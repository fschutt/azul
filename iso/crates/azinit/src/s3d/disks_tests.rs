//! The node's disk work as `GET /admin/disks` shows it (`s3d/disks.rs`): a running rebalance
//! shows the pieces and bytes it moved so far, across its rounds, while it runs - not only once
//! it ended - so `azctl dev rebalance` and AzCtl's Local page can show the moves as they happen.

use super::*;

#[test]
fn a_running_rebalance_shows_its_moves_so_far_across_its_rounds() {
    let ops = DiskOps::default();
    ops.begin_rebalance(1_700_000_000);
    let p = ops.last_rebalance.lock().unwrap().clone().unwrap();
    assert_eq!(
        (p.label.as_str(), p.state, p.moved, p.bytes),
        ("*", MoveState::Running, 0, ByteSize::new(0))
    );
    // the second round, after a first that moved 10 pieces of 1000 bytes, is at 4 of 400
    ops.report(
        Report::Rebalance {
            moved: 10,
            bytes: 1000,
        },
        4,
        400,
    );
    let p = ops.last_rebalance.lock().unwrap().clone().unwrap();
    assert_eq!((p.moved, p.bytes), (14, ByteSize::new(1400)));
    assert_eq!(p.started_at, UnixSecs::new(1_700_000_000));
    assert_eq!(p.state, MoveState::Running);
}

#[test]
fn an_evacuation_shows_its_own_moves_and_leaves_the_rebalance_alone() {
    let ops = DiskOps::default();
    ops.evacuations.lock().unwrap().insert(
        "azlin-data1".into(),
        Progress {
            label: "azlin-data1".into(),
            state: MoveState::Running,
            ..Default::default()
        },
    );
    ops.report(Report::Evacuation("azlin-data1"), 7, 700);
    {
        let ev = ops.evacuations.lock().unwrap();
        let p = ev.get("azlin-data1").unwrap();
        assert_eq!((p.moved, p.bytes), (7, ByteSize::new(700)));
    }
    assert!(ops.last_rebalance.lock().unwrap().is_none());
}

#[test]
fn a_report_after_the_rebalance_ended_keeps_its_final_figures() {
    let ops = DiskOps::default();
    *ops.last_rebalance.lock().unwrap() = Some(Progress {
        label: "*".into(),
        state: MoveState::Done,
        moved: 3,
        bytes: ByteSize::new(30),
        ..Default::default()
    });
    ops.report(Report::Rebalance { moved: 0, bytes: 0 }, 9, 90);
    let p = ops.last_rebalance.lock().unwrap().clone().unwrap();
    assert_eq!(
        (p.state, p.moved, p.bytes),
        (MoveState::Done, 3, ByteSize::new(30))
    );
}

/// X-DELTA-NODE-DATA-7: the disks a map has on a server are the ones it has in or draining; a disk
/// it has out, and another server's, are not. The GC's sweep and a rescan's candidates both ask
/// this one function.
#[test]
fn x_delta_node_data_7_a_map_places_the_disks_in_or_draining_of_the_server() {
    use azlin_proto::placement::{Disk, Rule};
    let mut m = azlin_proto::placement::fixture::first("t", Rule::THREE_DCS_ONE_SERVER, 0);
    for (id, server, state) in [
        (1, 1, DiskState::In),
        (2, 1, DiskState::Draining),
        (3, 1, DiskState::Out),
        (4, 2, DiskState::In),
    ] {
        m.disks.push(Disk {
            id,
            server,
            tag: format!("t{id}"),
            capacity_gb: 16_000,
            state,
            weight_milli: 1000,
        });
    }
    assert_eq!(placed_on(&m, 1), vec![1, 2], "in and draining; not out");
    assert_eq!(placed_on(&m, 2), vec![4]);
    assert_eq!(placed_on(&m, 3), Vec::<u32>::new(), "a server with no disk");
}

