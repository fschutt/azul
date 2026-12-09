//! KDF and MAC: independent-implementation vectors and the domain-separation properties.

use super::*;
use crate::vectors::with_prefix;

#[test]
fn hkdf_sha512_matches_the_independent_implementation() {
    for kat in with_prefix("hkdf-sha512") {
        let okm = kat.bytes("okm").unwrap();
        let mut out = vec![0u8; okm.len()];
        hkdf_sha512(&kat.bytes("salt").unwrap(), &kat.bytes("ikm").unwrap(), &kat.bytes("info").unwrap(), &mut out).unwrap();
        assert_eq!(out, okm, "{}", kat.name);
    }
}

#[test]
fn hmac_matches_rfc4231() {
    let k = &with_prefix("hmac-sha512")[0];
    assert_eq!(mac(&k.bytes("key").unwrap(), &k.bytes("message").unwrap()).unwrap().to_vec(), k.bytes("mac").unwrap());
    let k = &with_prefix("hmac-sha256")[0];
    assert_eq!(mac_sha256(&k.bytes("key").unwrap(), &k.bytes("message").unwrap()).unwrap().to_vec(), k.bytes("mac").unwrap());
}

#[test]
fn kdf_separates_contexts_and_part_boundaries() {
    let a = Context("azul-crypto/test a");
    let b = Context("azul-crypto/test b");
    let (mut x, mut y, mut z, mut w) = ([0u8; 32], [0u8; 32], [0u8; 32], [0u8; 32]);
    kdf(&a, &[b"ab", b"c"], &mut x).unwrap();
    kdf(&a, &[b"a", b"bc"], &mut y).unwrap();
    kdf(&b, &[b"ab", b"c"], &mut z).unwrap();
    kdf(&a, &[b"ab", b"c"], &mut w).unwrap();
    assert_ne!(x, y);
    assert_ne!(x, z);
    assert_eq!(x, w);
}

#[test]
fn the_output_is_capped() {
    let mut out = vec![0u8; MAX_KDF_OUTPUT + 1];
    assert!(matches!(kdf(&Context("t"), &[b"x"], &mut out), Err(CryptoError::TooLarge { .. })));
    let mut ok = vec![0u8; MAX_KDF_OUTPUT];
    assert!(kdf(&Context("t"), &[b"x"], &mut ok).is_ok());
}

#[test]
fn blake3_modes_are_deterministic_and_separated() {
    let a = blake3_derive_key("ctx a", b"key");
    assert_eq!(*a, *blake3_derive_key("ctx a", b"key"));
    assert_ne!(*a, *blake3_derive_key("ctx b", b"key"));
    let key = [9u8; 32];
    assert_eq!(blake3_keyed(&key, b"x"), blake3_keyed(&key, b"x"));
    assert_ne!(blake3_keyed(&key, b"x"), blake3_keyed(&key, b"y"));
}
