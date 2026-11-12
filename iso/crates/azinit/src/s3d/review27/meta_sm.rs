//! REVIEW27 regression tests (REGRESS27): one per finding, each reproducing the failure on the code REVIEW27
//! read. A known open bug is `#[ignore = "RNN open: ..."]`; its fix lane removes the marker in the commit of the
//! fix. Index: iso/docs/REVIEW27-TESTS.md.
//!
//! The state machine (`meta/sm.rs`): R35 (a failed snapshot install left an empty in-memory meta.db behind;
//! fixed), R36 (the meta renames had no directory fsync after them; fixed by b3c73b5d).

use std::time::Duration;

use openraft::storage::{RaftSnapshotBuilder, RaftStateMachine};

use super::*;

fn entry(index: u64, key: &str) -> Entry {
    Entry {
        log_id: LogId::new(openraft::CommittedLeaderId::new(1, 1), index),
        payload: EntryPayload::Normal(RaftRequest::Put {
            bucket: "b".into(),
            key: key.into(),
            meta: azlin_proto::raft::ObjectMeta {
                size: azlin_proto::units::ByteSize::new(1),
                etag: "e".into(),
                ..Default::default()
            },
            if_match: None,
            if_none_match_any: false,
            quota: azlin_proto::raft::QuotaCheck::Enforce(azlin_proto::raft::StoredBytes(u64::MAX)),
        }),
    }
}

/// R35: `install_snapshot` swaps meta.db for an in-memory placeholder under the lock, then
/// removes the WAL, renames the received file over meta.db and opens it. Any error on that way
/// (the WAL removal, the rename, `MetaDb::open` on ENOSPC) returned with the placeholder still in
/// place: Raft went fatal (R04) and every local read (`uploads_list`, `usage`, `held`, the PG
/// engine's and the admin reads) answered from an empty database. Fixed by abd59771 (the file as
/// it is opens again after a failed install). Here the rename over meta.db fails (an injected
/// fault, keyed by the follower's path: a read-only directory does not stop root, so the test
/// runs in CI's containers too): the install fails, and the state machine still answers from the
/// old file.
#[tokio::test]
async fn r35_a_failed_snapshot_install_keeps_the_old_meta_db() {
    let dir = tempfile::tempdir().unwrap();
    let mut leader =
        StateMachine::open(&dir.path().join("l/l.db"), &dir.path().join("ls")).unwrap();
    leader
        .apply(vec![entry(1, "k1"), entry(2, "k2")])
        .await
        .unwrap();
    let snap = leader.build_snapshot().await.unwrap();
    // the follower's meta.db in a directory of its own, its snapshots elsewhere
    let fdir = dir.path().join("f");
    let fdb = fdir.join("f.db");
    let mut follower = StateMachine::open(&fdb, &dir.path().join("fs")).unwrap();
    follower.apply(vec![entry(1, "old")]).await.unwrap();
    let mut incoming = follower.begin_receiving_snapshot().await.unwrap();
    let mut from = snap.snapshot;
    tokio::io::copy(&mut from, &mut incoming).await.unwrap();
    tokio::io::AsyncWriteExt::shutdown(&mut incoming)
        .await
        .unwrap();
    *crate::s3d::meta::sm::FAIL_INSTALL_AT.lock().unwrap() = Some(fdb.clone());
    let installed = follower.install_snapshot(&snap.meta, incoming).await;
    assert!(
        crate::s3d::meta::sm::FAIL_INSTALL_AT
            .lock()
            .unwrap()
            .is_none(),
        "the fault never fired: the install did not reach its rename"
    );
    assert!(installed.is_err(), "the rename over meta.db failed");
    let db = follower.lock();
    let old = db.object("b", "old", false);
    assert!(
        matches!(old, Ok(Some(_))),
        "R35: after a failed snapshot install the state machine answers from an empty in-memory \
         placeholder instead of the old meta.db: object b/old = {old:?}"
    );
    assert!(
        matches!(db.object("b", "k1", false), Ok(None)),
        "the snapshot was installed after all"
    );
}

