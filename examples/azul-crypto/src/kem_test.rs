//! Key encapsulation: the component operations against public vectors, then the suite bundles.
//!
//! Vector sources: RFC 7748 section 6.1 (X25519), Wycheproof (P-384 ECDH), NIST ACVP FIPS 203
//! (ML-KEM key generation and encapsulation). See `vectors.rs`.

use super::*;
use crate::ids::{AlgId, FRODO_KEM_1344_SHAKE};
use crate::registry::{SUITE_CLASSIC, SUITE_DROP, SUITE_HYBRID_768, SUITE_ROOT_1024, SUITE_STRONG_1024};
use crate::rng::testing::SeqRng;
use crate::vectors::{all, Kat};

fn kat(name: &str) -> Kat {
    all().into_iter().find(|k| k.name == name).unwrap_or_else(|| panic!("vector {name} is missing"))
}

fn field(k: &Kat, key: &str) -> Vec<u8> {
    k.bytes(key).unwrap_or_else(|| panic!("{}: field {key}", k.name))
}

#[test]
fn x25519_matches_rfc_7748() {
    let k = kat("x25519-rfc7748-6.1");
    assert_eq!(comp_public(X25519, &field(&k, "secret")).unwrap(), field(&k, "public"));
    assert_eq!(comp_public(X25519, &field(&k, "peer_secret")).unwrap(), field(&k, "peer_public"));
    let shared = field(&k, "shared");
    assert_eq!(comp_decaps(X25519, &field(&k, "secret"), &field(&k, "peer_public")).unwrap().as_slice(), shared.as_slice());
    assert_eq!(comp_decaps(X25519, &field(&k, "peer_secret"), &field(&k, "public")).unwrap().as_slice(), shared.as_slice());
}

#[test]
fn x25519_refuses_a_point_of_low_order() {
    let zero = [0u8; 32];
    assert_eq!(comp_encaps(X25519, &zero, &mut SeqRng::counting(1, 64)).unwrap_err(), CryptoError::BadKey("x25519-non-contributory"));
    assert_eq!(comp_decaps(X25519, &[7u8; 32], &zero).unwrap_err(), CryptoError::BadKey("x25519-non-contributory"));
    assert_eq!(comp_decaps(X25519, &[7u8; 31], &[1u8; 32]).unwrap_err(), CryptoError::BadKey("x25519-secret-length"));
    assert_eq!(comp_decaps(X25519, &[7u8; 32], &[1u8; 31]).unwrap_err(), CryptoError::Malformed("x25519-ephemeral-length"));
}

#[test]
fn p384_matches_wycheproof() {
    let k = kat("p384-ecdh-wycheproof-1");
    let shared = field(&k, "shared");
    assert_eq!(comp_decaps(P384_ECDH, &field(&k, "secret"), &field(&k, "peer_public")).unwrap().as_slice(), shared.as_slice());
    assert!(check_public(P384_ECDH, &field(&k, "peer_public")).is_ok());
}

#[test]
fn p384_refuses_points_off_the_curve() {
    for name in ["p384-ecdh-wycheproof-invalid-773", "p384-ecdh-wycheproof-invalid-774"] {
        let k = kat(name);
        assert_eq!(check_public(P384_ECDH, &field(&k, "peer_public")).unwrap_err(), CryptoError::BadKey("p384-public"), "{name}");
        assert_eq!(comp_decaps(P384_ECDH, &field(&k, "secret"), &field(&k, "peer_public")).unwrap_err(), CryptoError::Malformed("p384-ephemeral"), "{name}");
        assert_eq!(comp_encaps(P384_ECDH, &field(&k, "peer_public"), &mut SeqRng::counting(1, 256)).unwrap_err(), CryptoError::BadKey("p384-public"), "{name}");
    }
}

#[test]
fn p384_key_pair_agrees_with_itself() {
    let (public, secret) = comp_keygen(P384_ECDH, &mut SeqRng::counting(0, 48)).unwrap();
    assert_eq!(public.len(), 97);
    assert_eq!(public[0], 4);
    assert_eq!(secret.len(), 48);
    assert_eq!(comp_public(P384_ECDH, &secret).unwrap(), public);
    let (epk, ss_sender) = comp_encaps(P384_ECDH, &public, &mut SeqRng::counting(100, 48)).unwrap();
    let ss_receiver = comp_decaps(P384_ECDH, &secret, &epk).unwrap();
    assert_eq!(ss_sender.as_slice(), ss_receiver.as_slice());
    assert_eq!(ss_sender.len(), 48);
}

