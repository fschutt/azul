use super::*;
use crate::item::{Item, Kind, Mark};

fn added(kind: Kind, name: &str, cause: Cause) -> What {
    What::Added { item: Item::new(kind, name), is: Mark::Open { by: 0 }, cause }
}

#[test]
fn what_nobody_announced_is_critical_and_what_is_explained_is_a_note() {
    assert_eq!(added(Kind::Port, "tcp 0.0.0.0:4444", Cause::NotSaid).weight(), Weight::Critical);
    assert_eq!(added(Kind::Port, "tcp 0.0.0.0:4444", Cause::NotKnown).weight(), Weight::Critical);
    assert_eq!(added(Kind::Port, "tcp 0.0.0.0:4444", Cause::Job { name: "12".into() }).weight(), Weight::Note);
    assert_eq!(added(Kind::Program, "/x", Cause::Release { version: "1".into() }).weight(), Weight::Note);
}

#[test]
fn only_a_real_loopback_address_makes_a_port_light() {
    for (name, weight) in [("tcp 127.0.0.1:80", Weight::Note), ("tcp [::1]:80", Weight::Note), ("tcp [::]:80", Weight::Critical), ("tcp 12.7.0.1:80", Weight::Critical), ("tcp [::ffff:127.0.0.1]:80", Weight::Critical)] {
        assert_eq!(added(Kind::Port, name, Cause::NotSaid).weight(), weight, "{name}");
    }
    // the name of another item is no address
    assert_eq!(added(Kind::Service, "x 127.0.0.1", Cause::NotSaid).weight(), Weight::Critical);
}

#[test]
fn a_word_of_a_newer_version_is_read_and_rings() {
    let what: What = serde_json::from_str(r#"{"t":"something-new","x":1}"#).unwrap();
    assert_eq!(what, What::NotKnown);
    assert_eq!(what.weight(), Weight::Warning);
}

#[test]
fn the_evidence_is_cut_between_characters() {
    let keys = crate::help::keys().1;
    let alert = Alert { evidence: vec!["ä".repeat(1_000); 1_000], ..crate::help::alert(&keys, 1, What::Ends) }.capped();
    assert_eq!(alert.evidence.len(), MOST_LINES);
    assert!(alert.evidence.iter().all(|line| line.len() == MOST_LINE));
}

#[test]
fn notes_about_the_same_thing_are_one_line_and_what_weighs_more_stands_alone() {
    // one server: the alerts of another one are in lines of their own
    let keys = crate::help::keys().1;
    let line = |what: What| crate::help::alert(&keys, 1, what).line().map(|line| line.name);
    let port = |name: &str| Item::new(Kind::Port, name);
    let opened = |name: &str| line(What::Added { item: port(name), is: Mark::Open { by: 1_000 }, cause: Cause::NotSaid });
    let here = "tcp 127.0.0.1:3000";
    assert_eq!(opened(here), line(What::Removed { item: port(here), was: Mark::Open { by: 1_000 }, cause: Cause::NotSaid }));
    assert!(opened(here).is_some() && opened(here) != opened("tcp 127.0.0.1:3001"));
    assert_eq!(opened("tcp 0.0.0.0:3000"), None);
    let job = |name: &str| line(What::PortsOfJob { name: name.into() });
    assert!(job("12") == job("12") && job("12") != job("13"));
    let sign_in = |has_shell: bool, address: &str| line(What::SignIn { user: "felix".into(), has_shell, from: Origin::Address { address: address.into() } });
    assert!(sign_in(true, "203.0.113.5").is_some() && sign_in(true, "203.0.113.5") != sign_in(true, "203.0.113.6"));
    assert_eq!(sign_in(false, "203.0.113.5"), None);
}
