use azul_crypto::rng::OsRng;

use super::*;
use crate::testing::keys;

fn entry(name: &str, role: Role, keys: &SigningKeys) -> Entry {
    Entry { name: name.into(), role, key: PublicKey::of(&keys.verify_keys()) }
}

fn line(name: &str, role: Role, keys: &SigningKeys, proof: Proof) -> Line {
    Line { entry: entry(name, role, keys), proof }
}

const HERE: ServerId = ServerId([1; 32]);

#[test]
fn a_key_of_a_weaker_kind_or_with_a_byte_missing_is_none() {
    let good = PublicKey::of(&keys().verify_keys());
    assert!(good.read().is_ok());
    for suite in [0, 1, 2, 9999] {
        assert!(!Policy::strongest().accept.contains(&SuiteId(suite)), "the test names a kind that is good enough");
        assert_eq!(PublicKey { suite, key: good.key.clone() }.read().err(), Some(NoKey::Kind));
    }
    let mut short = good;
    short.key.0.pop();
    assert_eq!(short.read().err(), Some(NoKey::Length));
}

#[test]
fn a_list_has_an_owner_and_no_key_twice_and_an_end() {
    let (anna, clara) = (keys(), keys());
    assert_eq!(Keys::try_from(Vec::new()), Err(NoKeys::NoOwner));
    assert_eq!(Keys::try_from(vec![entry("Clara", Role::Admin, &clara)]), Err(NoKeys::NoOwner));
    let both = vec![entry("Anna", Role::Owner, &anna), entry("Clara", Role::Admin, &clara)];
    let list = Keys::try_from(both.clone()).unwrap();
    assert_eq!(list.entry(&PublicKey::of(&clara.verify_keys())), Some(&both[1]));
    assert_eq!(list.entry(&PublicKey::of(&keys().verify_keys())), None);
    // the same key with two roles
    let twice = vec![entry("Anna", Role::Owner, &anna), entry("Anna, too", Role::Admin, &anna)];
    assert_eq!(Keys::try_from(twice.clone()), Err(NoKeys::Twice));
    assert_eq!(Keys::try_from(vec![twice[0].clone(); KEYS_MOST + 1]), Err(NoKeys::TooMany));
    let mut weak = both;
    weak[1].key.suite = 1;
    assert_eq!(Keys::try_from(weak), Err(NoKeys::Key(NoKey::Kind)));

    // a file and an answer go through the same rules
    let text = serde_json::to_string(&list).unwrap();
    assert_eq!(serde_json::from_str::<Keys>(&text).unwrap(), list);
    assert!(serde_json::from_str::<Keys>(&serde_json::to_string(&twice).unwrap()).is_err());
    assert!(serde_json::from_str::<Keys>(&text.replace("owner", "admin")).is_err());
}

#[test]
fn the_digest_is_another_one_after_any_change() {
    let (anna, clara) = (keys(), keys());
    let list = |lines: [Entry; 2]| Keys::try_from(lines.to_vec()).unwrap().digest();
    let is = list([entry("Anna", Role::Owner, &anna), entry("Clara", Role::Admin, &clara)]);
    assert_eq!(is, list([entry("Anna", Role::Owner, &anna), entry("Clara", Role::Admin, &clara)]));
    for other in [
        list([entry("Anna", Role::Owner, &anna), entry("Clara", Role::Owner, &clara)]),
        list([entry("Anna", Role::Owner, &anna), entry("Clarb", Role::Admin, &clara)]),
        list([entry("Anna", Role::Owner, &anna), entry("Clara", Role::Admin, &keys())]),
        Keys::try_from(vec![entry("Anna", Role::Owner, &anna)]).unwrap().digest(),
    ] {
        assert_ne!(is, other);
    }
}

#[test]
fn a_proof_is_good_for_one_key_one_machine_and_one_role() {
    let (new, other) = (keys(), keys());
    let (key, there) = (PublicKey::of(&new.verify_keys()), ServerId([2; 32]));
    let proof = prove(HERE, Role::Admin, &new, &mut OsRng).unwrap();
    assert_eq!(check_proof(HERE, Role::Admin, &key, &proof), Ok(()));
    assert_eq!(check_proof(there, Role::Admin, &key, &proof), Err(NoProof));
    assert_eq!(check_proof(HERE, Role::Owner, &key, &proof), Err(NoProof));
    assert_eq!(check_proof(HERE, Role::Admin, &PublicKey::of(&other.verify_keys()), &proof), Err(NoProof));
    assert_eq!(check_proof(HERE, Role::Admin, &key, &HexBytes(proof.0[..proof.0.len() - 1].to_vec())), Err(NoProof));
    assert_eq!(check_proof(HERE, Role::Admin, &key, &HexBytes(Vec::new())), Err(NoProof));
}

#[test]
fn a_new_key_brings_a_proof_and_one_that_was_there_does_not() {
    let (anna, clara) = (keys(), keys());
    let was = Keys::first("Anna".into(), PublicKey::of(&anna.verify_keys())).unwrap();
    let owner = || line("Anna", Role::Owner, &anna, Proof::WasThere);
    let signed = |role| Proof::Signed(prove(HERE, role, &clara, &mut OsRng).unwrap());

    assert_eq!(was.changed(HERE, &[owner(), line("Clara", Role::Admin, &clara, Proof::WasThere)]), Err(No::NoProof));
    // she asked to be an admin, and the list says that she is an owner
    assert_eq!(was.changed(HERE, &[owner(), line("Clara", Role::Owner, &clara, signed(Role::Admin))]), Err(No::NoProof));
    let two = was.changed(HERE, &[owner(), line("Clara", Role::Admin, &clara, signed(Role::Admin))]).unwrap();
    assert_eq!(two.entries().len(), 2);

    // from now on her line can change without her: an owner takes a role away from somebody who does not answer
    let up = two.changed(HERE, &[owner(), line("Clara", Role::Owner, &clara, Proof::WasThere)]).unwrap();
    assert_eq!(up.entries()[1].role, Role::Owner);
    assert_eq!(up.changed(HERE, &[line("Clara", Role::Owner, &clara, Proof::WasThere)]).unwrap().entries().len(), 1);
    assert_eq!(two.changed(HERE, &[line("Clara", Role::Admin, &clara, Proof::WasThere)]), Err(No::Keys(NoKeys::NoOwner)));
}
