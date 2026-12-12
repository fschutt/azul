//! Hybrid sealing: round trips, the layout, the byte specification of suite 5 written out a second
//! time from the spec (so the combiner is not only tested against itself), tampering, policy.

use super::*;
use crate::ids::ML_KEM_1024;
use crate::kem::{comp_encaps, kem_keygen};
use crate::policy::PeerRule;
use crate::registry::{SUITE_CLASSIC, SUITE_COMPAT_SSH_MLKEM768X25519, SUITE_DROP, SUITE_HYBRID_768, SUITE_ROOT_1024, SUITE_STRONG_1024};
use crate::rng::testing::SeqRng;

const NOW: u64 = 1_800_000_000;

fn keys(suite: SuiteId) -> (KemPublic, KemSecret) {
    kem_keygen(suite, &mut SeqRng::counting(0, 4096)).unwrap()
}

fn other_keys(suite: SuiteId) -> (KemPublic, KemSecret) {
    kem_keygen(suite, &mut SeqRng::counting(77, 4096)).unwrap()
}

fn stream(seed: u8) -> SeqRng {
    SeqRng::counting(seed, 4096)
}

fn policy_for(suite: SuiteId) -> Policy {
    let mut policy = Policy::strongest().at(NOW);
    if suite == SUITE_HYBRID_768 {
        policy.min_strength = 2;
        policy = policy.with_accepted(SUITE_HYBRID_768);
    }
    policy
}

