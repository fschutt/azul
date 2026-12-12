//! What an Ed25519 public key is: a usable key, a key of small order, or no point at all.

use super::*;
use crate::vectors::decode_hex;

fn key(text: &str) -> [u8; 32] {
    decode_hex(text).unwrap().try_into().unwrap()
}

#[test]
fn a_public_key_of_rfc_8032_and_a_made_one_are_usable() {
    // RFC 8032 section 7.1, test 1.
    let rfc = key("d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a");
    assert_eq!(ed25519_public_check(&rfc), Ed25519Public::Usable);
    let pair = ed25519_from_seed(&[9u8; 32]);
    assert_eq!(ed25519_public_check(&pair.public()), Ed25519Public::Usable);
}

#[test]
fn a_point_of_small_order_is_named() {
    // The identity (order 1), the point of order 2, and the point with y = 0 (order 4).
    let mut identity = [0u8; 32];
    identity[0] = 1;
    assert_eq!(ed25519_public_check(&identity), Ed25519Public::SmallOrder);
    let order_two = key("ecffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f");
    assert_eq!(ed25519_public_check(&order_two), Ed25519Public::SmallOrder);
    assert_eq!(ed25519_public_check(&[0u8; 32]), Ed25519Public::SmallOrder);
}

#[test]
fn a_string_that_is_no_point_is_named() {
    // y = 2 has no x on the curve.
    let mut no_point = [0u8; 32];
    no_point[0] = 2;
    assert_eq!(ed25519_public_check(&no_point), Ed25519Public::NotAPoint);
}

#[test]
fn the_class_agrees_with_the_strict_verifier() {
    let pair = ed25519_from_seed(&[3u8; 32]);
    let signature = pair.sign(b"m");
    assert_eq!(ed25519_public_check(&pair.public()), Ed25519Public::Usable);
    assert!(ed25519_verify_strict(&pair.public(), b"m", &signature));
    let mut identity = [0u8; 32];
    identity[0] = 1;
    assert!(!ed25519_verify_strict(&identity, b"m", &signature));
    assert_ne!(ed25519_public_check(&identity), Ed25519Public::Usable);
}
