//! Shares: the split and the join (every k-subset joins, every smaller subset fails), the wire form,
//! the share seals at the strongest suite of the officer's bundle, and what a seal is bound to.

use super::*;
use crate::testkit::{escrow_of, BrokenRng, TestRng};
use azul_crypto::registry::{SUITE_CLASSIC, SUITE_HYBRID_768, SUITE_ROOT_1024, SUITE_STRONG_1024};

fn custody(k: usize, n: usize) -> Custody {
    Custody::member(k, n).unwrap()
}

fn officer(kem_suites: &[SuiteId], seed: u64) -> (OfficerBundle, OfficerSecrets) {
    OfficerSecrets::generate(kem_suites, SUITE_STRONG_1024, &mut TestRng::new(seed)).unwrap()
}

#[test]
fn every_k_subset_of_n_joins_and_every_smaller_subset_fails() {
    let (seed, escrow, _) = escrow_of(7);
    let shares = split_seed(&seed, &custody(3, 5), &mut TestRng::new(1)).unwrap();
    assert_eq!(shares.len(), 5);
    assert_eq!(shares.iter().map(SeedShare::index).collect::<Vec<u8>>(), [1, 2, 3, 4, 5]);
    for mask in 1u32..32 {
        let picked: Vec<SeedShare> = (0..5).filter(|i| ((mask >> i) & 1) == 1).map(|i| shares[i].duplicate()).collect();
        let result = join_and_check(&picked, &escrow);
        if picked.len() >= 3 {
            let (joined, secret) = result.unwrap();
            assert_eq!(joined, seed, "subset {mask:05b}");
            assert_eq!(secret.public().unwrap(), *escrow.public(), "subset {mask:05b}");
        } else {
            assert_eq!(result.err(), Some(EscrowError::SeedMismatch), "subset {mask:05b}");
        }
    }
}

#[test]
fn a_smaller_subset_joins_to_another_seed_without_an_error() {
    let (seed, _, _) = escrow_of(7);
    let shares = split_seed(&seed, &custody(3, 5), &mut TestRng::new(1)).unwrap();
    let two = join_seed(&shares[..2]).unwrap();
    assert_ne!(two, seed);
}

#[test]
fn shares_of_two_different_keys_do_not_join_to_either() {
    let (seed_a, escrow_a, _) = escrow_of(1);
    let (seed_b, escrow_b, _) = escrow_of(2);
    let a = split_seed(&seed_a, &custody(2, 3), &mut TestRng::new(1)).unwrap();
    let b = split_seed(&seed_b, &custody(2, 3), &mut TestRng::new(2)).unwrap();
    let mixed = [a[0].duplicate(), b[1].duplicate()];
    assert_eq!(join_and_check(&mixed, &escrow_a).err(), Some(EscrowError::SeedMismatch));
    assert_eq!(join_and_check(&mixed, &escrow_b).err(), Some(EscrowError::SeedMismatch));
}

#[test]
fn a_share_is_65_bytes_and_has_a_wire_form() {
    let (seed, _, _) = escrow_of(7);
    let shares = split_seed(&seed, &custody(2, 3), &mut TestRng::new(1)).unwrap();
    assert_eq!(SHARE_BYTES, 65);
    for share in &shares {
        let bytes = share.to_bytes();
        assert_eq!(bytes.len(), SHARE_BYTES);
        assert_eq!(bytes[0], share.index());
        assert_eq!(SeedShare::from_bytes(&bytes).unwrap(), *share);
    }
    assert_eq!(format!("{:?}", shares[0]), "SeedShare(index 1, ..)");
}

#[test]
fn a_share_of_any_other_length_or_index_zero_is_malformed() {
    for len in [0usize, 1, 2, 64, 66, 129, 4096] {
        let bytes = vec![5u8; len];
        assert_eq!(SeedShare::from_bytes(&bytes).err(), Some(EscrowError::Malformed("escrow-share-length")), "length {len}");
    }
    let mut zero_index = vec![5u8; SHARE_BYTES];
    zero_index[0] = 0;
    assert_eq!(SeedShare::from_bytes(&zero_index).err(), Some(EscrowError::Malformed("escrow-share-index")));
}

#[test]
fn a_share_is_wiped_on_demand() {
    let (seed, _, _) = escrow_of(7);
    let mut share = split_seed(&seed, &custody(2, 3), &mut TestRng::new(1)).unwrap().remove(0);
    assert!(share.y.iter().any(|byte| *byte != 0));
    assert!(share.wipe(), "every byte is zero after the wipe");
    assert!(share.y.iter().all(|byte| *byte == 0));
    assert_eq!(share.index(), 1, "the index is not a secret and stays");
}

