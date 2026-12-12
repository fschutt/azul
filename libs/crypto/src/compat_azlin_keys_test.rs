//! The helpers of the Azlin envelope of suite 1 and 2: X25519 and ML-KEM-768 with a message that
//! the caller draws. Known answers: RFC 7748 section 6.1 and NIST ACVP-Server FIPS 203.

use super::*;
use crate::vectors::with_prefix;

fn array32(bytes: Vec<u8>) -> [u8; 32] {
    bytes.try_into().unwrap()
}

#[test]
fn x25519_dh_matches_rfc_7748_in_both_directions() {
    let kat = &with_prefix("x25519-rfc7748")[0];
    let alice = array32(kat.bytes("secret").unwrap());
    let alice_public = array32(kat.bytes("public").unwrap());
    let bob = array32(kat.bytes("peer_secret").unwrap());
    let bob_public = array32(kat.bytes("peer_public").unwrap());
    let shared = kat.bytes("shared").unwrap();
    assert_eq!(x25519_dh(&alice, &bob_public).unwrap().to_vec(), shared);
    assert_eq!(x25519_dh(&bob, &alice_public).unwrap().to_vec(), shared);
}

#[test]
fn x25519_dh_refuses_a_public_key_of_low_order() {
    let secret = [0x42u8; 32];
    // The points 0 and 1 have a small order: the result of the exchange is all zero.
    assert!(x25519_dh(&secret, &[0u8; 32]).is_none());
    let mut one = [0u8; 32];
    one[0] = 1;
    assert!(x25519_dh(&secret, &one).is_none());
}

#[test]
fn mlkem768_public_of_seed_matches_nist() {
    let kat = &with_prefix("mlkem768-keygen-acvp")[0];
    let mut seed = kat.bytes("d").unwrap();
    seed.extend_from_slice(&kat.bytes("z").unwrap());
    assert_eq!(seed.len(), MLKEM768_SEED_BYTES);
    let public = mlkem768_public_of_seed(&seed).unwrap();
    assert_eq!(public.len(), MLKEM768_PUBLIC_BYTES);
    assert_eq!(public, kat.bytes("ek").unwrap());
    mlkem768_check_public(&public).unwrap();
}

#[test]
fn mlkem768_encapsulate_matches_nist_and_decapsulates() {
    let kat = &with_prefix("mlkem768-encaps-acvp")[0];
    let public = kat.bytes("ek").unwrap();
    let message = array32(kat.bytes("m").unwrap());
    let (ciphertext, secret) = mlkem768_encapsulate(&public, &message).unwrap();
    assert_eq!(ciphertext, kat.bytes("c").unwrap());
    assert_eq!(ciphertext.len(), MLKEM768_CIPHERTEXT_BYTES);
    assert_eq!(secret.to_vec(), kat.bytes("k").unwrap());

    // A key pair of a seed: what one encapsulates to, the other decapsulates.
    let keygen = &with_prefix("mlkem768-keygen-acvp")[0];
    let mut seed = keygen.bytes("d").unwrap();
    seed.extend_from_slice(&keygen.bytes("z").unwrap());
    let own_public = mlkem768_public_of_seed(&seed).unwrap();
    let (own_ct, own_secret) = mlkem768_encapsulate(&own_public, &[0x5au8; 32]).unwrap();
    assert_eq!(*mlkem768_decapsulate(&seed, &own_ct).unwrap(), *own_secret);
}

#[test]
fn a_damaged_ciphertext_gives_another_secret_and_a_short_one_is_refused() {
    let keygen = &with_prefix("mlkem768-keygen-acvp")[0];
    let mut seed = keygen.bytes("d").unwrap();
    seed.extend_from_slice(&keygen.bytes("z").unwrap());
    let public = mlkem768_public_of_seed(&seed).unwrap();
    let (mut ciphertext, secret) = mlkem768_encapsulate(&public, &[3u8; 32]).unwrap();
    ciphertext[0] ^= 1;
    let other = mlkem768_decapsulate(&seed, &ciphertext).unwrap();
    assert_ne!(*other, *secret);
    assert!(mlkem768_decapsulate(&seed, &ciphertext[..MLKEM768_CIPHERTEXT_BYTES - 1]).is_err());
}

#[test]
fn a_key_that_is_none_is_refused_before_it_is_used() {
    assert!(mlkem768_check_public(&[0u8; 1183]).is_err());
    assert!(mlkem768_check_public(&[0xffu8; MLKEM768_PUBLIC_BYTES]).is_err());
    assert!(mlkem768_encapsulate(&[0xffu8; MLKEM768_PUBLIC_BYTES], &[1u8; 32]).is_err());
    assert!(mlkem768_public_of_seed(&[0u8; 63]).is_err());
}

#[test]
fn the_message_is_served_once() {
    let mut source = OneMessage { message: &[9u8; 32], used: false };
    let mut out = [0u8; 32];
    source.fill(&mut out).unwrap();
    assert_eq!(out, [9u8; 32]);
    assert!(source.fill(&mut out).is_err());
    let mut short = OneMessage { message: &[9u8; 32], used: false };
    assert!(short.fill(&mut [0u8; 31]).is_err());
}
