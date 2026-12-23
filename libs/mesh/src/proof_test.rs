use azul_crypto::rng::OsRng;

use super::*;
use crate::help::{id, keys, NOW};

static HERE: [u8; EXPORTER_BYTES] = [7; EXPORTER_BYTES];

#[test]
fn a_proof_holds_for_one_connection_one_part_and_one_receiver() {
    let (public, secret) = keys();
    let proof = make(&secret, Part::Caller, "main", &id(2), &HERE, NOW, &mut OsRng).unwrap();
    assert_eq!(proof.len() + 60, most_bytes(), "the name of the network has 4 of 64 bytes");
    let claim = Claim::read(&proof).unwrap();
    assert_eq!((claim.id, claim.network.as_str()), (Id::of(&public), "main"));
    assert_eq!(claim.check(Part::Caller, &id(2), &HERE, NOW), Ok(()));

    assert_eq!(claim.check(Part::Answerer, &id(2), &HERE, NOW), Err(NoProof::NotSigned), "sent back to its maker");
    assert_eq!(claim.check(Part::Caller, &id(3), &HERE, NOW), Err(NoProof::NotSigned), "shown to a third server");
    let mut elsewhere = HERE;
    elsewhere[63] ^= 1;
    assert_eq!(claim.check(Part::Caller, &id(2), &elsewhere, NOW), Err(NoProof::NotSigned), "passed on to another connection");
    let other = Claim { network: "mail".to_string(), ..claim };
    assert_eq!(other.check(Part::Caller, &id(2), &HERE, NOW), Err(NoProof::NotSigned), "for another network");
}

#[test]
fn nobody_speaks_with_the_keys_of_another() {
    let (victim, thief) = (keys(), keys());
    let own = make(&thief.1, Part::Caller, "main", &id(2), &HERE, NOW, &mut OsRng).unwrap();
    let theirs = make(&victim.1, Part::Caller, "main", &id(2), &[8; EXPORTER_BYTES], NOW, &mut OsRng).unwrap();
    let keys_end = 6 + sig_public_len(SUITE).unwrap();
    let mixed = [&theirs[..keys_end], &own[keys_end..]].concat();
    let claim = Claim::read(&mixed).unwrap();
    assert_eq!(claim.id, Id::of(&victim.0));
    assert_eq!(claim.check(Part::Caller, &id(2), &HERE, NOW), Err(NoProof::NotSigned));
}

#[test]
fn a_proof_that_was_changed_or_cut_is_none() {
    let secret = keys().1;
    let proof = make(&secret, Part::Caller, "main", &id(2), &HERE, NOW, &mut OsRng).unwrap();
    let holds = |proof: &[u8]| Claim::read(proof).is_ok_and(|claim| claim.check(Part::Caller, &id(2), &HERE, NOW).is_ok());
    assert!(holds(&proof));
    for at in (0..8).chain((8..proof.len()).step_by(41)).chain([proof.len() - 1]) {
        let mut changed = proof.clone();
        changed[at] ^= 1;
        assert!(!holds(&changed), "byte {at} was changed");
    }
    for length in (0..proof.len()).step_by(37).chain([proof.len() - 1]) {
        assert_eq!(Claim::read(&proof[..length]).err(), Some(NoProof::Malformed), "cut at {length}");
    }
    assert!(Claim::read(&[&proof[..], &[0]].concat()).is_err());
}
