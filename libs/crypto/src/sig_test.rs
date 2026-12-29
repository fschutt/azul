//! Signatures and signature sets: public vectors for each component, then the set logic.
//!
//! Vector sources: RFC 8032 section 7.1 (Ed25519), NIST ACVP FIPS 204 (ML-DSA-87 and 65 key
//! generation, ML-DSA-87 verification with a context), NIST ACVP FIPS 205 (SLH-DSA-SHAKE-256s key
//! generation and verification). See `vectors.rs`. The signing of ML-DSA and SLH-DSA is hedged, so
//! it has no fixed output; those are tested by verification, by size and by round trip.
//! SLH-DSA is slow: run these tests with `--release`.

use super::*;
use crate::registry::{SUITE_CLASSIC, SUITE_DROP, SUITE_HYBRID_768, SUITE_ROOT_1024, SUITE_STRONG_1024};
use crate::rng::testing::SeqRng;
use crate::vectors::{all, Kat};
use sha2::Digest as _;

const NOW: u64 = 1_800_000_000;
const DOMAIN: &str = "azul/test v1";

fn stream(seed: u8) -> SeqRng {
    SeqRng::counting(seed, 1 << 16)
}

fn policy() -> Policy {
    Policy::strongest().at(NOW)
}

fn old_policy() -> Policy {
    Policy::strongest().reading_old().at(NOW)
}

fn keys(suite: SuiteId) -> (VerifyKeys, SigningKeys) {
    sig_keygen(suite, &mut stream(0)).unwrap()
}

fn kat(name: &str) -> Kat {
    all().into_iter().find(|k| k.name == name).unwrap_or_else(|| panic!("vector {name} is missing"))
}

fn field(k: &Kat, key: &str) -> Vec<u8> {
    k.bytes(key).unwrap_or_else(|| panic!("{}: field {key}", k.name))
}

/// A suite 1 set, made by hand: `sign` refuses to write under a deprecated suite.
fn classic_set(keys: &SigningKeys, key_id: Option<KeyId>, message: &[u8]) -> SigSet {
    let part = &keys.parts[0];
    let id = key_id.unwrap_or_else(|| component_key_id(part.component, &part.public));
    let signed = preimage(DOMAIN, SUITE_CLASSIC, &[(part.component, id)], message);
    let bytes = comp_sign(ED25519, &part.seed, &signed, &mut stream(0)).unwrap();
    SigSet { suite: SUITE_CLASSIC, records: vec![SigRecord { alg: ED25519, ver: 1, key_id: id, bytes }] }
}

fn unverified(reason: Reason, unchecked: Vec<AlgId>, failed: Vec<AlgId>) -> Verdict {
    Verdict::Unverified(Failure { reason, unchecked, failed })
}

// ---- vectors ----------------------------------------------------------------------------------

#[test]
fn ed25519_matches_rfc_8032() {
    for name in ["ed25519-rfc8032-7.1-1", "ed25519-rfc8032-7.1-2", "ed25519-rfc8032-7.1-3"] {
        let k = kat(name);
        let (seed, public, message, signature) = (field(&k, "secret"), field(&k, "public"), field(&k, "message"), field(&k, "signature"));
        assert_eq!(comp_public(ED25519, &seed).unwrap(), public, "{name}");
        assert_eq!(comp_sign(ED25519, &seed, &message, &mut stream(0)).unwrap(), signature, "{name}");
        assert!(comp_verify(ED25519, &public, &message, &signature), "{name}");
        let mut other = message.clone();
        other.push(0);
        assert!(!comp_verify(ED25519, &public, &other, &signature), "{name}");
        let mut bad = signature.clone();
        bad[0] ^= 1;
        assert!(!comp_verify(ED25519, &public, &message, &bad), "{name}");
        assert!(!comp_verify(ED25519, &public, &message, &signature[1..]), "{name}");
    }
}

