//! The key pair of a 32-byte seed, and the sizes the suite table gives for a key.

use super::*;
use crate::policy::Policy;
use crate::registry::{SUITE_CLASSIC, SUITE_DROP, SUITE_HYBRID_768, SUITE_ROOT_1024, SUITE_STRONG_1024};
use crate::seal::{open, seal_to};

/// A seed of 32 bytes counting up from `from` (a test seed, thrown away).
fn seed(from: u8) -> [u8; 32] {
    let mut out = [0u8; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = from.wrapping_add(i as u8);
    }
    out
}

/// The key id of the suite 3 pair of `seed(1)`: frozen, so a change of the seed stream (the
/// context, the block order, the KDF) shows up as a failure here.
const FROZEN_STRONG_KEY_ID: &str = "780dc4c5576724339c63699421fb8210";

#[test]
fn a_seed_names_one_key_pair_and_another_seed_another() {
    let (public, secret) = kem_keygen_from_seed(SUITE_STRONG_1024, &seed(1)).unwrap();
    let (again_public, again_secret) = kem_keygen_from_seed(SUITE_STRONG_1024, &seed(1)).unwrap();
    assert_eq!(public, again_public);
    assert_eq!(secret.to_bytes().as_slice(), again_secret.to_bytes().as_slice());
    let (other_public, other_secret) = kem_keygen_from_seed(SUITE_STRONG_1024, &seed(2)).unwrap();
    assert_ne!(public, other_public);
    assert_ne!(secret.to_bytes().as_slice(), other_secret.to_bytes().as_slice());
    assert_eq!(secret.public().unwrap(), public, "the secret rebuilds the public");
}

#[test]
fn the_key_pair_of_a_seed_is_frozen() {
    let (public, _) = kem_keygen_from_seed(SUITE_STRONG_1024, &seed(1)).unwrap();
    assert_eq!(public.key_id().to_hex(), FROZEN_STRONG_KEY_ID);
}

#[test]
fn the_pair_of_a_seed_seals_and_opens_under_the_strongest_policy() {
    let (public, secret) = kem_keygen_from_seed(SUITE_STRONG_1024, &seed(1)).unwrap();
    let policy = Policy::strongest();
    let sealed = seal_to(&policy, &public, b"ctx", b"a drive key", &mut crate::rng::testing::SeqRng::counting(3, 4096)).unwrap();
    assert_eq!(open(&policy, &secret, b"ctx", &sealed).unwrap().as_slice(), b"a drive key");
}

#[test]
fn the_seed_is_no_part_of_the_secret_and_the_two_halves_are_not_the_same_bytes() {
    let (_, secret) = kem_keygen_from_seed(SUITE_STRONG_1024, &seed(1)).unwrap();
    let bytes = secret.to_bytes();
    let needle = seed(1);
    assert!(!bytes.windows(32).any(|w| w == needle), "the seed is not stored in the secret");
    let (p384, ml_kem) = bytes.split_at(48);
    assert_ne!(p384, &ml_kem[..48], "each component draws its own block of the stream");
}

#[test]
fn an_unknown_suite_is_an_error_not_a_default() {
    assert_eq!(kem_keygen_from_seed(SuiteId(999), &seed(1)).err(), Some(CryptoError::UnknownSuite(999)));
}

#[test]
fn the_suite_table_gives_the_sizes_of_a_key_and_a_pair_has_exactly_those() {
    assert_eq!(kem_public_len(SUITE_STRONG_1024).unwrap(), 97 + 1568);
    assert_eq!(kem_secret_len(SUITE_STRONG_1024).unwrap(), 48 + 64);
    for suite in [SUITE_CLASSIC, SUITE_HYBRID_768, SUITE_STRONG_1024, SUITE_DROP, SUITE_ROOT_1024] {
        let (public, secret) = kem_keygen_from_seed(suite, &seed(5)).unwrap();
        assert_eq!(public.bytes.len(), kem_public_len(suite).unwrap(), "suite {suite}");
        assert_eq!(secret.to_bytes().len(), kem_secret_len(suite).unwrap(), "suite {suite}");
    }
}

#[test]
fn the_sizes_of_an_unknown_or_a_reserved_suite_are_errors() {
    assert_eq!(kem_public_len(SuiteId(999)).unwrap_err(), CryptoError::UnknownSuite(999));
    assert_eq!(kem_secret_len(SuiteId(999)).unwrap_err(), CryptoError::UnknownSuite(999));
    assert!(kem_secret_len(crate::registry::SUITE_COMPAT_DKIM_RSA).is_err());
}