#[test]
fn a_custody_of_255_officers_gives_255_shares_that_join_in_pairs() {
    let (seed, _, _) = escrow_of(7);
    let shares = split_seed(&seed, &custody(2, 255), &mut TestRng::new(1)).unwrap();
    assert_eq!(shares.len(), 255);
    assert_eq!(shares.iter().map(SeedShare::index).max(), Some(255));
    assert!(shares.iter().all(|share| share.to_bytes().len() == SHARE_BYTES));
    for (a, b) in [(0, 1), (0, 254), (100, 200), (253, 254)] {
        let joined = join_seed(&[shares[a].duplicate(), shares[b].duplicate()]).unwrap();
        assert_eq!(joined, seed, "shares {a} and {b}");
    }
}

#[test]
fn a_failing_random_source_makes_no_share() {
    let (seed, _, _) = escrow_of(7);
    assert_eq!(split_seed(&seed, &custody(2, 3), &mut BrokenRng).err(), Some(EscrowError::from(CryptoError::Rng)));
}

#[test]
fn an_empty_join_and_a_repeated_index_are_refused() {
    let (seed, _, _) = escrow_of(7);
    let shares = split_seed(&seed, &custody(2, 3), &mut TestRng::new(1)).unwrap();
    assert_eq!(join_seed(&[]).err(), Some(EscrowError::from(CryptoError::Malformed("shamir-no-share"))));
    assert_eq!(join_seed(&[shares[0].duplicate(), shares[0].duplicate()]).err(), Some(EscrowError::from(CryptoError::Malformed("shamir-share-repeated"))));
}

#[test]
fn a_share_is_sealed_at_the_strongest_suite_the_bundle_has() {
    let policy = Policy::strongest();
    let (seed, escrow, _) = escrow_of(7);
    let shares = split_seed(&seed, &custody(2, 3), &mut TestRng::new(1)).unwrap();
    let mut rng = TestRng::new(5);
    for order in [[SUITE_STRONG_1024, SUITE_ROOT_1024], [SUITE_ROOT_1024, SUITE_STRONG_1024]] {
        let (bundle, secrets) = officer(&order, 11);
        let sealed = seal_share(&policy, &shares[0], &escrow.id(), 0, &bundle, &custody(2, 3), &mut rng).unwrap();
        let header = seal::peek(&sealed.envelope).unwrap();
        assert_eq!(header.suite, SUITE_ROOT_1024, "suite 4 beats suite 3 in either order");
        assert_eq!(sealed.envelope.len(), seal::sealed_len(SUITE_ROOT_1024, SHARE_BYTES).unwrap());
        assert_eq!(sealed.index, 1);
        assert_eq!(sealed.generation, 0);
        assert_eq!(sealed.escrow_key_id, escrow.id());
        assert_eq!(open_share(&policy, &sealed, &secrets.kem).unwrap(), shares[0]);
    }
    let (suite3, secrets3) = officer(&[SUITE_STRONG_1024], 12);
    let sealed = seal_share(&policy, &shares[1], &escrow.id(), 0, &suite3, &custody(2, 3), &mut rng).unwrap();
    assert_eq!(seal::peek(&sealed.envelope).unwrap().suite, SUITE_STRONG_1024);
    assert_eq!(sealed.envelope.len(), seal::sealed_len(SUITE_STRONG_1024, SHARE_BYTES).unwrap());
    assert_eq!(open_share(&policy, &sealed, &secrets3.kem).unwrap(), shares[1]);
}

#[test]
fn a_bundle_weaker_than_suite_3_is_refused_for_a_new_share() {
    let policy = Policy::strongest();
    let (seed, escrow, _) = escrow_of(7);
    let shares = split_seed(&seed, &custody(2, 3), &mut TestRng::new(1)).unwrap();
    for weak in [SUITE_CLASSIC, SUITE_HYBRID_768] {
        let (bundle, _) = officer(&[weak], 13);
        assert_eq!(
            seal_share(&policy, &shares[0], &escrow.id(), 0, &bundle, &custody(2, 3), &mut TestRng::new(1)).err(),
            Some(EscrowError::SuiteTooWeak { suite: weak.0, needed: 3 }),
            "bundle of suite {weak}"
        );
    }
    // A weak key beside a strong one is no problem: the strongest is taken.
    let (mixed, _) = officer(&[SUITE_CLASSIC, SUITE_STRONG_1024], 14);
    assert!(seal_share(&policy, &shares[0], &escrow.id(), 0, &mixed, &custody(2, 3), &mut TestRng::new(1)).is_ok());
}

#[test]
fn the_owners_root_takes_suite_4_bundles_only() {
    let policy = Policy::strongest();
    let (seed, escrow, _) = escrow_of(7);
    let root = crate::custody::owner_root_custody();
    let shares = split_seed(&seed, &root, &mut TestRng::new(1)).unwrap();
    let (suite3, _) = officer(&[SUITE_STRONG_1024], 15);
    assert_eq!(
        seal_share(&policy, &shares[0], &escrow.id(), 0, &suite3, &root, &mut TestRng::new(1)).err(),
        Some(EscrowError::SuiteTooWeak { suite: 3, needed: 4 })
    );
}