/// R35's last case (test review: only the rename's failure was run): the received snapshot is
/// renamed over meta.db, and then opening it fails (`MetaDb::open` on ENOSPC). The install fails,
/// and the state machine answers from the file now in meta.db's place, the received snapshot,
/// never from the empty in-memory placeholder the install swapped in.
#[tokio::test]
async fn r35_a_meta_db_that_does_not_open_after_the_install_s_rename_is_opened_again() {
    let dir = tempfile::tempdir().unwrap();
    let mut leader =
        StateMachine::open(&dir.path().join("l/l.db"), &dir.path().join("ls")).unwrap();
    leader
        .apply(vec![entry(1, "k1"), entry(2, "k2")])
        .await
        .unwrap();
    let snap = leader.build_snapshot().await.unwrap();
    let fdb = dir.path().join("f").join("f.db");
    let mut follower = StateMachine::open(&fdb, &dir.path().join("fs")).unwrap();
    follower.apply(vec![entry(1, "old")]).await.unwrap();
    let mut incoming = follower.begin_receiving_snapshot().await.unwrap();
    let mut from = snap.snapshot;
    tokio::io::copy(&mut from, &mut incoming).await.unwrap();
    tokio::io::AsyncWriteExt::shutdown(&mut incoming)
        .await
        .unwrap();
    *crate::s3d::meta::sm::FAIL_OPEN_AFTER_INSTALL_AT
        .lock()
        .unwrap() = Some(fdb.clone());
    let installed = follower.install_snapshot(&snap.meta, incoming).await;
    assert!(
        crate::s3d::meta::sm::FAIL_OPEN_AFTER_INSTALL_AT
            .lock()
            .unwrap()
            .is_none(),
        "the fault never fired: the install did not reach its open"
    );
    assert!(installed.is_err(), "the open after the rename failed");
    let db = follower.lock();
    for key in ["k1", "k2"] {
        let got = db.object("b", key, false);
        assert!(
            matches!(got, Ok(Some(_))),
            "R35: after the failed open the state machine answers from an empty placeholder, not \
             from the file in meta.db's place: object b/{key} = {got:?}"
        );
    }
    assert!(
        matches!(db.object("b", "old", false), Ok(None)),
        "the old meta.db came back although the new one was renamed over it"
    );
}

/// R36: meta.db, the snapshots and raft.db are put in place by `rename` (the mirror's snapshot,
/// the heal, the restore of meta.db, the snapshot install over meta.db, `rebuild_broken`), and
/// the snapshot pointers `current.json`/`previous.json` are replaced. No rename was followed by an
/// fsync of its directory. A power cut right after one can bring the old name back or lose the new
/// file, although the node went on as if it were there: `current.json` pointing at an older
/// snapshot whose log entries were purged already.
///
/// No fault layer models directory entries, so this checks the code itself: nothing in meta/
/// renames, writes or replaces a file raw (`fs::rename(`, `tokio::fs::rename(`, `fs::write(`,
/// `write_atomic(`); every rename goes through `util::durable::rename_synced` and every replace
/// through `DurableFile`, whose own test (`k3_11_a_replace_syncs_the_file_then_renames_then_syncs_
/// the_directory`) proves the directory sync, and meta uses them.
///
/// The scan is the shared gate's (`azlin_proto::pins::gate`, with the RF3 gate's needles and their
/// own cases): every compiled file of s3d/meta, test items and comments left out by the lexer, so
/// a test-only item near a file's top cuts nothing short (a text cut saw 63 of sm.rs's lines).
#[cfg(unix)]
#[test]
fn r36_every_meta_rename_is_followed_by_a_directory_sync() {
    use azlin_proto::pins::gate::{self, Root};
    const PATTERNS: [&str; 6] = [
        "fs::rename(",
        "fs::write(",
        "fs::copy(",
        "write_atomic",
        "fn rename_synced",
        "fn sync_dir",
    ];
    let needles: Vec<_> = crate::util::durable::tests::rf3_needles()
        .into_iter()
        .filter(|n| PATTERNS.contains(&n.name.as_str()))
        .collect();
    assert_eq!(
        needles.len(),
        PATTERNS.len(),
        "every pattern is one of the RF3 gate's needles"
    );
    gate::self_test(&needles);
    let meta: Vec<gate::Code> = gate::files(&[Root {
        dir: "iso/crates/azinit/src",
        min_files: 100,
    }])
    .into_iter()
    .filter(|f| f.rel.starts_with("iso/crates/azinit/src/s3d/meta/"))
    .collect();
    for name in ["sm.rs", "logstore.rs", "db.rs", "mod.rs"] {
        assert!(
            meta.iter()
                .any(|f| f.rel.ends_with(&format!("/meta/{name}"))),
            "the scan reads meta/{name}"
        );
    }
    let raw: Vec<String> = gate::hits(&meta, &needles)
        .into_iter()
        .map(|h| format!("{}:{}: {} ({})", h.rel, h.line, h.text, h.needle))
        .collect();
    assert!(
        raw.is_empty(),
        "R36: these put meta files in place around util::durable, with no directory fsync after \
         them, so a power cut can undo them: {raw:#?}"
    );
    let sm = gate::code(include_str!("../meta/sm.rs"));
    let sm: Vec<&str> = sm.lines().map(str::trim).collect();
    assert!(
        sm.iter()
            .any(|l| l.starts_with("use crate::util::durable::") && l.contains("rename_synced")),
        "meta/sm.rs renames through the helper that syncs the directory"
    );
    assert!(
        sm.iter()
            .any(|l| l.contains("DurableFile::new(snap_dir.join(CURRENT))")),
        "current.json is replaced durably"
    );
}

