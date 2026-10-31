//! The admin documents' wire form (src/admin_doc.rs): what the node writes reads back as the
//! same value, a failed restore is never a passing one, and a field the type does not have is
//! refused (the tests build with `deny_unknown_fields`).

use serde_json::json;

use crate::admin_doc::*;

fn report(done: u64, total: u64, kept: u64, failed: &[&str]) -> RestoreReport {
    RestoreReport {
        done,
        total,
        bytes: 10 * done,
        kept,
        failed: failed.iter().map(|f| f.to_string()).collect(),
        buckets: vec![RestoredBucket {
            bucket: "d-a".into(),
            as_of: Some(1000),
        }],
        listing_ms: 5,
        writing_ms: 70,
    }
}

/// ARCH27 K5-12: a restore that stopped is `failed` on the wire with its error, and never
/// passes; before, the node wrote `{"state": "done", "error": ...}` and the backup drill and the
/// R44 check read it as a whole restore.
#[test]
fn k5_12_a_failed_restore_is_failed_and_never_passes() {
    let failed = RestoreState::Failed {
        error: "the copy does not list".into(),
    };
    let wire = serde_json::to_value(&failed).unwrap();
    assert_eq!(
        wire,
        json!({"state": "failed", "error": "the copy does not list"})
    );
    let back: RestoreState = serde_json::from_value(wire).unwrap();
    assert_eq!(back, failed);
    assert!(back.ended() && !back.running());
    let why = back.passes().unwrap_err();
    assert!(why.contains("the copy does not list"), "{why}");
    // the old form of a failure does not read as a finished restore
    let old = serde_json::from_value::<RestoreState>(json!({"state": "done", "error": "x"}));
    assert!(old.is_err(), "{old:?}");
}

/// A restore passes only when it ran to its end, nothing failed, and every live object of the
/// copy is here: written now or kept as a newer version.
#[test]
fn a_restore_passes_only_whole() {
    assert!(RestoreState::Done(report(2, 2, 0, &[])).passes().is_ok());
    assert!(
        RestoreState::Done(report(1, 2, 1, &[])).passes().is_ok(),
        "one written, one kept as newer"
    );
    assert!(RestoreState::Done(report(1, 2, 0, &["d-a/k: 500"]))
        .passes()
        .is_err());
    assert!(RestoreState::Done(report(1, 2, 0, &[])).passes().is_err());
    for running in [
        RestoreState::Idle,
        RestoreState::Starting,
        RestoreState::Listing,
        RestoreState::Writing(RestoreProgress::default()),
    ] {
        assert!(running.passes().is_err(), "{running:?}");
    }
}

/// Each state reads back as itself; its name is the wire's `state`.
#[test]
fn every_restore_state_reads_back_as_itself() {
    let progress = RestoreProgress {
        dirs: 1,
        of_dirs: 3,
        done: 40,
        total: 100,
        bytes: 4000,
        kept: 2,
        failed: 1,
        writing_ms: 1200,
    };
    for st in [
        RestoreState::Idle,
        RestoreState::Starting,
        RestoreState::Listing,
        RestoreState::Writing(progress),
        RestoreState::Done(report(2, 2, 0, &[])),
        RestoreState::Failed { error: "e".into() },
    ] {
        let wire = serde_json::to_value(&st).unwrap();
        assert_eq!(wire["state"], st.name(), "{wire}");
        let back: RestoreState = serde_json::from_value(wire).unwrap();
        assert_eq!(back, st);
    }
    assert_eq!(
        serde_json::to_value(RestoreState::Done(report(2, 2, 0, &[]))).unwrap()["buckets"],
        json!([{"bucket": "d-a", "as_of": 1000}])
    );
}

/// `/admin/offsite` as the node writes it reads back whole; a field the type does not have is
/// refused, so a reader of a field the node never wrote does not compile and one the node added
/// shows in the tests.
#[test]
fn the_offsite_status_reads_back_and_refuses_a_field_it_does_not_have() {
    let st = OffsiteStatus {
        target: Some("https://box.example/azlin/".into()),
        lag_secs: Some(3),
        waiting: Some(false),
        last_error: None,
        copied_objects: Some(12),
        copied_bytes: Some(3000),
        snapshot_index: Some(40),
        unreadable: Some(0),
        updated_at: Some(1_700_000_000),
        audit: Some(OffsiteAudit {
            running: false,
            checked: 0,
            last: Some(AuditPass {
                started_at: 1,
                done_at: 2,
                checked: 40,
                read_back: 2,
                read_bytes: 10,
                found: 1,
                rewritten: 1,
                gaps: vec![AuditGap {
                    path: "objects/a/1.obj".into(),
                    version: 1,
                    kind: GapKind::Damaged("short".into()),
                    rewritten: true,
                }],
            }),
        }),
        restore: RestoreState::Writing(RestoreProgress::default()),
    };
    let wire = serde_json::to_value(&st).unwrap();
    let back: OffsiteStatus = serde_json::from_value(wire.clone()).unwrap();
    assert_eq!(back, st);
    let mut extra = wire;
    extra["started_at"] = json!(5);
    assert!(serde_json::from_value::<OffsiteStatus>(extra).is_err());
    // a node before its copier's first round: every copier field null, no restore yet
    let fresh: OffsiteStatus = serde_json::from_value(json!({
        "target": null, "lag_secs": null, "waiting": null, "last_error": null,
        "copied_objects": null, "copied_bytes": null, "snapshot_index": null,
        "unreadable": null, "updated_at": null, "audit": null, "restore": {"state": "idle"},
    }))
    .unwrap();
    assert_eq!(fresh, OffsiteStatus::default());
}
