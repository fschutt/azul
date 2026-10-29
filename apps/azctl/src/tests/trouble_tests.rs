//! The banners of a failed fetch in plain words: the title names what could not be loaded, a
//! control database that does not answer names its host (Open Setup), a database from an older
//! version says so (Rebuild on dev), azctl's raw message only under Details, and no banner
//! repeats the sidebar's Start. No azul types.

use super::*;
use crate::l10n::in_english;

fn failure(kind: &str, peer: Option<Peer>, address: Option<&str>) -> Failure {
    Failure {
        kind: kind.into(),
        message: "status: transport: error sending request for url (http://127.0.0.1:8080/v2/pipeline)"
            .into(),
        peer,
        address: address.map(String::from),
        ..Failure::default()
    }
}

fn says(kind: &str, message: &str) -> Failure {
    Failure {
        kind: kind.into(),
        message: message.into(),
        ..Failure::default()
    }
}

#[test]
fn on_dev_a_database_that_does_not_answer_is_a_local_environment_that_does_not_run() {
    in_english();
    let f = failure("unreachable", Some(Peer::ControlDb), Some("127.0.0.1:8080"));
    let b = banner("azctl-overview-status", &f, "dev");
    assert_eq!(b.title, "The local environment is not running");
    assert_eq!(b.fix, None, "Start is the sidebar's button alone");
    assert!(b.sentence.is_empty(), "{}", b.sentence);
    assert!(b.details.contains("transport"), "the raw text stays for Details");
    assert!(page_wide(&f, "dev"));
    let stopped = failure("no_environment", None, None);
    assert_eq!(banner("azctl-overview-status", &stopped, "dev").fix, None);
    assert!(page_wide(&stopped, "dev"));
}

#[test]
fn on_trial_and_live_a_silent_control_database_names_its_host_and_opens_setup() {
    in_english();
    let f = failure("unreachable", Some(Peer::ControlDb), Some("azlin-live-me.turso.io"));
    for env in ["trial", "live"] {
        let b = banner("azctl-overview-status", &f, env);
        assert!(b.title.contains("azlin-live-me.turso.io"), "{}", b.title);
        assert!(b.title.contains("control database"), "{}", b.title);
        assert_eq!(b.fix, Some(Fix::OpenSetup));
        assert!(b.sentence.is_empty(), "the title says it: {}", b.sentence);
        assert!(page_wide(&f, env));
    }
    let denied = failure("denied", Some(Peer::ControlDb), None);
    assert_eq!(banner("azctl-overview-status", &denied, "live").fix, Some(Fix::OpenSetup));
    assert!(page_wide(&denied, "live"));
}

#[test]
fn a_failed_load_names_what_could_not_be_loaded_and_keeps_the_raw_text_for_details() {
    in_english();
    let failed = says("failed", "status: something went wrong in the library");
    let b = banner("azctl-overview-status", &failed, "live");
    assert_eq!(b.title, "Couldn't load status");
    assert!(b.sentence.is_empty(), "no sentence about the window: {}", b.sentence);
    assert!(b.details.contains("something went wrong"));
    for words in [&b.title, &b.sentence] {
        assert!(!words.contains("Details"), "{words}");
        assert!(!words.contains("Failed:"), "{words}");
    }
    let refused = says("refused", "held back");
    let b = banner("azctl-disks-slot", &refused, "trial");
    assert_eq!(b.title, "Couldn't load disk health");
    assert_eq!(b.fix, None);
    assert!(!page_wide(&refused, "dev"));
}

#[test]
fn a_failure_of_one_card_keeps_its_own_banner_with_plain_words() {
    in_english();
    let node = failure("unreachable", Some(Peer::Other), Some("10.0.0.7:9101"));
    assert!(!page_wide(&node, "live"), "one server, not the whole page");
    let b = banner("azctl-disks-slot", &node, "live");
    assert!(b.title.contains("10.0.0.7:9101"), "{}", b.title);
    assert_eq!(b.fix, None);
    let setup = failure("not_configured", None, None);
    assert_eq!(banner("azctl-overview-status", &setup, "trial").fix, Some(Fix::OpenSetup));
    assert_eq!(banner("azctl-overview-status", &setup, "dev").fix, None, "dev needs no setup");
}