#[test]
fn a_bundle_without_a_usable_key_or_with_an_unknown_suite_is_an_error() {
    let policy = Policy::strongest();
    let (seed, escrow, _) = escrow_of(7);
    let shares = split_seed(&seed, &custody(2, 3), &mut TestRng::new(1)).unwrap();
    let (bundle, _) = officer(&[SUITE_STRONG_1024], 16);
    let empty = OfficerBundle { kem: Vec::new(), verify: bundle.verify.clone() };
    assert_eq!(
        seal_share(&policy, &shares[0], &escrow.id(), 0, &empty, &custody(2, 3), &mut TestRng::new(1)).err(),
        Some(EscrowError::Malformed("escrow-officer-no-kem"))
    );
    let mut unknown = bundle.clone();
    unknown.kem.push(KemPublic { suite: SuiteId(999), bytes: vec![1, 2, 3] });
    assert_eq!(
        seal_share(&policy, &shares[0], &escrow.id(), 0, &unknown, &custody(2, 3), &mut TestRng::new(1)).err(),
        Some(EscrowError::from(CryptoError::UnknownSuite(999)))
    );
}

#[test]
fn a_sealed_share_opens_only_for_its_officer() {
    let policy = Policy::strongest();
    let (seed, escrow, _) = escrow_of(7);
    let shares = split_seed(&seed, &custody(2, 3), &mut TestRng::new(1)).unwrap();
    let (bundle, secrets) = officer(&[SUITE_STRONG_1024], 17);
    let (_, other) = officer(&[SUITE_STRONG_1024], 18);
    let (_, only_suite_4) = officer(&[SUITE_ROOT_1024], 19);
    let sealed = seal_share(&policy, &shares[2], &escrow.id(), 3, &bundle, &custody(2, 3), &mut TestRng::new(2)).unwrap();
    assert_eq!(open_share(&policy, &sealed, &secrets.kem).unwrap(), shares[2]);
    assert_eq!(open_share(&policy, &sealed, &other.kem).err(), Some(EscrowError::from(CryptoError::WrongKey)));
    assert_eq!(open_share(&policy, &sealed, &only_suite_4.kem).err(), Some(EscrowError::from(CryptoError::WrongKey)));
    assert_eq!(open_share(&policy, &sealed, &[]).err(), Some(EscrowError::from(CryptoError::WrongKey)));
}

#[test]
fn a_sealed_share_is_bound_to_its_key_generation_and_slot() {
    let policy = Policy::strongest();
    let (seed, escrow, _) = escrow_of(7);
    let (_, other_escrow, _) = escrow_of(8);
    let shares = split_seed(&seed, &custody(2, 3), &mut TestRng::new(1)).unwrap();
    let (bundle, secrets) = officer(&[SUITE_STRONG_1024], 17);
    let sealed = seal_share(&policy, &shares[0], &escrow.id(), 4, &bundle, &custody(2, 3), &mut TestRng::new(2)).unwrap();
    let auth_failed = Some(EscrowError::from(CryptoError::AuthFailed));
    let other_key = SealedShare { escrow_key_id: other_escrow.id(), ..sealed.clone() };
    assert_eq!(open_share(&policy, &other_key, &secrets.kem).err(), auth_failed, "another escrow key");
    let other_generation = SealedShare { generation: 5, ..sealed.clone() };
    assert_eq!(open_share(&policy, &other_generation, &secrets.kem).err(), auth_failed, "another generation");
    let other_slot = SealedShare { index: 2, ..sealed.clone() };
    assert_eq!(open_share(&policy, &other_slot, &secrets.kem).err(), auth_failed, "another slot");
}

#[test]
fn damage_to_a_sealed_share_is_refused_in_the_header_and_the_body() {
    let policy = Policy::strongest();
    let (seed, escrow, _) = escrow_of(7);
    let shares = split_seed(&seed, &custody(2, 3), &mut TestRng::new(1)).unwrap();
    let (bundle, secrets) = officer(&[SUITE_STRONG_1024], 17);
    let sealed = seal_share(&policy, &shares[0], &escrow.id(), 0, &bundle, &custody(2, 3), &mut TestRng::new(2)).unwrap();
    // Every header offset, and every third offset of the rest.
    for offset in (0..sealed.envelope.len()).filter(|offset| *offset < 24 || offset % 3 == 0) {
        let mut damaged = sealed.clone();
        damaged.envelope[offset] ^= 0x01;
        assert!(open_share(&policy, &damaged, &secrets.kem).is_err(), "offset {offset}");
    }
}

#[test]
fn the_debug_forms_never_show_a_secret() {
    let (_, secrets) = officer(&[SUITE_STRONG_1024], 20);
    assert_eq!(format!("{secrets:?}"), "OfficerSecrets(..)");
}

#[test]
fn an_officer_has_an_id_that_is_the_id_of_the_signing_bundle() {
    let (bundle, secrets) = officer(&[SUITE_STRONG_1024], 21);
    assert_eq!(bundle.id(), secrets.sign.verify_keys().bundle_id());
    let (other, _) = officer(&[SUITE_STRONG_1024], 22);
    assert_ne!(bundle.id(), other.id());
}
