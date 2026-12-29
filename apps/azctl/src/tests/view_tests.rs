//! The tables' viewports, computed from the window, and the words a page shows.

use super::*;

#[test]
fn the_disks_table_is_as_wide_as_its_card_however_wide_the_window() {
    let (width, height) = disks_table_viewport(1276.0, 3);
    assert_eq!(width, 1252.0, "the card's width less its padding, not capped at 860");
    assert_eq!(height, 120.0, "three rows: the smallest table");
    assert_eq!(disks_table_viewport(600.0, 40).1, 340.0, "forty rows: a screen's worth, scrolled");
}

#[test]
fn the_events_table_takes_the_page_under_the_filters() {
    let alone = logs_table_height(900.0, 0, false, false);
    assert!(
        alone >= 660.0,
        "{alone}: the page head, the filters, the card's band and the status bar take under 240 px"
    );
    assert!(logs_table_height(900.0, 2, false, false) < alone, "the rollups card takes its share");
    assert!(logs_table_height(900.0, 0, true, true) < alone, "the capped line and a follow error too");
    assert_eq!(logs_table_height(300.0, 0, false, false), 220.0, "never under a few rows");
}

/// A published layout survives a lost disk, server or datacenter when its rule puts no more of
/// a chunk's pieces there than a chunk may lose, and there is more than one of them.
#[test]
fn what_a_layout_survives_follows_its_rule_and_its_servers() {
    // one server, every piece on its disks
    assert_eq!(survives(6, 6, 1, 1), (true, false, false));
    // three servers of one datacenter, two pieces each
    assert_eq!(survives(2, 6, 3, 1), (true, true, false));
    // three datacenters, two pieces each
    assert_eq!(survives(2, 2, 3, 3), (true, true, true));
    // the rule allows it, but there is only one datacenter to lose
    assert_eq!(survives(1, 2, 6, 1), (true, true, false));
}

/// TESTREVIEW27 (view_tests.rs:28): two servers at two pieces each hold four of a chunk's six:
/// the placement goes past the rule, and a lost server takes more than a chunk may lose.
#[test]
fn too_few_servers_for_the_rule_survives_nothing_on_that_level() {
    assert_eq!(survives(2, 6, 2, 1), (true, false, false));
    assert_eq!(survives(2, 2, 3, 2), (true, true, false), "two datacenters at two each: four of six");
    assert_eq!(survives(2, 6, 3, 1), (true, true, false), "three at two each hold all six");
}

/// What would make a layout survive more, in words: the servers or datacenters it needs.
#[test]
fn the_next_step_names_what_more_the_layout_needs() {
    let _words = crate::l10n::in_english();
    assert_eq!(
        growth_next(6, 6, 1, 1),
        "To survive a lost server, a chunk's 6 pieces must lie on at least 3 servers (at most 2 on one): add servers, then change the placement rule."
    );
    assert_eq!(
        growth_next(2, 6, 3, 1),
        "To survive a lost datacenter, a chunk's 6 pieces must lie in at least 3 datacenters (at most 2 in one): add datacenters, then change the placement rule."
    );
    assert_eq!(growth_next(2, 2, 3, 3), "It survives a lost server and a lost datacenter: grow by adding disks and servers; the rule stays.");
}

/// The Overview's fill bar marks the same thresholds as the Capacity page: azctl's.
#[test]
fn the_overview_marks_a_blocks_fill_where_the_capacity_page_does() {
    let th = azctl::api::thresholds();
    assert_eq!(fill_marks(), [th.warn, th.order, th.stop_placing]);
    assert_eq!(fill_tone(th.stop_placing), ui::Tone::Bad);
    assert_eq!(fill_tone(th.order), ui::Tone::Warn);
    assert_eq!(fill_tone(0.0), ui::Tone::Ok);
}

/// A1-5: a node whose meta.db could not be read reports `missing_pieces = -1`
/// (MISSING_UNKNOWN); the cell read "-" for it, as for a node with nothing to repair, and the
/// repair-stuck page it stands for was silent.
#[test]
fn a1_5_the_repair_cell_of_a_node_that_could_not_say_is_unknown_not_nothing() {
    let unknown = -1; // the wire's MISSING_UNKNOWN
    assert_eq!(repair_of(unknown, 0), Repair::Unknown, "the node could not read its pieces");
    assert_eq!(repair_of(0, unknown), Repair::Unknown, "or its placement groups");
    assert_eq!(repair_of(unknown, unknown), Repair::Unknown);
    assert_eq!(repair_of(0, 0), Repair::Nothing, "a node that said nothing to repair");
    assert_eq!(repair_of(12, 0), Repair::Pieces(12));
    assert_eq!(repair_of(0, 3), Repair::Groups(3));
    assert_eq!(repair_of(12, unknown), Repair::Pieces(12), "what is known is shown");
    assert_eq!(repair_of(unknown, 3), Repair::Unknown, "a count that could not be read hides nothing known");
}

