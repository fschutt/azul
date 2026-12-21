//! X-DELTA-AZDRIVE-KEYS-32: a removal tells what runs for the drive to stop before it takes the
//! drive's credentials and files away. A job that goes on holds the credentials and writes what
//! the removal took (an index update that kept its folder, a transfer that kept its drive).

use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

use azul_storage::{cap::Cap, meta::MemoryBucket, testing::TempDir, Drive, DriveError};

use crate::{
    archive::{run_rescue, Stops},
    fileops::TransferKind,
    find::IndexInfo,
    raise_cancels_of, TransferJob,
};

fn job(source: &str, target: &str) -> TransferJob {
    let bucket: Arc<dyn Drive> = Arc::new(MemoryBucket::new());
    TransferJob {
        kind: TransferKind::Copy,
        source_id: source.to_string(),
        target_id: target.to_string(),
        source: Some(Arc::clone(&bucket)),
        target: Some(bucket),
        items: Vec::new(),
        target_prefix: String::new(),
        plan: None,
        cancel: Arc::new(AtomicBool::new(false)),
        auto: None,
        action: 0,
        paused: false,
        before: crate::suspend::Before::default(),
    }
}

#[test]
fn a_removal_stops_the_index_update_and_the_transfers_to_and_from_the_drive_and_no_others() {
    let mut transfers = HashMap::new();
    transfers.insert(1, job("d_1", "d_2"));
    transfers.insert(2, job("d_3", "d_1"));
    transfers.insert(3, job("d_2", "d_3"));
    let mut indexes = HashMap::new();
    indexes.insert(String::from("d_1"), IndexInfo::default());
    indexes.insert(String::from("d_2"), IndexInfo::default());

    assert_eq!(raise_cancels_of(&indexes, &transfers, "d_1"), 3);
    let raised = |job: &TransferJob| job.cancel.load(Ordering::SeqCst);
    assert!(raised(&transfers[&1]), "a transfer from the drive");
    assert!(raised(&transfers[&2]), "a transfer to the drive");
    assert!(!raised(&transfers[&3]), "another drives' transfer runs on");
    assert!(
        indexes["d_1"].cancel.load(Ordering::SeqCst),
        "its index update"
    );
    assert!(
        !indexes["d_2"].cancel.load(Ordering::SeqCst),
        "another drive's"
    );
    // a drive with nothing running has nothing to stop
    assert_eq!(raise_cancels_of(&indexes, &transfers, "d_9"), 0);
}

/// The copy of a locked drive to this computer reads through a drive that stops answering once the
/// removal raised its flag: nothing more is asked of a drive that is gone, and a run that is told
/// at its start copies nothing and says so.
#[test]
fn a_rescue_copy_reads_through_a_drive_that_stops_when_the_drive_is_removed() {
    let inner: Arc<dyn Drive> = Arc::new(MemoryBucket::new());
    inner.put("docs/a.txt", b"alpha").unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let drive = Stops {
        inner,
        stop: Arc::clone(&stop),
    };
    assert_eq!(drive.get("docs/a.txt").unwrap(), b"alpha");
    assert_eq!(drive.head("docs/a.txt").unwrap().size, 5);

    stop.store(true, Ordering::SeqCst);
    assert_eq!(drive.get("docs/a.txt"), Err(DriveError::Cancelled));
    assert_eq!(drive.head("docs/a.txt").unwrap_err(), DriveError::Cancelled);
    assert!(matches!(
        drive.get_range("docs/a.txt", azul_storage::ByteRange::new(0, Some(1))),
        Err(DriveError::Cancelled)
    ));
    assert!(matches!(
        drive.list(&azul_storage::ListRequest::recursive("")),
        Err(DriveError::Cancelled)
    ));

    let dir = TempDir::new("stop-rescue");
    let folder = dir.path().join("copy");
    let report = run_rescue(
        &drive,
        &folder,
        Cap::Unknown("no probe"),
        None,
        &mut |_, _| {},
    );
    assert_eq!(report.copied, 0);
    assert!(!folder.join("docs").exists(), "nothing was copied");
}

