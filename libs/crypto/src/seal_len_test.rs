//! The length of an envelope comes from the suite: a caller that caps a sealed field takes it from
//! `sealed_len`, and the number is the length of an envelope that `seal_to` makes.

use super::*;
use crate::kem::kem_keygen;
use crate::registry::{SUITE_COMPAT_DKIM_RSA, SUITE_DROP, SUITE_HYBRID_768, SUITE_ROOT_1024, SUITE_STRONG_1024};
use crate::rng::testing::SeqRng;

fn stream() -> SeqRng {
    SeqRng::counting(0, 1 << 16)
}

#[test]
fn the_overhead_is_the_header_the_ciphertexts_the_nonce_the_length_word_and_the_tag() {
    // Header 24, nonce 24, length word 4, tag 16, and the ciphertext of each KEM component.
    assert_eq!(sealed_len(SUITE_DROP, 0).unwrap(), 24 + 24 + 4 + 16 + (32 + 1568));
    assert_eq!(sealed_len(SUITE_HYBRID_768, 0).unwrap(), 24 + 24 + 4 + 16 + (32 + 1088));
    assert_eq!(sealed_len(SUITE_STRONG_1024, 0).unwrap(), 1733);
    assert_eq!(sealed_len(SUITE_STRONG_1024, 100).unwrap(), 1833);
    // The root suite: P-384 (97), ML-KEM-1024 (1,568) and FrodoKEM-1344-SHAKE, whose ciphertext of
    // 21,632 bytes and the 64-byte salt of the standard make 21,696.
    assert_eq!(sealed_len(SUITE_ROOT_1024, 0).unwrap(), 24 + 24 + 4 + 16 + (97 + 1568 + 21_696));
    assert_eq!(sealed_len(SUITE_ROOT_1024, 0).unwrap(), 23_429);
}

#[test]
fn it_is_the_length_of_the_envelope_that_seal_to_makes() {
    let (public, _) = kem_keygen(SUITE_STRONG_1024, &mut stream()).unwrap();
    let policy = Policy::strongest().at(1_800_000_000);
    for data_len in [0usize, 1, 32, 1000] {
        let data = vec![7u8; data_len];
        let envelope = seal_to(&policy, &public, b"ctx", &data, &mut stream()).unwrap();
        assert_eq!(envelope.len(), sealed_len(SUITE_STRONG_1024, data_len).unwrap());
    }
}

#[test]
fn it_is_the_length_of_the_envelope_of_the_root_suite_too() {
    let (public, _) = kem_keygen(SUITE_ROOT_1024, &mut SeqRng::counting(0, 4096)).unwrap();
    let policy = Policy::strongest().at(1_800_000_000);
    for data_len in [0usize, 15] {
        let data = vec![7u8; data_len];
        let envelope = seal_to(&policy, &public, b"ctx", &data, &mut SeqRng::counting(9, 4096)).unwrap();
        assert_eq!(envelope.len(), sealed_len(SUITE_ROOT_1024, data_len).unwrap());
    }
}

#[test]
fn a_suite_that_does_not_seal_has_no_length() {
    assert!(matches!(sealed_len(SUITE_COMPAT_DKIM_RSA, 0), Err(CryptoError::Unsupported { .. })));
    assert!(matches!(sealed_len(SuiteId(999), 0), Err(CryptoError::UnknownSuite(999))));
}

#[test]
fn the_largest_overhead_is_the_one_of_the_root_suite() {
    assert_eq!(sealed_overhead_max(), 23_429);
    for suite in registry::suites().iter().filter_map(|s| sealed_len(s.id, 0).ok()) {
        assert!(suite <= sealed_overhead_max());
    }
}
