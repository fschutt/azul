//! The limits of the crate in one place: a wrong value is a named error, never a crash.

use crate::custody::{Custody, MAX_OFFICERS, SEED_BYTES, SHARE_BYTES};
use crate::error::EscrowError;
use crate::key::{EscrowKey, ESCROW_SUITE};
use crate::shares::{seal_share, split_seed, OfficerSecrets, SeedShare};
use crate::testkit::{escrow_of, TestRng};
use crate::wrap::{open_wrap, wrap_context, wrap_member_key};
use azul_crypto::kem::kem_public_len;
use azul_crypto::limits::Limits;
use azul_crypto::registry::SUITE_STRONG_1024;
use azul_crypto::seal::sealed_len;
use azul_crypto::{CryptoError, Policy};

const MEMBER: &[u8] = b"member-1";
const MEMBER_KEY: &[u8] = b"a member key of 43 bytes: 0123456789abcdefgh";

fn policy_with(limits: Limits) -> Policy {
    Policy { limits, ..Policy::strongest() }
}

#[test]
fn n_is_at_most_255_and_k_is_at_least_2_and_at_most_n() {
    assert_eq!(MAX_OFFICERS, 255);
    assert!(Custody::member(2, 255).is_ok());
    assert!(Custody::member(255, 255).is_ok());
    assert_eq!(Custody::member(2, 256).err(), Some(EscrowError::Custody { field: "n", value: 256, min: 2, max: 255 }));
    assert_eq!(Custody::member(1, 5).err(), Some(EscrowError::Custody { field: "k", value: 1, min: 2, max: 5 }));
    assert_eq!(Custody::member(6, 5).err(), Some(EscrowError::Custody { field: "k", value: 6, min: 2, max: 5 }));
}

#[test]
fn a_share_is_exactly_65_bytes_for_a_64_byte_seed() {
    assert_eq!((SEED_BYTES, SHARE_BYTES), (64, 65));
    for len in (0..=130).filter(|len| *len != SHARE_BYTES) {
        assert_eq!(SeedShare::from_bytes(&vec![9u8; len]).err(), Some(EscrowError::Malformed("escrow-share-length")), "{len} bytes");
    }
    assert!(SeedShare::from_bytes(&[9u8; SHARE_BYTES]).is_ok());
}

#[test]
fn the_sizes_of_the_blobs_come_from_the_suite_table() {
    let (seed, escrow, _) = escrow_of(5);
    assert_eq!(escrow.public().bytes.len(), kem_public_len(ESCROW_SUITE).unwrap());
    assert_eq!(escrow.to_record().len(), 24 + kem_public_len(ESCROW_SUITE).unwrap());
    let policy = Policy::strongest();
    let wrap = wrap_member_key(&policy, MEMBER, MEMBER_KEY, &escrow, &mut TestRng::new(1)).unwrap();
    assert_eq!(wrap.len(), sealed_len(ESCROW_SUITE, MEMBER_KEY.len()).unwrap());
    let custody = Custody::member(2, 3).unwrap();
    let shares = split_seed(&seed, &custody, &mut TestRng::new(2)).unwrap();
    let (bundle, _) = OfficerSecrets::generate(&[SUITE_STRONG_1024], SUITE_STRONG_1024, &mut TestRng::new(3)).unwrap();
    let sealed = seal_share(&policy, &shares[0], &escrow.id(), 0, &bundle, &custody, &mut TestRng::new(4)).unwrap();
    assert_eq!(sealed.envelope.len(), sealed_len(SUITE_STRONG_1024, SHARE_BYTES).unwrap());
}

#[test]
fn an_unknown_suite_is_named_wherever_a_suite_is_read() {
    let unknown = EscrowError::from(CryptoError::UnknownSuite(999));
    assert_eq!(Custody::new(2, 3, azul_crypto::SuiteId(999), SUITE_STRONG_1024).err(), Some(unknown.clone()));
    let public = azul_crypto::kem::KemPublic { suite: azul_crypto::SuiteId(999), bytes: Vec::new() };
    assert_eq!(EscrowKey::from_public(public).err(), Some(unknown));
}

#[test]
fn the_bundle_cap_of_azul_crypto_applies_to_the_escrow_key() {
    let (_, escrow, _) = escrow_of(5);
    let policy = policy_with(Limits { max_key_bundle: 1000, ..Limits::default() });
    let len = escrow.public().bytes.len();
    assert_eq!(
        wrap_member_key(&policy, MEMBER, MEMBER_KEY, &escrow, &mut TestRng::new(1)).err(),
        Some(EscrowError::from(CryptoError::TooLarge { what: "key-bundle", len, max: 1000 }))
    );
}

#[test]
fn the_context_plaintext_and_envelope_caps_apply_to_wraps() {
    let (_, escrow, secret) = escrow_of(5);
    let ctx_len = wrap_context(MEMBER, &escrow.id()).len();
    let small_context = policy_with(Limits { max_context: 10, ..Limits::default() });
    assert_eq!(
        wrap_member_key(&small_context, MEMBER, MEMBER_KEY, &escrow, &mut TestRng::new(1)).err(),
        Some(EscrowError::from(CryptoError::TooLarge { what: "context", len: ctx_len, max: 10 }))
    );
    let small_plaintext = policy_with(Limits { max_plaintext: 10, ..Limits::default() });
    assert_eq!(
        wrap_member_key(&small_plaintext, MEMBER, MEMBER_KEY, &escrow, &mut TestRng::new(1)).err(),
        Some(EscrowError::from(CryptoError::TooLarge { what: "plaintext", len: MEMBER_KEY.len(), max: 10 }))
    );
    let wrap = wrap_member_key(&Policy::strongest(), MEMBER, MEMBER_KEY, &escrow, &mut TestRng::new(1)).unwrap();
    let small_envelope = policy_with(Limits { max_envelope: 1000, ..Limits::default() });
    assert_eq!(
        open_wrap(&small_envelope, &secret, &escrow.id(), MEMBER, &wrap).err(),
        Some(EscrowError::from(CryptoError::TooLarge { what: "envelope", len: wrap.len(), max: 1000 }))
    );
}