#[test]
fn ml_dsa_key_generation_matches_acvp() {
    for (name, alg) in [("mldsa87-keygen-acvp-51", ML_DSA_87), ("mldsa87-keygen-acvp-52", ML_DSA_87), ("mldsa65-keygen-acvp-26", ML_DSA_65)] {
        let k = kat(name);
        assert_eq!(comp_public(alg, &field(&k, "seed")).unwrap(), field(&k, "pk"), "{name}");
    }
}

#[test]
fn ml_dsa_87_verification_matches_acvp_with_a_context() {
    for name in ["mldsa87-sigver-acvp-63", "mldsa87-sigver-acvp-66"] {
        let k = kat(name);
        let expected = k.text("passed") == Some("1");
        let got = mldsa_verify_ctx::<ml_dsa::MlDsa87>(&field(&k, "pk"), &field(&k, "message"), &field(&k, "context"), &field(&k, "signature"));
        assert_eq!(got, expected, "{name}");
    }
    assert_eq!(kat("mldsa87-sigver-acvp-63").text("passed"), Some("1"));
    assert_eq!(kat("mldsa87-sigver-acvp-66").text("passed"), Some("0"));
}

#[test]
fn slh_dsa_key_generation_matches_acvp() {
    for name in ["slhdsa-shake-256s-keygen-acvp-91", "slhdsa-shake-256s-keygen-acvp-92"] {
        let k = kat(name);
        let mut seed = field(&k, "sk_seed");
        seed.extend_from_slice(&field(&k, "sk_prf"));
        seed.extend_from_slice(&field(&k, "pk_seed"));
        assert_eq!(comp_public(SLH_DSA_SHAKE_256S, &seed).unwrap(), field(&k, "pk"), "{name}");
    }
}

#[test]
fn slh_dsa_verification_matches_acvp() {
    for name in ["slhdsa-shake-256s-sigver-acvp-398", "slhdsa-shake-256s-sigver-acvp-403"] {
        let k = kat(name);
        let expected = k.text("passed") == Some("1");
        assert_eq!(slh_shake_256s_verify_ctx(&field(&k, "pk"), &field(&k, "message"), &field(&k, "context"), &field(&k, "signature")), expected, "{name}");
    }
    assert_eq!(kat("slhdsa-shake-256s-sigver-acvp-398").text("passed"), Some("1"));
    assert_eq!(kat("slhdsa-shake-256s-sigver-acvp-403").text("passed"), Some("0"));
}

// ---- the preimage -----------------------------------------------------------------------------

#[test]
fn the_preimage_is_the_forges_byte_layout() {
    let id = KeyId([0xab; 16]);
    let got = preimage("dom", SUITE_STRONG_1024, &[(Component::new(ED25519, 1), id)], b"hi");
    let mut want = Vec::new();
    want.extend_from_slice(b"AZXSIG");
    want.push(1);
    want.extend_from_slice(&[0, 3]); // suite
    want.extend_from_slice(&[0, 3]); // domain length
    want.extend_from_slice(b"dom");
    want.extend_from_slice(&[0, 1]); // number of parts
    want.extend_from_slice(&[0, 1, 0, 1]); // algorithm 1, version 1
    want.extend_from_slice(&[0, 32]); // key id length
    want.extend_from_slice("ab".repeat(16).as_bytes());
    want.extend_from_slice(&2u64.to_be_bytes());
    want.extend_from_slice(b"hi");
    assert_eq!(got, want);
}

#[test]
fn the_preimage_binds_every_field() {
    let part = (Component::new(ED25519, 1), KeyId([1; 16]));
    let base = preimage("d", SUITE_STRONG_1024, &[part], b"m");
    assert_ne!(base, preimage("e", SUITE_STRONG_1024, &[part], b"m"));
    assert_ne!(base, preimage("d", SUITE_HYBRID_768, &[part], b"m"));
    assert_ne!(base, preimage("d", SUITE_STRONG_1024, &[part], b"n"));
    assert_ne!(base, preimage("d", SUITE_STRONG_1024, &[(Component::new(ED25519, 1), KeyId([2; 16]))], b"m"));
    assert_ne!(base, preimage("d", SUITE_STRONG_1024, &[(Component::new(ED25519, 2), KeyId([1; 16]))], b"m"));
    assert_ne!(base, preimage("d", SUITE_STRONG_1024, &[part, part], b"m"));
}

