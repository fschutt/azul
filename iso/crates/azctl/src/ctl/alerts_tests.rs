//! `azctl alerts`: the list, the rule table, mutes, and where the channels are looked for.

use super::*;
use azlin_proto::alerts::{Alert, Mute, PageClass, PageRow};

const NOW: i64 = 1_791_590_400;

fn page(id: i64, a: &Alert, opened: i64) -> PageRow {
    PageRow {
        id,
        key: a.key(),
        class: PageClass::Known(a.class),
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
            class: PageClass::Legacy,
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
    assert_eq!(mute_until("30d", NOW), Ok(NOW + MAX_MUTE_SECS.to_i64()));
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
    assert_eq!(down.clear_secs, azlin_proto::units::Secs::mins(5));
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

fn silence_offsite_missing() -> azlin_proto::alerts::Silence {
    azlin_proto::alerts::Silence::new(
        12,
        vec![azlin_proto::alerts::Matcher::parse("alert=node-down").unwrap()],
        NOW - 60,
        azlin_proto::units::Secs::hours(14 * 24),
        "replacing n7's power supply",
        "felix",
    )
    .unwrap()
}

/// A silenced page is still in the list, open, with the silence that holds it back; the silence
/// is listed with its matchers, end, reason and author (AzCtl's Alerts page reads both).
#[test]
fn a_silenced_alert_stays_listed_as_silenced_and_its_silence_is_listed() {
    let s = silence_offsite_missing();
    let d = alerts_doc_with(
        &pages(),
        &[],
        std::slice::from_ref(&s),
        &std::collections::BTreeMap::new(),
        Some(NOW - 120),
        ChannelsDoc::default(),
        NOW,
    );
    let down = d.open.iter().find(|r| r.key == "node-down:n7").unwrap();
    assert_eq!(down.silenced_by, Some(12));
    assert!(down.muted, "held back");
    let block = d.open.iter().find(|r| r.key == "block-down:b1").unwrap();
    assert_eq!(block.silenced_by, None, "a non-matching alert still pages");
    assert_eq!(d.silences.len(), 1);
    assert_eq!(d.silences[0].id, 12);
    assert_eq!(d.silences[0].matchers, vec!["alert=node-down".to_string()]);
    assert_eq!(d.silences[0].ends_at, NOW - 60 + 14 * 86_400);
    assert_eq!(d.silences[0].reason, "replacing n7's power supply");
    assert_eq!(d.silences[0].author, "felix");
    let text = alerts_text(&d);
    assert!(text.contains("silenced by #12"), "{text}");
    // an ended silence is neither listed nor holding anything back
    let late = alerts_doc_with(
        &pages(),
        &[],
        &[s],
        &std::collections::BTreeMap::new(),
        None,
        ChannelsDoc::default(),
        NOW + 15 * 86_400,
    );
    assert!(late.silences.is_empty());
    assert!(late.open.iter().all(|r| r.silenced_by.is_none()));
}

/// The command line the owner asked for parses: `alert` and `alerts` both, repeated `--match`,
/// a duration and a reason (both required).
#[test]
fn alert_silence_add_list_and_expire_parse() {
    use clap::Parser;
    let ok = [
        "azctl alert silence add --match alert=offsite-missing --match node=7 --for 14d --reason stage-1",
        "azctl alerts silence add --match site=ams1 --for 2h --reason maintenance",
        "azctl alert silence list",
        "azctl alert silence expire 12",
    ];
    for c in ok {
        let r = crate::ctl::Cli::try_parse_from(c.split_whitespace());
        assert!(r.is_ok(), "`{c}`: {:?}", r.err().map(|e| e.to_string()));
    }
    for c in [
        "azctl alert silence add --match alert=offsite-missing --reason no-duration",
        "azctl alert silence add --match alert=offsite-missing --for 14d",
        "azctl alert silence add --for 14d --reason no-matcher",
    ] {
        assert!(
            crate::ctl::Cli::try_parse_from(c.split_whitespace()).is_err(),
            "`{c}` parses"
        );
    }
    assert_eq!(silence_ends_at("90d", NOW), Ok(NOW + 90 * 86_400));
    assert!(silence_ends_at("91d", NOW).is_err(), "the cap");
}

// ---- the schema gap is the database layer's word, not a search of its English (X-AR3-NA3) ----------

/// A database before the alert tables: the list reads as none, the hint names the way out, and any
/// other statement error stays what it is.
#[test]
fn x_ar3_na3_a_missing_alert_table_is_known_by_its_kind_not_its_wording() {
    use azlin_proto::hrana::HranaError;
    let gap = |msg: &str| HranaError::Stmt(msg.to_string(), "select".into());
    for msg in [
        "no such table: pages",
        "SQLite error: no such column: resolved_at",
        "table pages has no column named delivered_at",
    ] {
        assert!(gap(msg).is_schema_gap(), "{msg}");
        let hint = schema_hint(gap(msg));
        assert_eq!(out::kind_of(&hint), out::NOT_CONFIGURED, "{msg}");
        let said = format!("{hint:#}");
        assert!(
            said.contains(msg) && said.contains("azctl schema apply"),
            "{said}"
        );
    }
    for msg in ["near \"selct\": syntax error", "database is locked"] {
        assert!(!gap(msg).is_schema_gap(), "{msg}");
        assert_eq!(
            out::kind_of(&schema_hint(gap(msg))),
            out::FAILED,
            "{msg}: an error that is no gap stays an error"
        );
    }
    // a pipeline whose failed statement lacks the table
    let partial = HranaError::Partial {
        at: 1,
        of: 3,
        cause: Box::new(gap("no such table: alert_mutes")),
    };
    assert!(schema_hint(partial).to_string().contains("alert tables"));
}

/// `rows_or_none` against a real (stand-in) database: a table that is not there reads as none, a
/// statement that is wrong is an error.
#[test]
fn x_ar3_na3_rows_or_none_reads_a_missing_table_as_none_and_a_wrong_statement_as_an_error() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        let none = rows_or_none(&ctl, "select id from alert_mutes_no_such_table", vec![])
            .await
            .expect("a table that is not there");
        assert!(none.is_empty());
        let e = rows_or_none(&ctl, "selct 1", vec![])
            .await
            .expect_err("a statement that does not parse");
        assert!(!format!("{e:#}").is_empty());
    });
}

/// X-AR3-ND1: a page of a class this AzCtl does not know is an open alert, listed by its key with a
/// warning - not a page "from before the alerts", which the list leaves out.
#[test]
fn x_ar3_nd1_a_page_of_a_class_this_azctl_does_not_know_is_listed_open() {
    let mut rows = pages();
    rows.push(PageRow {
        id: 9,
        key: "zz-newer:n7".into(),
        class: PageClass::Unknown("zz-newer".into()),
        node: Some(7),
        opened_at: NOW - 60,
        ..Default::default()
    });
    let d = alerts_doc(&rows, &[], Some(NOW - 120), ChannelsDoc::default(), NOW);
    let listed = d.open.iter().find(|r| r.key == "zz-newer:n7");
    let listed = listed.expect("the unknown page is open in the list");
    assert_eq!(listed.class, "zz-newer");
    assert_eq!(listed.severity, "warning");
    assert!(listed.text.contains("does not know"), "{}", listed.text);
    assert!(
        d.open.iter().all(|r| r.key != "block:b1:down"),
        "a page from before the alerts is still left out"
    );
}
