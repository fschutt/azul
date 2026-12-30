use azlin_orders::{
    frame::{CameTo, Done, Facts, Last, No, Undo},
    Ended, Number, OrderSet, OsRng,
};
use azul_crypto::sig::{default_suite, sig_keygen};

use super::*;
use crate::server_orders::server_orders_test::{framed, key, list, with};

/// What a server says with the list of Anna and these admins. The last order came from the last one in the list.
fn looked(admins: &[&str]) -> Looked {
    let keys = list(admins);
    let by = keys.entries().last().unwrap().signer();
    let last = LastOrder::Was(Last { number: Number::new(3), order: "open-port".into(), by, came_to: CameTo::Done });
    let program = Facts { name: Order::NAME.into(), orders: Order::VERSION, version: Order::RELEASE, sha384: Digest::of(b"program") };
    Looked { program, keys, last, undo: Undo::Quiet }
}

fn signers(admins: &[&str]) -> Signers {
    Signers::of(looked(admins), &sig_keygen(default_suite(false), &mut OsRng).unwrap().1)
}

#[test]
fn every_key_but_the_one_of_this_computer_is_shown() {
    let names = |signers: &Signers| signers.unknown().map(|entry| entry.name.as_str().to_string()).collect::<Vec<_>>();
    let mut found = signers(&["Clara"]);
    assert_eq!((names(&found), found.role(), found.last_by()), (vec!["Anna".to_string(), "Clara".to_string()], Role::Admin, Some("Clara")));
    // this computer is Clara's
    found.own = found.keys.entries()[1].key.print();
    assert_eq!((names(&found), found.role(), found.last_by()), (vec!["Anna".to_string()], Role::Admin, None));
    found.own = found.keys.entries()[0].key.print();
    assert_eq!((names(&found), found.role(), found.last_by()), (vec!["Clara".to_string()], Role::Owner, Some("Clara")));
}

#[test]
fn a_key_is_out_when_the_server_says_so() {
    let found = signers(&["Clara", "Dora"]);
    let clara = found.keys.entries()[1].key.print();
    let take = |answer| with(vec![framed(answer)], |owned, known| owned.take_out(known, &found, clara, &mut OsRng));
    let after = take(Ended::Done(Done::KeysSet)).unwrap();
    assert_eq!(after.keys.entries().iter().map(|entry| entry.name.as_str()).collect::<Vec<_>>(), ["Anna", "Dora"]);
    assert_eq!(key(take(Ended::No(No::ListChanged))), "azworkspace-orders-list-changed");
    assert_eq!(key(take(Ended::No(No::NotRecorded))), "azworkspace-orders-refused");
    // without the only owner nobody could change the list any more, so nothing is sent
    let anna = found.keys.entries()[0].key.print();
    assert_eq!(key(with(Vec::new(), |owned, known| owned.take_out(known, &found, anna, &mut OsRng))), "azworkspace-orders-refused");
}
