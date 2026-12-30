//! `SetVerifier` and `sign_set`: a signature of a suite is a set, one signature per component, and
//! the seam checks all of them. Nothing here has a fixed length: the key bundle and the set are as
//! long as the suite says.
//!
//! Implements planning/architecture.md section 2.5 (signed structures, one domain each) and
//! section 5.9 (every entry is signed by a device whose role allows it); crypto audit 2026-12-09,
//! CRYPTO-37.

use azlin_keys::sign::POINTER_V2;
use azlin_seams::{
    max_sig_len, sign_set, signing_input, Ed25519Verifier, FakeScheme, FakeSets, SetVerifier,
    SigAlg, SignatureVerifier, VerifyError, SET_DOMAIN,
};
use azul_crypto::limits::Limits;
use azul_crypto::policy::Policy;
use azul_crypto::registry::{SUITE_CLASSIC, SUITE_HYBRID_768, SUITE_ROOT_1024, SUITE_STRONG_1024};
use azul_crypto::rng::testing::SeqRng;
use azul_crypto::sig::{
    self, sig_keygen, sig_public_len, sigset_len, sigset_len_max, SigRecord, SigSet, SigningKeys,
    VerifyKeys,
};
use azul_crypto::SuiteId;

/// Where the Ed25519 signature starts in a set of suite 3: the AZX header (24 bytes), the record
/// count (2) and the frame of the first record (24).
const ED25519_SIG_AT: usize = 24 + 2 + 24;

fn stream(seed: u8) -> SeqRng {
    SeqRng::counting(seed, 1 << 16)
}

fn policy() -> Policy {
    Policy::strongest().at(1_800_000_000)
}

/// A policy that reads old data (suites 1 and 2) and may also write suite 2: the test makes old
/// data. Suite 1 is deprecated, so nothing writes it any more.
fn old_policy() -> Policy {
    let mut old = Policy::strongest().reading_old().at(1_800_000_000);
    old.min_strength = 2;
    old
}

/// A throw-away key pair of the test, made from a counting stream. Not a secret.
fn pair(suite: SuiteId, seed: u8) -> (VerifyKeys, SigningKeys) {
    sig_keygen(suite, &mut stream(seed)).expect("a key pair of a signing suite")
}

fn preimage() -> Vec<u8> {
    signing_input(&POINTER_V2, b"a head")
}

/// A good set of suite 3 over `preimage()`: (bundle, binary set).
fn good() -> (Vec<u8>, Vec<u8>) {
    let (public, secret) = pair(SUITE_STRONG_1024, 1);
    let set = sign_set(&policy(), &secret, &preimage(), &mut stream(40)).expect("sign");
    (public.to_bytes(), set)
}

#[test]
fn a_set_of_suite_3_verifies_and_its_sizes_come_from_the_suite() {
    let (public, set) = good();
    let alg = SigAlg::Set(SUITE_STRONG_1024);
    let verifier = SetVerifier::new(policy());
    assert_eq!(verifier.verify(alg, &public, &preimage(), &set), Ok(()));
    // Neither length is written in this crate: both are the suite's. Suite 3 is Ed25519 and
    // ML-DSA-87, so the signature is longer than 4,096 bytes.
    assert_eq!(
        public.len(),
        sig_public_len(SUITE_STRONG_1024).expect("a signing suite")
    );
    assert_eq!(
        set.len(),
        sigset_len(SUITE_STRONG_1024).expect("a signing suite")
    );
    assert!(set.len() > 4096, "{} bytes", set.len());
}

#[test]
fn a_set_is_signed_over_the_seam_domain_and_nothing_else_verifies() {
    let (public, secret) = pair(SUITE_STRONG_1024, 1);
    let alg = SigAlg::Set(SUITE_STRONG_1024);
    let verifier = SetVerifier::new(policy());
    // The same message under another domain is no signature of the seam.
    let other = sig::sign(
        &policy(),
        &secret,
        "azlin-seams other set v1",
        &preimage(),
        &mut stream(40),
    )
    .expect("sign")
    .to_bytes();
    assert_eq!(
        verifier.verify(alg, &public.to_bytes(), &preimage(), &other),
        Err(VerifyError::BadSignature)
    );
    // The constant is the one the signer takes.
    let own = sig::sign(&policy(), &secret, SET_DOMAIN, &preimage(), &mut stream(40))
        .expect("sign")
        .to_bytes();
    assert_eq!(
        verifier.verify(alg, &public.to_bytes(), &preimage(), &own),
        Ok(())
    );
}

