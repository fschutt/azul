//! CRYPTO-13b and CRYPTO-40, the key columns: `KemPub`, `SigPub` and `KeyColumns` under a suite. The
//! sizes come from the suite; the keys are throw-away test keys made from a counting stream.

use azlin_keys::strong::StrongKeys;
use azlin_keys::Secret;
use azlin_regbase::{BoundError, KemPub, KeyColumns, SigPub};
use azul_crypto::kem::{kem_keygen, kem_public_len, KemPublic};
use azul_crypto::registry::{
    SUITE_CLASSIC, SUITE_COMPAT_DKIM_RSA, SUITE_DROP, SUITE_HYBRID_768, SUITE_ROOT_1024,
    SUITE_STRONG_1024,
};
use azul_crypto::rng::testing::SeqRng;
use azul_crypto::seal::{open, seal_to};
use azul_crypto::sig::{sig_keygen, sig_public_len, sign, verify, VerifyKeys};
use azul_crypto::{Policy, SuiteId};

fn stream(seed: u8) -> SeqRng {
    SeqRng::counting(seed, 1 << 16)
}

fn kem_bundle(suite: SuiteId, seed: u8) -> Vec<u8> {
    kem_keygen(suite, &mut stream(seed)).unwrap().0.bytes
}

fn sig_bundle(suite: SuiteId, seed: u8) -> Vec<u8> {
    sig_keygen(suite, &mut stream(seed)).unwrap().0.to_bytes()
}

#[test]
fn crypto_13b_the_columns_of_suite_3_are_1665_and_2624_bytes() {
    let kem = KemPub::new(SUITE_STRONG_1024, kem_bundle(SUITE_STRONG_1024, 1)).unwrap();
    let sig = SigPub::new(SUITE_STRONG_1024, sig_bundle(SUITE_STRONG_1024, 2)).unwrap();
    assert_eq!(kem.len(), 1665);
    assert_eq!(sig.len(), 2624);
    assert_eq!(kem.len(), kem_public_len(SUITE_STRONG_1024).unwrap());
    assert_eq!(sig.len(), sig_public_len(SUITE_STRONG_1024).unwrap());
    assert_eq!(kem.suite(), SUITE_STRONG_1024);
    assert_eq!(sig.suite(), SUITE_STRONG_1024);
    assert!(!kem.is_empty() && !sig.is_empty());
    let columns = KeyColumns::new(kem.clone(), sig.clone()).unwrap();
    assert_eq!(columns.kem_pub(), &kem);
    assert_eq!(columns.sig_pub(), &sig);
    assert_eq!(columns.suite(), SUITE_STRONG_1024);
}

#[test]
fn crypto_13b_the_size_of_a_column_is_the_size_of_its_suite() {
    // another suite, another size: the number is never a constant of this crate
    for suite in [SUITE_CLASSIC, SUITE_HYBRID_768, SUITE_STRONG_1024] {
        let kem = KemPub::new(suite, kem_bundle(suite, 3)).unwrap();
        let sig = SigPub::new(suite, sig_bundle(suite, 4)).unwrap();
        assert_eq!(kem.len(), kem_public_len(suite).unwrap(), "{suite:?}");
        assert_eq!(sig.len(), sig_public_len(suite).unwrap(), "{suite:?}");
    }
    assert_eq!(kem_public_len(SUITE_HYBRID_768).unwrap(), 32 + 1184);
    assert_eq!(sig_public_len(SUITE_HYBRID_768).unwrap(), 32 + 1952);
    // the root suite adds FrodoKEM-1344 and SLH-DSA; its keys are not made here, the size is the suite's
    assert_eq!(sig_public_len(SUITE_ROOT_1024).unwrap(), 32 + 2592 + 64);
    assert!(kem_public_len(SUITE_ROOT_1024).unwrap() > 20_000);
}

#[test]
fn crypto_13b_a_bundle_of_the_wrong_size_or_suite_is_refused_and_never_cut() {
    let kem = kem_bundle(SUITE_STRONG_1024, 1);
    let sig = sig_bundle(SUITE_STRONG_1024, 2);
    // the old pq column of 1,184 bytes is the ML-KEM-768 key and no bundle of suite 3
    assert_eq!(
        KemPub::new(SUITE_STRONG_1024, vec![1; 1184]),
        Err(BoundError::WrongSize {
            what: "KemPub",
            len: 1184,
            expected: 1665
        })
    );
    assert_eq!(
        KemPub::new(SUITE_STRONG_1024, kem[..1664].to_vec()),
        Err(BoundError::WrongSize {
            what: "KemPub",
            len: 1664,
            expected: 1665
        })
    );
    let mut long = kem.clone();
    long.push(0);
    assert_eq!(
        KemPub::new(SUITE_STRONG_1024, long),
        Err(BoundError::WrongSize {
            what: "KemPub",
            len: 1666,
            expected: 1665
        })
    );
    // the 32-byte Ed25519 key of the old column is no bundle either
    assert_eq!(
        SigPub::new(SUITE_STRONG_1024, sig[..32].to_vec()),
        Err(BoundError::WrongSize {
            what: "SigPub",
            len: 32,
            expected: 2624
        })
    );
    assert_eq!(
        SigPub::new(SUITE_STRONG_1024, Vec::new()),
        Err(BoundError::WrongSize {
            what: "SigPub",
            len: 0,
            expected: 2624
        })
    );
    // a suite that is not known, one without a KEM and one without a signature
    assert_eq!(
        KemPub::new(SuiteId(999), kem.clone()),
        Err(BoundError::BadKey { what: "KemPub" })
    );
    assert_eq!(
        KemPub::new(SUITE_COMPAT_DKIM_RSA, kem),
        Err(BoundError::BadKey { what: "KemPub" })
    );
    assert_eq!(
        SigPub::new(SUITE_DROP, sig.clone()),
        Err(BoundError::BadKey { what: "SigPub" })
    );
    assert_eq!(
        SigPub::new(SuiteId(999), sig),
        Err(BoundError::BadKey { what: "SigPub" })
    );
}