/// X-DELTA-STRUCT-DRIVE-3: `Stops` wrote seven methods and left twenty to the trait's defaults, so its
/// `site()` was a place of its own, `local_path` was none and `metadata` was the default's - the FILES-2
/// shape again, and the census could not see it (it was classified as an adapter that "forwards no more").
/// It is the drive below for every call that is no request - the place, the path, the conditional
/// vocabulary - and a request asks the flag first and is answered by the drive below.
#[test]
fn x_delta_struct_drive_3_stops_is_the_drive_below_for_the_place_and_the_path_and_asks_the_flag_for_a_request(
) {
    let dir = TempDir::new("stops-forwards");
    let folder: Arc<dyn Drive> = Arc::new(azul_storage::LocalDrive::new(dir.path().to_path_buf()));
    folder.put("a.txt", b"alpha").unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let drive = Stops {
        inner: Arc::clone(&folder),
        stop: Arc::clone(&stop),
    };
    // The place and the path are the folder's: the overlap guards and the fast path of a copy rest on them.
    assert_eq!(drive.site(), folder.site());
    assert!(matches!(
        drive.site(),
        azul_storage::xfer::Site::Disk { .. }
    ));
    assert_eq!(drive.local_path("a.txt"), folder.local_path("a.txt"));
    assert!(drive.local_path("a.txt").is_some());
    assert_eq!(drive.conditional_writes(), folder.conditional_writes());
    // A request is the drive below's answer while the flag is down, and a refusal when it is raised -
    // `metadata` among them, which the old `Stops` left to the trait's default.
    assert_eq!(drive.get("a.txt").unwrap(), b"alpha");
    assert_eq!(drive.metadata("a.txt"), folder.metadata("a.txt"));
    stop.store(true, Ordering::SeqCst);
    assert_eq!(drive.get("a.txt"), Err(DriveError::Cancelled));
    assert_eq!(drive.metadata("a.txt"), Err(DriveError::Cancelled));
    assert_eq!(
        drive.site(),
        folder.site(),
        "a question about the drive waits for no flag"
    );
}

/// A call of every method of `drive` (`azul_storage::testing::every_method`): the one-byte file and the two reasons it
/// needs are made HERE - a test item may name a `Chose` and write a file, the support module may do neither (the chose
/// gate and the durable gate read it).
fn every_method_of(drive: &dyn Drive, dir: &std::path::Path) -> Vec<azul_storage::testing::Called> {
    use azul_storage::erase::{Chose, Target, Why};
    let file = dir.join("one-byte.txt");
    std::fs::write(&file, b"x").expect("the file of the call");
    let keys = Chose::job(
        "a call of every method",
        Target::Keys(vec![String::from("k")]),
    );
    let folder = Chose::job("a call of every method", Target::Folder(String::from("f/")));
    azul_storage::testing::every_method(
        drive,
        &file,
        || Why::UserChose(&keys),
        || Why::UserChose(&folder),
    )
}

/// X-DELTA-STRUCT3-7. The flag refuses EVERY request of the trait, not seven of them: `Stops` forwarded nine
/// write and batch methods straight to the drive below, so the claim "every request is refused with `Cancelled`
/// once the flag is raised" was wrong for `put_from`, `put_file`, `put_file_checked`, `put_from_if`,
/// `put_file_if`, `put_many`, `delete_many`, `move_many` and `put_from_many` (a later `move_many` through `Stops`
/// reached a removed drive with its credentials). The call of every method of the trait - the list's, so a method
/// the trait gets next is in it - goes through `Stops` over a probe: with the flag down each is the drive below's
/// answer and reaches it; with the flag up each request is `Cancelled` and the probe hears nothing more. RED
/// against the nine pass-throughs (the probe is written to by the batches and the files with the flag up).
#[test]
fn x_delta_struct3_7_a_raised_flag_refuses_every_request_of_the_trait_and_nothing_reaches_the_drive_below(
) {
    use azul_storage::testing::{Probe, METHOD_NAMES};

    let dir = TempDir::new("stops-every-method");
    let probe = Probe::new();
    let below: Arc<dyn Drive> = Arc::new(probe.clone());
    let stop = Arc::new(AtomicBool::new(false));
    let drive = Stops {
        inner: Arc::clone(&below),
        stop: Arc::clone(&stop),
    };

    let down = every_method_of(&drive, dir.path());
    assert_eq!(
        down.len(),
        METHOD_NAMES.len(),
        "every method of the trait was called"
    );
    for call in &down {
        assert_ne!(
            call.outcome,
            Err(DriveError::Cancelled),
            "{}: refused with the flag down",
            call.name
        );
    }
    let heard_down = probe.heard().len();
    assert!(
        heard_down >= 10,
        "the requests reached the drive below: {heard_down}"
    );

    stop.store(true, Ordering::SeqCst);
    let up = every_method_of(&drive, dir.path());
    assert_eq!(up.len(), METHOD_NAMES.len());
    // The nine calls the finding names are among them (each of them is a request the flag must refuse).
    for name in [
        "put_from",
        "put_file",
        "put_file_checked",
        "put_from_if",
        "put_file_if",
        "put_many",
        "delete_many",
        "move_many",
        "put_from_many",
    ] {
        assert!(
            up.iter().any(|call| call.name == name && call.request),
            "the call of every method did not call {name}"
        );
    }
    let mut not_refused = Vec::new();
    for call in up.iter().filter(|call| call.request) {
        if call.outcome != Err(DriveError::Cancelled) {
            not_refused.push(format!("{}: {:?}", call.name, call.outcome));
        }
    }
    assert!(
        not_refused.is_empty(),
        "requests the flag did not refuse: {not_refused:?}"
    );
    assert_eq!(
        probe.heard().len(),
        heard_down,
        "nothing reached the drive below with the flag up: {:?}",
        &probe.heard()[heard_down.min(probe.heard().len())..]
    );
    // The questions about the drive wait for no flag: they are the drive below's.
    assert_eq!(drive.site(), below.site());
    assert_eq!(drive.local_path("k"), below.local_path("k"));
}

