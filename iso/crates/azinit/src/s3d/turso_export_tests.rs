//! The server's daily export of the control database (B10): when it is due, and the rows it
//! leaves for the watcher. The whole way (Turso, the seal, the copy, the operator's restore) is
//! azctl's `backup_tests`, which has the Turso stand-in and the `age` crate.

use super::*;

const DAY: i64 = 86_400;
const NOW: i64 = 1_791_590_400;

#[test]
fn an_export_is_due_once_the_last_is_a_day_old_and_at_once_when_none_succeeded() {
    assert!(due(None, NOW), "never made");
    assert!(due(Some(0), NOW), "never succeeded");
    assert!(!due(Some(NOW - 600), NOW));
    assert!(!due(Some(NOW - DAY + 1), NOW));
    assert!(due(Some(NOW - DAY), NOW));
    // a clock that went back makes no export due before its day
    assert!(!due(Some(NOW + 3600), NOW));
}

/// A success writes the export's time; a failure writes 0 only where no row is, so the page
/// opens at once for an exporter that never worked and a success before ages on its own.
#[test]
fn a_success_writes_its_time_and_a_failure_never_overwrites_one() {
    let ok = succeeded(NOW);
    assert!(ok.sql.starts_with("insert or replace into service_status"), "{}", ok.sql);
    assert_eq!(
        ok.args.first(),
        Some(&Value::Text("turso-export".into()))
    );
    assert_eq!(ok.args.get(1), Some(&Value::Integer(NOW)));
    let failed = never_succeeded();
    assert!(
        failed.sql.starts_with("insert or ignore into service_status") && failed.sql.contains(", 0,"),
        "{}",
        failed.sql
    );
    // the watcher reads the same row
    assert_eq!(SERVICE, azlin_proto::watcher::SERVICE_TURSO_EXPORT);
}

#[test]
fn the_days_kept_are_at_least_one() {
    let cfg = OffsiteToml {
        url: Some("https://dav.example.net/azlin/".into()),
        env: Some("trial".into()),
        recipients: vec![
            "age1ql3z7hjy54pw3hyww5ayyfg7zqgvc7w3j2elw8zmrj2kg5sfn9aqmcac8p".into(),
        ],
        ..Default::default()
    };
    assert_eq!(plan_of(&cfg, 0).unwrap().keep_days, 1);
    assert_eq!(plan_of(&cfg, 90).unwrap().keep_days, 90);
}
