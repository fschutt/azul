//! The table of the orders.

use std::collections::BTreeSet;

use azlin_contract::native::Right;

use crate::dispatch::origin::{Job, ServiceKey};
use crate::dispatch::{Kind, Sender, Touches};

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
        .filter(|(_, sender)| !matches!(sender, Sender::People(..)))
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
            (Kind::AccountErase, Sender::Cluster(Job::Tick)),
        ]
    );
}

#[test]
fn what_somebody_without_a_credential_of_his_own_may_send_is_named_here() {
    // A stranger, and the visitor of a link. A new line here is an order for the whole world.
    let open: Vec<(Kind, Right)> = Kind::ALL
        .iter()
        .filter_map(|kind| match kind.sender() {
            Sender::People(right, _) => Some((*kind, right)),
            Sender::Service(_) | Sender::Cluster(_) => None,
        })
        .filter(|(_, right)| {
            matches!(
                right,
                Right::Anybody | Right::Open | Right::Append | Right::Drop | Right::Joining
            )
        })
        .collect();
    assert_eq!(
        open,
        [
            (Kind::SessionRefresh, Right::Anybody),
            (Kind::EnrollBegin, Right::Anybody),
            (Kind::TeamLogJoin, Right::Joining),
            (Kind::LogAppend, Right::Append),
            (Kind::RequestUpload, Right::Drop),
            (Kind::LinkOpen, Right::Anybody),
        ]
    );
}

#[test]
fn a_right_in_a_space_writes_into_one_space() {
    for kind in Kind::ALL {
        let Sender::People(right, touches) = kind.sender() else {
            continue;
        };
        let in_a_space = match right {
            Right::Read | Right::Change | Right::Append | Right::Drop => true,
            // ending links: they can be links of many spaces
            Right::Manage => *kind != Kind::LinkRevoke,
            Right::Anybody
            | Right::Own
            | Right::Member
            | Right::Open
            | Right::Signed
            | Right::OwnUpload
            | Right::OtherNode
            | Right::Service
            | Right::Joining
            | Right::Recovering => false,
        };
        assert!(
            !in_a_space || touches == Touches::OneSpace,
            "{kind:?}: {touches:?}"
        );
    }
}
