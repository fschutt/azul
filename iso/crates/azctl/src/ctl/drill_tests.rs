//! The restore drill's bookkeeping: which step comes next, when it has passed, what the copy's
//! state and a restore's report must say, and the test data's bytes.

use super::*;

fn r(step: Step, ok: bool, id: i64) -> StepResult {
    StepResult {
        step,
        at: 0,
        ok,
        detail: String::new(),
        server_id: Some(id),
    }
}

fn begun() -> DrillState {
    DrillState {
        env: "trial".into(),
        node: "n1".into(),
        node_id: 1,
        bucket: "drill-20261024-0600".into(),
        results: vec![r(Step::Seed, true, 1)],
        ..DrillState::default()
    }
}

#[test]
fn the_drill_walks_seed_copy_export_then_a_stand_in_restores_and_reads_back() {
    let mut s = begun();
    assert_eq!(s.next(), Step::Copy);
    s.results.push(r(Step::Copy, false, 1));
    assert_eq!(s.next(), Step::Copy, "a copy that lags is checked again");
    s.results.push(r(Step::Copy, true, 1));
    assert_eq!(s.next(), Step::Turso);
    s.results.push(r(Step::Turso, true, 1));
    assert_eq!(
        s.next(),
        Step::Replace,
        "the server's name still stands for the server itself"
    );
    s.results.push(r(Step::Replace, false, 1));
    assert_eq!(s.next(), Step::Replace);
    s.results.push(r(Step::Replace, true, 7));
    assert_eq!(s.next(), Step::Restore);
    s.results.push(r(Step::Restore, true, 7));
    assert_eq!(s.next(), Step::ReadBack);
    s.results.push(r(Step::ReadBack, true, 7));
    assert_eq!(s.rounds(), vec![7]);
    assert!(!s.passed(), "one server is half the drill");
    assert_eq!(s.next(), Step::Back);
    s.results.push(r(Step::Back, true, 9));
    assert_eq!(s.next(), Step::Restore);
    s.results.push(r(Step::Restore, true, 9));
    s.results.push(r(Step::ReadBack, true, 9));
    assert_eq!(s.rounds(), vec![7, 9]);
    assert!(s.passed());
    assert_eq!(s.next(), Step::Cleanup);
}

#[test]
fn a_read_back_counts_only_after_a_passed_restore_on_the_same_server() {
    let mut s = begun();
    s.results
        .extend([r(Step::Copy, true, 1), r(Step::Turso, true, 1)]);
    // the original server reading back proves nothing
    s.results.push(r(Step::Restore, true, 1));
    s.results.push(r(Step::ReadBack, true, 1));
    assert!(s.rounds().is_empty());
    // a read-back before the stand-in restored
    s.results.push(r(Step::ReadBack, true, 7));
    s.results.push(r(Step::Restore, true, 7));
    assert!(s.rounds().is_empty());
    s.results.push(r(Step::Restore, false, 8));
    s.results.push(r(Step::ReadBack, true, 8));
    assert!(s.rounds().is_empty(), "a failed restore");
}

#[test]
fn a_step_stands_by_its_newest_result() {
    let mut s = begun();
    assert_eq!(s.mark(Step::Copy), Mark::Open);
    s.results.push(r(Step::Copy, true, 1));
    s.results.push(r(Step::Copy, false, 1));
    assert_eq!(s.mark(Step::Copy), Mark::Failed);
    assert_eq!(s.mark(Step::Seed), Mark::Passed);
}

#[test]
fn the_copy_passes_under_a_minute_behind_and_without_an_error() {
    let copy = |lag: Option<i64>, error: Option<&str>| OffsiteStatus {
        lag_secs: lag.and_then(azlin_proto::units::Secs::from_i64),
        last_error: error.map(String::from),
        ..Default::default()
    };
    assert!(copy_passes(&copy(Some(12), None)).0);
    assert!(!copy_passes(&copy(Some(75), None)).0);
    assert!(!copy_passes(&copy(Some(3), Some("502 from the box"))).0);
    assert!(
        !copy_passes(&OffsiteStatus::default()).0,
        "a server that copies nothing"
    );
}

