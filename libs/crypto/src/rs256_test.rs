//! RS256: the OpenSSL known-answer vector (RSASSA-PKCS1-v1_5 is deterministic, so our signature
//! must equal OpenSSL's byte for byte), key generation, the PKCS#8 and SPKI forms, the size range,
//! blinding and the refusals. Key generation is slow without optimisation: run with `--release`.

use super::*;
use crate::rng::testing::SeqRng;
use crate::rng::OsRng;
use crate::vectors::all;

fn vector(name: &str) -> crate::vectors::Kat {
    all().into_iter().find(|k| k.name == name).unwrap_or_else(|| panic!("vector {name} is missing"))
}

fn openssl() -> (Vec<u8>, Vec<u8>, Vec<u8>, Vec<u8>) {
    let k = vector("rs256-pkcs1v15-sha256-openssl-1");
    let get = |key: &str| k.bytes(key).unwrap_or_else(|| panic!("field {key}"));
    (get("pkcs8"), get("spki"), get("message"), get("signature"))
}

#[test]
fn the_signature_equals_the_one_openssl_made() {
    let (pkcs8, spki, message, signature) = openssl();
    let key = Rs256Key::from_pkcs8_der(&pkcs8).expect("the OpenSSL key loads");
    assert_eq!(key.bits(), 2048);
    assert_eq!(key.public_spki_der().unwrap(), spki);
    assert_eq!(key.sign(&message, &mut SeqRng::counting(1, 4096)).unwrap(), signature);
    assert!(Rs256Key::verify(&spki, &message, &signature));
}

#[test]
fn the_blinding_bytes_do_not_change_the_signature() {
    let (pkcs8, _spki, message, signature) = openssl();
    let key = Rs256Key::from_pkcs8_der(&pkcs8).unwrap();
    // The blinding factor is drawn below the modulus; a stream that starts above it is refused as it
    // is drawn again and again, so this seed starts low.
    assert_eq!(key.sign(&message, &mut SeqRng::counting(7, 4096)).unwrap(), signature);
    assert_eq!(key.sign(&message, &mut OsRng).unwrap(), signature);
}

#[test]
fn a_source_that_fails_fails_the_signature() {
    let (pkcs8, _spki, message, _signature) = openssl();
    let key = Rs256Key::from_pkcs8_der(&pkcs8).unwrap();
    assert_eq!(key.sign(&message, &mut SeqRng::new(&[])).unwrap_err(), CryptoError::Rng);
}

#[test]
fn a_changed_message_or_signature_or_key_does_not_verify() {
    let (_pkcs8, spki, message, signature) = openssl();
    let mut other = message.clone();
    other[0] ^= 1;
    assert!(!Rs256Key::verify(&spki, &other, &signature));
    let mut damaged = signature.clone();
    damaged[10] ^= 1;
    assert!(!Rs256Key::verify(&spki, &message, &damaged));
    assert!(!Rs256Key::verify(&spki, &message, &signature[1..]));
    assert!(!Rs256Key::verify(&spki, &message, &[]));
    let mut longer = signature.clone();
    longer.push(0);
    assert!(!Rs256Key::verify(&spki, &message, &longer));
    // A key of another pair does not verify it.
    let stranger = Rs256Key::generate(2048, &mut OsRng).unwrap();
    assert!(!Rs256Key::verify(&stranger.public_spki_der().unwrap(), &message, &signature));
}

#[test]
fn a_new_key_signs_and_verifies_and_round_trips_through_pkcs8() {
    let key = Rs256Key::generate(2048, &mut OsRng).unwrap();
    assert_eq!(key.bits(), 2048);
    let message = b"GET /v2/domainTemplates/providers/example.com/services/svc/apply?domain=a.example";
    let signature = key.sign(message, &mut OsRng).unwrap();
    assert_eq!(signature.len(), 256);
    let spki = key.public_spki_der().unwrap();
    assert!(Rs256Key::verify(&spki, message, &signature));

    let der = key.to_pkcs8_der().unwrap();
    let again = Rs256Key::from_pkcs8_der(&der).unwrap();
    assert_eq!(again.public_spki_der().unwrap(), spki);
    assert_eq!(again.sign(message, &mut OsRng).unwrap(), signature, "PKCS#1 v1.5 is deterministic");
}

#[test]
fn key_generation_draws_from_the_given_source() {
    assert_eq!(Rs256Key::generate(2048, &mut SeqRng::new(&[1, 2, 3])).unwrap_err(), CryptoError::Rng);
}

