//! `azctl alerts`: the list, the rule table, mutes, and where the channels are looked for.

use super::*;
use azlin_proto::alerts::{Alert, Mute, PageRow};

const NOW: i64 = 1_791_590_400;

fn page(id: i64, a: &Alert, opened: i64) -> PageRow {
    PageRow {
        id,
        key: a.key(),
        class: Some(a.class),
        node: a.node,
        block: a.block,
        opened_at: opened,
        ..Default::default()
    }
}

fn pages() -> Vec<PageRow> {
    let down = Alert::of_node(Class::NodeDown, 7, 2);
    let block = Alert::of_block(Class::BlockDown, 1);
    let disk = Alert::of_node(Class::DiskFailed, 2, 1);
    vec![
        page(1, &down, NOW - 900),
        PageRow {
            delivered_at: Some(NOW - 590),
            ..page(2, &block, NOW - 600)
        },
        PageRow {
            delivered_at: Some(NOW - 3000),
            resolved_at: Some(NOW - 2000),
            ..page(3, &disk, NOW - 3600)
        },
        PageRow {
            id: 4,
            key: "block:b1:down".into(),
            class: None,
            opened_at: NOW - 86_400,
            ..Default::default()
        },
    ]
}

fn mute_all_node_down() -> Mute {
    Mute {
        class: Class::NodeDown,
        node: None,
        block: None,
        until: NOW + 3600,
    }
}

#[test]
fn the_list_shows_open_alerts_most_severe_first_with_what_to_do_and_which_are_muted() {
    let d = alerts_doc(
        &pages(),
        &[mute_all_node_down()],
        Some(NOW - 120),
        ChannelsDoc::default(),
        NOW,
    );
    let keys: Vec<&str> = d.open.iter().map(|r| r.key.as_str()).collect();
    assert_eq!(keys, vec!["block-down:b1", "node-down:n7"]);
    assert_eq!(d.open[0].severity, "critical");
    assert!(!d.open[0].muted);
    assert_eq!(d.open[0].delivered_at, Some(NOW - 590));
    assert!(d.open[1].muted, "node-down is muted for an hour");
    assert_eq!(
        d.open[1].text,
        "Azlin warning: node 7 (block 2) stopped reporting. Open AzCtl."
    );
    assert_eq!(
        d.open[1].todo,
        azlin_proto::alerts::todo(Class::NodeDown, Some(7), Some(2))
    );
    let history: Vec<&str> = d.history.iter().map(|r| r.key.as_str()).collect();
    assert_eq!(
        history,
        vec!["disk-failed:n2"],
        "a page from before is left out"
    );
    assert_eq!(d.mutes.len(), 1);
    assert_eq!(d.mutes[0].class, "node-down");
    assert_eq!(d.watcher_ran_at, Some(NOW - 120));
}

#[test]
fn the_list_text_names_the_keys_what_to_do_and_the_mutes() {
    let d = alerts_doc(
        &pages(),
        &[mute_all_node_down()],
        Some(NOW - 120),
        ChannelsDoc::default(),
        NOW,
    );
    let text = alerts_text(&d);
    for want in [
        "block-down:b1",
        "node-down:n7",
        "What to do:",
        "muted",
        "disk-failed:n2",
    ] {
        assert!(text.contains(want), "{want} in:\n{text}");
    }
    let empty = alerts_text(&AlertsDoc::default());
    assert!(empty.contains("No open alerts"), "{empty}");
}

#[test]
fn a_mute_lasts_its_duration_and_at_most_thirty_days() {
    assert_eq!(mute_until("2h", NOW), Ok(NOW + 7200));
    assert_eq!(mute_until("30m", NOW), Ok(NOW + 1800));
    assert_eq!(mute_until("30d", NOW), Ok(NOW + MAX_MUTE_SECS));
    assert!(mute_until("31d", NOW).is_err());
    assert!(
        mute_until("0", NOW).is_err(),
        "`alerts unmute` lifts a mute"
    );
    assert!(mute_until("soon", NOW).is_err());
}

#[test]
fn an_unknown_class_is_refused_with_the_classes_there_are() {
    assert_eq!(parse_class("node-down"), Ok(Class::NodeDown));
    assert_eq!(parse_class(" time-sync "), Ok(Class::TimeSync));
    let err = parse_class("nope").unwrap_err();
    assert!(
        err.contains("node-down") && err.contains("time-sync"),
        "{err}"
    );
    assert!(
        parse_class("more").is_err() && parse_class("daily-report").is_err(),
        "no page has these classes"
    );
}

#[test]
fn the_rule_table_lists_every_class_with_its_words() {
    let rows = rules();
    assert_eq!(rows.len(), Class::ALL.len());
    let down = rows
        .iter()
        .find(|r| r.class == "node-down")
        .expect("node-down");
    assert_eq!(down.severity, "warning");
    assert_eq!(down.subject, "node");
    assert_eq!(down.notice, "node {node} (block {block}) stopped reporting");
    assert_eq!(down.clear_secs, 300);
    let text = rules_text(&rows);
    assert!(
        text.contains("time-sync") && text.contains("critical"),
        "{text}"
    );
}

#[test]
fn a_channel_comes_from_the_environment_then_the_keychain_then_the_secrets_repo() {
    let all = |s: Source<'_>| -> Option<String> {
        match s {
            Source::Env(_) => None,
            Source::Keychain(_) => Some("https://keychain.example/hook".into()),
            Source::Secret(..) => Some("https://repo.example/hook".into()),
            Source::Config => None,
        }
    };
    assert_eq!(
        first_of(&DISCORD_SOURCES, all).as_deref(),
        Some("https://keychain.example/hook")
    );
    let blank_keychain = |s: Source<'_>| -> Option<String> {
        match s {
            Source::Keychain(_) => Some("  ".into()),
            Source::Secret(WATCHER_FILE, _) => Some("https://repo.example/hook".into()),
            _ => None,
        }
    };
    assert_eq!(
        first_of(&DISCORD_SOURCES, blank_keychain).as_deref(),
        Some("https://repo.example/hook"),
        "a blank entry counts as none"
    );
    // the plain config file is the last place, and only for the ping
    assert_eq!(PING_SOURCES.last(), Some(&Source::Config));
    assert!(!DISCORD_SOURCES.contains(&Source::Config));
    assert!(!WEBHOOK_SOURCES.contains(&Source::Config));
}
