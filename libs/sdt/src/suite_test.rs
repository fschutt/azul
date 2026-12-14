use azul_crypto::rng::testing::SeqRng;

use super::*;
use crate::text::{hex, unhex};

/// RFC 9180, appendix A.1.1: DHKEM(X25519, HKDF-SHA256), HKDF-SHA256, AES-128-GCM, base mode. The
/// suite id differs from ours in the AEAD id only, so the key schedule below uses a key of 16 bytes
/// and the suite id of that appendix. The wrap itself is tested with our AES-256-GCM further down.
const A11_SUITE_ID: [u8; 10] = *b"HPKE\x00\x20\x00\x01\x00\x01";
const A11_INFO: &str = "4f6465206f6e2061204772656369616e2055726e";
const A11_SK_EM: &str = "52c4a758a802cd8b936eceea314432798d5baf2d7e9235dc084ab1b9cfa2f736";
const A11_PK_EM: &str = "37fda3567bdbd628e88668c3c8d7e97d1d1253b6d4ea6d44c150f741f1bf4431";
const A11_SK_RM: &str = "4612c550263fc8ad58375df3f557aac531d26850903e55a9f23f21d8534e8ac8";
const A11_PK_RM: &str = "3948cfe0ad1ddb695d780e59077195da6c56506b027329794ab02bca80815c4d";
const A11_SHARED: &str = "fe0e18c9f024ce43799ae393c7e8fe8fce9d218875e8227b0187c04e7d2ea1fc";
const A11_SECRET: &str = "12fff91991e93b48de37e7daddb52981084bd8aa64289c3788471d9a9712f397";
const A11_KEY: &str = "4531685d41d65f03dc48f6b8302c05b0";
const A11_BASE_NONCE: &str = "56d890e5accaaf011cff4b7d";

fn bytes32(text: &str) -> [u8; 32] {
    unhex::<32>(text).unwrap()
}

/// A random source for a test: the stream is long enough for a wrap and for a signature of suite 3.
fn rng() -> SeqRng {
    SeqRng::counting(1, 1 << 16)
}

#[test]
fn the_public_keys_of_rfc_9180_a_1_1_come_from_the_secrets() {
    let suite = Suite::V1;
    assert_eq!(hex(&suite.slot_public(&bytes32(A11_SK_EM)).unwrap()), A11_PK_EM);
    assert_eq!(hex(&suite.slot_public(&bytes32(A11_SK_RM)).unwrap()), A11_PK_RM);
}

#[test]
fn encap_and_decap_give_the_shared_secret_of_rfc_9180_a_1_1() {
    let (enc, shared) = hpke_encap(&bytes32(A11_SK_EM), &bytes32(A11_PK_RM)).unwrap();
    assert_eq!(hex(&enc), A11_PK_EM);
    assert_eq!(hex(&*shared), A11_SHARED);
    let again = hpke_decap(&enc, &bytes32(A11_SK_RM)).unwrap();
    assert_eq!(hex(&*again), A11_SHARED);
}

#[test]
fn the_key_schedule_gives_the_secret_key_and_nonce_of_rfc_9180_a_1_1() {
    let info = unhex::<20>(A11_INFO).unwrap();
    let (key, nonce, secret) = hpke_schedule_steps(&A11_SUITE_ID, &bytes32(A11_SHARED), &info, 16).unwrap();
    assert_eq!(hex(&secret), A11_SECRET);
    assert_eq!(hex(&key), A11_KEY);
    assert_eq!(hex(&nonce), A11_BASE_NONCE);
}

#[test]
fn a_wrap_opens_with_the_secret_of_its_recipient_and_with_no_other() {
    let suite = Suite::V1;
    let secret = bytes32(A11_SK_RM);
    let public = suite.slot_public(&secret).unwrap();
    let file_key = [7u8; 32];
    let mut rng = SeqRng::counting(1, 32);
    let wrap = suite.wrap_key(&public, b"site-and-epoch", &file_key, &mut rng).unwrap();
    assert_eq!(wrap.len(), WRAP_BYTES);
    assert_eq!(wrap.len(), suite.wrap_bytes());
    assert_eq!(*suite.unwrap_key(&secret, b"site-and-epoch", &wrap).unwrap(), file_key);
    // another secret, another info, another byte: nothing opens
    assert!(suite.unwrap_key(&bytes32(A11_SK_EM), b"site-and-epoch", &wrap).is_err());
    assert!(suite.unwrap_key(&secret, b"another site", &wrap).is_err());
    for at in [0usize, 31, 32, 79] {
        let mut broken = wrap.clone();
        broken[at] ^= 1;
        assert!(suite.unwrap_key(&secret, b"site-and-epoch", &broken).is_err(), "byte {at}");
    }
    assert!(suite.unwrap_key(&secret, b"site-and-epoch", &wrap[..79]).is_err());
    let mut longer = wrap.clone();
    longer.push(0);
    assert!(suite.unwrap_key(&secret, b"site-and-epoch", &longer).is_err());
}

