//! `verify_set` on sets made here: a good one, and every way a set or a key can be wrong.

use azul_crypto::policy::Policy;
use azul_crypto::registry::SUITE_STRONG_1024;
use azul_crypto::rng::OsRng;
use azul_crypto::sig::{sig_keygen, sign, SigningKeys, VerifyKeys};

use crate::{verify_set, ERR_ARGUMENT, ERR_KEYS, ERR_SET, REJECTED, VERIFIED};

const DOMAIN: &str = "azmeet/v2/proof";
const MESSAGE: &[u8] = b"azmeet/v2/proof\nroom\ndevice\nkem\nsig_pk";

/// Throw-away keys for the tests, and the set they sign `MESSAGE` with.
fn signed() -> (VerifyKeys, SigningKeys, Vec<u8>) {
    let (verify, keys) = sig_keygen(SUITE_STRONG_1024, &mut OsRng).expect("keys");
    let set = sign(&Policy::strongest(), &keys, DOMAIN, MESSAGE, &mut OsRng).expect("set");
    (verify, keys, set.to_bytes())
}

#[test]
fn a_set_of_suite_3_verifies_with_both_components() {
    let (verify, _keys, set) = signed();
    let bundle = verify.to_bytes();
    assert_eq!(bundle.len(), 32 + 2592);
    assert_eq!(verify_set(&bundle, DOMAIN.as_bytes(), MESSAGE, &set), VERIFIED);
}

#[test]
fn another_message_domain_or_key_is_rejected() {
    let (verify, _keys, set) = signed();
    let bundle = verify.to_bytes();
    assert_eq!(verify_set(&bundle, DOMAIN.as_bytes(), b"another message", &set), REJECTED);
    assert_eq!(verify_set(&bundle, b"azmeet/v2/admit", MESSAGE, &set), REJECTED);
    let (other, _, _) = signed();
    assert_eq!(verify_set(&other.to_bytes(), DOMAIN.as_bytes(), MESSAGE, &set), REJECTED);
}

#[test]
fn a_bit_flipped_in_either_component_is_rejected() {
    let (verify, _keys, set) = signed();
    let bundle = verify.to_bytes();
    // The first record is the Ed25519 signature, the second the ML-DSA-87 one: flip a byte near
    // each end of the set.
    for at in [set.len() - 1, set.len() - 2000, 60] {
        let mut broken = set.clone();
        broken[at] ^= 0x01;
        let verdict = verify_set(&bundle, DOMAIN.as_bytes(), MESSAGE, &broken);
        assert!(verdict == REJECTED || verdict == ERR_SET, "byte {at}: {verdict}");
    }
}

#[test]
fn a_set_with_one_component_missing_is_rejected() {
    let (verify, _keys, set) = signed();
    let bundle = verify.to_bytes();
    let mut parsed = azul_crypto::sig::SigSet::from_bytes(&set, &azul_crypto::limits::Limits::default()).expect("set");
    parsed.records.truncate(1);
    assert_eq!(verify_set(&bundle, DOMAIN.as_bytes(), MESSAGE, &parsed.to_bytes()), REJECTED);
}

#[test]
fn input_that_is_no_key_no_set_and_no_text_is_a_code_never_a_panic() {
    let (verify, _keys, set) = signed();
    let bundle = verify.to_bytes();
    assert_eq!(verify_set(&bundle[..100], DOMAIN.as_bytes(), MESSAGE, &set), ERR_KEYS);
    assert_eq!(verify_set(&[], DOMAIN.as_bytes(), MESSAGE, &set), ERR_KEYS);
    assert_eq!(verify_set(&bundle, DOMAIN.as_bytes(), MESSAGE, &[]), ERR_SET);
    assert_eq!(verify_set(&bundle, DOMAIN.as_bytes(), MESSAGE, &set[..40]), ERR_SET);
    assert_eq!(verify_set(&bundle, &[0xff, 0xfe], MESSAGE, &set), ERR_ARGUMENT);
}