fn refused_code(error: CryptoError) -> &'static str {
    match error {
        CryptoError::Refused(d) => d.code,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn every_sealing_suite_round_trips() {
    for suite in [SUITE_DROP, SUITE_STRONG_1024, SUITE_HYBRID_768] {
        let policy = policy_for(suite);
        let (public, secret) = keys(suite);
        let sealed = seal_to(&policy, &public, b"ctx", b"hello", &mut stream(100)).unwrap();
        let opened = open(&policy, &secret, b"ctx", &sealed).unwrap();
        assert_eq!(opened.as_slice(), b"hello", "suite {suite}");
    }
}

#[test]
fn empty_and_large_payloads_round_trip() {
    let policy = Policy::strongest().at(NOW);
    let (public, secret) = keys(SUITE_DROP);
    let empty = seal_to(&policy, &public, b"", b"", &mut stream(1)).unwrap();
    assert_eq!(open(&policy, &secret, b"", &empty).unwrap().len(), 0);
    let big: Vec<u8> = (0..1_048_576u32).map(|i| (i % 251) as u8).collect();
    let sealed = seal_to(&policy, &public, b"big", &big, &mut stream(2)).unwrap();
    assert_eq!(open(&policy, &secret, b"big", &sealed).unwrap().as_slice(), big.as_slice());
}

#[test]
fn suite_one_opens_but_is_never_written() {
    let (public, secret) = keys(SUITE_CLASSIC);
    let strict = Policy::strongest().at(NOW);
    let old = Policy::strongest().reading_old().at(NOW);
    assert_eq!(refused_code(seal_to(&old, &public, b"c", b"x", &mut stream(1)).unwrap_err()), "suite-deprecated");
    let envelope = seal_core(&public, b"c", b"x", &mut stream(1)).unwrap();
    assert_eq!(open(&old, &secret, b"c", &envelope).unwrap().as_slice(), b"x");
    assert_eq!(refused_code(open(&strict, &secret, b"c", &envelope).unwrap_err()), "suite-not-accepted");
    assert_eq!(envelope.len(), 24 + 32 + 24 + 4 + 1 + 16);
}

#[test]
fn the_layout_of_suite_five() {
    let policy = Policy::strongest().at(NOW);
    let (public, _) = keys(SUITE_DROP);
    let data = b"the drop";
    let envelope = seal_to(&policy, &public, b"ctx", data, &mut stream(1)).unwrap();
    let kem_len = 32 + 1568;
    assert_eq!(envelope.len(), 24 + kem_len + 24 + 4 + data.len() + 16);
    assert_eq!(&envelope[..3], b"AZX");
    assert_eq!(envelope[3], 1, "kind: envelope");
    assert_eq!(envelope[4], 1, "layout version");
    assert_eq!(&envelope[5..7], &[0u8, 5]);
    assert_eq!(&envelope[7..23], &public.key_id().0);
    assert_eq!(envelope[23], 0, "flags");
    let at = 24 + kem_len + 24;
    let ct_len = u32::from_be_bytes([envelope[at], envelope[at + 1], envelope[at + 2], envelope[at + 3]]) as usize;
    assert_eq!(ct_len, data.len() + 16);
    assert_eq!(peek(&envelope).unwrap().suite, SUITE_DROP);
    assert_eq!(suite_of(&envelope).unwrap(), (SUITE_DROP, public.key_id()));
}

#[test]
fn the_layout_of_suite_three() {
    let policy = Policy::strongest().at(NOW);
    let (public, _) = keys(SUITE_STRONG_1024);
    let envelope = seal_to(&policy, &public, b"ctx", b"abc", &mut stream(1)).unwrap();
    assert_eq!(envelope.len(), 24 + 97 + 1568 + 24 + 4 + 3 + 16);
    assert_eq!(&envelope[5..7], &[0u8, 3]);
    assert_eq!(envelope[24], 4, "the P-384 ephemeral key is an uncompressed point");
}

#[test]
fn the_randomness_is_drawn_in_the_documented_order() {
    let policy = Policy::strongest().at(NOW);
    let (public, _) = keys(SUITE_DROP);
    let mut rng = stream(1);
    seal_to(&policy, &public, b"", b"x", &mut rng).unwrap();
    assert_eq!(rng.used(), 32 + 32 + 24, "X25519 secret, ML-KEM m, nonce");
    let (public, _) = keys(SUITE_STRONG_1024);
    let mut rng = stream(1);
    seal_to(&policy, &public, b"", b"x", &mut rng).unwrap();
    assert_eq!(rng.used(), 48 + 32 + 24, "P-384 scalar, ML-KEM m, nonce");
}

#[test]
fn suite_five_matches_the_azlin_drop_byte_specification_written_out_again() {
    use chacha20poly1305::aead::{Aead, KeyInit, Payload};
    use sha2::Digest as _;

    let policy = Policy::strongest().at(NOW);
    let (public, _) = keys(SUITE_DROP);
    let ctx = b"drive-7 / drop";
    let data = b"a sealed mail";
    let bytes: Vec<u8> = (0..88u32).map(|i| (i * 3 + 101) as u8).collect();
    let envelope = seal_to(&policy, &public, ctx, data, &mut SeqRng::new(&bytes)).unwrap();

    // The specification of the mail-to-drive lane, step by step, with the crates directly.
    let x_public: [u8; 32] = public.bytes[..32].try_into().unwrap();
    let ml_kem_ek = &public.bytes[32..];
    let eph = x25519_dalek::StaticSecret::from(<[u8; 32]>::try_from(&bytes[..32]).unwrap());
    let epk = x25519_dalek::PublicKey::from(&eph);
    let ss_x25519 = eph.diffie_hellman(&x25519_dalek::PublicKey::from(x_public));
    let (kem_ct, ss_mlkem) = comp_encaps(ML_KEM_1024, ml_kem_ek, &mut SeqRng::new(&bytes[32..64])).unwrap();
    let nonce = &bytes[64..88];
    let mut ikm = Vec::new();
    ikm.extend_from_slice(&ss_mlkem);
    ikm.extend_from_slice(ss_x25519.as_bytes());
    ikm.extend_from_slice(epk.as_bytes());
    ikm.extend_from_slice(&kem_ct);
    ikm.extend_from_slice(&x_public);
    ikm.extend_from_slice(&sha2::Sha384::digest(ml_kem_ek));
    let mut key = [0u8; 32];
    hkdf::Hkdf::<sha2::Sha512>::new(Some(b"azlin-drop/1 salt"), &ikm).expand(b"azlin-drop/1 suite=5 aead-key", &mut key).unwrap();

    let mut header = b"AZX".to_vec();
    header.extend_from_slice(&[1, 1, 0, 5]);
    header.extend_from_slice(&public.key_id().0);
    header.push(0);
    assert_eq!(header.len(), 24);
    let mut aad = header.clone();
    aad.extend_from_slice(epk.as_bytes());
    aad.extend_from_slice(&kem_ct);
    aad.extend_from_slice(&(ctx.len() as u32).to_be_bytes());
    aad.extend_from_slice(ctx);
    let cipher = chacha20poly1305::XChaCha20Poly1305::new_from_slice(&key).unwrap();
    let body = cipher.encrypt(chacha20poly1305::XNonce::from_slice(nonce), Payload { msg: data, aad: &aad }).unwrap();

    let mut expected = header;
    expected.extend_from_slice(epk.as_bytes());
    expected.extend_from_slice(&kem_ct);
    expected.extend_from_slice(nonce);
    expected.extend_from_slice(&(body.len() as u32).to_be_bytes());
    expected.extend_from_slice(&body);
    assert_eq!(envelope, expected);
}

/// The vector the mail-to-drive lane wrote (`azlin-drop` 0.1, `vectors/suite5.kat`): a whole
/// sealed file from fixed inputs. The three draws are fed in order: 32, 32 and 24 bytes.
fn drop_vector() -> crate::vectors::Kat {
    crate::vectors::all().into_iter().find(|k| k.name == "azlin-drop-suite5-1").expect("the azlin-drop vector is in the data file")
}

#[test]
fn the_azlin_drop_vector_is_sealed_byte_for_byte() {
    let k = drop_vector();
    let get = |key: &str| k.bytes(key).unwrap_or_else(|| panic!("field {key}"));
    let policy = Policy::strongest().at(NOW);
    let secret = KemSecret::from_bytes(SUITE_DROP, &get("secret")).unwrap();
    let public = secret.public().unwrap();
    assert_eq!(public.bytes, get("public"));
    assert_eq!(public.key_id().0.to_vec(), get("key_id"));
    let mut draws = get("eph");
    draws.extend_from_slice(&get("kem"));
    draws.extend_from_slice(&get("nonce"));
    assert_eq!(draws.len(), 32 + 32 + 24);
    let envelope = seal_to(&policy, &public, &get("ctx"), &get("plaintext"), &mut SeqRng::new(&draws)).unwrap();
    assert_eq!(envelope, get("sealed"));
    assert_eq!(envelope.len(), get("plaintext").len() + 24 + 32 + 1568 + 24 + 4 + 16);
}

#[test]
fn the_azlin_drop_vector_opens_with_its_secret_and_only_in_its_context() {
    let k = drop_vector();
    let get = |key: &str| k.bytes(key).unwrap_or_else(|| panic!("field {key}"));
    let policy = Policy::strongest().at(NOW);
    let secret = KemSecret::from_bytes(SUITE_DROP, &get("secret")).unwrap();
    let opened = open(&policy, &secret, &get("ctx"), &get("sealed")).unwrap();
    assert_eq!(opened.as_slice(), get("plaintext").as_slice());
    assert!(open(&policy, &secret, b"drop:ffffffffffffffffffffffffffffffff", &get("sealed")).is_err());
    let mut damaged = get("sealed");
    damaged[30] ^= 1;
    assert!(open(&policy, &secret, &get("ctx"), &damaged).is_err());
}

#[test]
fn the_same_bytes_give_the_same_envelope_and_other_bytes_another() {
    let policy = Policy::strongest().at(NOW);
    let (public, _) = keys(SUITE_STRONG_1024);
    let one = seal_to(&policy, &public, b"c", b"data", &mut stream(1)).unwrap();
    let two = seal_to(&policy, &public, b"c", b"data", &mut stream(1)).unwrap();
    let three = seal_to(&policy, &public, b"c", b"data", &mut stream(2)).unwrap();
    assert_eq!(one, two);
    assert_ne!(one, three);
}

#[test]
fn the_context_is_bound_to_the_envelope() {
    let policy = Policy::strongest().at(NOW);
    let (public, secret) = keys(SUITE_DROP);
    let envelope = seal_to(&policy, &public, b"drive-1", b"x", &mut stream(1)).unwrap();
    assert_eq!(open(&policy, &secret, b"drive-2", &envelope).unwrap_err(), CryptoError::AuthFailed);
    assert_eq!(open(&policy, &secret, b"", &envelope).unwrap_err(), CryptoError::AuthFailed);
    assert!(open(&policy, &secret, b"drive-1", &envelope).is_ok());
}

#[test]
fn a_changed_byte_is_refused_wherever_it_is() {
    let policy = Policy::strongest().at(NOW);
    let (public, secret) = keys(SUITE_DROP);
    let envelope = seal_to(&policy, &public, b"c", b"payload", &mut stream(1)).unwrap();
    let flip = |at: usize| {
        let mut copy = envelope.clone();
        copy[at] ^= 1;
        open(&policy, &secret, b"c", &copy).unwrap_err()
    };
    let end = envelope.len() - 1;
    assert_eq!(flip(0), CryptoError::Malformed("envelope-magic"));
    assert_eq!(flip(3), CryptoError::Malformed("envelope-kind"));
    assert_eq!(flip(23), CryptoError::Malformed("envelope-flags"));
    assert_eq!(flip(7), CryptoError::WrongKey, "the key id");
    for at in [24, 55, 56, 1000, 1623, 1624, 1647, 1652, 1655, end] {
        assert_eq!(flip(at), CryptoError::AuthFailed, "byte {at}");
    }
    // The length field.
    assert_eq!(flip(1651), CryptoError::Malformed("envelope-length"));
}

#[test]
fn a_header_this_reader_does_not_know_is_a_clear_error() {
    let policy = Policy::strongest().at(NOW);
    let (public, secret) = keys(SUITE_DROP);
    let envelope = seal_to(&policy, &public, b"c", b"payload", &mut stream(1)).unwrap();
    let with = |edit: &dyn Fn(&mut Vec<u8>)| {
        let mut copy = envelope.clone();
        edit(&mut copy);
        open(&policy, &secret, b"c", &copy).unwrap_err()
    };
    assert_eq!(with(&|b| b[4] = 2), CryptoError::Malformed("envelope-fmt-ver"));
    assert_eq!(with(&|b| b[4] = 0), CryptoError::Malformed("envelope-fmt-ver"));
    assert_eq!(with(&|b| b[5..7].copy_from_slice(&77u16.to_be_bytes())), CryptoError::UnknownSuite(77));
    assert_eq!(with(&|b| b[5..7].copy_from_slice(&0u16.to_be_bytes())), CryptoError::UnknownSuite(0));
    assert_eq!(refused_code(with(&|b| b[5..7].copy_from_slice(&0x8001u16.to_be_bytes()))), "suite-not-accepted");
    let compat = policy.clone().with_accepted(SUITE_COMPAT_SSH_MLKEM768X25519);
    let mut copy = envelope.clone();
    copy[5..7].copy_from_slice(&0x8001u16.to_be_bytes());
    assert_eq!(open(&compat, &secret, b"c", &copy).unwrap_err(), CryptoError::Unsupported { suite: SUITE_COMPAT_SSH_MLKEM768X25519, what: "kem" });
}

#[test]
fn a_short_or_long_envelope_is_malformed_never_a_panic() {
    let policy = Policy::strongest().at(NOW);
    let (public, secret) = keys(SUITE_DROP);
    let envelope = seal_to(&policy, &public, b"c", b"payload", &mut stream(1)).unwrap();
    for len in [0, 3, 10, 23] {
        assert_eq!(open(&policy, &secret, b"c", &envelope[..len]).unwrap_err(), CryptoError::Malformed("envelope-short"), "{len}");
    }
    for len in [24, 56, 1000, 1623, 1647, 1651] {
        assert_eq!(open(&policy, &secret, b"c", &envelope[..len]).unwrap_err(), CryptoError::Malformed("envelope-short"), "{len}");
    }
    assert_eq!(open(&policy, &secret, b"c", &envelope[..envelope.len() - 1]).unwrap_err(), CryptoError::Malformed("envelope-length"));
    let mut long = envelope.clone();
    long.push(0);
    assert_eq!(open(&policy, &secret, b"c", &long).unwrap_err(), CryptoError::Malformed("envelope-length"));
}

#[test]
fn the_wrong_secret_is_named_as_the_wrong_key() {
    let policy = Policy::strongest().at(NOW);
    let (public, _) = keys(SUITE_DROP);
    let envelope = seal_to(&policy, &public, b"c", b"x", &mut stream(1)).unwrap();
    let (_, same_suite_other_key) = other_keys(SUITE_DROP);
    assert_eq!(open(&policy, &same_suite_other_key, b"c", &envelope).unwrap_err(), CryptoError::WrongKey);
    let (_, other_suite) = keys(SUITE_STRONG_1024);
    assert_eq!(open(&policy, &other_suite, b"c", &envelope).unwrap_err(), CryptoError::WrongKey);
}

#[test]
fn peek_reads_only_envelopes() {
    assert_eq!(peek(b"").unwrap_err(), CryptoError::Malformed("envelope-short"));
    let other_kind = crate::header::Header::plain(Kind::File, 1).to_bytes();
    assert_eq!(peek(&other_kind).unwrap_err(), CryptoError::Malformed("envelope-kind"));
}

#[test]
fn the_policy_decides_what_may_be_written() {
    let strict = Policy::strongest().at(NOW);
    let (public, _) = keys(SUITE_HYBRID_768);
    assert_eq!(refused_code(seal_to(&strict, &public, b"c", b"x", &mut stream(1)).unwrap_err()), "suite-below-minimum");
    let unknown = KemPublic { suite: SuiteId(77), bytes: vec![0; 10] };
    assert_eq!(seal_to(&strict, &unknown, b"c", b"x", &mut stream(1)).unwrap_err(), CryptoError::UnknownSuite(77));
    let root = KemPublic { suite: SUITE_ROOT_1024, bytes: vec![0; 10] };
    // The root suite runs now; a public key of ten bytes is not a key.
    assert_eq!(seal_to(&strict, &root, b"c", b"x", &mut stream(1)).unwrap_err(), CryptoError::Malformed("kem-public-length"));
}

#[test]
fn a_peer_rule_lets_one_peer_have_a_weaker_suite_and_the_log_says_so() {
    let (public, secret) = keys(SUITE_HYBRID_768);
    let rule = PeerRule::new("old.example", &[SUITE_HYBRID_768], &[], "the server offers nothing larger", "owner", NOW).unwrap();
    let policy = Policy::strongest().at(NOW).with_peer_rule(rule);
    let sealed = seal_to_peer(&policy, "old.example", &public, b"c", b"x", &mut stream(1)).unwrap();
    let used = sealed.weaker_by.expect("the rule was used");
    assert_eq!((used.code, used.peer.as_str(), used.suite), ("crypto-weaker-allowed", "old.example", Some(SUITE_HYBRID_768)));
    assert_eq!(refused_code(seal_to_peer(&policy, "other.example", &public, b"c", b"x", &mut stream(1)).unwrap_err()), "suite-below-minimum");
    assert_eq!(refused_code(seal_to(&policy, &public, b"c", b"x", &mut stream(1)).unwrap_err()), "suite-below-minimum");
    // Opening has no peer: the accept list decides.
    assert!(open(&policy, &secret, b"c", &sealed.bytes).is_err());
    assert_eq!(open(&policy.clone().reading_old(), &secret, b"c", &sealed.bytes).unwrap().as_slice(), b"x");
    // A strong suite for the same peer carries no badge.
    let (strong, _) = keys(SUITE_STRONG_1024);
    assert!(seal_to_peer(&policy, "old.example", &strong, b"c", b"x", &mut stream(1)).unwrap().weaker_by.is_none());
}

#[test]
fn inputs_are_capped_with_a_diagnostic() {
    let (public, secret) = keys(SUITE_DROP);
    let mut policy = Policy::strongest().at(NOW);
    policy.limits.max_plaintext = 4;
    assert_eq!(seal_to(&policy, &public, b"c", b"12345", &mut stream(1)).unwrap_err(), CryptoError::TooLarge { what: "plaintext", len: 5, max: 4 });
    let mut policy = Policy::strongest().at(NOW);
    policy.limits.max_context = 4;
    assert_eq!(seal_to(&policy, &public, b"12345", b"x", &mut stream(1)).unwrap_err(), CryptoError::TooLarge { what: "context", len: 5, max: 4 });
    let mut policy = Policy::strongest().at(NOW);
    policy.limits.max_key_bundle = 10;
    assert_eq!(seal_to(&policy, &public, b"c", b"x", &mut stream(1)).unwrap_err(), CryptoError::TooLarge { what: "key-bundle", len: 1600, max: 10 });
    let envelope = seal_to(&Policy::strongest().at(NOW), &public, b"c", b"x", &mut stream(1)).unwrap();
    let mut policy = Policy::strongest().at(NOW);
    policy.limits.max_envelope = 100;
    assert!(matches!(open(&policy, &secret, b"c", &envelope).unwrap_err(), CryptoError::TooLarge { what: "envelope", .. }));
}

#[test]
fn a_bad_public_bundle_is_refused_before_anything_is_sealed() {
    let policy = Policy::strongest().at(NOW);
    let (public, _) = keys(SUITE_DROP);
    let short = KemPublic { suite: SUITE_DROP, bytes: public.bytes[1..].to_vec() };
    assert_eq!(seal_to(&policy, &short, b"c", b"x", &mut stream(1)).unwrap_err(), CryptoError::Malformed("kem-public-length"));
    let mut rng = stream(1);
    let zero_x25519 = KemPublic { suite: SUITE_DROP, bytes: [vec![0u8; 32], public.bytes[32..].to_vec()].concat() };
    assert_eq!(seal_to(&policy, &zero_x25519, b"c", b"x", &mut rng).unwrap_err(), CryptoError::BadKey("x25519-non-contributory"));
}

#[test]
fn rewrap_moves_a_secret_to_a_new_key_and_context() {
    let policy = Policy::strongest().at(NOW);
    let (pub_a, sec_a) = keys(SUITE_DROP);
    let (pub_b, sec_b) = other_keys(SUITE_STRONG_1024);
    let envelope = seal_to(&policy, &pub_a, b"old", b"payload", &mut stream(1)).unwrap();
    let moved = rewrap(&policy, &sec_a, b"old", &envelope, &pub_b, b"new", &mut stream(2)).unwrap();
    assert_eq!(suite_of(&moved).unwrap(), (SUITE_STRONG_1024, pub_b.key_id()));
    assert_eq!(open(&policy, &sec_b, b"new", &moved).unwrap().as_slice(), b"payload");
    assert_eq!(open(&policy, &sec_b, b"old", &moved).unwrap_err(), CryptoError::AuthFailed);
    assert_eq!(rewrap(&policy, &sec_a, b"wrong", &envelope, &pub_b, b"new", &mut stream(2)).unwrap_err(), CryptoError::AuthFailed);
}
