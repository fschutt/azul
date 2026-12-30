//! The table of the orders.

use std::collections::BTreeSet;

use crate::dispatch::origin::{Job, ServiceKey};
use crate::dispatch::{Kind, Sender};

#[test]
fn every_order_has_a_number_and_a_word_of_its_own() {
    let numbers: BTreeSet<u16> = Kind::ALL.iter().map(|kind| kind.number()).collect();
    let words: BTreeSet<&str> = Kind::ALL.iter().map(|kind| kind.word()).collect();
    assert_eq!(numbers.len(), Kind::ALL.len());
    assert_eq!(words.len(), Kind::ALL.len());
    assert!(!numbers.contains(&0), "0 is what an empty field reads as");
}

#[test]
fn what_no_person_may_send_is_named_here() {
    let others: Vec<(Kind, Sender)> = Kind::ALL
        .iter()
        .map(|kind| (*kind, kind.sender()))
        .filter(|(_, sender)| *sender != Sender::People)
        .collect();
    // a new line here is an order that a person can never send: whoever adds one says which key or
    // which job it comes from
    assert_eq!(
        others,
        [
            (Kind::RestoreAsOf, Sender::Service(ServiceKey::Operator)),
            (Kind::LinkCount, Sender::Cluster(Job::LinkCounts)),
            (Kind::EntitlementPut, Sender::Service(ServiceKey::Payments)),
            (Kind::OperatorRow, Sender::Service(ServiceKey::Operator)),
            (Kind::KeyRevocation, Sender::Service(ServiceKey::Operator)),
            (Kind::GroupKey, Sender::Cluster(Job::Keys)),
            (Kind::Tick, Sender::Cluster(Job::Tick)),
            (Kind::Map, Sender::Cluster(Job::Map)),
        ]
    );
}
