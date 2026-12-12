//! The owner's own root: an offline root bundle split 2 of 3, every officer holds a suite 4 bundle,
//! every share is sealed at suite 4, and any two officers rebuild the escrow secret that opens the
//! wrap of the root bundle. One officer alone gets nothing.

use crate::custody::owner_root_custody;
use crate::error::EscrowError;
use crate::shares::{join_and_check, open_share, seal_share, split_seed, OfficerSecrets, SealedShare, SeedShare};
use crate::testkit::{escrow_of, TestRng};
use crate::wrap::{open_wrap, wrap_member_key};
use azul_crypto::registry::SUITE_ROOT_1024;
use azul_crypto::{seal, CryptoError, Policy};

const ROOT_BUNDLE: &[u8] = b"the offline root bundle of the owner (a throw-away test value)";
const ROOT_ID: &[u8] = b"owner-root-backup";

#[test]
fn two_of_three_officers_with_suite_4_bundles_open_the_wrap_and_one_does_not() {
    let policy = Policy::strongest();
    let custody = owner_root_custody();
    let (seed, escrow, _) = escrow_of(9);
    let mut rng = TestRng::new(40);
    let officers: Vec<_> = (0..3).map(|_| OfficerSecrets::generate(&[SUITE_ROOT_1024], SUITE_ROOT_1024, &mut rng).unwrap()).collect();

    let shares = split_seed(&seed, &custody, &mut rng).unwrap();
    assert_eq!((custody.k(), custody.n(), shares.len()), (2, 3, 3));
    let wrap = wrap_member_key(&policy, ROOT_ID, ROOT_BUNDLE, &escrow, &mut rng).unwrap();
    assert_eq!(seal::peek(&wrap).unwrap().suite, SUITE_ROOT_1024);

    let sealed: Vec<SealedShare> = shares
        .iter()
        .zip(&officers)
        .map(|(share, (bundle, _))| seal_share(&policy, share, &escrow.id(), 0, bundle, &custody, &mut rng).unwrap())
        .collect();
    for item in &sealed {
        assert_eq!(seal::peek(&item.envelope).unwrap().suite, SUITE_ROOT_1024, "every share seal is suite 4");
    }

    // Each officer opens the share on the officer's own device.
    let opened: Vec<SeedShare> = sealed.iter().zip(&officers).map(|(item, (_, secrets))| open_share(&policy, item, &secrets.kem).unwrap()).collect();
    for (a, b) in [(0, 1), (0, 2), (1, 2), (2, 0)] {
        let (joined, secret) = join_and_check(&[opened[a].duplicate(), opened[b].duplicate()], &escrow).unwrap();
        assert_eq!(joined, seed, "officers {a} and {b}");
        let plain = open_wrap(&policy, &secret, &escrow.id(), ROOT_ID, &wrap).unwrap();
        assert_eq!(plain.as_slice(), ROOT_BUNDLE, "officers {a} and {b}");
    }
    for (index, single) in opened.iter().enumerate() {
        assert_eq!(join_and_check(&[single.duplicate()], &escrow).err(), Some(EscrowError::SeedMismatch), "officer {index} alone");
    }
}

#[test]
fn an_officers_share_opens_only_for_that_officer() {
    let policy = Policy::strongest();
    let custody = owner_root_custody();
    let (seed, escrow, _) = escrow_of(9);
    let mut rng = TestRng::new(41);
    let a = OfficerSecrets::generate(&[SUITE_ROOT_1024], SUITE_ROOT_1024, &mut rng).unwrap();
    let b = OfficerSecrets::generate(&[SUITE_ROOT_1024], SUITE_ROOT_1024, &mut rng).unwrap();
    let shares = split_seed(&seed, &custody, &mut rng).unwrap();
    let sealed = seal_share(&policy, &shares[0], &escrow.id(), 0, &a.0, &custody, &mut rng).unwrap();
    assert!(open_share(&policy, &sealed, &a.1.kem).is_ok());
    assert_eq!(open_share(&policy, &sealed, &b.1.kem).err(), Some(EscrowError::from(CryptoError::WrongKey)));
}
