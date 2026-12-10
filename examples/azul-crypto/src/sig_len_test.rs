//! The length of a signature set comes from the suite: a caller that caps a signature field takes
//! it from `sigset_len`, and the number is the length of a set that `sign` makes.

use super::*;
use crate::registry::{SUITE_CLASSIC, SUITE_COMPAT_DKIM_RSA, SUITE_DROP, SUITE_HYBRID_768, SUITE_ROOT_1024, SUITE_STRONG_1024};
use crate::rng::testing::SeqRng;

fn stream() -> SeqRng {
    SeqRng::counting(0, 1 << 16)
}

#[test]
fn the_length_is_the_header_the_count_and_one_frame_and_signature_per_component() {
    // Header 24, count 2, per record 24 and the signature.
    assert_eq!(sigset_len(SUITE_CLASSIC).unwrap(), 24 + 2 + (24 + 64));
    assert_eq!(sigset_len(SUITE_HYBRID_768).unwrap(), 24 + 2 + (24 + 64) + (24 + 3309));
    assert_eq!(sigset_len(SUITE_STRONG_1024).unwrap(), 4765);
    assert_eq!(sigset_len(SUITE_ROOT_1024).unwrap(), 34_581);
}

#[test]
fn it_is_the_length_of_the_set_that_sign_makes() {
    let (_, keys) = sig_keygen(SUITE_STRONG_1024, &mut stream()).unwrap();
    let policy = Policy::strongest().at(1_800_000_000);
    let set = sign(&policy, &keys, "azul/test v1", b"a message", &mut stream()).unwrap();
    assert_eq!(set.to_bytes().len(), sigset_len(SUITE_STRONG_1024).unwrap());
}

#[test]
fn a_suite_that_does_not_sign_has_no_length() {
    assert!(matches!(sigset_len(SUITE_DROP), Err(CryptoError::Unsupported { .. })));
    assert!(matches!(sigset_len(SUITE_COMPAT_DKIM_RSA), Err(CryptoError::Unsupported { .. })));
    assert!(matches!(sigset_len(SuiteId(999)), Err(CryptoError::UnknownSuite(999))));
}

#[test]
fn the_longest_ordinary_set_is_the_one_of_suite_3_and_a_root_set_is_longer() {
    assert_eq!(sigset_len_max(), 4765);
    for suite in [SUITE_CLASSIC, SUITE_HYBRID_768, SUITE_STRONG_1024] {
        assert!(sigset_len(suite).unwrap() <= sigset_len_max());
    }
    assert!(sigset_len(SUITE_ROOT_1024).unwrap() > sigset_len_max());
}
