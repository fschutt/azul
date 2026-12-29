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
