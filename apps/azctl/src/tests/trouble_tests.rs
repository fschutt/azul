//! The banners of a failed fetch in plain words: after a restart of the computer the local
//! environment does not run (Start), a control database that does not answer names its host
//! (Open Setup), azctl's raw message only under Details. No azul types.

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

#[test]
fn on_dev_a_database_that_does_not_answer_is_a_local_environment_that_does_not_run() {
    in_english();
    let f = failure("unreachable", Some(Peer::ControlDb), Some("127.0.0.1:8080"));
    let b = banner("azctl-overview-status", &f, "dev");
    assert_eq!(b.title, "The local environment is not running");
    assert_eq!(b.fix, Some(Fix::Start));
    assert!(!b.sentence.contains("127.0.0.1") && !b.sentence.contains("transport"), "{}", b.sentence);
    assert!(b.details.contains("transport"), "the raw text stays for Details");
    assert!(page_wide(&f, "dev"));
    let stopped = failure("no_environment", None, None);
    assert_eq!(banner("azctl-overview-status", &stopped, "dev").fix, Some(Fix::Start));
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
        assert!(page_wide(&f, env));
    }
    let denied = failure("denied", Some(Peer::ControlDb), None);
    assert_eq!(banner("azctl-overview-status", &denied, "live").fix, Some(Fix::OpenSetup));
    assert!(page_wide(&denied, "live"));
}

#[test]
fn a_failure_of_one_card_keeps_its_own_banner_with_plain_words() {
    in_english();
    let node = failure("unreachable", Some(Peer::Other), Some("10.0.0.7:9101"));
    assert!(!page_wide(&node, "live"), "one server, not the whole page");
    let b = banner("azctl-disks-slot", &node, "live");
    assert!(b.title.contains("10.0.0.7:9101"), "{}", b.title);
    assert_eq!(b.fix, None);
    let refused = failure("refused", None, None);
    assert!(!page_wide(&refused, "dev"));
    let b = banner("azctl-overview-status", &refused, "live");
    assert!(b.title.starts_with("Refused"), "{}", b.title);
    assert!(!b.sentence.contains("transport"));
    let setup = failure("not_configured", None, None);
    assert_eq!(banner("azctl-overview-status", &setup, "trial").fix, Some(Fix::OpenSetup));
    assert_eq!(banner("azctl-overview-status", &setup, "dev").fix, None, "dev needs no setup");
}

#[test]
fn the_banners_speak_german_too() {
    in_english();
    azul_appkit::l10n::set_locale("de-DE");
    let f = failure("unreachable", Some(Peer::ControlDb), Some("127.0.0.1:8080"));
    assert_eq!(banner("azctl-overview-status", &f, "dev").title, "Die lokale Umgebung läuft nicht");
    let live = failure("unreachable", Some(Peer::ControlDb), Some("x.turso.io"));
    assert!(banner("azctl-overview-status", &live, "live").title.contains("Steuerdatenbank"));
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
