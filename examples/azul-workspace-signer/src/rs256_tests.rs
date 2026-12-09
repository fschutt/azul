//! RS256 against the test vector of the design agent, and the limits of the keys.

use crate::{
    rs256::{base64_encode, Algorithm, KeyError, PrivateKey, PublicKey, DEFAULT_BITS, MAX_BITS, MIN_BITS},
    throwaway::{is_throwaway, key_one, key_two, KEY_ONE},
};

/// `vector.json` of the design agent: the exact bytes that are signed, and the signature a correct
/// signer holding `TEST_ONLY_private_key` gives (PKCS#1 v1.5 is deterministic).
pub(crate) const VECTOR_SIGNED: &str = "dkimedkey=AbCd%2B%2FEf%3D&dkimedselector=azlined1&dkimrsakey=MIIBIjAN%2B%2FBg%3D%3D&dkimselector=azlin1&dmarcpolicy=none&domain=example.org&groupId=server%2Cmail&host=sub&ip=203.0.113.7&redirect_uri=https%3A%2F%2Fworkspace.azlin.io%2Fdomainconnect%2Fdone&state=s-123";
pub(crate) const VECTOR_SIGNATURE: &str = "lp5mHBSl9EKGNCWOZlpK/6Qz6E/AuWw2yhtJPH0g788JHqdmygQeRogOpSZUH/4sF0+X3xjpkGxsTua5iCNjxsCCXgrQ8cclSGuS76/DkQgNuhZ1O/GOQiIjIqmC9CoWuiRxvRDoRfACrdtpKvihM1eImNjjcWrRnEy498MHAUK7E0elG5xbYC784xRBeOFOT2WqbKYO5FBth0s5wktGml+GGjEBr7tLN/6SzBZPrtYnlxxwXCzQHYyau0qHOo0/rW7XRaV84eAXPcYKkUFSjWYlofVgZIVBa+IBF7E2wTRk+Gnlyglc5Rs4jaU3JTXrjbA+G0ngqBWl58Yesi5o4Q==";

#[test]
fn the_test_vector_gives_exactly_the_expected_bytes() {
    let signature = key_one().sign(VECTOR_SIGNED.as_bytes()).unwrap();
    assert_eq!(base64_encode(&signature), VECTOR_SIGNATURE);
    assert_eq!(signature.len(), 256, "a 2048-bit key gives 256 bytes");
}

#[test]
fn the_public_half_verifies_the_vector_and_nothing_else() {
    let public = key_one().public();
    let signature = key_one().sign(VECTOR_SIGNED.as_bytes()).unwrap();
    assert!(public.verify(VECTOR_SIGNED.as_bytes(), &signature));
    assert!(!public.verify(b"another message", &signature));
    let mut flipped = signature.clone();
    flipped[100] ^= 1;
    assert!(!public.verify(VECTOR_SIGNED.as_bytes(), &flipped));
    assert!(!public.verify(VECTOR_SIGNED.as_bytes(), &signature[..255]), "a short signature");
    assert!(!public.verify(VECTOR_SIGNED.as_bytes(), &[]), "no signature");
    assert!(!key_two().public().verify(VECTOR_SIGNED.as_bytes(), &signature), "another key");
}

#[test]
fn the_two_throwaway_keys_are_2048_bit_keys_and_differ() {
    assert_eq!(key_one().bits(), 2048);
    assert_eq!(key_two().bits(), 2048);
    assert_ne!(key_one().public(), key_two().public());
    assert!(is_throwaway(&key_one().public()));
    assert!(is_throwaway(&key_two().public()));
    assert!(!KEY_ONE.contains("-----"), "no PEM markers in the repository");
}