/// A1-7: the header's "12 s ago" was worked out when the window was built and nothing rebuilds an
/// idle window, so it stayed on screen for hours; the header names the time of the fetch and no
/// age. A check the person started (it is never fetched by a refresh) names its own time.
#[test]
fn a1_7_the_head_names_the_fetch_time_and_no_age_and_a_check_its_own_time() {
    let _words = crate::l10n::in_english();
    let mut s = crate::tests::windowless();
    s.page = Page::Overview;
    let main = main_slot(s.page, &s).expect("the Overview's main slot");
    let morning = 1_700_000_000_i64;
    s.slots.entry(main.clone()).or_default().fetched_at = Some(morning + 6 * 3_600);
    s.slots.entry("health-check".to_string()).or_default().fetched_at = Some(morning);
    let head = fetched_words(&s, Some(main.as_str())).expect("the head's words");
    assert_eq!(head, format!("fetched {} UTC", format::utc_time(morning + 6 * 3_600)));
    assert!(!head.contains("ago"), "{head}");
    // the verdict of the morning has its own time, not the page's
    assert_eq!(
        checked_words(&s, "health-check"),
        Some(format!("checked {} UTC", format::utc_time(morning)))
    );
    assert_eq!(checked_words(&s, "speed"), None, "a check never run has no time");
    // a fetch on its way says so after the time
    s.slots.entry(main.clone()).or_default().running = Some(9);
    assert_eq!(
        fetched_words(&s, Some(main.as_str())),
        Some(format!("fetched {} UTC; fetching again…", format::utc_time(morning + 6 * 3_600)))
    );
}

/// What the section `section` of the Keys page shows for azctl's answer `status`: a word of the
/// resources as its key (the window looks the word up when it draws), a sentence of azctl as it is.
fn keys_words(section: usize, status: &serde_json::Value) -> Vec<String> {
    let mut s = crate::tests::windowless();
    s.page = Page::Keys;
    s.filters.set_section(Page::Keys, section);
    crate::tests::show_doc(&mut s, "secrets-status", &status.to_string());
    crate::tests::texts_of(&keys(&s, &RefAny::new(())))
}

/// S0756: on a computer without the token master azctl can check no row of a server or a cluster. It
/// answers with empty lists and the reason (`rows_error`). The page showed "none ending within 7 days"
/// in green then, although no server was looked at. A new environment without servers has the same
/// empty lists and no reason: there the badge is true.
#[test]
fn the_keys_page_says_why_no_server_is_listed_and_nothing_green_about_their_tokens() {
    let _words = crate::l10n::in_english();
    let mut status: serde_json::Value =
        serde_json::from_str(include_str!("../../fixtures/secrets-status.json")).expect("the fixture");
    for list in ["node_admin_tokens", "node_trust", "block_secrets", "node_tokens"] {
        status[list] = serde_json::json!([]);
    }
    let (green, none) = ("azctl-keys-none-ending", "azctl-word-none");
    let shows = |words: &[String], word: &str| words.iter().any(|w| w == word);
    let no_servers = keys_words(place::KEYS_TOKENS, &status);
    assert!(shows(&no_servers, green), "no servers, so no token ends: {no_servers:?}");
    assert!(shows(&no_servers, none), "an empty list: {no_servers:?}");

    let why = "this computer's keychain holds no token master to check the signatures of the servers with";
    status["rows_error"] = serde_json::json!(why);
    let tokens = keys_words(place::KEYS_TOKENS, &status);
    assert!(!shows(&tokens, green), "green although no server was checked: {tokens:?}");
    assert!(!shows(&tokens, none), "an empty list says there are none: {tokens:?}");
    for (section, shown) in [
        ("tokens", tokens),
        ("keys", keys_words(place::KEYS_KEYS, &status)),
    ] {
        assert_eq!(shown.iter().filter(|w| *w == why).count(), 1, "{section}: the reason, once: {shown:?}");
    }
}
