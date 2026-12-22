//! The Alerts page's document, read from the fixture the fake azctl answers with, and what its
//! buttons run. No azul types.

use super::*;
use crate::model::{parse, Parsed};
use crate::pages::{Filters, Page};

macro_rules! fixture {
    ($name:literal) => {
        include_str!(concat!("../../fixtures/", $name))
    };
}

fn body(text: &str) -> Body {
    match parse(text, Some(0)) {
        Parsed::Doc(d) => d.body,
        other => panic!("not a document: {other:?}"),
    }
}

#[test]
fn the_alerts_list_reads_into_its_page() {
    let Body::Alerts(d) = body(fixture!("alerts-list.json")) else {
        panic!("alerts list reads into its own view");
    };
    assert_eq!(d.open.len(), 2);
    assert_eq!(d.open[0].key, "block-down:b1");
    assert_eq!(d.open[0].severity, "critical");
    assert_eq!((d.open[0].node, d.open[0].block), (None, Some(1)));
    assert_eq!(d.open[0].delivered_at, Some(1_760_099_010));
    assert!(d.open[1].muted);
    // what to do, in words: the command azctl quotes for a terminal is no part of it
    assert!(d.open[1].todo.contains("last boot"), "{}", d.open[1].todo);
    assert!(!d.open[1].todo.contains("azctl"), "{}", d.open[1].todo);
    assert_eq!(d.history[0].resolved_at, Some(1_760_090_000));
    assert_eq!(d.mutes[0].node, Some(3));
    assert_eq!(d.watcher_ran_at, Some(1_760_099_880));
    assert!(d.channels.discord && !d.channels.webhook && d.channels.ping);
    assert_eq!(
        nav_count(&d),
        Some(("2".to_string(), true)),
        "a critical one: the alert tone"
    );
}

#[test]
fn the_buttons_mute_unmute_and_test_for_the_alerts_node_or_block() {
    assert_eq!(
        mute_args("node-down", Some(3), Some(1), "2h"),
        vec!["alerts", "mute", "node-down", "--for", "2h", "--node", "3"]
    );
    assert_eq!(
        mute_args("block-down", None, Some(1), "8h"),
        vec!["alerts", "mute", "block-down", "--for", "8h", "--block", "1"]
    );
    assert_eq!(
        mute_args("token-server-errors", None, None, "1d"),
        vec!["alerts", "mute", "token-server-errors", "--for", "1d"]
    );
    assert_eq!(
        unmute_args("node-down", Some(3), None),
        vec!["alerts", "unmute", "node-down", "--node", "3"]
    );
    assert_eq!(test_args(), vec!["alerts", "test"]);
}

#[test]
fn the_alerts_page_fetches_the_list_and_a_quiet_fleet_has_no_count() {
    let f = Filters::default();
    let fetches = Page::Alerts.fetches(&f);
    assert_eq!(fetches.len(), 2);
    assert_eq!(fetches[0].key, "alerts");
    assert_eq!(fetches[0].args, vec!["alerts", "list"]);
    assert_eq!(fetches[1].key, "silences");
    assert_eq!(fetches[1].args, vec!["alerts", "silence", "list"]);
    assert_eq!(nav_count(&AlertsDoc::default()), None);
    let warn = AlertsDoc {
        open: vec![AlertRow {
            severity: "warning".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    assert_eq!(nav_count(&warn), Some(("1".to_string(), false)));
    assert!(
        Page::Alerts.index() > Page::Releases.index(),
        "the number keys 1-0 keep their pages"
    );
}

/// The silences in force (HARDEN25's `alert silence`), read into the library's own struct, and
/// the Expire button of each.
#[test]
fn the_silences_read_into_the_page_and_each_expires_on_its_button() {
    let Body::Silences(d) = body(fixture!("alerts-silence-list.json")) else {
        panic!("the silence list reads into its own view");
    };
    assert_eq!(d.silences.len(), 2);
    assert_eq!(d.silences[0].id, 3);
    assert_eq!(d.silences[0].matchers, vec!["alert=offsite-missing", "site=ams1"]);
    assert_eq!(silence_words(&d.silences[0]), "alert=offsite-missing, site=ams1");
    assert_eq!(expire_args(3), vec!["alerts", "silence", "expire", "3"]);
}

#[test]
fn the_documents_of_the_buttons_read_as_done_actions() {
    for f in [
        fixture!("alerts-test-done.json"),
        fixture!("alerts-mute-done.json"),
        fixture!("alerts-unmute-done.json"),
        fixture!("alerts-silence-expire-done.json"),
    ] {
        let Body::Action(a) = body(f) else {
            panic!("an action document");
        };
        assert!(a.done && !a.dry_run, "{}", a.summary);
    }
}