#[test]
fn component_key_ids_are_the_sha384_prefix() {
    let (vk, _) = keys(SUITE_STRONG_1024);
    for part in &vk.parts {
        let mut input = part.alg.0.to_be_bytes().to_vec();
        input.extend_from_slice(&part.ver.to_be_bytes());
        input.extend_from_slice(&part.public);
        let digest = sha2::Sha384::digest(&input);
        assert_eq!(part.key_id().0.as_slice(), &digest[..16]);
    }
    let mut bundle = Vec::new();
    for part in &vk.parts {
        bundle.extend_from_slice(&part.public);
    }
    assert_eq!(vk.bundle_id(), KeyId::of_bundle(SUITE_STRONG_1024, &bundle));
}

// ---- suites -----------------------------------------------------------------------------------

#[test]
fn the_default_suite_is_the_strongest_that_signs() {
    assert_eq!(default_suite(false), SUITE_STRONG_1024);
    assert_eq!(default_suite(true), SUITE_ROOT_1024);
}

#[test]
fn suite_three_signs_and_verifies_with_both_components() {
    let (vk, sk) = keys(SUITE_STRONG_1024);
    let set = sign(&policy(), &sk, DOMAIN, b"message", &mut stream(9)).unwrap();
    assert_eq!(set.suite, SUITE_STRONG_1024);
    assert_eq!(set.records.len(), 2);
    assert_eq!((set.records[0].alg, set.records[0].bytes.len()), (ED25519, 64));
    assert_eq!((set.records[1].alg, set.records[1].bytes.len()), (ML_DSA_87, 4627));
    assert_eq!(set.records[0].key_id, vk.parts[0].key_id());
    assert_eq!(verify(&policy(), &vk, DOMAIN, b"message", &set), Verdict::Verified(Verified { suite: SUITE_STRONG_1024, level: 3, post_quantum: true }));
}

#[test]
fn suite_two_signs_when_the_policy_lets_it() {
    let (vk, sk) = keys(SUITE_HYBRID_768);
    assert_eq!(match sign(&policy(), &sk, DOMAIN, b"m", &mut stream(1)).unwrap_err() {
        CryptoError::Refused(d) => d.code,
        other => panic!("{other:?}"),
    }, "suite-below-minimum");
    let mut weaker = old_policy();
    weaker.min_strength = 2;
    let set = sign(&weaker, &sk, DOMAIN, b"m", &mut stream(1)).unwrap();
    assert_eq!(set.records[1].alg, ML_DSA_65);
    assert_eq!(set.records[1].bytes.len(), 3309);
    assert_eq!(verify(&weaker, &vk, DOMAIN, b"m", &set), Verdict::Verified(Verified { suite: SUITE_HYBRID_768, level: 2, post_quantum: true }));
}

#[test]
fn suite_four_signs_with_three_components_and_a_stripped_root_signature_fails() {
    let (vk, sk) = keys(SUITE_ROOT_1024);
    assert_eq!(sk.to_bytes().len(), 32 + 32 + 96);
    let set = sign(&policy(), &sk, DOMAIN, b"root message", &mut stream(5)).unwrap();
    let sizes: Vec<usize> = set.records.iter().map(|r| r.bytes.len()).collect();
    assert_eq!(sizes, vec![64, 4627, 29792]);
    assert_eq!(verify(&policy(), &vk, DOMAIN, b"root message", &set), Verdict::Verified(Verified { suite: SUITE_ROOT_1024, level: 4, post_quantum: true }));
    let mut stripped = set.clone();
    stripped.records.pop();
    assert_eq!(verify(&policy(), &vk, DOMAIN, b"root message", &stripped), unverified(Reason::MissingComponent, vec![SLH_DSA_SHAKE_256S], vec![]));
    let mut bad = set;
    let last = bad.records.len() - 1;
    bad.records[last].bytes[100] ^= 1;
    assert_eq!(verify(&policy(), &vk, DOMAIN, b"root message", &bad), unverified(Reason::BadSignature, vec![], vec![SLH_DSA_SHAKE_256S]));
}