#[test]
fn ml_kem_key_generation_matches_acvp() {
    for (name, alg) in [("mlkem1024-keygen-acvp-51", ML_KEM_1024), ("mlkem1024-keygen-acvp-52", ML_KEM_1024), ("mlkem768-keygen-acvp-26", ML_KEM_768)] {
        let k = kat(name);
        let mut seed = field(&k, "d");
        seed.extend_from_slice(&field(&k, "z"));
        assert_eq!(comp_public(alg, &seed).unwrap(), field(&k, "ek"), "{name}");
        assert!(check_public(alg, &field(&k, "ek")).is_ok(), "{name}");
    }
}

#[test]
fn ml_kem_encapsulation_matches_acvp() {
    for (name, alg) in [("mlkem1024-encaps-acvp-51", ML_KEM_1024), ("mlkem1024-encaps-acvp-52", ML_KEM_1024), ("mlkem768-encaps-acvp-26", ML_KEM_768)] {
        let k = kat(name);
        let (c, shared) = comp_encaps(alg, &field(&k, "ek"), &mut SeqRng::new(&field(&k, "m"))).unwrap();
        assert_eq!(c, field(&k, "c"), "{name}");
        assert_eq!(shared.as_slice(), field(&k, "k").as_slice(), "{name}");
    }
}

#[test]
fn ml_kem_decapsulates_what_it_encapsulated() {
    for alg in [ML_KEM_768, ML_KEM_1024] {
        let (public, seed) = comp_keygen(alg, &mut SeqRng::counting(9, 64)).unwrap();
        let (ct, sender) = comp_encaps(alg, &public, &mut SeqRng::counting(40, 32)).unwrap();
        let receiver = comp_decaps(alg, &seed, &ct).unwrap();
        assert_eq!(sender.as_slice(), receiver.as_slice());
        // Implicit rejection: a changed ciphertext gives another secret, not an error.
        let mut bad = ct.clone();
        bad[0] ^= 1;
        let other = comp_decaps(alg, &seed, &bad).unwrap();
        assert_ne!(sender.as_slice(), other.as_slice());
        assert_eq!(comp_decaps(alg, &seed, &ct[1..]).unwrap_err(), CryptoError::Malformed("mlkem-ciphertext-length"));
    }
}

#[test]
fn ml_kem_refuses_a_public_key_that_is_not_canonical() {
    let (mut public, _) = comp_keygen(ML_KEM_1024, &mut SeqRng::counting(9, 64)).unwrap();
    // The first 12-bit coefficient becomes 4095, which is not below q = 3329.
    public[0] = 0xff;
    public[1] |= 0x0f;
    assert_eq!(check_public(ML_KEM_1024, &public).unwrap_err(), CryptoError::BadKey("mlkem-public"));
    assert_eq!(check_public(ML_KEM_1024, &public[1..]).unwrap_err(), CryptoError::BadKey("mlkem-public-length"));
}

#[test]
fn the_reserved_ids_say_so() {
    assert!(!kem_implemented(AlgId(999)));
    for alg in [X25519, P384_ECDH, ML_KEM_768, ML_KEM_1024, FRODO_KEM_1344_SHAKE] {
        assert!(kem_implemented(alg));
    }
    for reserved in [crate::ids::CLASSIC_MCELIECE_8192128, crate::ids::HQC_256] {
        assert!(!kem_implemented(reserved));
    }
    assert_eq!(kem_keygen(SuiteId(77), &mut SeqRng::counting(0, 1024)).unwrap_err(), CryptoError::UnknownSuite(77));
    assert_eq!(comp_keygen(AlgId(999), &mut SeqRng::counting(0, 64)).unwrap_err(), CryptoError::UnknownAlg(999));
}

#[test]
fn bundle_sizes_follow_the_component_table() {
    for (suite, public_len, secret_len) in [(SUITE_CLASSIC, 32, 32), (SUITE_HYBRID_768, 32 + 1184, 32 + 64), (SUITE_STRONG_1024, 97 + 1568, 48 + 64), (SUITE_DROP, 32 + 1568, 32 + 64)] {
        let (public, secret) = kem_keygen(suite, &mut SeqRng::counting(0, 4096)).unwrap();
        assert_eq!(public.suite, suite);
        assert_eq!(public.bytes.len(), public_len, "suite {suite}");
        assert_eq!(secret.to_bytes().len(), secret_len, "suite {suite}");
        assert_eq!(secret.suite(), suite);
        assert_eq!(secret.public().unwrap(), public, "suite {suite}");
        assert!(public.validate().is_ok());
    }
}