/// REVIEW28 X-AR1-16: `rescan` had no guard, so two at once (an operator's call and the rescan after
/// a format) each released the failed disks and tried to rejoin them under the other; and
/// `rebalance` swapped a flag and cleared it at the end of its task, which a panic skipped. A
/// rescan now takes its turn: it waits for the one that runs, takes the key when that ends, and
/// gives up with a sentence after its bound. RED by reasoning: `queue_for` and `DiskOps::one` do
/// not exist on the old code.
#[tokio::test(start_paused = true)]
async fn x_ar1_16_a_rescan_waits_for_the_one_that_runs_and_gives_up_after_its_bound() {
    let ops = DiskOps::default();
    let first = queue_for(&ops.one, RESCAN, Duration::from_secs(1))
        .await
        .unwrap();
    // a second waits, and takes its turn when the first ends
    let one = ops.one.clone();
    let second = tokio::spawn(async move {
        queue_for(&one, RESCAN, Duration::from_secs(60))
            .await
            .map(drop)
    });
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert!(
        !second.is_finished(),
        "a rescan ran beside the one that runs"
    );
    drop(first);
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(second.await.unwrap(), Ok(()));
    // one that does not end in time: the waiter gives up and says so
    let held = ops.one.begin(RESCAN, "a rescan").unwrap();
    let late = queue_for(&ops.one, RESCAN, Duration::from_secs(3)).await;
    assert!(
        late.as_ref()
            .err()
            .is_some_and(|e| e.contains("still running after 3 s")),
        "{:?}",
        late.err()
    );
    drop(held);
    // a rebalance and a rescan are different runs; the snapshot reads the rebalance's guard
    let rebalance = ops.one.begin(REBALANCE, "a rebalance").unwrap();
    assert!(queue_for(&ops.one, RESCAN, Duration::from_secs(1))
        .await
        .is_ok());
    assert!(ops.one.is_held(&REBALANCE));
    drop(rebalance);
    assert!(
        !ops.one.is_held(&REBALANCE),
        "a rebalance that ended or panicked is not running"
    );
}

// ---- X-DELTA-NODE-INIT-24: data disks init mounted after the start ------------------------------

/// The directory tree of a node's data disks: `azlin-data0..2` under a temporary root, the first open
/// in a store (what the `--data-dir` arguments of s3d's start named), and `root/azlin-dataN` for the
/// table of mounts.
fn late_disks() -> (tempfile::TempDir, crate::s3d::store::Store) {
    let root = tempfile::tempdir().unwrap();
    for n in 0..3 {
        std::fs::create_dir_all(root.path().join(format!("azlin-data{n}"))).unwrap();
    }
    // what the node gives its store at its start: the store checks what it opens - this node's, an XFS
    // mount in the table the tests write (X-DELTA-NODE3-4)
    let store = crate::s3d::store::Store::open(
        &[root.path().join("azlin-data0")],
        1 << 20,
        crate::s3d::store::Admission {
            node_id: NODE,
            mounts: Some(root.path().join(TABLE)),
        },
    )
    .unwrap();
    (root, store)
}

/// Where the tests write the kernel's table of mounts: the file the store's admission names.
const TABLE: &str = "mounts-table";

/// One look for late-mounted disks with `mounts` as the kernel's table of mounts at that moment.
fn adopt(
    root: &tempfile::TempDir,
    store: &crate::s3d::store::Store,
    answer: &crate::s3d::health::LabelsAnswer,
    mounts: &str,
) -> Vec<String> {
    std::fs::write(root.path().join(TABLE), mounts).unwrap();
    adopt_into(store, answer)
}

/// A table of mounts as the kernel prints it, listing `labels` under `root` with `fstype`.
fn mounts_of(root: &Path, labels: &[&str], fstype: &str) -> String {
    labels
        .iter()
        .map(|l| {
            format!(
                "/dev/sd{l} {}/{l} {fstype} rw,noatime,attr2,inode64 0 0\n",
                root.display()
            )
        })
        .collect()
}

