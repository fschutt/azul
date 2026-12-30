use azlin_orders::{
    frame::{BuiltFor, CameTo, Done, Facts, Last, No, Undo},
    send::{Door, Processor, Reached},
    Ended, Number, OrderSet, OsRng, Refusal,
};
use azul_crypto::sig::{default_suite, sig_keygen};

use super::*;
use crate::{
    server_orders::{
        server_orders_test::{framed, key, list, with},
        NewKey, Signs, Stay, Taken,
    },
    signed_doc::{keys_of_text, keys_text},
};

/// A key of the computer before, and what a server says that has it in its list with this role.
fn of_before(role: Role) -> (SigningKeys, Looked) {
    let keys = sig_keygen(default_suite(false), &mut OsRng).unwrap().1;
    let mut looked = looked(&["Clara"]);
    let mut entries = looked.keys.entries().to_vec();
    entries[1] = Entry { name: "Anna, laptop".into(), role, key: PublicKey::of(&keys.verify_keys()) };
    looked.keys = Keys::try_from(entries).unwrap();
    (keys, looked)
}

fn not_signed() -> (Door, Reached<Words>) {
    framed(Ended::Refused(Refusal::NotSigned))
}

#[test]
fn a_server_puts_the_new_key_in_the_place_of_the_one_of_before() {
    let (old, looked) = of_before(Role::Owner);
    let other = sig_keygen(default_suite(false), &mut OsRng).unwrap().1;
    let before = || -> Outcome<Vec<SigningKeys>> { Ok(vec![keys_of_text(&keys_text(&other))?, keys_of_text(&keys_text(&old))?]) };
    // the key of today, another one of before, and then the right one
    let answers = vec![not_signed(), not_signed(), framed(Ended::Done(Done::Looked(looked.clone()))), framed(Ended::Done(Done::KeysSet))];
    let (print, came) = with(answers, |owned, known| (PublicKey::of(&owned.keys.verify_keys()).print(), owned.take_orders_since(&before, NewKey::TakesOver, Some(*known), &mut OsRng)));
    let (Taken { signers, .. }, signs) = came.unwrap();
    assert!(matches!(signs, Signs::Now));
    let old = PublicKey::of(&old.verify_keys()).print();
    assert!(signers.keys.entries().iter().all(|entry| entry.key.print() != old));
    // the others stay, and this computer keeps its role
    assert_eq!((signers.own, signers.role()), (print, Role::Owner));
    assert_eq!(signers.unknown().map(|entry| entry.name.as_str()).collect::<Vec<_>>(), ["Anna"]);
}

/// An admin may not change the list, so an owner has to do it. Until then the server can still be reached with the key of before.
#[test]
fn a_server_that_keeps_the_key_of_before_says_so() {
    let (old, looked) = of_before(Role::Admin);
    let again = looked.clone();
    let before = || -> Outcome<Vec<SigningKeys>> { Ok(vec![keys_of_text(&keys_text(&old))?]) };
    let refused = framed(Ended::Refused(Refusal::NotAllowed { needs: Role::Owner }));
    let answers = vec![not_signed(), framed(Ended::Done(Done::Looked(looked))), refused];
    let still = |answers, new| match with(answers, |owned, known| owned.take_orders_since(&before, new, Some(*known), &mut OsRng)).unwrap().1 {
        Signs::Before { keys, stays } => {
            assert_eq!(PublicKey::of(&keys.verify_keys()), PublicKey::of(&old.verify_keys()));
            stays
        }
        Signs::Now => panic!("the list was not changed"),
    };
    match still(answers, NewKey::TakesOver) {
        Stay::Refused(why) => assert_eq!(why.key, "azworkspace-orders-only-owner"),
        Stay::NotAsked => panic!("it was asked"),
    }
    // a key that a lost computer has too is told to no server
    let answers = vec![not_signed(), framed(Ended::Done(Done::Looked(again)))];
    assert_eq!(still(answers, NewKey::NotAlone), Stay::NotAsked);
}

#[test]
fn the_keys_of_before_are_asked_only_when_the_new_one_is_not_known() {
    let never = || -> Outcome<Vec<SigningKeys>> { panic!("they were read") };
    let since = |answers| with(answers, |owned, known| owned.take_orders_since(&never, NewKey::TakesOver, Some(*known), &mut OsRng));
    assert!(matches!(since(vec![framed(Ended::Done(Done::Looked(looked(&[]))))]), Ok((_, Signs::Now))));
    assert_eq!(key(since(vec![framed(Ended::Refused(Refusal::NotRoot))]).map(|_| ())), "azworkspace-orders-refused");
    // no key of before is known there either
    let none = with(vec![not_signed()], |owned, known| owned.take_orders_since(&|| Ok(Vec::new()), NewKey::TakesOver, Some(*known), &mut OsRng));
    assert_eq!(key(none.map(|_| ())), "azworkspace-orders-other-owner");
}

/// What a server says with the list of Anna and these admins. The last order came from the last one in the list.
fn looked(admins: &[&str]) -> Looked {
    let keys = list(admins);
    let by = keys.entries().last().unwrap().signer();
    let last = LastOrder::Was(Last { number: Number::new(3), order: "open-port".into(), by, came_to: CameTo::Done });
    let program = Facts { name: Order::NAME.into(), orders: Order::VERSION, version: Order::RELEASE, sha384: Digest::of(b"program"), built_for: BuiltFor::Linux(Processor::X86_64) };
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
