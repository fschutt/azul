//! The client data, the PRF salts, the struct versions per API version and the capabilities of
//! the Windows passkey path.

use super::*;

#[test]
fn the_client_data_is_what_a_browser_writes_for_the_relying_party() {
    let challenge: Vec<u8> = (0..16).collect();
    let created = client_data_json(Kind::Create, &challenge, "azlin.io");
    assert_eq!(
        String::from_utf8(created).unwrap(),
        r#"{"type":"webauthn.create","challenge":"AAECAwQFBgcICQoLDA0ODw","origin":"https://azlin.io","crossOrigin":false}"#
    );
    let got = client_data_json(Kind::Get, &[0xfb, 0xff, 0xfe].repeat(6), "azlin.io");
    assert_eq!(
        String::from_utf8(got).unwrap(),
        r#"{"type":"webauthn.get","challenge":"-__--__--__--__--__--__-","origin":"https://azlin.io","crossOrigin":false}"#
    );
}

#[test]
fn a_relying_party_id_is_escaped_in_the_client_data() {
    let json = String::from_utf8(client_data_json(Kind::Get, &[0; 16], "a\"b\\c\u{1}")).unwrap();
    assert!(json.contains(r#""origin":"https://a\"b\\c\u0001""#), "{json}");
}

#[test]
fn a_prf_salt_is_the_hash_webauthn_names() {
    let salt = prf_salt(b"abc");
    let hex: String = salt.iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(hex, "425507dfa7404b2fc3743ff9673c78e7b3c2f9d298b533ae2d8277203f73f4b7");
}

#[test]
fn each_api_version_gets_the_options_it_reads() {
    assert_eq!((make_credential_options_version(1), get_assertion_options_version(1)), (3, 4));
    assert_eq!((make_credential_options_version(2), get_assertion_options_version(2)), (3, 4));
    assert_eq!((make_credential_options_version(3), get_assertion_options_version(3)), (4, 5));
    assert_eq!((make_credential_options_version(4), get_assertion_options_version(4)), (5, 6));
    assert_eq!((make_credential_options_version(5), get_assertion_options_version(5)), (5, 6));
    assert_eq!((make_credential_options_version(6), get_assertion_options_version(6)), (6, 6));
    assert_eq!((make_credential_options_version(9), get_assertion_options_version(9)), (6, 6));
}

#[test]
fn prf_is_asked_for_where_the_api_can_evaluate_it() {
    assert_eq!(create_prf(3), CreatePrf::No);
    assert_eq!(create_prf(4), CreatePrf::HmacSecretExtension);
    assert_eq!(create_prf(5), CreatePrf::HmacSecretExtension);
    assert_eq!(create_prf(6), CreatePrf::EnablePrf);
    assert!(!assertion_has_hmac_secret(2) && assertion_has_hmac_secret(3));
    assert!(!attestation_has_prf_enabled(4) && attestation_has_prf_enabled(5));
    assert!(!attestation_has_transport(2) && attestation_has_transport(3));
    assert!(!attestation_has_extensions(1) && attestation_has_extensions(2));
}

#[test]
fn the_transport_names_the_attachment() {
    assert_eq!(attachment_of_transport(0), PasskeyAttachment::Any);
    assert_eq!(attachment_of_transport(0x10), PasskeyAttachment::Platform);
    assert_eq!(attachment_of_transport(0x01), PasskeyAttachment::CrossPlatform);
    assert_eq!(attachment_of_transport(0x20), PasskeyAttachment::CrossPlatform);
}

#[test]
fn capabilities_follow_the_api_version_and_windows_hello() {
    assert_eq!(capabilities_of(0, true), PasskeyCapabilities::none());
    let old = capabilities_of(3, true);
    assert!(old.platform_authenticator && old.user_verifying_platform_authenticator && !old.prf);
    let no_hello = capabilities_of(7, false);
    assert!(!no_hello.platform_authenticator && no_hello.prf);
}
