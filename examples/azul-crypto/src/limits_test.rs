//! The input caps.

use super::*;

#[test]
fn the_cap_names_the_input_and_the_numbers() {
    assert!(cap("x", 5, 5).is_ok());
    assert_eq!(cap("x", 6, 5), Err(CryptoError::TooLarge { what: "x", len: 6, max: 5 }));
}

#[test]
fn the_defaults_hold_the_largest_known_objects() {
    let l = Limits::default();
    assert!(l.max_signature >= 29_792, "SLH-DSA-SHAKE-256s signature");
    assert!(l.max_key_bundle >= 1_665 + 21_520 + 1_568, "root suite bundle");
    assert!(l.max_sig_records >= 3);
    assert!(l.max_kdf_memory_kib >= 1024 * 1024);
    assert!(l.min_new_kdf_memory_kib >= 512 * 1024);
}
