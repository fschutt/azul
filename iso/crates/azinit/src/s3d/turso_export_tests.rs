//! The server's daily export of the control database (B10): when it is due, and which nodes
//! make it. The whole way (Turso, the seal, the copy, the operator's restore) is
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
    // a clock that went back a little makes no export due before its day
    assert!(!due(Some(NOW + 600), NOW));
    assert!(!due(Some(NOW + STAMP_AHEAD_MAX_SECS), NOW));
}

/// TESTREVIEW27 (turso_export_tests.rs:17-18): an export stamped by a node whose clock ran a
/// year ahead stopped every node's daily backup for that year, silently. A stamp further ahead
/// than [`STAMP_AHEAD_MAX_SECS`] counts as no export, and the newest export is read below it.
#[test]
fn an_export_stamped_far_in_the_future_is_due_and_names_the_clock() {
    assert!(due(Some(NOW + 2 * DAY), NOW), "two days ahead");
    assert!(due(Some(NOW + 365 * DAY), NOW), "a year ahead");
    assert!(due(Some(NOW + STAMP_AHEAD_MAX_SECS + 1), NOW));
    assert!(due(Some(i64::MAX), NOW));
}

/// Only the nodes node_config's `turso_export_nodes` names export (and get an export token).
#[test]
fn a_node_exports_only_when_node_config_names_it() {
    assert!(named(Some("3"), 3));
    assert!(named(Some(" 1, 3 ,7"), 3));
    assert!(!named(Some("1,7"), 3));
    assert!(!named(Some(""), 3));
    assert!(!named(None, 3));
    assert!(!named(Some("x,33"), 3));
    // the token server reads the same knob and the same list
    assert_eq!(EXPORT_NODES_KEY, azlin_proto::watcher::EXPORT_NODES_KEY);
}

#[test]
fn the_days_kept_are_at_least_one() {
    let cfg = OffsiteToml {
        url: Some("https://dav.example.net/azlin/".into()),
        env: Some("trial".into()),
        recipients: vec!["age1ql3z7hjy54pw3hyww5ayyfg7zqgvc7w3j2elw8zmrj2kg5sfn9aqmcac8p".into()],
        ..Default::default()
    };
    assert_eq!(plan_of(&cfg, Days::new(0)).unwrap().keep, Days::new(1));
    assert_eq!(plan_of(&cfg, Days::new(90)).unwrap().keep, Days::new(90));
}