#[test]
fn a_recipient_key_of_low_order_is_refused_before_anything_is_sealed() {
    let suite = Suite::V1;
    let mut rng = SeqRng::counting(1, 32);
    let e = suite.wrap_key(&[0u8; 32], b"info", &[1u8; 32], &mut rng).unwrap_err();
    assert_eq!(e.code, "sdt-key-recipient");
    let e = suite.wrap_key(&[1u8; 31], b"info", &[1u8; 32], &mut rng).unwrap_err();
    assert_eq!(e.code, "sdt-key-recipient");
}

#[test]
fn the_digest_is_sha_256_and_the_tree_hashes_carry_their_prefix() {
    let suite = Suite::V1;
    // SHA-256 of "abc" and of nothing (FIPS 180-2 and the empty string)
    assert_eq!(hex(&suite.digest(&[b"abc"])), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    assert_eq!(hex(&suite.digest(&[])), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    assert_eq!(suite.digest(&[b"a", b"bc"]), suite.digest(&[b"abc"]));
    assert_eq!(suite.leaf(b"abc"), suite.digest(&[&[0], b"abc"]));
    let (l, r) = (suite.leaf(b"l"), suite.leaf(b"r"));
    assert_eq!(suite.node(&l, &r), suite.digest(&[&[1], &l, &r]));
    assert_ne!(suite.leaf(b"abc"), suite.digest(&[b"abc"]));
}

#[test]
fn derive_is_hkdf_sha_256_with_label_and_context_as_the_info() {
    let suite = Suite::V1;
    let key = [9u8; 32];
    let a = suite.derive(&key, b"sdt1 block", &[&[1u8; 32]]).unwrap();
    let b = suite.derive(&key, b"sdt1 block", &[&[1u8; 16], &[1u8; 16]]).unwrap();
    assert_eq!(*a, *b, "the context is concatenated");
    assert_ne!(*a, *suite.derive(&key, b"sdt1 meta", &[&[1u8; 32]]).unwrap());
    assert_ne!(*a, *suite.derive(&key, b"sdt1 block", &[&[2u8; 32]]).unwrap());
}

#[test]
fn seal_and_open_round_trip_and_bind_the_associated_data() {
    let suite = Suite::V1;
    let key = [3u8; 32];
    let nonce = [0u8; 12];
    let sealed = suite.seal(&key, &nonce, b"ad", b"plain text").unwrap();
    assert_eq!(sealed.len(), "plain text".len() + TAG_BYTES);
    assert_eq!(&**suite.open(&key, &nonce, b"ad", &sealed).unwrap(), b"plain text");
    assert!(suite.open(&key, &nonce, b"other", &sealed).is_err());
    assert!(suite.open(&[4u8; 32], &nonce, b"ad", &sealed).is_err());
    assert!(suite.open(&key, &nonce, b"ad", &sealed[..sealed.len() - 1]).is_err());
}

#[test]
fn a_signature_checks_with_the_public_key_and_with_nothing_else() {
    let suite = Suite::V1;
    let seed = [5u8; 32];
    let public = suite.signer_public(&seed).unwrap();
    assert_eq!(public.len(), suite.signer_public_bytes());
    let signature = suite.sign(&seed, b"message", &mut rng()).unwrap();
    assert_eq!(signature.len(), suite.signature_bytes());
    assert!(suite.verify(&public, b"message", &signature));
    assert!(!suite.verify(&public, b"messagE", &signature));
    assert!(!suite.verify(&suite.signer_public(&[6u8; 32]).unwrap(), b"message", &signature));
    let mut broken = signature.clone();
    broken[0] ^= 1;
    assert!(!suite.verify(&public, b"message", &broken));
    assert!(!suite.verify(&public, b"message", &signature[..63]));
    assert!(!suite.verify(&public[..31], b"message", &signature));
}

#[test]
fn suites_one_and_three_are_known_and_no_other() {
    assert_eq!(Suite::from_id(1), Ok(Suite::V1));
    assert_eq!(Suite::from_id(3), Ok(Suite::V3));
    assert_eq!(Suite::V1.id(), 1);
    assert_eq!(Suite::V3.id(), 3);
    assert_eq!(Suite::DEFAULT, Suite::V3, "what this build makes is the strongest suite it writes");
    for id in [0u8, 2, 4, 5, 255] {
        let e = Suite::from_id(id).unwrap_err();
        assert_eq!((e.code, e.rule), ("sdt-reject-suite", 2), "suite {id}");
    }
}

#[test]
fn the_sizes_of_suite_three_are_those_of_azlin_crypto_and_those_of_suite_one_are_fixed() {
    assert_eq!(
        (Suite::V1.slot_public_bytes(), Suite::V1.wrap_bytes(), Suite::V1.signer_public_bytes(), Suite::V1.signature_bytes()),
        (32, 80, 32, 64)
    );
    // the numbers that azlin-crypto documents for its suite 3: the heads and the footers of the format are laid out from them
    assert_eq!(Suite::V3.slot_public_bytes(), 1665);
    assert_eq!(Suite::V3.wrap_bytes(), 1765);
    assert_eq!(Suite::V3.signer_public_bytes(), 2624);
    assert_eq!(Suite::V3.signature_bytes(), 4765);
    assert_eq!(Suite::of_public_len(32), Some(Suite::V1));
    assert_eq!(Suite::of_public_len(1665), Some(Suite::V3));
    for len in [0usize, 31, 33, 64, 1664, 1666, 2624] {
        assert_eq!(Suite::of_public_len(len), None, "{len} bytes");
    }
}

#[test]
fn the_slot_key_of_suite_three_is_made_from_the_secret_and_from_nothing_else() {
    let suite = Suite::V3;
    let public = suite.slot_public(&[7u8; 32]).unwrap();
    assert_eq!(public.len(), suite.slot_public_bytes());
    assert_eq!(public, suite.slot_public(&[7u8; 32]).unwrap(), "the same secret makes the same key on every computer");
    assert_ne!(public, suite.slot_public(&[8u8; 32]).unwrap());
}

#[test]
fn a_wrap_of_suite_three_opens_with_the_secret_of_its_recipient_and_with_no_other() {
    let suite = Suite::V3;
    let secret = [3u8; 32];
    let public = suite.slot_public(&secret).unwrap();
    let file_key = [7u8; 32];
    let wrap = suite.wrap_key(&public, b"site-and-epoch", &file_key, &mut rng()).unwrap();
    assert_eq!(wrap.len(), suite.wrap_bytes());
    assert_eq!(*suite.unwrap_key(&secret, b"site-and-epoch", &wrap).unwrap(), file_key);
    // another secret, another info, another byte, another length: nothing opens
    assert!(suite.unwrap_key(&[4u8; 32], b"site-and-epoch", &wrap).is_err());
    assert!(suite.unwrap_key(&secret, b"another site", &wrap).is_err());
    for at in [0usize, 10, 30, 100, 1000, 1700, 1764] {
        let mut broken = wrap.clone();
        broken[at] ^= 1;
        assert!(suite.unwrap_key(&secret, b"site-and-epoch", &broken).is_err(), "byte {at}");
    }
    assert!(suite.unwrap_key(&secret, b"site-and-epoch", &wrap[..wrap.len() - 1]).is_err());
    let mut longer = wrap.clone();
    longer.push(0);
    assert!(suite.unwrap_key(&secret, b"site-and-epoch", &longer).is_err());
    assert!(suite.unwrap_key(&secret, b"site-and-epoch", &[]).is_err());
}

#[test]
fn two_wraps_of_one_key_to_one_recipient_differ() {
    let suite = Suite::V3;
    let secret = [3u8; 32];
    let public = suite.slot_public(&secret).unwrap();
    let first = suite.wrap_key(&public, b"info", &[7u8; 32], &mut SeqRng::counting(1, 4096)).unwrap();
    let second = suite.wrap_key(&public, b"info", &[7u8; 32], &mut SeqRng::counting(100, 4096)).unwrap();
    assert_ne!(first, second);
    assert_eq!(*suite.unwrap_key(&secret, b"info", &first).unwrap(), [7u8; 32]);
    assert_eq!(*suite.unwrap_key(&secret, b"info", &second).unwrap(), [7u8; 32]);
}

#[test]
fn a_recipient_key_that_is_none_is_refused_and_so_is_a_random_source_that_fails() {
    let suite = Suite::V3;
    let code = |public: &[u8]| suite.wrap_key(public, b"info", &[1u8; 32], &mut rng()).unwrap_err().code;
    assert_eq!(code(&[]), "sdt-key-recipient");
    assert_eq!(code(&[1u8; 32]), "sdt-key-recipient", "a key of suite 1");
    assert_eq!(code(&vec![0u8; suite.slot_public_bytes()]), "sdt-key-recipient", "the right size and no key");
    assert_eq!(code(&vec![1u8; suite.slot_public_bytes() + 1]), "sdt-key-recipient");
    let public = suite.slot_public(&[3u8; 32]).unwrap();
    assert_eq!(code(&public[..public.len() - 1]), "sdt-key-recipient");
    let e = suite.wrap_key(&public, b"info", &[1u8; 32], &mut SeqRng::counting(1, 10)).unwrap_err();
    assert_eq!(e.code, "sdt-rng");
}

#[test]
fn a_wrap_of_one_suite_is_no_wrap_of_the_other() {
    let secret = [3u8; 32];
    let v1 = Suite::V1.wrap_key(&Suite::V1.slot_public(&secret).unwrap(), b"info", &[7u8; 32], &mut rng()).unwrap();
    let v3 = Suite::V3.wrap_key(&Suite::V3.slot_public(&secret).unwrap(), b"info", &[7u8; 32], &mut rng()).unwrap();
    assert!(Suite::V3.unwrap_key(&secret, b"info", &v1).is_err());
    assert!(Suite::V1.unwrap_key(&secret, b"info", &v3).is_err());
    let e = Suite::V3.wrap_key(&Suite::V1.slot_public(&secret).unwrap(), b"info", &[7u8; 32], &mut rng()).unwrap_err();
    assert_eq!(e.code, "sdt-key-recipient");
    let e = Suite::V1.wrap_key(&Suite::V3.slot_public(&secret).unwrap(), b"info", &[7u8; 32], &mut rng()).unwrap_err();
    assert_eq!(e.code, "sdt-key-recipient");
}

#[test]
fn the_symmetric_half_is_the_same_in_both_suites() {
    let key = [9u8; 32];
    let nonce = [1u8; 12];
    assert_eq!(Suite::V1.digest(&[b"abc"]), Suite::V3.digest(&[b"abc"]));
    assert_eq!(Suite::V1.leaf(b"abc"), Suite::V3.leaf(b"abc"));
    assert_eq!(*Suite::V1.derive(&key, b"sdt1 block", &[b"x"]).unwrap(), *Suite::V3.derive(&key, b"sdt1 block", &[b"x"]).unwrap());
    let sealed = Suite::V1.seal(&key, &nonce, b"ad", b"plain").unwrap();
    assert_eq!(sealed, Suite::V3.seal(&key, &nonce, b"ad", b"plain").unwrap());
    assert_eq!(&**Suite::V3.open(&key, &nonce, b"ad", &sealed).unwrap(), b"plain");
}

#[test]
fn a_signature_of_suite_three_checks_with_the_public_key_and_with_nothing_else() {
    let suite = Suite::V3;
    let seed = [5u8; 32];
    let public = suite.signer_public(&seed).unwrap();
    assert_eq!(public.len(), suite.signer_public_bytes());
    assert_eq!(public, suite.signer_public(&seed).unwrap(), "the same seed makes the same keys on every computer");
    let signature = suite.sign(&seed, b"message", &mut rng()).unwrap();
    assert_eq!(signature.len(), suite.signature_bytes());
    assert!(suite.verify(&public, b"message", &signature));
    assert!(!suite.verify(&public, b"messagE", &signature));
    assert!(!suite.verify(&suite.signer_public(&[6u8; 32]).unwrap(), b"message", &signature));
    // every part of the set is checked: its header, the id of a key, the Ed25519 signature, the ML-DSA signature
    for at in [0usize, 5, 30, 100, 2000, 4764] {
        let mut broken = signature.clone();
        broken[at] ^= 1;
        assert!(!suite.verify(&public, b"message", &broken), "byte {at}");
    }
    assert!(!suite.verify(&public, b"message", &signature[..signature.len() - 1]));
    assert!(!suite.verify(&public, b"message", &[]));
    assert!(!suite.verify(&public[..public.len() - 1], b"message", &signature));
    assert!(!suite.verify(&[], b"message", &signature));
}

#[test]
fn both_signatures_of_a_set_have_to_check() {
    // the Ed25519 half of the key and the ML-DSA half of another: the set does not verify under the mixed key
    let suite = Suite::V3;
    let first = suite.signer_public(&[5u8; 32]).unwrap();
    let second = suite.signer_public(&[6u8; 32]).unwrap();
    let signature = suite.sign(&[5u8; 32], b"message", &mut rng()).unwrap();
    let mut mixed = first.clone();
    mixed[32..].copy_from_slice(&second[32..]);
    assert!(!suite.verify(&mixed, b"message", &signature));
    let mut other = second.clone();
    other[32..].copy_from_slice(&first[32..]);
    assert!(!suite.verify(&other, b"message", &signature));
    assert!(suite.verify(&first, b"message", &signature));
}

#[test]
fn a_signature_of_one_suite_is_no_signature_of_the_other() {
    let seed = [5u8; 32];
    let v1 = Suite::V1.sign(&seed, b"message", &mut rng()).unwrap();
    let v3 = Suite::V3.sign(&seed, b"message", &mut rng()).unwrap();
    assert!(!Suite::V3.verify(&Suite::V3.signer_public(&seed).unwrap(), b"message", &v1));
    assert!(!Suite::V1.verify(&Suite::V1.signer_public(&seed).unwrap(), b"message", &v3));
    assert!(!Suite::V1.verify(&Suite::V3.signer_public(&seed).unwrap(), b"message", &v1));
}

#[test]
fn a_signature_of_suite_three_names_its_domain() {
    // the same message signed under another domain of azlin-crypto does not verify here
    let seed = [5u8; 32];
    let keys = signing_keys(&seed).unwrap();
    let policy = Policy::strongest();
    let elsewhere = sig::sign(&policy, &keys, "another domain", b"message", &mut rng()).unwrap().to_bytes();
    let public = Suite::V3.signer_public(&seed).unwrap();
    assert_eq!(elsewhere.len(), Suite::V3.signature_bytes());
    assert!(!Suite::V3.verify(&public, b"message", &elsewhere));
    let here = sig::sign(&policy, &keys, SIGNATURE_DOMAIN, b"message", &mut rng()).unwrap().to_bytes();
    assert!(Suite::V3.verify(&public, b"message", &here));
}

#[test]
fn the_id_of_a_publisher_is_the_key_for_suite_one_and_a_hash_of_the_key_for_suite_three() {
    let v1 = Suite::V1.signer_public(&[5u8; 32]).unwrap();
    assert_eq!(Suite::V1.publisher_id(&v1)[..], v1[..]);
    let v3 = Suite::V3.signer_public(&[5u8; 32]).unwrap();
    let id = Suite::V3.publisher_id(&v3);
    assert_eq!(id, Suite::V3.digest(&[b"azlin-sdt/v3 publisher", &v3]));
    assert_eq!(id, Suite::V3.publisher_id(&v3), "the same key, the same id");
    assert_ne!(id, Suite::V3.publisher_id(&Suite::V3.signer_public(&[6u8; 32]).unwrap()));
    assert_ne!(id[..], v1[..]);
    // a key that is no key of suite 1 is still given an id of 32 bytes
    assert_eq!(Suite::V1.publisher_id(&[1u8; 5]), Suite::V1.digest(&[&[1u8; 5]]));
}

#[test]
fn a_failure_of_the_random_source_is_an_sdt_rng_refusal() {
    let mut empty = SeqRng::counting(1, 0);
    let mut out = [0u8; 4];
    assert_eq!(Suite::V1.random(&mut empty, &mut out).unwrap_err().code, "sdt-rng");
    let mut some = SeqRng::counting(1, 4);
    Suite::V3.random(&mut some, &mut out).unwrap();
    assert_eq!(out, [1, 2, 3, 4]);
}