/// REVIEW28 B6-TS3: R36 above is a source gate over s3d/meta, and the property it protects - a
/// directory sync after the rename that puts meta.db in place - was proven only by `util::durable`'s
/// own test. Here the real install runs, with the directory sync of meta.db's directory armed to
/// fail (the seam `durable_tests` uses): the install reports the failure, and the fault is spent -
/// the sync was made, after the rename, on the path the install takes. An install whose rename was
/// not followed by a directory sync leaves the fault waiting and the install succeeds.
#[cfg(unix)]
#[tokio::test]
async fn b6_ts3_a_snapshot_install_syncs_meta_db_s_directory_after_its_rename() {
    use crate::util::durable::{dir_sync_fault_waits, fail_next_dir_sync};
    let dir = tempfile::tempdir().unwrap();
    let mut leader =
        StateMachine::open(&dir.path().join("l/l.db"), &dir.path().join("ls")).unwrap();
    leader
        .apply(vec![entry(1, "k1"), entry(2, "k2")])
        .await
        .unwrap();
    let snap = leader.build_snapshot().await.unwrap();
    let fdir = dir.path().join("f");
    let fdb = fdir.join("f.db");
    let mut follower = StateMachine::open(&fdb, &dir.path().join("fs")).unwrap();
    follower.apply(vec![entry(1, "old")]).await.unwrap();
    let mut incoming = follower.begin_receiving_snapshot().await.unwrap();
    let mut from = snap.snapshot;
    tokio::io::copy(&mut from, &mut incoming).await.unwrap();
    tokio::io::AsyncWriteExt::shutdown(&mut incoming)
        .await
        .unwrap();
    fail_next_dir_sync(&fdir);
    let installed = follower.install_snapshot(&snap.meta, incoming).await;
    assert!(
        !dir_sync_fault_waits(&fdir),
        "B6-TS3: the install renamed the received file over meta.db and never synced its directory"
    );
    assert!(
        installed.is_err(),
        "a directory that did not sync is a failed install, not a silent one"
    );
    // the rename had happened: the state machine answers from the file now in meta.db's place
    let db = follower.lock();
    assert!(
        matches!(db.object("b", "k1", false), Ok(Some(_))),
        "the renamed snapshot is what meta.db holds"
    );
}

/// B6-TS3, the other put-in-place on the way: a new snapshot of meta.db is renamed from its
/// building file to its name and the directory synced, before the pointer `current.json` may name
/// it. The snapshot directory's sync is armed to fail; building the snapshot reports it.
#[cfg(unix)]
#[tokio::test]
async fn b6_ts3_a_new_snapshot_is_renamed_into_its_name_and_the_directory_synced() {
    use crate::util::durable::{dir_sync_fault_waits, fail_next_dir_sync};
    let dir = tempfile::tempdir().unwrap();
    let snaps = dir.path().join("ls");
    let mut sm = StateMachine::open(&dir.path().join("l/l.db"), &snaps).unwrap();
    sm.apply(vec![entry(1, "k1")]).await.unwrap();
    fail_next_dir_sync(&snaps);
    let built = sm.build_snapshot().await;
    assert!(
        !dir_sync_fault_waits(&snaps),
        "B6-TS3: the snapshot was renamed into its name and its directory never synced"
    );
    assert!(built.is_err(), "the failed sync is the failed snapshot");
}