#[test]
fn a_changed_domain_or_message_fails_every_component() {
    let (vk, sk) = keys(SUITE_STRONG_1024);
    let set = sign(&policy(), &sk, DOMAIN, b"message", &mut stream(9)).unwrap();
    let both = unverified(Reason::BadSignature, vec![], vec![ED25519, ML_DSA_87]);
    assert_eq!(verify(&policy(), &vk, "azul/other", b"message", &set), both);
    assert_eq!(verify(&policy(), &vk, DOMAIN, b"messagf", &set), both);
    let mut one = set.clone();
    one.records[1].bytes[7] ^= 1;
    assert_eq!(verify(&policy(), &vk, DOMAIN, b"message", &one), unverified(Reason::BadSignature, vec![], vec![ML_DSA_87]));
}

#[test]
fn a_component_cannot_be_stripped_and_replayed_under_a_weaker_suite() {
    let (vk, sk) = keys(SUITE_STRONG_1024);
    let set = sign(&policy(), &sk, DOMAIN, b"message", &mut stream(9)).unwrap();
    let mut stripped = set.clone();
    stripped.records.truncate(1);
    assert_eq!(verify(&policy(), &vk, DOMAIN, b"message", &stripped), unverified(Reason::MissingComponent, vec![ML_DSA_87], vec![]));
    // The Ed25519 record alone, called a suite 1 set: its signature covers the suite 3 preimage.
    let as_classic = SigSet { suite: SUITE_CLASSIC, records: vec![set.records[0].clone()] };
    assert_eq!(verify(&old_policy(), &vk, DOMAIN, b"message", &as_classic), unverified(Reason::BadSignature, vec![], vec![ED25519]));
    // The whole set, called a suite 2 set: the ML-DSA-65 record is missing.
    let as_hybrid = SigSet { suite: SUITE_HYBRID_768, records: set.records.clone() };
    assert_eq!(verify(&old_policy(), &vk, DOMAIN, b"message", &as_hybrid), unverified(Reason::MissingComponent, vec![ML_DSA_65], vec![]));
}

#[test]
fn an_unknown_suite_a_missing_key_and_a_refusing_policy_are_each_their_own_reason() {
    let (vk, sk) = keys(SUITE_STRONG_1024);
    let set = sign(&policy(), &sk, DOMAIN, b"message", &mut stream(9)).unwrap();
    let unknown = SigSet { suite: SuiteId(77), records: set.records.clone() };
    assert_eq!(verify(&policy(), &vk, DOMAIN, b"message", &unknown), unverified(Reason::UnknownSuite, vec![], vec![]));
    let empty = SigSet { suite: SUITE_STRONG_1024, records: Vec::new() };
    assert_eq!(verify(&policy(), &vk, DOMAIN, b"message", &empty), unverified(Reason::NoSignature, vec![], vec![]));
    let no_keys: Vec<VerifyKey> = Vec::new();
    assert_eq!(verify(&policy(), &no_keys, DOMAIN, b"message", &set), unverified(Reason::UnknownKey, vec![], vec![ED25519, ML_DSA_87]));
    let mut only_root = policy();
    only_root.accept = vec![SUITE_ROOT_1024];
    assert_eq!(verify(&only_root, &vk, DOMAIN, b"message", &set), unverified(Reason::NotAccepted, vec![], vec![]));
}