/// X-DELTA-NODE5-12: the drill checked only that a snapshot INDEX exists, so a copy whose newest
/// snapshot had aged past what a restore may call whole (the node cannot cut a fresh one) passed the
/// copy step. It fails now, with the age and the node's last answer; a snapshot the node does not call
/// stale passes as it did.
#[test]
fn x_delta_node5_12_the_drill_fails_on_a_snapshot_too_old_for_a_restore() {
    use azlin_proto::units::Secs;
    let copy = |stale: Option<bool>, age: Option<i64>, ask: Option<&str>| OffsiteStatus {
        lag_secs: Secs::from_i64(3),
        copied_objects: Some(3),
        snapshot_index: Some(40),
        snapshot_stale: stale,
        snapshot_age_secs: age.and_then(Secs::from_i64),
        snapshot_ask_error: ask.map(String::from),
        ..Default::default()
    };
    let (ok, why) = copy_passes(&copy(Some(true), Some(51 * 3_600), Some("no core running")));
    assert!(!ok, "a snapshot of 51 h passed the drill: {why}");
    assert!(
        why.contains("51 h old")
            && why.contains("no core running")
            && why.contains("not be called whole"),
        "{why}"
    );
    assert!(!copy_passes(&copy(Some(true), None, None)).0);
    assert!(copy_passes(&copy(Some(false), Some(3_600), None)).0);
    assert!(
        copy_passes(&copy(None, None, None)).0,
        "a node that does not say: the old rule"
    );
}

/// REVIEW28 X-DELTA-NODE-DATA-4: a restore of a copy that holds objects and no snapshot stops (it
/// cannot tell what was deleted), and the copier takes the first snapshot at the round that copies
/// the first version. The drill's copy step waits for it: a copy with objects and no snapshot yet
/// does not pass, whatever its lag; with the snapshot it does; a copy that holds nothing yet is the
/// old rule's.
#[test]
fn x_delta_node_data_4_the_drill_waits_for_the_snapshot_a_restore_needs() {
    let copy = |objects: Option<u64>, snapshot: Option<u64>| OffsiteStatus {
        lag_secs: azlin_proto::units::Secs::from_i64(3),
        copied_objects: objects,
        snapshot_index: snapshot,
        ..Default::default()
    };
    let (ok, why) = copy_passes(&copy(Some(3), None));
    assert!(!ok, "a lag of 3 s and no snapshot passed");
    assert!(
        why.contains("no snapshot yet") && why.contains("try again in a minute"),
        "{why}"
    );
    assert!(copy_passes(&copy(Some(3), Some(40))).0);
    assert!(
        copy_passes(&copy(Some(0), None)).0,
        "nothing copied: the old rule"
    );
    assert!(
        copy_passes(&copy(None, None)).0,
        "a node that does not say: the old rule"
    );
}

/// REVIEW28 B4-3: a copy that is not behind and reports no error but lacks versions the copier set
/// aside (a target that refuses big files) is not a copy that passes the drill.
#[test]
fn b4_3_a_copy_that_lacks_set_aside_versions_does_not_pass() {
    let copy = |unreadable: Option<u64>| OffsiteStatus {
        lag_secs: azlin_proto::units::Secs::from_i64(3),
        unreadable,
        ..Default::default()
    };
    assert!(copy_passes(&copy(None)).0);
    assert!(copy_passes(&copy(Some(0))).0);
    let (ok, why) = copy_passes(&copy(Some(2)));
    assert!(!ok);
    assert!(why.contains("2 version(s) are set aside"), "{why}");
}

