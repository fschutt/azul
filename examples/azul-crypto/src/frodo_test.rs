//! FrodoKEM-1344-SHAKE: the FrodoKEM team's known-answer vector, then the seed-based key pair, the
//! round trip and the refusals.
//!
//! Source of the vector: the FrodoKEM team's reference implementation (microsoft/PQCrypto-LWEKE,
//! commit 7a4e7219d06305e16aef734213001cd8fefbcc14, `KAT/PQCkemKAT_43088_shake.rsp`, count 0), the
//! form with a salt. See `vectors.rs`. These tests are slow without optimisation: run them with
//! `--release`.

use super::*;
use crate::rng::testing::SeqRng;
use crate::vectors::all;

fn reference() -> (Vec<u8>, Vec<u8>, Vec<u8>, Vec<u8>) {
    let k = all().into_iter().find(|k| k.name == "frodokem-1344-shake-kat-0").expect("the FrodoKEM vector is in the data file");
    let get = |key: &str| k.bytes(key).unwrap_or_else(|| panic!("field {key}"));
    (get("pk"), get("sk"), get("ct"), get("ss"))
}

#[test]
fn the_sizes_are_those_of_the_standard() {
    let info = comp_info(FRODO_KEM_1344_SHAKE).expect("implemented");
    assert_eq!((info.public_len, info.ct_len, info.ss_len), (21520, 21696, 32));
    assert_eq!(info.secret_len, 64);
    assert!(comp_info(AlgId(19)).is_none());
}

#[test]
fn decapsulation_matches_the_reference_vector() {
    let (pk, sk, ct, ss) = reference();
    assert_eq!(sk.len(), 43088);
    assert_eq!(decaps_reference_key(&sk, &ct).unwrap(), ss);
    // The public key the reference secret key carries is the vector's public key.
    assert_eq!(public_of_reference_key(&sk).unwrap(), pk);
    assert!(check_public(FRODO_KEM_1344_SHAKE, &pk).is_ok());
}

#[test]
fn a_damaged_reference_ciphertext_gives_another_secret_not_a_crash() {
    let (_pk, sk, mut ct, ss) = reference();
    ct[100] ^= 1;
    let other = decaps_reference_key(&sk, &ct).unwrap();
    assert_ne!(other, ss);
    assert_eq!(other.len(), 32);
}

#[test]
fn a_seed_gives_one_key_and_another_seed_another() {
    let seed = [7u8; 64];
    let one = public(FRODO_KEM_1344_SHAKE, &seed).unwrap();
    assert_eq!(one.len(), 21520);
    assert_eq!(public(FRODO_KEM_1344_SHAKE, &seed).unwrap(), one);
    let mut other = seed;
    other[0] ^= 1;
    assert_ne!(public(FRODO_KEM_1344_SHAKE, &other).unwrap(), one);
}

#[test]
fn key_generation_draws_its_seed_and_returns_it() {
    let (public_key, secret) = keygen(FRODO_KEM_1344_SHAKE, &mut SeqRng::counting(3, 64)).unwrap();
    let expected: Vec<u8> = (3u8..67).collect();
    assert_eq!(secret.as_slice(), expected.as_slice());
    assert_eq!(public(FRODO_KEM_1344_SHAKE, &secret).unwrap(), public_key);
    assert_eq!(keygen(FRODO_KEM_1344_SHAKE, &mut SeqRng::counting(3, 63)).unwrap_err(), CryptoError::Rng);
}

#[test]
fn what_is_encapsulated_is_decapsulated() {
    let (public_key, secret) = keygen(FRODO_KEM_1344_SHAKE, &mut SeqRng::counting(9, 64)).unwrap();
    let (ct, ss) = encaps(FRODO_KEM_1344_SHAKE, &public_key, &mut SeqRng::counting(40, 64)).unwrap();
    assert_eq!(ct.len(), 21696);
    assert_eq!(ss.len(), 32);
    assert_eq!(decaps(FRODO_KEM_1344_SHAKE, &secret, &ct).unwrap().as_slice(), ss.as_slice());
    // The same draws give the same ciphertext; other draws give another one.
    let (ct_again, ss_again) = encaps(FRODO_KEM_1344_SHAKE, &public_key, &mut SeqRng::counting(40, 64)).unwrap();
    assert_eq!((ct_again, ss_again.as_slice()), (ct.clone(), ss.as_slice()));
    let (ct_other, _) = encaps(FRODO_KEM_1344_SHAKE, &public_key, &mut SeqRng::counting(41, 64)).unwrap();
    assert_ne!(ct_other, ct);
    // A damaged ciphertext of the right length gives another secret (implicit rejection).
    let mut damaged = ct.clone();
    damaged[5] ^= 1;
    assert_ne!(decaps(FRODO_KEM_1344_SHAKE, &secret, &damaged).unwrap().as_slice(), ss.as_slice());
}

#[test]
fn the_refusals_name_what_is_wrong() {
    let seed = [1u8; 64];
    assert_eq!(public(FRODO_KEM_1344_SHAKE, &seed[1..]).unwrap_err(), CryptoError::BadKey("frodo-seed-length"));
    assert_eq!(check_public(FRODO_KEM_1344_SHAKE, &[0u8; 10]).unwrap_err(), CryptoError::BadKey("frodo-public-length"));
    assert_eq!(decaps(FRODO_KEM_1344_SHAKE, &seed, &[0u8; 10]).unwrap_err(), CryptoError::Malformed("frodo-ciphertext-length"));
    assert_eq!(public(AlgId(19), &seed).unwrap_err(), CryptoError::UnknownAlg(19));
    assert_eq!(encaps(FRODO_KEM_1344_SHAKE, &[0u8; 5], &mut SeqRng::counting(0, 64)).unwrap_err(), CryptoError::BadKey("frodo-public-length"));
}

#[test]
fn the_root_suite_seals_and_opens() {
    use crate::kem::kem_keygen;
    use crate::policy::Policy;
    use crate::registry::SUITE_ROOT_1024;
    use crate::seal::{open, peek, seal_to};

    let policy = Policy::strongest().at(1_800_000_000);
    let (public, secret) = kem_keygen(SUITE_ROOT_1024, &mut SeqRng::counting(0, 4096)).unwrap();
    assert_eq!(public.bytes.len(), 97 + 1568 + 21520);
    assert_eq!(secret.to_bytes().len(), 48 + 64 + 64);
    let envelope = seal_to(&policy, &public, b"ctx", b"the escrow seed", &mut SeqRng::counting(9, 4096)).unwrap();
    assert_eq!(peek(&envelope).unwrap().suite, SUITE_ROOT_1024);
    assert_eq!(open(&policy, &secret, b"ctx", &envelope).unwrap().as_slice(), b"the escrow seed");
    assert!(open(&policy, &secret, b"other", &envelope).is_err());
    let mut damaged = envelope.clone();
    let last = damaged.len() - 1;
    damaged[last] ^= 1;
    assert!(open(&policy, &secret, b"ctx", &damaged).is_err());
}