#[test]
fn another_message_key_or_signature_does_not_verify() {
    let (public, set) = good();
    let alg = SigAlg::Set(SUITE_STRONG_1024);
    let verifier = SetVerifier::new(policy());

    let mut message = preimage();
    message.push(0);
    assert_eq!(
        verifier.verify(alg, &public, &message, &set),
        Err(VerifyError::BadSignature)
    );
    assert_eq!(
        verifier.verify(alg, &public, b"", &set),
        Err(VerifyError::BadSignature)
    );

    // Another signer's bundle: the records name keys that are not in it.
    let (stranger, _) = pair(SUITE_STRONG_1024, 90);
    assert_eq!(
        verifier.verify(alg, &stranger.to_bytes(), &preimage(), &set),
        Err(VerifyError::BadSignature)
    );

    // One bit of the Ed25519 signature, and one bit of the last byte (the ML-DSA signature): both
    // components must verify, so either flip is refused.
    for at in [ED25519_SIG_AT + 7, set.len() - 1] {
        let mut flipped = set.clone();
        if let Some(byte) = flipped.get_mut(at) {
            *byte ^= 1;
        }
        assert_eq!(
            verifier.verify(alg, &public, &preimage(), &flipped),
            Err(VerifyError::BadSignature),
            "bit flipped at {at}"
        );
    }
}

#[test]
fn a_set_without_one_of_the_components_is_refused() {
    let (public, set) = good();
    let alg = SigAlg::Set(SUITE_STRONG_1024);
    let verifier = SetVerifier::new(policy());
    let parsed = SigSet::from_bytes(&set, &Limits::default()).expect("a set");
    assert_eq!(parsed.records.len(), 2);

    // Only the classical half: the post-quantum component is missing, so the set does not count.
    let mut classical = parsed.clone();
    classical.records.truncate(1);
    assert_eq!(
        verifier.verify(alg, &public, &preimage(), &classical.to_bytes()),
        Err(VerifyError::Malformed)
    );
    // Only the post-quantum half.
    let mut post_quantum = parsed.clone();
    post_quantum.records.remove(0);
    assert_eq!(
        verifier.verify(alg, &public, &preimage(), &post_quantum.to_bytes()),
        Err(VerifyError::Malformed)
    );
    // No record at all.
    let mut empty = parsed;
    empty.records.clear();
    assert_eq!(
        verifier.verify(alg, &public, &preimage(), &empty.to_bytes()),
        Err(VerifyError::Malformed)
    );
}

#[test]
fn a_set_that_is_cut_padded_or_too_long_is_malformed() {
    let (public, set) = good();
    let alg = SigAlg::Set(SUITE_STRONG_1024);
    let verifier = SetVerifier::new(policy());
    assert_eq!(
        verifier.verify(alg, &public, &preimage(), b""),
        Err(VerifyError::Malformed)
    );
    assert_eq!(
        verifier.verify(alg, &public, &preimage(), &[0u8; 3]),
        Err(VerifyError::Malformed)
    );
    assert_eq!(
        verifier.verify(alg, &public, &preimage(), &set[..set.len() - 1]),
        Err(VerifyError::Malformed)
    );
    let mut padded = set.clone();
    padded.push(0);
    assert_eq!(
        verifier.verify(alg, &public, &preimage(), &padded),
        Err(VerifyError::Malformed)
    );
    // A signature record over the cap of the policy: the cap is a diagnostic, never a crash.
    let mut huge = SigSet::from_bytes(&set, &Limits::default()).expect("a set");
    let first = huge.records.first().cloned().expect("a record");
    huge.records.push(SigRecord {
        ver: 9,
        bytes: vec![0; 70_000],
        ..first
    });
    assert_eq!(
        verifier.verify(alg, &public, &preimage(), &huge.to_bytes()),
        Err(VerifyError::Malformed)
    );
}

#[test]
fn a_bundle_of_the_wrong_length_is_a_bad_key() {
    let (public, set) = good();
    let alg = SigAlg::Set(SUITE_STRONG_1024);
    let verifier = SetVerifier::new(policy());
    assert_eq!(
        verifier.verify(alg, b"", &preimage(), &set),
        Err(VerifyError::BadKey)
    );
    assert_eq!(
        verifier.verify(alg, &public[..public.len() - 1], &preimage(), &set),
        Err(VerifyError::BadKey)
    );
    let mut longer = public.clone();
    longer.push(0);
    assert_eq!(
        verifier.verify(alg, &longer, &preimage(), &set),
        Err(VerifyError::BadKey)
    );
    // A single Ed25519 key is no bundle of suite 3.
    assert_eq!(
        verifier.verify(alg, &public[..32], &preimage(), &set),
        Err(VerifyError::BadKey)
    );
}

#[test]
fn the_suite_of_the_alg_is_the_suite_of_the_set() {
    let (public, set) = good();
    let verifier = SetVerifier::new(old_policy());
    // The set says suite 3; the alg says suite 2 with the bundle of suite 2.
    let (hybrid_public, _) = pair(SUITE_HYBRID_768, 5);
    assert_eq!(
        verifier.verify(
            SigAlg::Set(SUITE_HYBRID_768),
            &hybrid_public.to_bytes(),
            &preimage(),
            &set
        ),
        Err(VerifyError::Malformed)
    );
    // A suite that does not exist is not a suite this build checks.
    let unknown = SigAlg::Set(SuiteId(999));
    assert_eq!(
        verifier.verify(unknown, &public, &preimage(), &set),
        Err(VerifyError::BadKey)
    );
}