#[test]
fn crypto_13b_a_bundle_with_a_key_that_is_none_is_refused() {
    // P-384 point that is not on the curve: zeros of the right size
    let mut kem = kem_bundle(SUITE_STRONG_1024, 1);
    kem[..97].fill(0);
    assert_eq!(
        KemPub::new(SUITE_STRONG_1024, kem),
        Err(BoundError::BadKey { what: "KemPub" })
    );
    // the identity point of Ed25519 has small order: no signature can verify under it
    let mut sig = sig_bundle(SUITE_STRONG_1024, 2);
    sig[..32].fill(0);
    sig[0] = 1;
    assert_eq!(
        SigPub::new(SUITE_STRONG_1024, sig),
        Err(BoundError::BadKey { what: "SigPub" })
    );
}

#[test]
fn crypto_13b_two_columns_of_two_suites_are_no_row() {
    let kem = KemPub::new(SUITE_HYBRID_768, kem_bundle(SUITE_HYBRID_768, 1)).unwrap();
    let sig = SigPub::new(SUITE_STRONG_1024, sig_bundle(SUITE_STRONG_1024, 2)).unwrap();
    assert_eq!(
        KeyColumns::new(kem, sig),
        Err(BoundError::BadKey { what: "KeyColumns" })
    );
}

#[test]
fn crypto_13b_the_columns_and_the_strong_public_value_of_azlin_keys_convert_both_ways() {
    let keys = StrongKeys::from_seeds(
        &Secret::from_bytes([5; 32]),
        &Secret::from_bytes([6; 32]),
        Some(&Secret::from_bytes([7; 64])),
    )
    .unwrap();
    let public = keys.public().unwrap();
    let columns = KeyColumns::from_strong_public(&public).unwrap();
    assert_eq!(columns.kem_pub().len(), 1665);
    assert_eq!(columns.sig_pub().len(), 2624);
    // the value of azlin-keys: the suite (2 bytes) and both bundles, 4,291 bytes
    assert_eq!(public.to_bytes().len(), 4291);
    assert_eq!(2 + columns.kem_pub().len() + columns.sig_pub().len(), 4291);
    assert_eq!(columns.to_strong_public().unwrap(), public);
    // the columns hold what the value holds
    assert_eq!(columns.kem_pub().as_bytes(), public.kem.bytes.as_slice());
    assert_eq!(
        columns.sig_pub().as_bytes(),
        public.verify.to_bytes().as_slice()
    );
    // a row of another suite is no StrongPublic
    let kem = KemPub::new(SUITE_HYBRID_768, kem_bundle(SUITE_HYBRID_768, 1)).unwrap();
    let sig = SigPub::new(SUITE_HYBRID_768, sig_bundle(SUITE_HYBRID_768, 2)).unwrap();
    let other = KeyColumns::new(kem, sig).unwrap();
    assert_eq!(
        other.to_strong_public(),
        Err(BoundError::BadKey { what: "KeyColumns" })
    );
}

#[test]
fn crypto_13b_a_column_is_what_seal_to_and_verify_take() {
    let policy = Policy::strongest().at(1_800_000_000);
    // an envelope sealed to the column opens with the secret that made it
    let (public, secret) = kem_keygen(SUITE_STRONG_1024, &mut stream(8)).unwrap();
    let column = KemPub::new(public.suite, public.bytes.clone()).unwrap();
    let to: KemPublic = column.to_kem_public();
    let envelope = seal_to(&policy, &to, b"ctx", b"the secret", &mut stream(9)).unwrap();
    let opened = open(&policy, &secret, b"ctx", &envelope).unwrap();
    assert_eq!(opened.as_slice(), b"the secret");
    // a signature set verifies with the keys of the column
    let (verify_keys, signing) = sig_keygen(SUITE_STRONG_1024, &mut stream(10)).unwrap();
    let column = SigPub::new(SUITE_STRONG_1024, verify_keys.to_bytes()).unwrap();
    let set = sign(
        &policy,
        &signing,
        "azlin-test-v1",
        b"message",
        &mut stream(11),
    )
    .unwrap();
    let keys: VerifyKeys = column.to_verify_keys().unwrap();
    assert!(verify(&policy, &keys, "azlin-test-v1", b"message", &set).is_verified());
}

#[test]
fn crypto_13b_debug_prints_the_suite_and_the_length_only() {
    let kem = KemPub::new(SUITE_STRONG_1024, kem_bundle(SUITE_STRONG_1024, 1)).unwrap();
    let sig = SigPub::new(SUITE_STRONG_1024, sig_bundle(SUITE_STRONG_1024, 2)).unwrap();
    let kem_text = format!("{kem:?}");
    let sig_text = format!("{sig:?}");
    assert!(kem_text.contains("len 1665"), "{kem_text}");
    assert!(sig_text.contains("len 2624"), "{sig_text}");
    assert!(kem_text.len() < 60 && sig_text.len() < 60);
}