/// init's list of the data labels, as `(label, state)`.
fn labels_of(disks: &[(&str, crate::s3d::health::LabelState)]) -> crate::s3d::health::LabelsAnswer {
    crate::s3d::health::LabelsAnswer {
        at: UnixSecs::new(1_700_000_000),
        disks: disks
            .iter()
            .map(|(label, state)| crate::s3d::health::LabeledDisk {
                dev: format!("sd{label}"),
                label: label.to_string(),
                id: crate::s3d::inventory::FsId::new([0; 16]),
                state: *state,
            })
            .collect(),
    }
}

fn open_labels(store: &crate::s3d::store::Store) -> Vec<String> {
    store.disks().iter().map(|d| d.label.clone()).collect()
}

/// The node the tests' store belongs to: the owner mark a late disk is checked against.
const NODE: u64 = 1;

/// X-DELTA-NODE2-9: the late-mount look opened any data disk init lists as mounted, without the owner
/// check a start makes (`owner::owned_dirs`): a disk moved here from another server, marked for that
/// node, was opened by the node within 30 seconds - its writer thread, its tail repair - though a
/// start leaves it out. The look makes the start's check: another node's disk, and a disk whose mark
/// does not read, are left out (with the `data_dir` event) and looked at again at every look; this
/// node's own disk and a new one - marked as this node's now - are opened. RED by the fix reverted:
/// the other node's disk was opened.
#[test]
fn x_delta_node2_9_a_disk_marked_for_another_node_is_not_adopted() {
    use crate::s3d::health::LabelState::Mounted;
    use crate::s3d::owner::{mark, owner_of, Owner, OWNER_FILE};
    let (root, store) = late_disks();
    let dir = |n: u32| root.path().join(format!("azlin-data{n}"));
    // data1 was another server's disk (node 7); data2 is new
    mark(&dir(1), 7).unwrap();
    let answer = labels_of(&[
        ("azlin-data0", Mounted),
        ("azlin-data1", Mounted),
        ("azlin-data2", Mounted),
    ]);
    let mounts = mounts_of(
        root.path(),
        &["azlin-data0", "azlin-data1", "azlin-data2"],
        "xfs",
    );
    assert_eq!(adopt(&root, &store, &answer, &mounts), ["azlin-data2"]);
    assert_eq!(
        open_labels(&store),
        ["azlin-data0", "azlin-data2"],
        "another node's disk was opened"
    );
    assert_eq!(
        owner_of(&dir(1), NODE),
        Owner::Other(7),
        "its mark is left as it was"
    );
    assert_eq!(
        owner_of(&dir(2), NODE),
        Owner::Ours,
        "a new disk is marked as this node's"
    );
    // the next look: nothing to add, the other node's disk is still left out
    assert!(adopt(&root, &store, &answer, &mounts).is_empty());
    // a mark that does not read: whose disk it is is not known, so it is not opened either
    let (root, store) = late_disks();
    std::fs::write(root.path().join("azlin-data1").join(OWNER_FILE), b"garbage").unwrap();
    let answer = labels_of(&[("azlin-data0", Mounted), ("azlin-data1", Mounted)]);
    let mounts = mounts_of(root.path(), &["azlin-data0", "azlin-data1"], "xfs");
    assert!(adopt(&root, &store, &answer, &mounts).is_empty());
    assert_eq!(open_labels(&store), ["azlin-data0"]);
}