#[test]
fn a_key_of_another_algorithm_is_an_unknown_key() {
    let (vk_dsa, _) = keys(SUITE_HYBRID_768);
    let (_, sk_ed) = sig_keygen(SUITE_CLASSIC, &mut stream(50)).unwrap();
    let wrong_id = vk_dsa.parts[1].key_id();
    let set = classic_set(&sk_ed, Some(wrong_id), b"message");
    assert_eq!(verify(&old_policy(), &vk_dsa, DOMAIN, b"message", &set), unverified(Reason::UnknownKey, vec![], vec![ED25519]));
}

#[test]
fn the_caps_apply_to_a_set_before_any_check() {
    let (vk, sk) = keys(SUITE_STRONG_1024);
    let set = sign(&policy(), &sk, DOMAIN, b"message", &mut stream(9)).unwrap();
    let mut many = set.clone();
    while many.records.len() <= policy().limits.max_sig_records {
        many.records.push(set.records[0].clone());
    }
    assert_eq!(verify(&policy(), &vk, DOMAIN, b"message", &many), unverified(Reason::TooLarge, vec![], vec![]));
    let mut small = policy();
    small.limits.max_message = 3;
    assert_eq!(verify(&small, &vk, DOMAIN, b"message", &set), unverified(Reason::TooLarge, vec![], vec![]));
    let mut short_domain = policy();
    short_domain.limits.max_domain = 3;
    assert_eq!(verify(&short_domain, &vk, DOMAIN, b"message", &set), unverified(Reason::TooLarge, vec![], vec![]));
    let mut small_sig = policy();
    small_sig.limits.max_signature = 100;
    assert_eq!(verify(&small_sig, &vk, DOMAIN, b"message", &set), unverified(Reason::TooLarge, vec![], vec![ML_DSA_87]));
}

#[test]
fn signing_is_capped_and_refused_by_policy_with_a_diagnostic() {
    let (_, sk3) = keys(SUITE_STRONG_1024);
    let long_domain = "d".repeat(257);
    assert_eq!(sign(&policy(), &sk3, &long_domain, b"m", &mut stream(1)).unwrap_err(), CryptoError::TooLarge { what: "domain", len: 257, max: 256 });
    let mut small = policy();
    small.limits.max_message = 3;
    assert_eq!(sign(&small, &sk3, DOMAIN, b"four", &mut stream(1)).unwrap_err(), CryptoError::TooLarge { what: "message", len: 4, max: 3 });
    let (_, sk1) = keys(SUITE_CLASSIC);
    match sign(&old_policy(), &sk1, DOMAIN, b"m", &mut stream(1)).unwrap_err() {
        CryptoError::Refused(d) => assert_eq!(d.code, "suite-deprecated"),
        other => panic!("{other:?}"),
    }
    assert_eq!(sign(&policy(), &sk3, DOMAIN, b"m", &mut SeqRng::counting(0, 10)).unwrap_err(), CryptoError::Rng);
}

#[test]
fn a_suite_without_signatures_cannot_make_keys() {
    assert_eq!(sig_keygen(SUITE_DROP, &mut stream(0)).unwrap_err(), CryptoError::Unsupported { suite: SUITE_DROP, what: "signature" });
    assert_eq!(sig_keygen(SuiteId(77), &mut stream(0)).unwrap_err(), CryptoError::UnknownSuite(77));
}

#[test]
fn signing_is_hedged_and_a_fixed_source_gives_a_fixed_signature() {
    let (vk, sk) = keys(SUITE_STRONG_1024);
    let one = sign(&policy(), &sk, DOMAIN, b"message", &mut stream(1)).unwrap();
    let again = sign(&policy(), &sk, DOMAIN, b"message", &mut stream(1)).unwrap();
    let two = sign(&policy(), &sk, DOMAIN, b"message", &mut stream(2)).unwrap();
    assert_eq!(one, again);
    assert_eq!(one.records[0], two.records[0], "Ed25519 is deterministic");
    assert_ne!(one.records[1].bytes, two.records[1].bytes, "ML-DSA mixes in fresh randomness");
    assert!(verify(&policy(), &vk, DOMAIN, b"message", &two).is_verified());
}

