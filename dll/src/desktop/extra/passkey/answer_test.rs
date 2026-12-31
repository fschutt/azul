//! The public key read out of an attestation object, the raw answers as results, and the Apple
//! and Windows errors as statuses. The objects are written byte by byte here, as an
//! authenticator writes them.

use super::*;

fn x() -> [u8; 32] {
    core::array::from_fn(|i| i as u8 + 1)
}

fn y() -> [u8; 32] {
    core::array::from_fn(|i| 0xff - i as u8)
}

/// A COSE EC2 key, ES256 on P-256: {1: 2, 3: -7, -1: 1, -2: x, -3: y}.
fn cose_es256() -> Vec<u8> {
    let mut key = vec![0xa5, 0x01, 0x02, 0x03, 0x26, 0x20, 0x01, 0x21, 0x58, 0x20];
    key.extend_from_slice(&x());
    key.extend_from_slice(&[0x22, 0x58, 0x20]);
    key.extend_from_slice(&y());
    key
}

/// A COSE OKP key, EdDSA on Ed25519: {1: 1, 3: -8, -1: 6, -2: x}.
fn cose_ed25519() -> Vec<u8> {
    let mut key = vec![0xa4, 0x01, 0x01, 0x03, 0x27, 0x20, 0x06, 0x21, 0x58, 0x20];
    key.extend_from_slice(&x());
    key
}

/// Authenticator data with attested credential data: the RP id hash, flags UP | UV | AT, the
/// counter, the AAGUID, the credential id `abcd` and the key.
fn auth_data(cose: &[u8]) -> Vec<u8> {
    let mut data = vec![0u8; 32];
    data.push(0x45);
    data.extend_from_slice(&[0, 0, 0, 0]);
    data.extend_from_slice(&[0u8; 16]);
    data.extend_from_slice(&[0x00, 0x04]);
    data.extend_from_slice(b"abcd");
    data.extend_from_slice(cose);
    data
}

/// An attestation object of format `none`: {"fmt": "none", "attStmt": {}, "authData": bytes}.
fn attestation(auth: &[u8]) -> Vec<u8> {
    let mut object = vec![0xa3, 0x63];
    object.extend_from_slice(b"fmt");
    object.push(0x64);
    object.extend_from_slice(b"none");
    object.push(0x67);
    object.extend_from_slice(b"attStmt");
    object.push(0xa0);
    object.push(0x68);
    object.extend_from_slice(b"authData");
    let len = u16::try_from(auth.len()).expect("short");
    object.push(0x59);
    object.extend_from_slice(&len.to_be_bytes());
    object.extend_from_slice(auth);
    object
}

#[test]
fn an_es256_key_becomes_a_p256_spki() {
    let auth = auth_data(&cose_es256());
    let object = attestation(&auth);
    assert_eq!(auth_data_of_attestation(&object), Some(auth.as_slice()));
    let (spki, alg) = public_key_of_auth_data(&auth).expect("a key");
    assert_eq!(alg, COSE_ES256);
    assert_eq!(spki.len(), 91);
    assert_eq!(&spki[..26], &P256_SPKI_PREFIX);
    assert_eq!(spki[26], 0x04);
    assert_eq!(&spki[27..59], &x());
    assert_eq!(&spki[59..], &y());
}

#[test]
fn an_eddsa_key_becomes_an_ed25519_spki() {
    let (spki, alg) = public_key_of_auth_data(&auth_data(&cose_ed25519())).expect("a key");
    assert_eq!(alg, COSE_EDDSA);
    assert_eq!(spki.len(), 44);
    assert_eq!(&spki[12..], &x());
}

#[test]
fn a_raw_registration_reads_its_key_and_keeps_the_object() {
    let auth = auth_data(&cose_es256());
    let raw = RawRegistration {
        credential_id: b"abcd".to_vec(),
        client_data_json: b"{}".to_vec(),
        attestation_object: attestation(&auth),
        attachment: PasskeyAttachment::Platform,
        prf_enabled: true,
        prf_first: Some(vec![7; 32]),
        prf_second: None,
    };
    let registration = registration(raw.clone());
    assert_eq!(registration.status, PasskeyStatus::Ok);
    assert_eq!(registration.credential_id.as_slice(), b"abcd");
    assert_eq!(registration.public_key_alg, COSE_ES256);
    assert_eq!(registration.authenticator_data.as_slice(), auth.as_slice());
    assert_eq!(registration.attestation_object.as_slice(), raw.attestation_object.as_slice());
    assert!(registration.prf_enabled);
    assert_eq!(registration.prf_first.as_ref().map(U8Vec::as_slice), Some([7u8; 32].as_slice()));
    assert!(registration.prf_second.is_none());

    let unreadable = registration_of_garbage();
    assert_eq!(unreadable.status, PasskeyStatus::Ok, "the credential stands; only the key is unknown");
    assert!(unreadable.public_key_spki.as_slice().is_empty());
    assert_eq!(unreadable.public_key_alg, 0);
}

fn registration_of_garbage() -> PasskeyRegistration {
    registration(RawRegistration { credential_id: b"id".to_vec(), attestation_object: vec![0xff, 0x00], ..RawRegistration::default() })
}