/// X-DELTA-NODE-INIT-24: init's first pass mounts the data disks one after another, s3d starts when
/// the pass ends or after ten minutes, and a disk that mounted after that was mounted and unseen -
/// s3d opened only what its start's arguments named and a rescan came from an operator - so its
/// placed disk counted `Down` from s3d's start and out after ten minutes. The look the node makes
/// every 30 seconds opens a data disk init lists as mounted that the kernel's table shows as an XFS
/// mount next to the open ones, once. RED by reasoning: `adopt_into` and `Store::ever_had` do not
/// exist on the old code, which opened nothing a start did not name.
#[test]
fn x_delta_node_init_24_a_data_disk_init_mounted_after_the_start_is_opened() {
    use crate::s3d::health::LabelState::{Mounted, Unmounted};
    let (root, store) = late_disks();
    // data1 mounted after the start; data2 is not mounted yet (its mount point may exist)
    let answer = labels_of(&[
        ("azlin-data0", Mounted),
        ("azlin-data1", Mounted),
        ("azlin-data2", Unmounted),
    ]);
    let mounts = mounts_of(root.path(), &["azlin-data0", "azlin-data1"], "xfs");
    assert_eq!(adopt(&root, &store, &answer, &mounts), ["azlin-data1"]);
    assert_eq!(open_labels(&store), ["azlin-data0", "azlin-data1"]);
    // the next look has nothing to add
    assert!(adopt(&root, &store, &answer, &mounts).is_empty());
    // data2 mounts later: it is opened at the look after init lists it
    let answer = labels_of(&[
        ("azlin-data0", Mounted),
        ("azlin-data1", Mounted),
        ("azlin-data2", Mounted),
    ]);
    let mounts = mounts_of(
        root.path(),
        &["azlin-data0", "azlin-data1", "azlin-data2"],
        "xfs",
    );
    assert_eq!(adopt(&root, &store, &answer, &mounts), ["azlin-data2"]);
    assert_eq!(
        open_labels(&store),
        ["azlin-data0", "azlin-data1", "azlin-data2"]
    );
}

/// The same look through the two readings it makes, init's list (a file in the readings directory)
/// and the kernel's table (a file): a list that is not there (no init, or init has not looked) and a
/// table that does not read each leave everything as it is.
#[test]
fn x_delta_node_init_24_the_look_reads_init_s_list_and_the_kernels_table() {
    use crate::s3d::health::LabelState::Mounted;
    let (root, store) = late_disks();
    let health = tempfile::tempdir().unwrap();
    let table = root.path().join(TABLE);
    std::fs::write(
        &table,
        mounts_of(root.path(), &["azlin-data0", "azlin-data1"], "xfs"),
    )
    .unwrap();
    // no list yet: nothing
    assert!(adopt_once_in(&store, health.path()).is_empty());
    let list = labels_of(&[("azlin-data0", Mounted), ("azlin-data1", Mounted)]);
    std::fs::write(
        health.path().join(crate::s3d::health::LABELS_FILE),
        serde_json::to_vec(&list).unwrap(),
    )
    .unwrap();
    // a table that does not read is no table of nothing mounted, and no table of everything: nothing
    std::fs::remove_file(&table).unwrap();
    assert!(adopt_once_in(&store, health.path()).is_empty());
    assert_eq!(open_labels(&store), ["azlin-data0"]);
    // both read: the late disk is opened
    std::fs::write(
        &table,
        mounts_of(root.path(), &["azlin-data0", "azlin-data1"], "xfs"),
    )
    .unwrap();
    assert_eq!(adopt_once_in(&store, health.path()), ["azlin-data1"]);
    assert_eq!(open_labels(&store), ["azlin-data0", "azlin-data1"]);
}