#[test]
fn the_algorithm_has_a_name_for_the_app_and_a_name_for_dns() {
    assert_eq!(Algorithm::RsaSha256.wire_id(), "rsa-sha256");
    assert_eq!(Algorithm::RsaSha256.dns_id(), "RS256");
    assert_eq!(Algorithm::from_dns_id("RS256"), Some(Algorithm::RsaSha256));
    assert_eq!(Algorithm::from_dns_id("rs256"), None);
    assert_eq!(Algorithm::from_dns_id("RS512"), None);
    // the app takes the signature whose algorithm is in its list
    assert!(azworkspace_core::domain_connect::SIGNATURE_ALGORITHMS.contains(&Algorithm::RsaSha256.wire_id()));
}

#[test]
fn a_key_size_outside_the_range_is_refused_with_the_numbers() {
    assert_eq!((MIN_BITS, DEFAULT_BITS, MAX_BITS), (2048, 3072, 4096));
    for asked in [0, 512, 1024, 2047, 4097, 8192, usize::MAX] {
        assert_eq!(PrivateKey::generate(asked).unwrap_err(), KeyError::Bits { asked, min: 2048, max: 4096 });
    }
    let text = PrivateKey::generate(1024).unwrap_err().to_string();
    assert!(text.contains("1024") && text.contains("2048") && text.contains("4096"), "{text}");
}

#[test]
fn a_small_key_signs_and_verifies_but_is_not_read_back() {
    let small = PrivateKey::generate_any(1024).unwrap();
    assert_eq!(small.bits(), 1024);
    let signature = small.sign(b"message").unwrap();
    assert!(small.public().verify(b"message", &signature));
    assert_eq!(PrivateKey::from_text(&small.to_base64().unwrap()).unwrap_err(), KeyError::TooSmall { bits: 1024 });
    assert_eq!(PublicKey::from_spki_der(&small.public().to_spki_der().unwrap()).unwrap_err(), KeyError::TooSmall { bits: 1024 });
}

#[test]
fn a_key_is_read_from_base64_with_or_without_line_breaks_and_from_pem() {
    let compact = key_one().to_base64().unwrap();
    assert!(!compact.contains("-----") && !compact.contains('\n'));
    let wrapped: String = compact.as_bytes().chunks(64).map(|c| String::from_utf8_lossy(c).into_owned()).collect::<Vec<_>>().join("\n");
    let pem = format!("{0}BEGIN PRIVATE KEY{0}\n{wrapped}\n{0}END PRIVATE KEY{0}\n", "-----");
    for text in [compact.clone(), format!("  {wrapped}\n\n"), pem] {
        assert_eq!(PrivateKey::from_text(&text).unwrap().public(), key_one().public());
    }
}

#[test]
fn text_that_is_not_a_key_is_refused() {
    assert_eq!(PrivateKey::from_text("").unwrap_err(), KeyError::Unreadable);
    assert_eq!(PrivateKey::from_text("not a key").unwrap_err(), KeyError::Unreadable);
    assert_eq!(PrivateKey::from_text("AAAA").unwrap_err(), KeyError::Unreadable);
    let pem_without_body = format!("{0}BEGIN PRIVATE KEY{0}\nAAAA\n{0}END PRIVATE KEY{0}", "-----");
    assert_eq!(PrivateKey::from_text(&pem_without_body).unwrap_err(), KeyError::Unreadable);
    let cut = &KEY_ONE[..KEY_ONE.len() / 2];
    assert_eq!(PrivateKey::from_text(cut).unwrap_err(), KeyError::Unreadable);
    assert_eq!(PrivateKey::from_text(&"A".repeat(20_000)).unwrap_err(), KeyError::TooLong);
    assert_eq!(PublicKey::from_spki_der(&[]).unwrap_err(), KeyError::Unreadable);
    assert_eq!(PublicKey::from_spki_der(&[0x30, 0x03, 0x02, 0x01, 0x01]).unwrap_err(), KeyError::Unreadable);
}

#[test]
fn a_private_key_never_prints_itself() {
    let shown = format!("{:?}", key_one());
    assert!(shown.contains("2048"), "{shown}");
    assert!(!shown.contains(&KEY_ONE[40..80]), "no part of the key in the debug text");
    assert!(!shown.contains("MII"));
}