// ---- several sets beside one record -----------------------------------------------------------

#[test]
fn the_best_set_beside_a_record_wins_and_a_weaker_one_never_lowers_it() {
    let (vk3, sk3) = keys(SUITE_STRONG_1024);
    let (vk1, sk1) = sig_keygen(SUITE_CLASSIC, &mut stream(50)).unwrap();
    let mut dir = vk3.parts.clone();
    dir.extend(vk1.parts.clone());
    let set3 = sign(&policy(), &sk3, DOMAIN, b"message", &mut stream(9)).unwrap();
    let set1 = classic_set(&sk1, None, b"message");
    let level = |v: Verdict| match v {
        Verdict::Verified(v) => Some((v.level, v.post_quantum)),
        Verdict::Unverified(_) => None,
    };
    assert_eq!(level(verify_any(&old_policy(), &dir, DOMAIN, b"message", &[set1.clone(), set3.clone()])), Some((3, true)));
    assert_eq!(level(verify_any(&old_policy(), &dir, DOMAIN, b"message", &[set3.clone(), set1.clone()])), Some((3, true)));
    assert_eq!(level(verify_any(&old_policy(), &dir, DOMAIN, b"message", std::slice::from_ref(&set1))), Some((1, false)));
    // A broken stronger set never hides a good weaker one, and never counts for itself.
    let mut broken = set3.clone();
    broken.records[1].bytes[0] ^= 1;
    assert_eq!(level(verify_any(&old_policy(), &dir, DOMAIN, b"message", &[broken.clone(), set1.clone()])), Some((1, false)));
    assert_eq!(verify_any(&old_policy(), &dir, DOMAIN, b"message", &[broken]), unverified(Reason::BadSignature, vec![], vec![ML_DSA_87]));
    assert_eq!(verify_any(&old_policy(), &dir, DOMAIN, b"message", &[]), unverified(Reason::NoSignature, vec![], vec![]));
    // The strict policy does not read suite 1.
    assert_eq!(verify_any(&policy(), &dir, DOMAIN, b"message", &[set1]), unverified(Reason::NotAccepted, vec![], vec![]));
}

#[test]
fn a_second_set_is_added_beside_the_first() {
    let (vk3, sk3) = keys(SUITE_STRONG_1024);
    let (vk1, sk1) = sig_keygen(SUITE_CLASSIC, &mut stream(50)).unwrap();
    let mut dir = vk3.parts.clone();
    dir.extend(vk1.parts.clone());
    let sets = countersign(&policy(), vec![classic_set(&sk1, None, b"message")], &sk3, DOMAIN, b"message", &mut stream(9)).unwrap();
    assert_eq!(sets.len(), 2);
    assert_eq!(sets[0].suite, SUITE_CLASSIC, "history is not rewritten");
    assert_eq!(sets[1].suite, SUITE_STRONG_1024);
    assert!(verify_any(&old_policy(), &dir, DOMAIN, b"message", &sets).is_verified());
}

// ---- keys and the binary form -----------------------------------------------------------------

#[test]
fn signing_keys_round_trip_and_are_never_printed() {
    let (vk, sk) = keys(SUITE_STRONG_1024);
    let bytes = sk.to_bytes();
    assert_eq!(bytes.len(), 64);
    let again = SigningKeys::from_bytes(SUITE_STRONG_1024, &bytes).unwrap();
    assert_eq!(again.verify_keys(), vk);
    assert_eq!(again.suite(), SUITE_STRONG_1024);
    assert_eq!(SigningKeys::from_bytes(SUITE_STRONG_1024, &bytes[1..]).unwrap_err(), CryptoError::Malformed("sig-secret-length"));
    let mut long = bytes.to_vec();
    long.push(0);
    assert_eq!(SigningKeys::from_bytes(SUITE_STRONG_1024, &long).unwrap_err(), CryptoError::Malformed("sig-secret-length"));
    assert_eq!(SigningKeys::from_bytes(SuiteId(77), &bytes).unwrap_err(), CryptoError::UnknownSuite(77));
    assert_eq!(format!("{sk:?}"), "SigningKeys(suite 3, ..)");
}