#[test]
fn the_size_range_is_enforced_with_the_numbers() {
    for bits in [0usize, 1024, 2047, 4097, 8192] {
        assert_eq!(
            Rs256Key::generate(bits, &mut OsRng).unwrap_err(),
            CryptoError::CostOutOfRange { what: "rsa-bits", value: bits as u64, min: 2048, max: 4096 },
            "{bits} bits"
        );
    }
    assert_eq!(RS256_DEFAULT_BITS, 3072);
}

#[test]
fn a_key_file_that_is_too_long_or_not_a_key_is_an_error_not_a_crash() {
    let too_long = vec![0x30u8; RS256_MAX_PKCS8_LEN + 1];
    assert_eq!(
        Rs256Key::from_pkcs8_der(&too_long).unwrap_err(),
        CryptoError::TooLarge { what: "rsa-pkcs8", len: RS256_MAX_PKCS8_LEN + 1, max: RS256_MAX_PKCS8_LEN }
    );
    for junk in [&b""[..], &[0u8; 10][..], &[0x30, 0x03, 0x02, 0x01, 0x00][..]] {
        assert_eq!(Rs256Key::from_pkcs8_der(junk).unwrap_err(), CryptoError::BadKey("rsa-pkcs8"));
    }
    // A damaged key of the right shape is refused too.
    let (mut pkcs8, _spki, _message, _signature) = openssl();
    let middle = pkcs8.len() / 2;
    pkcs8[middle] ^= 0xff;
    assert!(Rs256Key::from_pkcs8_der(&pkcs8).is_err());
}

#[test]
fn a_public_key_that_does_not_fit_gives_false() {
    let (_pkcs8, spki, message, signature) = openssl();
    assert!(!Rs256Key::verify(&[], &message, &signature));
    assert!(!Rs256Key::verify(&[0u8; 20], &message, &signature));
    assert!(!Rs256Key::verify(&vec![0x30u8; RS256_MAX_SPKI_LEN + 1], &message, &signature));
    assert!(!Rs256Key::verify(&spki[..spki.len() - 1], &message, &signature));
}

#[test]
fn a_genuine_signature_under_a_1024_bit_key_is_refused_for_the_size() {
    use rsa::pkcs8::DecodePublicKey;
    let k = vector("rs256-pkcs1v15-sha256-openssl-small-key");
    let (spki, message, signature) = (k.bytes("spki").unwrap(), k.bytes("message").unwrap(), k.bytes("signature").unwrap());
    // The signature is good: the `rsa` crate itself verifies it ...
    let key = rsa::PublicKey::from_public_key_der(&spki).unwrap();
    assert!(key.pkcs1v15_verify::<rsa::sha2::Sha256>(&message, &signature).is_ok());
    // ... and this module will not take a key of that size.
    assert!(!Rs256Key::verify(&spki, &message, &signature));
}

#[test]
fn the_key_does_not_print() {
    let (pkcs8, _spki, _message, _signature) = openssl();
    let key = Rs256Key::from_pkcs8_der(&pkcs8).unwrap();
    assert_eq!(format!("{key:?}"), "Rs256Key(..)");
}

#[test]
fn the_size_of_a_public_key_is_read_with_the_reason_for_a_refusal() {
    let (_pkcs8, spki, _message, _signature) = openssl();
    assert_eq!(Rs256Key::public_bits(&spki), Ok(2048));
    // A key under the range: the size is in the error.
    let small = vector("rs256-pkcs1v15-sha256-openssl-small-key").bytes("spki").unwrap();
    assert_eq!(
        Rs256Key::public_bits(&small),
        Err(CryptoError::CostOutOfRange { what: "rsa-bits", value: 1024, min: 2048, max: 4096 })
    );
    // Not a key, and too long.
    assert_eq!(Rs256Key::public_bits(&[]), Err(CryptoError::BadKey("rsa-spki")));
    assert_eq!(Rs256Key::public_bits(&[0u8; 20]), Err(CryptoError::BadKey("rsa-spki")));
    assert_eq!(Rs256Key::public_bits(&spki[..spki.len() - 1]), Err(CryptoError::BadKey("rsa-spki")));
    assert_eq!(
        Rs256Key::public_bits(&vec![0x30u8; RS256_MAX_SPKI_LEN + 1]),
        Err(CryptoError::TooLarge { what: "rsa-spki", len: RS256_MAX_SPKI_LEN + 1, max: RS256_MAX_SPKI_LEN })
    );
}
