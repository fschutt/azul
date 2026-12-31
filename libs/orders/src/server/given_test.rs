use std::fs;

use super::*;
use crate::{
    frame,
    testing::{keys, line, Bed, Owned},
    testkit::{owned, Toy, ToyDone, ToyWork},
    Ended, Entry, NoKeys, PublicKey, Role, StatePart,
};

const SERVER: ServerId = ServerId([7; 32]);

fn entry(name: &str, role: Role) -> Entry {
    Entry { name: name.into(), role, key: PublicKey::of(&keys().verify_keys()) }
}

fn list(entries: &[&Entry]) -> Keys {
    Keys::try_from(entries.iter().map(|entry| (*entry).clone()).collect::<Vec<Entry>>()).unwrap()
}

fn name(name: &str) -> Toy {
    Toy::Name { name: name.into() }
}

/// The machine of `owned` with the key of its app as an admin, and with an owner who never gives an order.
fn given(name: &str) -> (Owned<ToyWork>, Keys, Entry) {
    let owned = owned(name);
    let owner = entry("the root key", Role::Owner);
    let admin = Entry { name: "map key 1".into(), role: Role::Admin, key: PublicKey::of(&owned.keys.verify_keys()) };
    let keys = list(&[&owner, &admin]);
    assert_eq!(owned.bed.home.give(owned.server, keys.clone()).unwrap().keys, keys);
    (owned, keys, owner)
}

#[test]
fn a_new_machine_takes_the_name_and_the_list() {
    let bed = Bed::new("given-new", "toy");
    let keys = list(&[&entry("the root key", Role::Owner)]);
    let access = Access { server: SERVER, keys };
    assert_eq!(bed.home.give(SERVER, access.keys.clone()), Ok(access.clone()));
    assert_eq!(bed.home.access(), Ok(access));
    assert_eq!(bed.home.record().unwrap().number, Number::NONE);
}

#[test]
fn an_old_order_does_nothing_when_its_key_comes_back() {
    let (owned, keys, owner) = given("given-back");
    let old = owned.bytes(&crate::Act::Own(name("Anna")));
    assert!(matches!(crate::testing::read(&owned.take(&old)), Ended::<ToyDone, ()>::Done(_)));
    // the key goes, another name comes, and the key comes back
    let home = &owned.bed.home;
    home.give(owned.server, list(&[&owner])).unwrap();
    assert_eq!(crate::testing::read::<_, Ended<(), ()>>(&owned.take(&old)), Ended::Refused(Refusal::NotSigned));
    home.give(SERVER, keys.clone()).unwrap();
    assert_eq!(crate::testing::read::<_, Ended<(), ()>>(&owned.take(&old)), Ended::Refused(Refusal::OtherServer));
    home.give(owned.server, keys).unwrap();
    assert_eq!(crate::testing::read::<_, Ended<(), ()>>(&owned.take(&old)), Ended::Refused(Refusal::Used { last: Number::new(1) }));
}

#[test]
fn a_list_without_an_owner_is_none_and_changes_nothing() {
    let (owned, keys, _) = given("given-empty");
    assert_eq!(Keys::try_from(Vec::new()), Err(NoKeys::NoOwner));
    assert_eq!(Keys::try_from(vec![entry("map key 2", Role::Admin)]), Err(NoKeys::NoOwner));
    assert_eq!(owned.bed.home.access().unwrap().keys, keys);
}

#[test]
fn a_damaged_file_is_never_a_new_machine() {
    let keys = list(&[&entry("the root key", Role::Owner)]);
    for (file, part) in [("keys", StatePart::Keys), ("last", StatePart::LastOrder)] {
        let bed = Bed::new(&format!("given-damaged-{file}"), "toy");
        bed.home.give(SERVER, keys.clone()).unwrap();
        for bad in ["", "{", "null"] {
            bed.put(&format!("/var/lib/toy/{file}"), bad);
            assert_eq!(bed.home.give(ServerId([8; 32]), keys.clone()), Err(Refusal::State(part)), "{file}: {bad:?}");
            assert_eq!(bed.text(&format!("/var/lib/toy/{file}")), bad, "it stays for a person to look at");
        }
    }
}

/// Somebody deleted the list of keys, or the machine stopped in the middle of its first start.
#[test]
fn the_number_stays_when_only_the_list_is_gone() {
    let (owned, keys, _) = given("given-half");
    let old = owned.bytes(&crate::Act::Own(name("Anna")));
    let _ = owned.take(&old);
    fs::remove_file(owned.bed.at("/var/lib/toy/keys")).unwrap();
    owned.bed.home.give(owned.server, keys.clone()).unwrap();
    assert_eq!(crate::testing::read::<_, Ended<(), ()>>(&owned.take(&old)), Ended::Refused(Refusal::Used { last: Number::new(1) }));
    // and a list without a number is damage
    fs::remove_file(owned.bed.at("/var/lib/toy/last")).unwrap();
    assert_eq!(owned.bed.home.give(owned.server, keys), Err(Refusal::State(StatePart::LastOrder)));
}

/// The list comes from the map, so no order changes it. Nobody has the private half of the owner's key at hand, and an admin may not.
#[test]
fn an_admin_changes_neither_the_list_nor_the_program() {
    let (owned, keys, _) = given("given-admin");
    let mine = line(owned.server, "Mallory", Role::Owner, &crate::testing::keys());
    let not = Ended::Refused(Refusal::NotAllowed { needs: Role::Owner });
    assert_eq!(owned.frame(frame::Order::SetKeys { was: keys.digest(), keys: vec![mine] }), not);
    let program = b"another program";
    let act = crate::Act::Frame(frame::Order::NewProgram { sha384: crate::Digest::of(program), bytes: program.len() as u64 });
    let bytes = [owned.bytes(&act), program.to_vec()].concat();
    assert_eq!(crate::testing::read::<_, Ended<frame::Done, frame::No>>(&owned.take(&bytes)), not);
    assert_eq!(owned.bed.home.access().unwrap().keys, keys);
}

/// A machine that shows its name before the first order comes. What is there when it begins again stays.
#[test]
fn a_record_that_was_begun_goes_on() {
    let bed = Bed::new("given-begin", "toy");
    bed.home.make().unwrap();
    assert_eq!(bed.home.record(), Err(Refusal::State(StatePart::LastOrder)));
    let held = bed.home.lock().unwrap();
    bed.home.begin(&held).unwrap();
    assert_eq!(bed.home.record().unwrap().number, Number::NONE);
    let (last, number) = (LastOrder::None, Number::new(7));
    bed.home.set_record(&Record { number, last }).unwrap();
    bed.home.begin(&held).unwrap();
    assert_eq!(bed.home.record().unwrap().number, number);
}
