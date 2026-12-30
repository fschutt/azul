use azlin_orders::{Ended, Left, OsRng, Unsure};
use azlin_root::mail::No;

use super::*;
use crate::{
    limits::Limits,
    server_orders::server_orders_test::{key, own, with, Answer},
};

fn entry(domain: &str) -> RelayEntry {
    RelayEntry::new(domain, None, "relay.example.net", 465, "sender", &Limits::default()).unwrap()
}

fn set(entries: &[RelayEntry], secret: &str, answers: Vec<Answer>) -> Outcome<OldRelays> {
    let secret = Secret::new(secret);
    let relays: Vec<Active<'_>> = entries.iter().map(|entry| Active { entry, secret: &secret }).collect();
    with(answers.into_iter().map(own).collect(), |owned, known| owned.set_relays(known, &relays, &mut OsRng))
}

fn done(done: Done) -> Answer {
    Ended::Done(azlin_root::Done::Mail(done))
}

#[test]
fn the_server_gets_the_relay_as_the_person_chose_it() {
    let secret = Secret::new("pass word");
    let relay = Active { entry: &entry("example.org"), secret: &secret }.relay().unwrap();
    assert_eq!((relay.domain.as_str(), relay.host.to_string().as_str(), relay.port.get(), relay.tls), ("example.org", "relay.example.net", 465, Tls::FromTheStart));
    assert_eq!((relay.user.as_str(), relay.password.expose()), ("sender", "pass word"));
    let starts = RelayEntry::new("example.org", None, "192.0.2.7", 587, "sender", &Limits::default()).unwrap();
    let relay = Active { entry: &starts, secret: &secret }.relay().unwrap();
    assert_eq!((relay.host.to_string().as_str(), relay.tls), ("192.0.2.7", Tls::StartTls));
}

#[test]
fn what_is_no_relay_goes_nowhere() {
    // no answer is waiting, so an order that left would fail the test
    let hostile = RelayEntry { domain: "a.example' || true || '".to_string(), ..entry("example.org") };
    assert_eq!(set(&[hostile], "x", Vec::new()).unwrap_err().get("field"), Some("domain"));
    let hostile = RelayEntry { host: "$(reboot).example".to_string(), ..entry("example.org") };
    assert_eq!(set(&[hostile], "x", Vec::new()).unwrap_err().get("field"), Some("host"));
    for (entries, secret) in [(vec![entry("example.org"); 2], "x"), (vec![entry("example.org")], ""), (vec![entry("example.org")], "a\r\nb")] {
        assert_eq!(set(&entries, secret, Vec::new()).unwrap_err().key, "azworkspace-relay-plan-unsafe");
    }
}

#[test]
fn every_answer_has_its_meaning() {
    assert_eq!(set(&[entry("example.org")], "x", vec![done(Done::Relays(OldRelays::Gone))]), Ok(OldRelays::Gone));
    assert_eq!(set(&[], "x", vec![done(Done::Relays(OldRelays::Stay))]), Ok(OldRelays::Stay));
    assert_eq!(key(set(&[], "x", vec![done(Done::NewAdministrator)])), "azworkspace-orders-no-answer");
    assert_eq!(key(set(&[], "x", vec![Ended::NotKnown(Unsure::NotSeen)])), "azworkspace-orders-no-answer");
    let stopped = Ended::Stopped { why: azlin_root::No::Mail(No::NotReloaded), left: Left::Changed };
    assert_eq!(key(set(&[], "x", vec![stopped])), "azworkspace-orders-half");
}