// ---- REVIEW28 -------------------------------------------------------------------------------------

/// REVIEW28 B5-2: `install_snapshot` held the readers and the apply's lock until the copy of the
/// installed snapshot to the mirror device was done, so every read of the block parked on a slot
/// and every apply waited for tens of seconds on a large meta.db, and the leader's chunk timed
/// out. The gate holds the mirror copy; while it waits, a read and an apply must go through.
#[tokio::test]
async fn review28_b5_2_reads_and_applies_go_on_while_an_installed_snapshot_is_mirrored() {
    let dir = tempfile::tempdir().unwrap();
    let mut leader =
        StateMachine::open(&dir.path().join("l/l.db"), &dir.path().join("ls")).unwrap();
    leader
        .apply(vec![entry(1, "k1"), entry(2, "k2")])
        .await
        .unwrap();
    let snap = leader.build_snapshot().await.unwrap();
    let mirror = dir.path().join("mirror");
    let mut follower = StateMachine::open(&dir.path().join("f/f.db"), &dir.path().join("fs"))
        .unwrap()
        .with_snapshot_mirror(&mirror);
    follower.apply(vec![entry(1, "old")]).await.unwrap();
    let mut incoming = follower.begin_receiving_snapshot().await.unwrap();
    let mut from = snap.snapshot;
    tokio::io::copy(&mut from, &mut incoming).await.unwrap();
    tokio::io::AsyncWriteExt::shutdown(&mut incoming)
        .await
        .unwrap();
    let (release, hold) = std::sync::mpsc::channel::<()>();
    *crate::s3d::meta::sm::MIRROR_GATE.lock().unwrap() = Some((mirror.clone(), hold));
    let mut installing = follower.clone();
    let meta = snap.meta.clone();
    let install = tokio::spawn(async move { installing.install_snapshot(&meta, incoming).await });
    // the install is at the mirror copy once the gate has been taken
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while crate::s3d::meta::sm::MIRROR_GATE.lock().unwrap().is_some() {
        assert!(
            std::time::Instant::now() < deadline,
            "the install never reached the mirror copy"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // while the copy waits: a read of the installed database, and an apply on top of it
    let read = tokio::time::timeout(
        Duration::from_secs(3),
        follower.read(|db| db.object("b", "k1", false).map_err(|e| e.to_string())),
    )
    .await
    .expect("B5-2: a read waited for the mirror copy");
    assert!(matches!(read, Ok(Some(_))), "{read:?}");
    let applied = tokio::time::timeout(
        Duration::from_secs(3),
        follower.apply(vec![entry(3, "later")]),
    )
    .await
    .expect("B5-2: an apply waited for the mirror copy");
    assert!(applied.is_ok());
    drop(release);
    install.await.unwrap().unwrap();
}

/// REVIEW28 B1-6: a read took the reader slot its counter named and waited behind whatever ran
/// there, while the other three connections sat idle. It takes the first free slot now, and when
/// all are held it waits no longer than its own budget.
#[test]
fn review28_b1_6_a_slow_read_on_one_connection_does_not_hold_up_reads_that_find_another_free() {
    use azlin_proto::outcome::Read;
    let dir = tempfile::tempdir().unwrap();
    let sm = StateMachine::open(&dir.path().join("m.db"), &dir.path().join("snaps")).unwrap();
    let (started_tx, started_rx) = std::sync::mpsc::channel::<()>();
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let slow = {
        let sm = sm.clone();
        std::thread::spawn(move || {
            sm.read_blocking(READ_BUDGET, |_| {
                let _ = started_tx.send(());
                let _ = release_rx.recv_timeout(Duration::from_secs(10));
                Read::Found(())
            })
        })
    };
    started_rx.recv_timeout(Duration::from_secs(10)).unwrap();
    // four quick reads: the rotation sends the fourth to the slot the slow read holds
    let quick: Vec<_> = (0..4)
        .map(|_| {
            let sm = sm.clone();
            std::thread::spawn(move || {
                let t = std::time::Instant::now();
                let r = sm.read_blocking(READ_BUDGET, |db| {
                    db.object("b", "x", false).map_err(|e| e.to_string())
                });
                (r.is_ok(), t.elapsed())
            })
        })
        .collect();
    for q in quick {
        let (ok, took) = q.join().unwrap();
        assert!(ok);
        assert!(
            took < Duration::from_millis(500),
            "B1-6: a quick read waited {took:?} behind the slow one"
        );
    }
    let _ = release_tx.send(());
    let _ = slow.join();
}

/// REVIEW28 B1-6: with every connection held, a read gives up after its budget instead of waiting
/// for ever.
#[test]
fn review28_b1_6_with_every_connection_held_a_read_gives_up_after_its_budget() {
    use azlin_proto::outcome::Read;
    let dir = tempfile::tempdir().unwrap();
    let sm = StateMachine::open(&dir.path().join("m.db"), &dir.path().join("snaps")).unwrap();
    let (started_tx, started_rx) = std::sync::mpsc::channel::<()>();
    let release = std::sync::Arc::new(std::sync::Mutex::new(false));
    let holders: Vec<_> = (0..4)
        .map(|_| {
            let (sm, started, release) = (sm.clone(), started_tx.clone(), release.clone());
            std::thread::spawn(move || {
                sm.read_blocking(READ_BUDGET, |_| {
                    let _ = started.send(());
                    let until = std::time::Instant::now() + Duration::from_secs(10);
                    while !*release.lock().unwrap() && std::time::Instant::now() < until {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Read::Found(())
                })
            })
        })
        .collect();
    for _ in 0..4 {
        started_rx.recv_timeout(Duration::from_secs(10)).unwrap();
    }
    let t = std::time::Instant::now();
    let r = sm.read_blocking(Duration::from_millis(300), |db| {
        db.object("b", "x", false).map_err(|e| e.to_string())
    });
    let took = t.elapsed();
    assert!(
        matches!(&r, Err(why) if why.contains("stayed busy")),
        "B1-6: {r:?}"
    );
    assert!(took < Duration::from_secs(3), "{took:?}");
    *release.lock().unwrap() = true;
    for h in holders {
        let _ = h.join();
    }
}

/// REVIEW28 B5-3: a snapshot that cannot fit is not started: it wrote until the disk was full,
/// removed what it wrote, waited ten seconds and did it again, and each try took the last free
/// bytes from meta.db and the Raft log. Nothing is written when the room is short.
#[test]
fn review28_b5_3_a_snapshot_that_cannot_fit_waits_without_writing() {
    let room = |bytes: u64, inodes: Option<u64>| {
        Some(Room {
            bytes: azlin_proto::units::ByteSize::new(bytes),
            inodes,
        })
    };
    let e = snapshot_room(30 << 30, room(20 << 30, Some(1000))).unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::StorageFull);
    assert!(snapshot_room(30 << 30, room(40 << 30, Some(1000))).is_ok());
    assert!(
        snapshot_room(1 << 20, room(40 << 30, Some(0))).is_err(),
        "no inode"
    );
    assert!(
        snapshot_room(1 << 20, room(40 << 30, None)).is_ok(),
        "a filesystem that counts no inodes"
    );
    assert!(
        snapshot_room(30 << 30, None).is_ok(),
        "the room cannot be told"
    );
    // the margin: the file's size and the free space meta.db's applies keep
    assert!(snapshot_room(1 << 30, room((1 << 30) + META_FREE_MIN - 1, None)).is_err());
    assert!(snapshot_room(1 << 30, room((1 << 30) + META_FREE_MIN, None)).is_ok());
}

/// REVIEW28 B5-3 (the TR29 `building.db` failure): a create on a filesystem without room is
/// ENOSPC, which SQLite reports as `CannotOpen`; it is a full disk when the filesystem says it
/// has no room, and stays what it is when it has.
#[test]
fn review28_b5_3_cannot_open_on_a_filesystem_without_room_is_storage_full() {
    use std::io::ErrorKind;
    let cannot_open = || std::io::Error::other("unable to open database file");
    let no_bytes = Some(Room {
        bytes: azlin_proto::units::ByteSize::new(0),
        inodes: Some(5),
    });
    assert_eq!(
        classify(cannot_open(), no_bytes).kind(),
        ErrorKind::StorageFull
    );
    let no_inodes = Some(Room {
        bytes: azlin_proto::units::ByteSize::new(100 << 30),
        inodes: Some(0),
    });
    assert_eq!(
        classify(cannot_open(), no_inodes).kind(),
        ErrorKind::StorageFull
    );
    let roomy = Some(Room {
        bytes: azlin_proto::units::ByteSize::new(100 << 30),
        inodes: Some(1_000_000),
    });
    assert_eq!(
        classify(cannot_open(), roomy).kind(),
        ErrorKind::Other,
        "a permissions fault must not read as a full disk for ever"
    );
    assert_eq!(classify(cannot_open(), None).kind(), ErrorKind::Other);
    let full = std::io::Error::new(ErrorKind::StorageFull, "full");
    assert_eq!(classify(full, roomy).kind(), ErrorKind::StorageFull);
}

/// REVIEW28 B5-3: a disk that stays full is asked less and less often.
#[test]
fn review28_b5_3_the_wait_backs_off() {
    let secs: Vec<u64> = (0..8).map(|n| snapshot_full_wait(n).as_secs()).collect();
    assert_eq!(secs, [10, 20, 40, 80, 160, 300, 300, 300]);
    assert_eq!(snapshot_full_wait(u32::MAX).as_secs(), 300);
}

/// X-DELTA-EDGE-6 (E4): openraft answers the leader's last chunk of a snapshot only when the state
/// machine has installed it ("the response can only be sent when the snapshot is installed",
/// openraft 0.9.25 `handle_install_full_snapshot`), under the leader's `install_snapshot_timeout`:
/// whatever the install does before it returns counts against that timeout and grows with meta.db.
/// The copy of the installed snapshot to the mirror device is the pass on the slowest device (a data
/// disk) and nothing of the node waits for it, so the install is answered while the copy still waits
/// at its gate, the mirror gets the snapshot after, and the installed database is in use meanwhile.
/// RED on the code before: the install did not return until the copy was done, here until the gate
/// opened.
#[tokio::test]
async fn x_delta_edge_6_the_install_is_answered_before_the_snapshot_reaches_the_mirror() {
    let dir = tempfile::tempdir().unwrap();
    let mut leader =
        StateMachine::open(&dir.path().join("l/l.db"), &dir.path().join("ls")).unwrap();
    leader
        .apply(vec![entry(1, "k1"), entry(2, "k2")])
        .await
        .unwrap();
    let snap = leader.build_snapshot().await.unwrap();
    let mirror = dir.path().join("mirror");
    let mut follower = StateMachine::open(&dir.path().join("f/f.db"), &dir.path().join("fs"))
        .unwrap()
        .with_snapshot_mirror(&mirror);
    follower.apply(vec![entry(1, "old")]).await.unwrap();
    let mut incoming = follower.begin_receiving_snapshot().await.unwrap();
    let mut from = snap.snapshot;
    tokio::io::copy(&mut from, &mut incoming).await.unwrap();
    tokio::io::AsyncWriteExt::shutdown(&mut incoming)
        .await
        .unwrap();
    let (release, hold) = std::sync::mpsc::channel::<()>();
    *crate::s3d::meta::sm::MIRROR_GATE.lock().unwrap() = Some((mirror.clone(), hold));
    let mut installing = follower.clone();
    let meta = snap.meta.clone();
    let install = tokio::spawn(async move { installing.install_snapshot(&meta, incoming).await });
    // answered while the copy to the mirror has not run
    let answered = tokio::time::timeout(Duration::from_secs(20), install)
        .await
        .expect(
            "EDGE-6: the install waited for the copy to the mirror device, and the leader's chunk \
             RPC with it",
        );
    answered.unwrap().unwrap();
    // the copy is at its gate (taken once it waits), and the mirror holds nothing yet
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while crate::s3d::meta::sm::MIRROR_GATE.lock().unwrap().is_some() {
        assert!(
            std::time::Instant::now() < deadline,
            "the copy to the mirror never started after the answer"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        read_info(&mirror.join(CURRENT)).is_none(),
        "the mirror holds no snapshot while its copy waits"
    );
    // the installed database is in use meanwhile
    let read = follower
        .read(|db| db.object("b", "k1", false).map_err(|e| e.to_string()))
        .await;
    assert!(matches!(read, Ok(Some(_))), "{read:?}");
    drop(release);
    // the copy runs after the gate: the mirror names the snapshot and holds it whole
    let file = snapshot_file(&snap.meta);
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    loop {
        let named = read_info(&mirror.join(CURRENT)).is_some_and(|i| i.file == file);
        if named && mirror.join(&file).exists() {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the mirror never got the installed snapshot"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(
        file_blake3(&mirror.join(&file)).unwrap(),
        file_blake3(&follower.snap_dir.join(&file)).unwrap(),
        "the mirror's copy is the kept snapshot"
    );
}

/// X-DELTA-EDGE-6 (E4): a large database through the production entry, the install a follower
/// makes at the last chunk of a snapshot: a meta.db padded with 96 MiB of blobs is received into
/// `incoming.db` and installed. It is whole (every row), the kept snapshot is its copy and names
/// its BLAKE3, the mirror gets it after the answer, and the time the answer took is printed (this
/// is a measurement, not an oracle: the passes before the answer - sync, quick check, copy, hash -
/// each read or write the file once, so the time is a multiple of the device's pass over it).
#[tokio::test]
async fn x_delta_edge_6_a_large_snapshot_is_installed_whole_and_its_time_is_measured() {
    const MIB: usize = 96;
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src.db");
    {
        let db = MetaDb::open(&src).unwrap();
        db.conn
            .execute_batch("create table pad(x blob not null)")
            .unwrap();
        for _ in 0..MIB {
            db.conn
                .execute("insert into pad values (randomblob(1048576))", [])
                .unwrap();
        }
        db.conn
            .execute_batch("pragma wal_checkpoint(truncate)")
            .unwrap();
    }
    let size = std::fs::metadata(&src).unwrap().len();
    assert!(size > (MIB as u64) << 20, "setup: the database is {size} B");
    let meta = SnapshotMeta {
        last_log_id: Some(LogId::new(openraft::CommittedLeaderId::new(1, 1), 7)),
        last_membership: Default::default(),
        snapshot_id: "x-delta-edge-6".into(),
    };
    let mirror = dir.path().join("mirror");
    let mut follower = StateMachine::open(&dir.path().join("f/f.db"), &dir.path().join("fs"))
        .unwrap()
        .with_snapshot_mirror(&mirror);
    let mut incoming = follower.begin_receiving_snapshot().await.unwrap();
    let mut from = tokio::fs::File::open(&src).await.unwrap();
    tokio::io::copy(&mut from, &mut incoming).await.unwrap();
    tokio::io::AsyncWriteExt::shutdown(&mut incoming)
        .await
        .unwrap();
    let started = std::time::Instant::now();
    follower.install_snapshot(&meta, incoming).await.unwrap();
    let took = started.elapsed();
    eprintln!(
        "EDGE-6: a {} MiB snapshot was installed in {took:?} ({:.0} MiB/s)",
        size >> 20,
        (size >> 20) as f64 / took.as_secs_f64()
    );
    let rows: Result<i64, String> = follower
        .read(|db| {
            db.conn
                .query_row("select count(*) from pad", [], |r| r.get(0))
                .map_err(|e| e.to_string())
        })
        .await;
    assert_eq!(rows, Ok(MIB as i64), "every row is there");
    let kept = read_info(&follower.snap_dir.join(CURRENT)).expect("the install named its snapshot");
    assert_eq!(kept.file, snapshot_file(&meta));
    assert_eq!(
        kept.blake3,
        Some(file_blake3(&src).unwrap()),
        "the kept snapshot is a whole copy of what was received"
    );
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    while !read_info(&mirror.join(CURRENT)).is_some_and(|i| i.file == kept.file) {
        assert!(
            std::time::Instant::now() < deadline,
            "the mirror never got the installed snapshot"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}
