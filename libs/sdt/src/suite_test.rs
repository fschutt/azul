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

#[test]
fn the_public_keys_of_rfc_9180_a_1_1_come_from_the_secrets() {
    let suite = Suite::V1;
    assert_eq!(hex(&suite.slot_public(&bytes32(A11_SK_EM))), A11_PK_EM);
    assert_eq!(hex(&suite.slot_public(&bytes32(A11_SK_RM))), A11_PK_RM);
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
    let public = suite.slot_public(&secret);
    let file_key = [7u8; 32];
    let mut rng = SeqRng::counting(1, 32);
    let wrap = suite.wrap_key(&public, b"site-and-epoch", &file_key, &mut rng).unwrap();
    assert_eq!(wrap.len(), WRAP_BYTES);
    assert_eq!(*suite.unwrap_key(&secret, b"site-and-epoch", &wrap).unwrap(), file_key);
    // another secret, another info, another byte: nothing opens
    assert!(suite.unwrap_key(&bytes32(A11_SK_EM), b"site-and-epoch", &wrap).is_err());
    assert!(suite.unwrap_key(&secret, b"another site", &wrap).is_err());
    for at in [0usize, 31, 32, 79] {
        let mut broken = wrap;
        broken[at] ^= 1;
        assert!(suite.unwrap_key(&secret, b"site-and-epoch", &broken).is_err(), "byte {at}");
    }
    assert!(suite.unwrap_key(&secret, b"site-and-epoch", &wrap[..79]).is_err());
}

#[test]
fn a_recipient_key_of_low_order_is_refused_before_anything_is_sealed() {
    let suite = Suite::V1;
    let mut rng = SeqRng::counting(1, 32);
    let e = suite.wrap_key(&[0u8; 32], b"info", &[1u8; 32], &mut rng).unwrap_err();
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
    let public = suite.signer_public(&seed);
    let signature = suite.sign(&seed, b"message");
    assert!(suite.verify(&public, b"message", &signature));
    assert!(!suite.verify(&public, b"messagE", &signature));
    assert!(!suite.verify(&suite.signer_public(&[6u8; 32]), b"message", &signature));
    let mut broken = signature;
    broken[0] ^= 1;
    assert!(!suite.verify(&public, b"message", &broken));
}

#[test]
fn only_suite_one_is_known() {
    assert_eq!(Suite::from_id(1), Ok(Suite::V1));
    assert_eq!(Suite::V1.id(), 1);
    for id in [0u8, 2, 255] {
        let e = Suite::from_id(id).unwrap_err();
        assert_eq!((e.code, e.rule), ("sdt-reject-suite", 2));
    }
}
