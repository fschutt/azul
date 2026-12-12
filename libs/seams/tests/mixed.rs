//! `MixedVerifier`: Ed25519 keys and signature sets of suite 3 through one verifier, and no way from
//! a set down to a classic signature.
//!
//! Implements planning/architecture.md section 5.9 (every entry is signed by a device whose role
//! allows it) and section 2.5 (signed structures, one domain each); crypto audit 2026-12-09,
//! CRYPTO-32.

use azlin_keys::sign::{sign_preimage, POINTER_V2};
use azlin_keys::{Secret, SignKeypair};
use azlin_seams::{
    sign_set, signing_input, MixedVerifier, SigAlg, SignatureVerifier, VerifyError,
};
use azul_crypto::policy::Policy;
use azul_crypto::registry::SUITE_STRONG_1024;
use azul_crypto::rng::testing::SeqRng;
use azul_crypto::sig::sig_keygen;

fn policy() -> Policy {
    Policy::strongest().at(1_800_000_000)
}

fn preimage() -> Vec<u8> {
    signing_input(&POINTER_V2, b"an entry")
}

#[test]
fn an_ed25519_key_is_checked_as_ever() {
    let key = SignKeypair::from_seed(&Secret::from_bytes([3; 32]));
    let public = key.verify_key();
    let sig = sign_preimage(&preimage(), &key);
    let verifier = MixedVerifier::new(policy());
    assert_eq!(
        verifier.verify(SigAlg::Ed25519, public.as_bytes(), &preimage(), sig.as_bytes()),
        Ok(())
    );
    assert_eq!(
        verifier.verify(SigAlg::Ed25519, public.as_bytes(), b"another", sig.as_bytes()),
        Err(VerifyError::BadSignature)
    );
}

#[test]
fn a_bundle_is_checked_with_a_set_and_not_with_a_classic_signature() {
    let mut rng = SeqRng::counting(7, 1 << 16);
    let (public, secret) = sig_keygen(SUITE_STRONG_1024, &mut rng).expect("keys of suite 3");
    let bundle = public.to_bytes();
    let mut signing = SeqRng::counting(9, 1 << 16);
    let set = sign_set(&policy(), &secret, &preimage(), &mut signing).expect("a set");
    let verifier = MixedVerifier::new(policy());
    let alg = SigAlg::Set(SUITE_STRONG_1024);
    assert_eq!(verifier.verify(alg, &bundle, &preimage(), &set), Ok(()));
    assert_eq!(
        verifier.verify(alg, &bundle, b"another", &set),
        Err(VerifyError::BadSignature)
    );
    // The Ed25519 key of the bundle with a classic signature of its own: it is no set.
    let classic = SignKeypair::from_seed(&Secret::from_bytes([3; 32]));
    let bare = sign_preimage(&preimage(), &classic);
    assert_eq!(
        verifier.verify(alg, &bundle, &preimage(), bare.as_bytes()),
        Err(VerifyError::Malformed),
        "a classic signature does not pass for a key of suite 3"
    );
    // And a bundle is no Ed25519 key.
    assert_eq!(
        verifier.verify(SigAlg::Ed25519, &bundle, &preimage(), &set),
        Err(VerifyError::BadKey)
    );
}

#[test]
fn every_other_algorithm_is_unsupported() {
    let verifier = MixedVerifier::new(policy());
    for alg in [SigAlg::MlDsa65, SigAlg::EcdsaP256] {
        assert_eq!(
            verifier.verify(alg, &[0; 32], &preimage(), &[0; 64]),
            Err(VerifyError::Unsupported(alg))
        );
    }
}
