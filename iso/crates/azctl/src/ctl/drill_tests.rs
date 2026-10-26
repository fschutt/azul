//! The restore drill's bookkeeping: which step comes next, when it has passed, what the copy's
//! state and a restore's report must say, and the test data's bytes.

use super::*;
use serde_json::json;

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
    assert!(copy_passes(&json!({ "lag_secs": 12, "last_error": null })).0);
    assert!(!copy_passes(&json!({ "lag_secs": 75, "last_error": null })).0);
    assert!(!copy_passes(&json!({ "lag_secs": 3, "last_error": "502 from the box" })).0);
    assert!(!copy_passes(&json!({})).0, "a server that copies nothing");
}

#[test]
fn a_restore_passes_when_done_with_nothing_failed_and_every_object_written() {
    assert!(restore_passes(&json!({ "state": "done", "failed": [], "done": 2, "total": 2 })).0);
    assert!(
        !restore_passes(&json!({ "state": "done", "failed": ["d1.bin"], "done": 1, "total": 2 })).0
    );
    assert!(!restore_passes(&json!({ "state": "running", "failed": [], "done": 1, "total": 2 })).0);
    assert!(!restore_passes(&json!({ "state": "done", "failed": [], "done": 1, "total": 2 })).0);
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
