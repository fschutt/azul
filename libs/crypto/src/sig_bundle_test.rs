//! The public key bundle of a signer in bytes: what a roster record carries.

use super::*;
use crate::registry::{SUITE_CLASSIC, SUITE_STRONG_1024};
use crate::rng::testing::SeqRng;

fn keys() -> (VerifyKeys, SigningKeys) {
    sig_keygen(SUITE_STRONG_1024, &mut SeqRng::counting(3, 1 << 12)).unwrap()
}

#[test]
fn a_bundle_of_suite_3_is_the_ed25519_key_then_the_ml_dsa_87_key() {
    let (verify, _) = keys();
    let bytes = verify.to_bytes();
    assert_eq!(bytes.len(), 32 + 2592);
    assert_eq!(sig_public_len(SUITE_STRONG_1024).unwrap(), 2624);
    assert_eq!(&bytes[..32], verify.parts[0].public.as_slice());
    assert_eq!(&bytes[32..], verify.parts[1].public.as_slice());
    assert_eq!(VerifyKeys::from_bytes(SUITE_STRONG_1024, &bytes).unwrap(), verify);
}

#[test]
fn a_bundle_of_the_wrong_length_or_an_unknown_suite_is_refused_with_a_reason() {
    let (verify, _) = keys();
    let bytes = verify.to_bytes();
    for len in [0, 31, 32, 2623, 2625] {
        let mut cut = bytes.clone();
        cut.resize(len, 0);
        assert_eq!(
            VerifyKeys::from_bytes(SUITE_STRONG_1024, &cut).unwrap_err(),
            CryptoError::Malformed("sig-public-length"),
            "{len}"
        );
    }
    assert!(matches!(VerifyKeys::from_bytes(SuiteId(999), &bytes), Err(CryptoError::UnknownSuite(_))));
    assert!(sig_public_len(SuiteId(999)).is_err());
}

#[test]
fn a_bundle_read_back_verifies_what_its_signer_signed() {
    let (verify, signing) = keys();
    let policy = Policy::strongest().at(1_800_000_000);
    let set = sign(&policy, &signing, "azul/test bundle", b"text", &mut SeqRng::counting(9, 1 << 14)).unwrap();
    let read = VerifyKeys::from_bytes(SUITE_STRONG_1024, &verify.to_bytes()).unwrap();
    assert!(verify_ok(&policy, &read, &set));
    // The classic suite signs too, with one component: its bundle is the Ed25519 key alone.
    let (classic, _) = sig_keygen(SUITE_CLASSIC, &mut SeqRng::counting(4, 64)).unwrap();
    assert_eq!(classic.to_bytes().len(), sig_public_len(SUITE_CLASSIC).unwrap());
}

fn verify_ok(policy: &Policy, keys: &VerifyKeys, set: &SigSet) -> bool {
    verify(policy, keys, "azul/test bundle", b"text", set).is_verified()
}