#[test]
fn malformed_cbor_is_refused_not_misread() {
    let auth = auth_data(&cose_es256());
    let object = attestation(&auth);
    assert_eq!(auth_data_of_attestation(&object[..object.len() - 1]), None, "cut short");
    assert_eq!(auth_data_of_attestation(&[0xbf]), None, "an indefinite map");
    assert_eq!(auth_data_of_attestation(&[0x80]), None, "not a map");

    let mut deep = vec![0xa2, 0x63];
    deep.extend_from_slice(b"fmt");
    deep.extend(core::iter::repeat_n(0x81, MAX_DEPTH + 4));
    deep.push(0x00);
    assert_eq!(auth_data_of_attestation(&deep), None, "nested past the limit");

    let mut no_at = auth.clone();
    no_at[32] = 0x05;
    assert_eq!(public_key_of_auth_data(&no_at), None, "no attested credential data");
    assert_eq!(public_key_of_auth_data(&auth[..60]), None, "the key cut off");

    let mut short_x = cose_es256();
    short_x[9] = 0x1f;
    assert_eq!(public_key_of_auth_data(&auth_data(&short_x)), None, "x is not 32 bytes");
}

#[test]
fn a_raw_assertion_keeps_its_fields() {
    let assertion = assertion(RawAssertion {
        credential_id: b"abcd".to_vec(),
        user_handle: b"user".to_vec(),
        client_data_json: b"{}".to_vec(),
        authenticator_data: vec![1; 37],
        signature: vec![0x30, 0x06],
        prf_first: Some(vec![1; 32]),
        prf_second: Some(vec![2; 32]),
    });
    assert_eq!(assertion.status, PasskeyStatus::Ok);
    assert_eq!(assertion.user_handle.as_slice(), b"user");
    assert_eq!(assertion.signature.as_slice(), &[0x30, 0x06]);
    assert!(assertion.prf_first.is_some() && assertion.prf_second.is_some());
    assert!(assertion.message.as_str().is_empty());
}

#[test]
fn apple_errors_are_the_statuses_a_browser_names() {
    assert_eq!(apple_status(apple_code::CANCELED, ""), PasskeyStatus::NotAllowed);
    assert_eq!(apple_status(apple_code::NOT_INTERACTIVE, ""), PasskeyStatus::NotAllowed);
    assert_eq!(apple_status(apple_code::MATCHED_EXCLUDED_CREDENTIAL, ""), PasskeyStatus::InvalidState);
    assert_eq!(apple_status(apple_code::NOT_HANDLED, ""), PasskeyStatus::NotSupported);
    assert_eq!(
        apple_status(apple_code::FAILED, "Application with identifier X is not associated with domain azlin.io"),
        PasskeyStatus::Security
    );
    assert_eq!(apple_status(apple_code::FAILED, "something else"), PasskeyStatus::Unknown);
    assert_eq!(apple_status(apple_code::UNKNOWN, ""), PasskeyStatus::Unknown);
    assert_eq!(apple_status(apple_code::INVALID_RESPONSE, ""), PasskeyStatus::Unknown);
}

#[test]
fn windows_errors_are_named_first_and_read_by_hresult_after() {
    assert_eq!(windows_status("NotAllowedError", 0), PasskeyStatus::NotAllowed);
    assert_eq!(windows_status("InvalidStateError", 0), PasskeyStatus::InvalidState);
    assert_eq!(windows_status("ConstraintError", 0), PasskeyStatus::Constraint);
    assert_eq!(windows_status("NotSupportedError", 0), PasskeyStatus::NotSupported);
    // the name wins over the HRESULT
    assert_eq!(windows_status("NotAllowedError", windows_code::NTE_EXISTS), PasskeyStatus::NotAllowed);
    assert_eq!(windows_status("UnknownError", windows_code::NTE_USER_CANCELLED), PasskeyStatus::NotAllowed);
    assert_eq!(windows_status("", windows_code::CANCELLED), PasskeyStatus::NotAllowed);
    assert_eq!(windows_status("", windows_code::NTE_EXISTS), PasskeyStatus::InvalidState);
    assert_eq!(windows_status("", windows_code::NTE_NOT_SUPPORTED), PasskeyStatus::NotSupported);
    assert_eq!(windows_status("", windows_code::E_INVALIDARG), PasskeyStatus::Type);
    assert_eq!(windows_status("UnknownError", -1), PasskeyStatus::Unknown);
}

/// webauthn.dll has one name for four codes. An app says something else for each: "cancelled", "time is up", "your passkey is on another device".
#[test]
fn windows_says_by_the_hresult_why_it_was_not_allowed() {
    for name in ["NotAllowedError", ""] {
        assert_eq!(windows_status(name, windows_code::NTE_USER_CANCELLED), PasskeyStatus::NotAllowed);
        assert_eq!(windows_status(name, windows_code::TIMEOUT), PasskeyStatus::TimedOut);
        assert_eq!(windows_status(name, windows_code::NTE_NOT_FOUND), PasskeyStatus::NoPasskey);
        assert_eq!(windows_status(name, windows_code::NTE_DEVICE_NOT_FOUND), PasskeyStatus::NoPasskey);
    }
}