#[test]
fn key_generation_draws_component_by_component() {
    // Suite 5: 32 bytes for X25519, then 64 for ML-KEM (d || z).
    let (_, secret) = kem_keygen(SUITE_DROP, &mut SeqRng::counting(0, 96)).unwrap();
    let expected: Vec<u8> = (0u8..96).collect();
    assert_eq!(secret.to_bytes().as_slice(), expected.as_slice());
    // Suite 3: 48 bytes for P-384, then 64.
    let (_, secret) = kem_keygen(SUITE_STRONG_1024, &mut SeqRng::counting(0, 112)).unwrap();
    let expected: Vec<u8> = (0u8..112).collect();
    assert_eq!(secret.to_bytes().as_slice(), expected.as_slice());
    // A source that runs dry is an error, never a short key.
    assert_eq!(kem_keygen(SUITE_DROP, &mut SeqRng::counting(0, 95)).unwrap_err(), CryptoError::Rng);
}

#[test]
fn the_same_bytes_give_the_same_keys() {
    let one = kem_keygen(SUITE_DROP, &mut SeqRng::counting(5, 96)).unwrap().0;
    let two = kem_keygen(SUITE_DROP, &mut SeqRng::counting(5, 96)).unwrap().0;
    let other = kem_keygen(SUITE_DROP, &mut SeqRng::counting(6, 96)).unwrap().0;
    assert_eq!(one, two);
    assert_ne!(one, other);
    assert_eq!(one.key_id(), KeyId::of_bundle(SUITE_DROP, &one.bytes));
    assert_ne!(one.key_id(), KeyId::of_bundle(SUITE_STRONG_1024, &one.bytes));
}

#[test]
fn secrets_are_read_with_their_exact_length_only() {
    let (_, secret) = kem_keygen(SUITE_DROP, &mut SeqRng::counting(0, 96)).unwrap();
    let bytes = secret.to_bytes();
    let again = KemSecret::from_bytes(SUITE_DROP, &bytes).unwrap();
    assert_eq!(again.public().unwrap(), secret.public().unwrap());
    assert_eq!(KemSecret::from_bytes(SUITE_DROP, &bytes[1..]).unwrap_err(), CryptoError::Malformed("kem-secret-length"));
    let mut long = bytes.to_vec();
    long.push(0);
    assert_eq!(KemSecret::from_bytes(SUITE_DROP, &long).unwrap_err(), CryptoError::Malformed("kem-secret-length"));
    assert_eq!(KemSecret::from_bytes(SuiteId(77), &bytes).unwrap_err(), CryptoError::UnknownSuite(77));
    // A suite-5 secret is not a suite-4 secret: the lengths differ.
    assert_eq!(KemSecret::from_bytes(SUITE_ROOT_1024, &bytes).unwrap_err(), CryptoError::Malformed("kem-secret-length"));
}

#[test]
fn secrets_are_never_printed() {
    let (public, secret) = kem_keygen(SUITE_DROP, &mut SeqRng::counting(0, 96)).unwrap();
    assert_eq!(format!("{secret:?}"), "KemSecret(suite 5, ..)");
    let text = format!("{public:?}");
    assert!(text.starts_with("KemPublic(suite 5, 1600 bytes, "));
}

#[test]
fn a_public_bundle_is_validated_whole() {
    let (public, _) = kem_keygen(SUITE_STRONG_1024, &mut SeqRng::counting(0, 4096)).unwrap();
    let mut short = public.clone();
    short.bytes.pop();
    assert_eq!(short.validate().unwrap_err(), CryptoError::Malformed("kem-public-length"));
    let mut long = public.clone();
    long.bytes.push(0);
    assert_eq!(long.validate().unwrap_err(), CryptoError::Malformed("kem-public-length"));
    // A P-384 half that is not on the curve.
    let mut off = public.clone();
    off.bytes[96] ^= 1;
    assert_eq!(off.validate().unwrap_err(), CryptoError::BadKey("p384-public"));
    // A tag byte that is not an uncompressed point.
    let mut tag = public.clone();
    tag.bytes[0] = 5;
    assert_eq!(tag.validate().unwrap_err(), CryptoError::BadKey("p384-public"));
    let unknown = KemPublic { suite: SuiteId(77), bytes: public.bytes.clone() };
    assert_eq!(unknown.validate().unwrap_err(), CryptoError::UnknownSuite(77));
}

#[test]
fn a_wiped_secret_is_zero_in_place_and_keeps_its_length() {
    let (_, mut secret) = kem_keygen(SUITE_DROP, &mut SeqRng::counting(1, 96)).unwrap();
    let len = secret.to_bytes().len();
    assert!(secret.to_bytes().iter().any(|byte| *byte != 0));
    assert!(secret.wipe());
    let after = secret.to_bytes();
    assert_eq!(after.len(), len);
    assert!(after.iter().all(|byte| *byte == 0));
    assert_eq!(secret.suite(), SUITE_DROP);
}
