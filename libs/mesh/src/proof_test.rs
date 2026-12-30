use azul_crypto::rng::OsRng;

use super::*;
use crate::help::{id, keys, KIND};

static HERE: [u8; EXPORTER_BYTES] = [7; EXPORTER_BYTES];

#[test]
fn a_proof_holds_for_one_connection_one_part_and_one_receiver() {
    let (public, secret) = keys();
    let proof = make(&secret, Part::Caller, KIND, "main", &id(2), &HERE, &mut OsRng).unwrap();
    assert_eq!(proof.len() + 60, most_bytes(), "the name of the network has 4 of 64 bytes");
    let claim = Claim::read(&proof).unwrap();
    assert_eq!((claim.id, claim.network.as_str()), (Id::of(&public), "main"));
    assert_eq!(claim.check(Part::Caller, KIND, &id(2), &HERE), Ok(()));

    assert_eq!(claim.check(Part::Answerer, KIND, &id(2), &HERE), Err(NoProof::NotSigned), "sent back to its maker");
    assert_eq!(claim.check(Part::Caller, KIND, &id(3), &HERE), Err(NoProof::NotSigned), "shown to a third server");
    let mut elsewhere = HERE;
    elsewhere[63] ^= 1;
    assert_eq!(claim.check(Part::Caller, KIND, &id(2), &elsewhere), Err(NoProof::NotSigned), "passed on to another connection");
    let other = Claim { network: "mail".to_string(), ..claim };
    assert_eq!(other.check(Part::Caller, KIND, &id(2), &HERE), Err(NoProof::NotSigned), "for another network");
}

/// The keys, the name of the network, the receiver and the connection are the same: only the kind is another.
#[test]
fn a_proof_for_one_kind_of_network_is_none_for_another_kind() {
    let secret = keys().1;
    for made in NetworkKind::ALL {
        let proof = make(&secret, Part::Caller, made, "main", &id(2), &HERE, &mut OsRng).unwrap();
        let claim = Claim::read(&proof).unwrap();
        assert_eq!(claim.kind, made);
        for asked in NetworkKind::ALL {
            let judged = claim.check(Part::Caller, asked, &id(2), &HERE);
            if asked == made {
                assert_eq!(judged, Ok(()));
                continue;
            }
            assert_eq!(judged, Err(NoProof::OtherKind(made)), "{made} for {asked}");
            // Whoever writes the other kind into the proof has no signature for it.
            let mut changed = proof.clone();
            changed[1] = byte_of(asked);
            assert_eq!(Claim::read(&changed).unwrap().check(Part::Caller, asked, &id(2), &HERE), Err(NoProof::NotSigned), "{made} written as {asked}");
        }
    }
    let mut unknown = make(&secret, Part::Caller, KIND, "main", &id(2), &HERE, &mut OsRng).unwrap();
    unknown[1] = 9;
    assert_eq!(Claim::read(&unknown).err(), Some(NoProof::Malformed));
}

#[test]
fn nobody_speaks_with_the_keys_of_another() {
    let (victim, thief) = (keys(), keys());
    let own = make(&thief.1, Part::Caller, KIND, "main", &id(2), &HERE, &mut OsRng).unwrap();
    let theirs = make(&victim.1, Part::Caller, KIND, "main", &id(2), &[8; EXPORTER_BYTES], &mut OsRng).unwrap();
    let keys_end = 7 + sig_public_len(SUITE).unwrap();
    let mixed = [&theirs[..keys_end], &own[keys_end..]].concat();
    let claim = Claim::read(&mixed).unwrap();
    assert_eq!(claim.id, Id::of(&victim.0));
    assert_eq!(claim.check(Part::Caller, KIND, &id(2), &HERE), Err(NoProof::NotSigned));
}

#[test]
fn a_proof_that_was_changed_or_cut_is_none() {
    let secret = keys().1;
    let proof = make(&secret, Part::Caller, KIND, "main", &id(2), &HERE, &mut OsRng).unwrap();
    let holds = |proof: &[u8]| Claim::read(proof).is_ok_and(|claim| claim.check(Part::Caller, KIND, &id(2), &HERE).is_ok());
    assert!(holds(&proof));
    for at in (0..9).chain((9..proof.len()).step_by(41)).chain([proof.len() - 1]) {
        let mut changed = proof.clone();
        changed[at] ^= 1;
        assert!(!holds(&changed), "byte {at} was changed");
    }
    for length in (0..proof.len()).step_by(37).chain([proof.len() - 1]) {
        assert_eq!(Claim::read(&proof[..length]).err(), Some(NoProof::Malformed), "cut at {length}");
    }
    assert!(Claim::read(&[&proof[..], &[0]].concat()).is_err());
}

#[test]
fn a_client_takes_the_server_that_it_wanted_on_its_own_connection_only() {
    let (wanted, other) = (keys(), keys());
    let id_of = |keys: &(VerifyKeys, SigningKeys)| Id::of(&keys.0);
    let read = |proof: Vec<u8>| Claim::read(&proof).unwrap();

    let claim = read(make_for_client(&wanted.1, &HERE, &mut OsRng).unwrap());
    assert_eq!(claim.check_for_client(&id_of(&wanted), &HERE), Ok(()));
    let mut elsewhere = HERE;
    elsewhere[0] ^= 1;
    assert_eq!(claim.check_for_client(&id_of(&wanted), &elsewhere), Err(NotWanted::NoProof(NoProof::NotSigned)), "passed on by somebody in the middle");
    assert_eq!(read(make_for_client(&other.1, &HERE, &mut OsRng).unwrap()).check_for_client(&id_of(&wanted), &HERE), Err(NotWanted::OtherServer));

    let lie = Claim { id: id_of(&wanted), ..read(make_for_client(&other.1, &HERE, &mut OsRng).unwrap()) };
    assert_eq!(lie.check_for_client(&id_of(&wanted), &HERE), Err(NotWanted::NoProof(NoProof::NotSigned)), "another server with the wanted name");
}

#[test]
fn a_proof_for_a_client_opens_no_link_and_the_proof_of_a_link_is_none_for_a_client() {
    let (public, secret) = keys();
    let own = Id::of(&public);
    let for_client = Claim::read(&make_for_client(&secret, &HERE, &mut OsRng).unwrap()).unwrap();
    for part in [Part::Caller, Part::Answerer] {
        assert_eq!(for_client.check(part, NetworkKind::Storage, &own, &HERE), Err(NoProof::NotSigned));
        // The same kind, the same network and the same ids as in a proof for a client: only the part is another.
        let of_a_link = Claim::read(&make(&secret, part, NetworkKind::Storage, CLIENT_NETWORK, &own, &HERE, &mut OsRng).unwrap()).unwrap();
        assert_eq!(of_a_link.check_for_client(&own, &HERE), Err(NotWanted::NoProof(NoProof::NotSigned)));
    }
    let of_a_network = Claim::read(&make(&secret, Part::ForClient, NetworkKind::Storage, "main", &own, &HERE, &mut OsRng).unwrap()).unwrap();
    assert_eq!(of_a_network.check_for_client(&own, &HERE), Err(NotWanted::NoProof(NoProof::NotSigned)));
    // A server of a CI network has no files for a client.
    let of_the_ci = Claim::read(&make(&secret, Part::ForClient, NetworkKind::Ci, CLIENT_NETWORK, &own, &HERE, &mut OsRng).unwrap()).unwrap();
    assert_eq!(of_the_ci.check_for_client(&own, &HERE), Err(NotWanted::NoProof(NoProof::OtherKind(NetworkKind::Ci))));
}