/// REVIEW28 X-AR3-NC1: the go-live drill's copy step passed on a lag under a minute and no error,
/// and read nothing of the versions the copier set aside (B4-3); with the copy's lag at zero, a
/// copy that lacks versions is still no copy that passes, and the step says since when.
#[test]
fn x_ar3_nc1_the_drill_does_not_pass_over_versions_the_copy_lacks() {
    let copy = |unreadable: Option<u64>, since: Option<i64>| OffsiteStatus {
        lag_secs: azlin_proto::units::Secs::from_i64(0),
        unreadable,
        unreadable_since: since.map(azlin_proto::units::UnixSecs::new),
        ..Default::default()
    };
    assert!(copy_passes(&copy(None, None)).0);
    assert!(copy_passes(&copy(Some(0), None)).0);
    let (ok, why) = copy_passes(&copy(Some(1), None));
    assert!(!ok && why.contains("1 version(s) are set aside"), "{why}");
    let (ok, why) = copy_passes(&copy(Some(4), Some(1_790_000_000)));
    assert!(!ok);
    assert!(
        why.contains("4 version(s)")
            && why.contains(&format!(
                "since {}",
                azlin_proto::time::rfc3339(1_790_000_000)
            )),
        "{why}"
    );
    // an error of the round is the reason, as before
    let mut errored = copy(Some(4), None);
    errored.last_error = Some("502 from the box".into());
    let (ok, why) = copy_passes(&errored);
    assert!(!ok && why.contains("502 from the box"), "{why}");
}

#[test]
fn a_restore_passes_when_done_with_nothing_failed_and_every_object_written() {
    let done = |done: u64, total: u64, failed: &[&str]| {
        RestoreState::Done(azlin_proto::admin_doc::RestoreReport {
            done,
            total,
            failed: failed.iter().map(|f| f.to_string()).collect(),
            ..Default::default()
        })
    };
    assert!(restore_passes(&done(2, 2, &[])).0);
    assert!(!restore_passes(&done(1, 2, &["d1.bin"])).0);
    assert!(!restore_passes(&RestoreState::Writing(Default::default())).0);
    assert!(!restore_passes(&done(1, 2, &[])).0);
}

/// TESTREVIEW27 drill_tests.rs:98: a restore that failed on its way (it was `done` with an `error`
/// and no counts, 0 == 0) and one that wrote nothing of nothing (`done 0 / total 0`) passed.
#[test]
fn a_done_restore_with_an_error_or_nothing_written_fails_the_drill() {
    let nothing = RestoreState::Done(azlin_proto::admin_doc::RestoreReport::default());
    let (ok, detail) = restore_passes(&nothing);
    assert!(!ok, "{detail}");
    let failed = RestoreState::Failed {
        error: "the copy does not list".into(),
    };
    assert!(!restore_passes(&failed).0);
    // a failed restore reads as failed from the node's answer, never as done
    let wire: RestoreState =
        serde_json::from_value(serde_json::json!({"state": "failed", "error": "x"})).unwrap();
    assert_eq!(wire, RestoreState::Failed { error: "x".into() });
}

/// ARCH27 K5-12: a restore that stopped before its end fails the drill's restore step; the node
/// used to report it as done with an `error` the drill did not read.
#[test]
fn k5_12_a_failed_restore_fails_the_drill() {
    let (ok, detail) = restore_passes(&RestoreState::Failed {
        error: "no [offsite] url".into(),
    });
    assert!(!ok);
    assert!(detail.contains("no [offsite] url"), "{detail}");
}

#[test]
fn test_data_is_the_same_for_a_seed_and_differs_between_seeds() {
    let a = random_bytes(b"drill-1/d2.bin", 4096);
    assert_eq!(a.len(), 4096);
    assert_eq!(a, random_bytes(b"drill-1/d2.bin", 4096));
    assert_ne!(a, random_bytes(b"drill-1/d1.bin", 4096));
    assert!(a.iter().any(|b| *b != 0));
}

#[test]
fn the_test_bucket_is_named_by_the_minute_the_drill_began() {
    // 2026-10-24 06:07 UTC
    let t = azlin_proto::time::days_from_civil(2026, 10, 24) * 86_400 + 6 * 3600 + 7 * 60;
    assert_eq!(bucket_name(t), "drill-20261024-0607");
}
