//! The claim seal of version 1: the vector that `scripts/azlin_claim.py` (the mock token server's
//! seal) answers for `--vector`, and the refusals of the reader.

use super::*;
use crate::compat::x25519_public_of;
use crate::vectors::{decode_hex, encode_hex};

/// The claim secret is the bytes 1 to 32, the ephemeral secret 101 to 132, the nonce 201 to 212.
const SECRET: &str = "0102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f20";
const PUBLIC: &str = "07a37cbc142093c8b755dc1b10e86cb426374ad16aa853ed0bdfc0b2b86d1c7c";
const EPHEMERAL_SECRET: &str = "65666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f8081828384";
const NONCE: &str = "c9cacbcccdcecfd0d1d2d3d4";
const CHECKOUT: &[u8] = b"ck_vector";
const PLAIN: &[u8] = br#"{"drive_token":"dt_f_vector.0.claimed","drive":{"id":"d_vector"}}"#;
const SEALED: &str = "5714769d116bf76436ae74bc793d2c30ad1903c59ac5273805c7e2698b410c36c9cacbcccdcecfd0d1d2d3d439a4930f8dc38f2fa25108d44b0d675e3136a2bb60cf93d8a344f88baa35a0c70ed8d974a7a831215c87a60c8105ddee859009f8caa22e11eb91dd3b50231f2319bb02e1e9ec016f674c3553489632d217";

fn array<const N: usize>(hex: &str) -> [u8; N] {
    decode_hex(hex).unwrap().try_into().unwrap()
}

#[test]
fn the_claim_key_has_the_public_key_of_the_vector() {
    assert_eq!(encode_hex(&x25519_public_of(&array(SECRET))), PUBLIC);
}

#[test]
fn the_reader_opens_the_claim_the_token_server_made() {
    let sealed = decode_hex(SEALED).unwrap();
    assert_eq!(sealed.len(), 32 + 12 + PLAIN.len() + 16);
    let plain = open_azlin_claim_v1(&array(SECRET), CHECKOUT, &sealed).unwrap();
    assert_eq!(plain.as_slice(), PLAIN);
}

#[test]
fn the_sealer_of_the_tests_makes_the_same_bytes() {
    let sealed = legacy_seal_azlin_claim_v1(&array(EPHEMERAL_SECRET), &array(PUBLIC), &array(NONCE), CHECKOUT, PLAIN).unwrap();
    assert_eq!(encode_hex(&sealed), SEALED);
}

#[test]
fn a_claim_opens_for_its_checkout_and_its_key_only() {
    let sealed = decode_hex(SEALED).unwrap();
    for other in [&b"ck_2"[..], b"ck_vector ", b"CK_VECTOR", b""] {
        assert_eq!(open_azlin_claim_v1(&array(SECRET), other, &sealed).unwrap_err(), CryptoError::AuthFailed);
    }
    let other_secret = [7u8; 32];
    assert_eq!(open_azlin_claim_v1(&other_secret, CHECKOUT, &sealed).unwrap_err(), CryptoError::AuthFailed);
}

#[test]
fn a_changed_byte_does_not_open() {
    let sealed = decode_hex(SEALED).unwrap();
    for at in [0, 31, 32, 43, 44, sealed.len() / 2, sealed.len() - 17, sealed.len() - 1] {
        let mut changed = sealed.clone();
        changed[at] ^= 1;
        assert!(open_azlin_claim_v1(&array(SECRET), CHECKOUT, &changed).is_err(), "byte {at}");
    }
    let mut cut = sealed.clone();
    cut.pop();
    assert_eq!(open_azlin_claim_v1(&array(SECRET), CHECKOUT, &cut).unwrap_err(), CryptoError::AuthFailed);
}

#[test]
fn what_is_too_short_is_malformed() {
    for len in [0, 1, 59] {
        let bytes = vec![0u8; len];
        assert_eq!(
            open_azlin_claim_v1(&array(SECRET), CHECKOUT, &bytes).unwrap_err(),
            CryptoError::Malformed("azlin-claim-v1-length"),
            "{len} bytes"
        );
    }
}

#[test]
fn an_ephemeral_key_of_low_order_is_refused() {
    let mut zero = vec![0u8; AZLIN_CLAIM_V1_MIN_BYTES + 4];
    zero[40] = 1;
    assert_eq!(open_azlin_claim_v1(&array(SECRET), CHECKOUT, &zero).unwrap_err(), CryptoError::BadKey("x25519-non-contributory"));
    let low = [0u8; 32];
    assert_eq!(
        legacy_seal_azlin_claim_v1(&array(EPHEMERAL_SECRET), &low, &array(NONCE), CHECKOUT, PLAIN).unwrap_err(),
        CryptoError::BadKey("x25519-non-contributory")
    );
}
