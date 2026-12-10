//! The bare Ed25519 signature, HKDF-SHA-256 and the X25519 types that the AzMeet version 1 reader
//! uses. Each has a known answer from its RFC.

use super::*;
use crate::vectors::{decode_hex, encode_hex};

fn bytes<const N: usize>(text: &str) -> [u8; N] {
    decode_hex(text).unwrap().try_into().unwrap()
}

#[test]
fn an_ed25519_pair_signs_the_message_of_rfc_8032_test_1_and_the_verifier_agrees() {
    let seed: [u8; 32] = bytes("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60");
    let pair = ed25519_from_seed(&seed);
    let signature = pair.sign(b"");
    assert_eq!(
        encode_hex(&signature),
        "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b"
    );
    assert!(ed25519_verify_strict(&pair.public(), b"", &signature));
    assert!(!ed25519_verify_strict(&pair.public(), b"x", &signature), "another message");
    let mut altered = signature;
    altered[10] ^= 1;
    assert!(!ed25519_verify_strict(&pair.public(), b"", &altered), "an altered signature");
    let other = ed25519_from_seed(&[7u8; 32]);
    assert!(!ed25519_verify_strict(&other.public(), b"", &signature), "another key");
}

#[test]
fn the_strict_verifier_refuses_a_key_of_small_order_and_a_malleable_signature() {
    let zero_key = [0u8; 32];
    assert!(!ed25519_verify_strict(&zero_key, b"m", &[0u8; 64]));
    // The identity point as a key, with the identity point and a zero scalar as the signature.
    let mut identity = [0u8; 32];
    identity[0] = 1;
    let mut sig = [0u8; 64];
    sig[0] = 1;
    assert!(!ed25519_verify_strict(&identity, b"m", &sig));
    // A signature whose scalar is not reduced (S + L) is the malleable form of a good one.
    let pair = ed25519_from_seed(&[9u8; 32]);
    let good = pair.sign(b"m");
    assert!(ed25519_verify_strict(&pair.public(), b"m", &good));
    let order: [u8; 32] = bytes("edd3f55c1a631258d69cf7a2def9de1400000000000000000000000000000010");
    let mut carry = 0u16;
    let mut malleable = good;
    for i in 0..32 {
        let sum = u16::from(good[32 + i]) + u16::from(order[i]) + carry;
        malleable[32 + i] = (sum & 0xff) as u8;
        carry = sum >> 8;
    }
    assert!(!ed25519_verify_strict(&pair.public(), b"m", &malleable));
}

#[test]
fn hkdf_sha256_matches_rfc_5869_test_case_1_and_refuses_an_output_that_is_too_long() {
    let ikm = [0x0bu8; 22];
    let salt: Vec<u8> = (0u8..=0x0c).collect();
    let info: Vec<u8> = (0xf0u8..=0xf9).collect();
    let mut okm = [0u8; 42];
    hkdf_sha256(&salt, &ikm, &info, &mut okm).unwrap();
    assert_eq!(
        encode_hex(&okm),
        "3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf34007208d5b887185865"
    );
    let mut long = vec![0u8; 255 * 32 + 1];
    assert!(matches!(hkdf_sha256(&salt, &ikm, &info, &mut long), Err(CryptoError::TooLarge { .. })));
    let mut longest = vec![0u8; 255 * 32];
    assert!(hkdf_sha256(&salt, &ikm, &info, &mut longest).is_ok());
}

#[test]
fn the_x25519_types_agree_on_the_shared_secret_of_rfc_7748_section_6_1() {
    let alice = X25519Secret::from(bytes::<32>("77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a"));
    let bob = X25519Secret::from(bytes::<32>("5dab087e624a8a4b79e17f8b83800ee66f3bb1292618b6fd1c2f8b27ff88e0eb"));
    let alice_public = X25519Public::from(&alice);
    let bob_public = X25519Public::from(&bob);
    assert_eq!(encode_hex(alice_public.as_bytes()), "8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a");
    assert_eq!(encode_hex(bob_public.as_bytes()), "de9edb7d7b7dc1b4d35b61c2ece435373f8343c85b78674dadfc7e146f882b4f");
    let shared: X25519Shared = alice.diffie_hellman(&bob_public);
    assert_eq!(encode_hex(shared.as_bytes()), "4a5d9d5ba4ce2de1728e3bf480350f25e07e21c947d19e3376f09b3c1e161742");
    assert_eq!(shared.as_bytes(), bob.diffie_hellman(&alice_public).as_bytes());
    assert_eq!(x25519_public_of(&alice.to_bytes()), alice_public.to_bytes());
}

#[test]
fn sha256_matches_fips_180_for_abc_and_the_empty_message() {
    assert_eq!(encode_hex(&sha256(b"abc")), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    assert_eq!(encode_hex(&sha256(b"")), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
}

#[test]
fn a_public_key_is_usable_when_it_is_a_point_of_the_curve_and_not_of_small_order() {
    assert!(ed25519_public_usable(&ed25519_from_seed(&[9u8; 32]).public()));
    // The identity point and the zero key are of small order.
    let mut identity = [0u8; 32];
    identity[0] = 1;
    assert!(!ed25519_public_usable(&identity));
    assert!(!ed25519_public_usable(&[0u8; 32]));
    // Some small `y` has no `x`: such 32 bytes are no point of the curve.
    let no_point = (2u8..=255)
        .map(|y| {
            let mut bytes = [0u8; 32];
            bytes[0] = y;
            bytes
        })
        .find(|bytes| !ed25519_public_usable(bytes))
        .expect("some small y is no point of the curve");
    assert!(!ed25519_public_usable(&no_point));
}