#[test]
fn the_binary_form_round_trips_and_names_its_header() {
    let (_, sk) = keys(SUITE_STRONG_1024);
    let set = sign(&policy(), &sk, DOMAIN, b"message", &mut stream(9)).unwrap();
    let bytes = set.to_bytes();
    assert_eq!(&bytes[..3], b"AZX");
    assert_eq!(bytes[3], 2, "kind: signature set");
    assert_eq!(&bytes[5..7], &[0u8, 3]);
    assert_eq!(&bytes[7..23], &set.records[0].key_id.0);
    assert_eq!(SigSet::from_bytes(&bytes, &Limits::default()).unwrap(), set);
}

#[test]
fn a_damaged_binary_set_is_malformed_never_a_panic() {
    let (_, sk) = keys(SUITE_STRONG_1024);
    let set = sign(&policy(), &sk, DOMAIN, b"message", &mut stream(9)).unwrap();
    let bytes = set.to_bytes();
    let limits = Limits::default();
    assert_eq!(SigSet::from_bytes(&bytes[..bytes.len() - 1], &limits).unwrap_err(), CryptoError::Malformed("sigset-short"));
    assert_eq!(SigSet::from_bytes(&bytes[..24], &limits).unwrap_err(), CryptoError::Malformed("sigset-short"));
    assert_eq!(SigSet::from_bytes(&bytes[..10], &limits).unwrap_err(), CryptoError::Malformed("sigset-header"));
    let mut long = bytes.clone();
    long.push(0);
    assert_eq!(SigSet::from_bytes(&long, &limits).unwrap_err(), CryptoError::Malformed("sigset-trailing"));
    for at in 7..7 + KEY_ID_BYTES {
        let mut other = bytes.clone();
        other[at] ^= 1;
        assert_eq!(SigSet::from_bytes(&other, &limits).unwrap_err(), CryptoError::Malformed("sigset-key-id"), "byte {at}");
    }
    let mut wrong_kind = bytes.clone();
    wrong_kind[3] = 1;
    assert_eq!(SigSet::from_bytes(&wrong_kind, &limits).unwrap_err(), CryptoError::Malformed("sigset-header"));
    let mut many = bytes.clone();
    many[24..26].copy_from_slice(&17u16.to_be_bytes());
    assert_eq!(SigSet::from_bytes(&many, &limits).unwrap_err(), CryptoError::TooLarge { what: "sig-records", len: 17, max: 16 });
    // One record that claims four gigabytes.
    let mut huge = bytes[..24].to_vec();
    huge.extend_from_slice(&1u16.to_be_bytes());
    huge.extend_from_slice(&[0, 1, 0, 1]);
    huge.extend_from_slice(&[0u8; 16]);
    huge.extend_from_slice(&u32::MAX.to_be_bytes());
    assert_eq!(SigSet::from_bytes(&huge, &limits).unwrap_err(), CryptoError::TooLarge { what: "signature", len: u32::MAX as usize, max: 65536 });
}

#[test]
fn an_unknown_suite_in_a_binary_set_is_kept_and_judged_unverified() {
    let (vk, sk) = keys(SUITE_STRONG_1024);
    let mut set = sign(&policy(), &sk, DOMAIN, b"message", &mut stream(9)).unwrap();
    set.suite = SuiteId(77);
    let bytes = set.to_bytes();
    let read = SigSet::from_bytes(&bytes, &Limits::default()).unwrap();
    assert_eq!(read, set);
    assert_eq!(verify(&policy(), &vk, DOMAIN, b"message", &read), unverified(Reason::UnknownSuite, vec![], vec![]));
}