#[test]
fn the_policy_decides_which_suites_are_read() {
    // Suite 2 is old data: a policy that reads old data verifies it, the strongest one does not.
    let (public, secret) = pair(SUITE_HYBRID_768, 5);
    let set = sign_set(&old_policy(), &secret, &preimage(), &mut stream(60)).expect("sign suite 2");
    let alg = SigAlg::Set(SUITE_HYBRID_768);
    assert_eq!(
        set.len(),
        sigset_len(SUITE_HYBRID_768).expect("a signing suite")
    );
    assert_eq!(
        SetVerifier::new(old_policy()).verify(alg, &public.to_bytes(), &preimage(), &set),
        Ok(())
    );
    assert_eq!(
        SetVerifier::new(policy()).verify(alg, &public.to_bytes(), &preimage(), &set),
        Err(VerifyError::Unsupported(alg))
    );
    // The strongest policy does not make a suite 2 signature in the first place.
    assert!(sign_set(&policy(), &secret, &preimage(), &mut stream(60)).is_err());
    // A suite 3 set is refused by a policy that accepts only the root suite.
    let (public3, set3) = good();
    let mut roots = Policy::strongest().at(1_800_000_000);
    roots.accept = vec![SUITE_ROOT_1024];
    assert_eq!(
        SetVerifier::new(roots).verify(
            SigAlg::Set(SUITE_STRONG_1024),
            &public3,
            &preimage(),
            &set3
        ),
        Err(VerifyError::Unsupported(SigAlg::Set(SUITE_STRONG_1024)))
    );
}

#[test]
fn every_other_algorithm_is_unsupported_for_this_verifier_and_a_set_for_the_others() {
    let (public, set) = good();
    let verifier = SetVerifier::new(policy());
    for alg in [SigAlg::Ed25519, SigAlg::MlDsa65, SigAlg::EcdsaP256] {
        assert_eq!(
            verifier.verify(alg, &public, &preimage(), &set),
            Err(VerifyError::Unsupported(alg)),
            "{alg:?}"
        );
    }
    let alg = SigAlg::Set(SUITE_STRONG_1024);
    assert_eq!(
        Ed25519Verifier.verify(alg, &public, &preimage(), &set),
        Err(VerifyError::Unsupported(alg))
    );
    assert_eq!(
        FakeScheme.verify(alg, &public, &preimage(), &set),
        Err(VerifyError::Unsupported(alg))
    );
    assert_eq!(
        VerifyError::Unsupported(alg).to_string(),
        "the signature algorithm Set(SuiteId(3)) is not supported here"
    );
}

#[test]
fn the_fake_sets_take_their_own_tags_and_no_single_algorithm() {
    let (public, _) = good();
    let alg = SigAlg::Set(SUITE_STRONG_1024);
    let tag = FakeSets::sign(&public, &preimage());
    assert_eq!(
        FakeSets.verify(alg, &public, &preimage(), &tag),
        Ok(()),
        "its own tag"
    );
    assert_eq!(
        FakeSets.verify(alg, &public, b"another preimage", &tag),
        Err(VerifyError::BadSignature)
    );
    // The same Ed25519 key with another ML-DSA key is another bundle.
    let mut other = public.clone();
    *other.last_mut().expect("a bundle") ^= 1;
    assert_eq!(
        FakeSets.verify(alg, &other, &preimage(), &tag),
        Err(VerifyError::BadSignature)
    );
    assert_eq!(
        FakeSets.verify(alg, &public, &preimage(), &tag[1..]),
        Err(VerifyError::Malformed)
    );
    for single in [SigAlg::Ed25519, SigAlg::MlDsa65, SigAlg::EcdsaP256] {
        assert_eq!(
            FakeSets.verify(single, &public, &preimage(), &tag),
            Err(VerifyError::Unsupported(single))
        );
    }
}

#[test]
fn a_verifier_is_usable_behind_the_trait_object() {
    let (public, set) = good();
    let verifier = SetVerifier::new(policy());
    let seam: &dyn SignatureVerifier = &verifier;
    assert_eq!(
        seam.verify(SigAlg::Set(SUITE_STRONG_1024), &public, &preimage(), &set),
        Ok(())
    );
}

#[test]
fn the_cap_of_a_signature_comes_from_the_registry() {
    let cap = max_sig_len();
    // The longest set of a suite for entries, rounded up to 4 KiB.
    assert_eq!(cap % 4096, 0);
    assert_eq!(cap, 8192);
    assert!(cap >= sigset_len_max());
    assert!(cap - sigset_len_max() < 4096);
    // Every suite for entries fits, the set of the root suite does not (it is no entry signature).
    for suite in [SUITE_CLASSIC, SUITE_HYBRID_768, SUITE_STRONG_1024] {
        assert!(
            sigset_len(suite).expect("a signing suite") <= cap,
            "{suite}"
        );
    }
    assert!(sigset_len(SUITE_ROOT_1024).expect("a signing suite") > cap);
    // The set that suite 3 makes fits it, with room.
    let (_, set) = good();
    assert!(set.len() <= cap);
}