/// A list that says Mounted and a mount point with nothing mounted on it: init's list is not
/// refreshed at an unmount, and opening the directory would make a disk of the RAM root under it -
/// its volume files written there and hidden by the next mount. Only a directory the kernel's table
/// lists as an XFS mount is opened; another file system, the state `Unmounted` or `Doubled`, and a
/// label that is no data disk's are not; a mount point whose table entry is another disk's (a label
/// that is a prefix of it) is not either.
#[test]
fn x_delta_node_init_24_only_a_directory_the_kernel_lists_as_an_xfs_mount_is_opened() {
    use crate::s3d::health::LabelState::{Doubled, Mounted, Unmounted};
    let (root, store) = late_disks();
    let untouched = |n: u32| {
        std::fs::read_dir(root.path().join(format!("azlin-data{n}")))
            .unwrap()
            .count()
            == 0
    };
    let answer = labels_of(&[("azlin-data0", Mounted), ("azlin-data1", Mounted)]);
    // listed as mounted, nothing mounted at it
    let stale = mounts_of(root.path(), &["azlin-data0"], "xfs");
    assert!(adopt(&root, &store, &answer, &stale).is_empty());
    assert!(
        untouched(1),
        "nothing was written under an unmounted mount point"
    );
    // another file system at it
    let ext4 = mounts_of(root.path(), &["azlin-data0", "azlin-data1"], "ext4");
    assert!(adopt(&root, &store, &answer, &ext4).is_empty());
    assert!(untouched(1));
    // a longer label's entry is not this label's
    let longer = format!(
        "/dev/sdx {}/azlin-data10 xfs rw 0 0\n",
        root.path().display()
    );
    assert!(adopt(&root, &store, &answer, &longer).is_empty());
    assert!(untouched(1));
    // the states that are no mount, and a name that is no data disk's
    let mounts = mounts_of(
        root.path(),
        &["azlin-data0", "azlin-data1", "azlin-meta"],
        "xfs",
    );
    for state in [Unmounted, Doubled] {
        let not_mounted = labels_of(&[("azlin-data1", state)]);
        assert!(
            adopt(&root, &store, &not_mounted, &mounts).is_empty(),
            "{state:?}"
        );
        assert!(untouched(1), "{state:?}");
    }
    let meta = labels_of(&[("azlin-meta", Mounted)]);
    assert!(adopt(&root, &store, &meta, &mounts).is_empty());
    assert_eq!(open_labels(&store), ["azlin-data0"]);
}

/// A disk this process let go of - evacuated, or released after it failed - and that is still
/// mounted and listed (init's list is not refreshed at the unmount it was asked for) is not a disk
/// that appeared after the start: it is not opened again behind the operator's back.
#[test]
fn x_delta_node_init_24_a_disk_the_node_let_go_of_is_not_adopted_again() {
    use crate::s3d::health::LabelState::Mounted;
    let (root, store) = late_disks();
    let answer = labels_of(&[("azlin-data0", Mounted), ("azlin-data1", Mounted)]);
    let mounts = mounts_of(root.path(), &["azlin-data0", "azlin-data1"], "xfs");
    assert_eq!(adopt(&root, &store, &answer, &mounts), ["azlin-data1"]);
    // the evacuation of data1 ended: the store let go of it
    assert!(store.remove_disk("azlin-data1"));
    assert!(
        store.ever_had("azlin-data1"),
        "the store remembers it had it"
    );
    assert!(adopt(&root, &store, &answer, &mounts).is_empty());
    assert_eq!(open_labels(&store), ["azlin-data0"]);
    // the first disk too, a disk the start opened
    assert!(store.ever_had("azlin-data0"));
    assert!(!store.ever_had("azlin-data2"));
}

/// The look for late-mounted disks takes the rescan's turn: a rescan finds the disks as it left
/// them, and one that runs beside the look would find a disk the look opened a moment ago not new -
/// "no new disk" for an operator who just plugged one in. While a rescan runs the look waits for its
/// next round; while the look runs, a rescan queues behind it (`queue_for`).
#[tokio::test(start_paused = true)]
async fn x_delta_node_init_24_the_look_for_late_disks_never_runs_beside_a_rescan() {
    let ops = DiskOps::default();
    let rescan = queue_for(&ops.one, RESCAN, Duration::from_secs(1))
        .await
        .unwrap();
    assert!(ops.late_look_turn().is_none(), "a rescan runs");
    drop(rescan);
    let look = ops.late_look_turn().expect("free again");
    assert!(
        queue_for(&ops.one, RESCAN, Duration::from_secs(1))
            .await
            .is_err(),
        "a rescan waits for the look"
    );
    drop(look);
    assert!(ops.late_look_turn().is_some());
}