/// X-DELTA-STRUCT3-8. A pinned read goes through `Stops` as ONE `get_range_if` at the drive below with its
/// condition (the body of the wrapper, which the census reads by name only), and is `Cancelled` - the probe
/// hears nothing - once the flag is raised.
#[test]
fn x_delta_struct3_8_stops_sends_a_pinned_read_down_with_its_condition_and_refuses_it_once_the_flag_is_up(
) {
    use azul_storage::testing::{pinned_read_arrives, PinnedRead, Probe};

    let probe = Probe::new();
    let stop = Arc::new(AtomicBool::new(false));
    let drive = Stops {
        inner: Arc::new(probe.clone()),
        stop: Arc::clone(&stop),
    };
    pinned_read_arrives(&drive, &probe, "object").expect("the pinned read arrives as sent");
    stop.store(true, Ordering::SeqCst);
    let heard = probe.heard().len();
    assert_eq!(
        pinned_read_arrives(&drive, &probe, "object"),
        Err(PinnedRead::Refused(DriveError::Cancelled))
    );
    assert_eq!(
        probe.heard().len(),
        heard,
        "nothing reached the drive below"
    );
}

/// X-DELTA-STRUCT4-4. `Stops` sends EVERY write that carries a condition down as ONE write of the same method with that
/// condition (it overrides nine write and batch methods by hand: the census read their names), and refuses them all
/// with `Cancelled` once the flag is up - nothing reaches the drive below. RED against a `put_file_if` that sends
/// `Precondition::Absent`, or a batch that drops its version.
#[test]
fn x_delta_struct4_4_stops_sends_every_conditional_write_down_with_its_condition_and_refuses_them_once_the_flag_is_up(
) {
    use azul_storage::testing::{
        conditional_write_arrives, versioned_batches_arrive, ConditionalWrite, Probe,
    };

    let dir = TempDir::new("struct4-4-stops");
    let file = dir.path().join("one-byte.txt");
    std::fs::write(&file, b"x").unwrap();
    let probe = Probe::new();
    let stop = Arc::new(AtomicBool::new(false));
    let drive = Stops {
        inner: Arc::new(probe.clone()),
        stop: Arc::clone(&stop),
    };
    conditional_write_arrives(&drive, &probe, &file, "object")
        .expect("the conditional writes arrive as sent");
    versioned_batches_arrive(&drive, &probe, "object")
        .expect("the batches' versions arrive as sent");
    stop.store(true, Ordering::SeqCst);
    let heard = probe.heard().len();
    assert_eq!(
        conditional_write_arrives(&drive, &probe, &file, "object"),
        Err(ConditionalWrite::Refused {
            call: "put_if",
            error: DriveError::Cancelled
        })
    );
    assert_eq!(
        probe.heard().len(),
        heard,
        "nothing reached the drive below"
    );
}

/// A transfer cancelled while it was planned left its notice "Copying a.txt to docs…" standing:
/// its action never heard of the end.
#[test]
fn a_transfer_stopped_before_it_ran_ends_its_actions_notice() {
    let tmp = TempDir::new("stopped-notice");
    let mut s = crate::scene::DriveScene {
        sandbox: Some(tmp.path().join("sandbox").to_string_lossy().into_owned()),
        ..crate::scene::DriveScene::default()
    }
    .into_state()
    .expect("an empty scene makes a state");
    let action = s.actions.begin();
    let items = [crate::fileops::SourceItem {
        key: String::from("a.txt"),
        is_folder: false,
        size: None,
    }];
    let notice = s.actions.queued(action, TransferKind::Copy, &items, "docs");
    s.toasts.report(action, notice);
    let id = s.queue.push(azul_appkit::l10n::Text::plain("copy"));
    let mut transfer = job("home", "home");
    transfer.action = action;
    s.transfers.insert(id, transfer);
    s.queue.start(id, 1);
    s.queue.cancel(id);

    crate::actions::transfer_stopped(&mut s, id);
    assert!(s.queue.is_idle());
    assert!(s.transfers.is_empty());
    assert!(!s.actions.is_open(action));
    let said: Vec<&str> = s
        .toasts
        .list
        .iter()
        .flat_map(|n| n.message.text.keys())
        .collect();
    assert_eq!(said, ["azdrive-transfer-cancelled"]);
}