#[test]
fn a_database_from_an_older_version_has_its_own_banner_and_takes_the_page() {
    in_english();
    let old = says("failed", "status: SQLite error: no such table: map_keys");
    let b = banner("azctl-overview-status", &old, "dev");
    assert_eq!(b.title, "The local database is from an older version");
    assert_eq!(b.fix, Some(Fix::Rebuild));
    assert!(b.details.contains("no such table"), "the raw text stays for Details");
    assert!(page_wide(&old, "dev"), "one banner for the page, not one per card");
    let column = says("failed", "no such column: nodes.profile");
    assert_eq!(banner("azctl-overview-status", &column, "dev").fix, Some(Fix::Rebuild));
    // a trial or live database lacking tables: Setup adds them, nothing is rebuilt
    let b = banner("azctl-overview-status", &old, "live");
    assert_eq!(b.fix, Some(Fix::OpenTables));
    assert!(b.title.contains("missing tables"), "{}", b.title);
    assert!(!outdated("connection refused"));
}

#[test]
fn the_banners_speak_german_too() {
    in_english();
    azul_appkit::l10n::set_locale("de-DE");
    let f = failure("unreachable", Some(Peer::ControlDb), Some("127.0.0.1:8080"));
    assert_eq!(banner("azctl-overview-status", &f, "dev").title, "Die lokale Umgebung läuft nicht");
    let live = failure("unreachable", Some(Peer::ControlDb), Some("x.turso.io"));
    assert!(banner("azctl-overview-status", &live, "live").title.contains("Steuerdatenbank"));
    let failed = says("failed", "x");
    assert_eq!(banner("azctl-overview-status", &failed, "live").title, "Konnte Status nicht laden");
    let old = says("failed", "no such table: map_keys");
    assert_eq!(
        banner("azctl-overview-status", &old, "dev").title,
        "Die lokale Datenbank stammt von einer älteren Version"
    );
    in_english();
}

#[test]
fn the_page_takes_the_first_failure_that_takes_it_down() {
    let one = failure("refused", None, None);
    let down = failure("unreachable", Some(Peer::ControlDb), None);
    let got = page_failure([&one, &down], "trial");
    assert_eq!(got.map(|f| f.kind.as_str()), Some("unreachable"));
    assert!(page_failure([&one], "trial").is_none());
}

#[test]
fn a_database_of_another_schema_says_update_in_plain_words_over_the_whole_page() {
    // M51: azctl refuses a control database a newer AzCtl made (refused, peer control_db)
    in_english();
    let f = Failure {
        kind: "refused".into(),
        message: "this database was made by a newer AzCtl/azctl (schema version 3; this one knows 2): update AzCtl/azctl first".into(),
        peer: Some(Peer::ControlDb),
        ..Failure::default()
    };
    for env in ["dev", "trial", "live"] {
        assert!(page_wide(&f, env), "{env}");
        let b = banner("azctl-overview-status", &f, env);
        assert_eq!(b.title, "This control database does not fit this AzCtl");
        assert!(b.sentence.contains("Update AzCtl"), "{}", b.sentence);
        assert!(!b.sentence.contains("schema version"), "the raw text only under Details");
        assert!(b.details.contains("schema version 3"));
        assert_eq!(b.fix, None);
    }
}

#[test]
fn a_trial_database_without_tables_says_not_set_up_and_opens_setup() {
    // M51: azctl refuses a trial or live database that has no tables (not_configured, control_db)
    in_english();
    let f = Failure {
        kind: "not_configured".into(),
        message: "the control database libsql://x.turso.io is not set up yet (no tables)".into(),
        peer: Some(Peer::ControlDb),
        ..Failure::default()
    };
    assert!(page_wide(&f, "trial"));
    let b = banner("azctl-overview-status", &f, "trial");
    assert_eq!(b.title, "The control database isn't set up yet");
    assert_eq!(b.fix, Some(Fix::OpenSetup));
    assert!(!b.sentence.contains("libsql"), "{}", b.sentence);
    let other = failure("not_configured", None, None);
    assert!(!page_wide(&other, "trial"), "a missing setting of one card is no page banner");
}
