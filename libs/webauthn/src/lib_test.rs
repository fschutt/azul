//! The checks of a passkey's answers, against answers made here with a P-256 key the way an authenticator makes them.

use azul_crypto::compat::{es256_signature_to_der, Es256Key};

use super::*;

const RP: &str = "azlin.io";
const ORIGIN: &str = "https://app.azlin.io";
const CHALLENGE: [u8; 32] = [5; 32];

fn expected() -> Expected<'static> {
    Expected { rp_id: RP, origin: ORIGIN, challenge: &CHALLENGE, user_verified: true }
}

fn key() -> Es256Key {
    Es256Key::from_secret(&[1; 32]).expect("a key")
}

fn client_data(kind: &str, challenge: &[u8], origin: &str) -> Vec<u8> {
    format!(r#"{{"type":"{kind}","challenge":"{}","origin":"{origin}","crossOrigin":false}}"#, URL_SAFE_NO_PAD.encode(challenge)).into_bytes()
}

fn auth_data(rp: &str, flags: u8, count: u32) -> Vec<u8> {
    let mut data = sha256(rp.as_bytes()).to_vec();
    data.push(flags);
    data.extend_from_slice(&count.to_be_bytes());
    data
}

fn sign(key: &Es256Key, auth: &[u8], client: &[u8]) -> Vec<u8> {
    let mut signed = auth.to_vec();
    signed.extend_from_slice(&sha256(client));
    es256_signature_to_der(&key.sign(&signed).expect("signed")).expect("der")
}

fn spki(key: &Es256Key) -> Vec<u8> {
    let mut spki = P256_SPKI_PREFIX.to_vec();
    spki.extend_from_slice(key.public_sec1());
    spki
}

#[test]
fn an_assertion_of_the_passkey_verifies_and_says_its_flags() {
    let key = key();
    let auth = auth_data(RP, FLAG_UP | FLAG_UV | FLAG_BE | FLAG_BS, 0);
    let client = client_data("webauthn.get", &CHALLENGE, ORIGIN);
    let signature = sign(&key, &auth, &client);
    let flags = verify_assertion(key.public_sec1(), &Assertion { auth_data: &auth, client_data_json: &client, signature_der: &signature }, &expected())
        .expect("verified");
    assert_eq!(flags, Flags { user_verified: true, backup_eligible: true, backed_up: true, sign_count: 0 });
}

#[test]
fn every_part_of_an_assertion_is_checked() {
    let key = key();
    let good_auth = auth_data(RP, FLAG_UP | FLAG_UV, 7);
    let good_client = client_data("webauthn.get", &CHALLENGE, ORIGIN);
    let check = |auth: &[u8], client: &[u8], signature: &[u8]| {
        verify_assertion(key.public_sec1(), &Assertion { auth_data: auth, client_data_json: client, signature_der: signature }, &expected())
    };
    let cases: Vec<(Vec<u8>, Vec<u8>, WebauthnError)> = vec![
        (good_auth.clone(), client_data("webauthn.create", &CHALLENGE, ORIGIN), WebauthnError::Type),
        (good_auth.clone(), client_data("webauthn.get", &[6; 32], ORIGIN), WebauthnError::Challenge),
        (good_auth.clone(), client_data("webauthn.get", &CHALLENGE, "https://evil.example"), WebauthnError::Origin),
        (good_auth.clone(), br#"{"type":"webauthn.get","challenge":"BQ","origin":"x","crossOrigin":true"#.to_vec(), WebauthnError::ClientData),
        (auth_data("evil.example", FLAG_UP | FLAG_UV, 7), good_client.clone(), WebauthnError::RelyingParty),
        (auth_data(RP, FLAG_UV, 7), good_client.clone(), WebauthnError::NotPresent),
        (auth_data(RP, FLAG_UP, 7), good_client.clone(), WebauthnError::NotVerified),
        (good_auth[..20].to_vec(), good_client.clone(), WebauthnError::AuthData),
    ];
    for (auth, client, refusal) in cases {
        let signature = sign(&key, &auth, &client);
        assert_eq!(check(&auth, &client, &signature).expect_err("refused"), refusal);
    }
    // a signature over other data, or of another key
    let signature = sign(&key, &auth_data(RP, FLAG_UP | FLAG_UV, 8), &good_client);
    assert_eq!(check(&good_auth, &good_client, &signature).expect_err("refused"), WebauthnError::Signature);
    let other = Es256Key::from_secret(&[2; 32]).expect("a key");
    assert_eq!(check(&good_auth, &good_client, &sign(&other, &good_auth, &good_client)).expect_err("refused"), WebauthnError::Signature);
}

#[test]
fn a_cross_origin_answer_is_refused() {
    let client = format!(r#"{{"type":"webauthn.get","challenge":"{}","origin":"{ORIGIN}","crossOrigin":true}}"#, URL_SAFE_NO_PAD.encode(CHALLENGE));
    let key = key();
    let auth = auth_data(RP, FLAG_UP | FLAG_UV, 0);
    let signature = sign(&key, &auth, client.as_bytes());
    let refused = verify_assertion(key.public_sec1(), &Assertion { auth_data: &auth, client_data_json: client.as_bytes(), signature_der: &signature }, &expected());
    assert_eq!(refused.expect_err("refused"), WebauthnError::CrossOrigin);
}

#[test]
fn a_registration_gives_the_point_of_an_es256_key_only() {
    let key = key();
    let client = client_data("webauthn.create", &CHALLENGE, ORIGIN);
    let auth = auth_data(RP, FLAG_UP | FLAG_UV, 0);
    let (point, flags) = check_registration(&client, &auth, &spki(&key), COSE_ES256, &expected()).expect("registered");
    assert_eq!(&point, key.public_sec1());
    assert!(flags.user_verified);
    assert_eq!(check_registration(&client, &auth, &spki(&key), -8, &expected()).expect_err("EdDSA"), WebauthnError::Key);
    assert_eq!(check_registration(&client, &auth, &spki(&key)[1..], COSE_ES256, &expected()).expect_err("cut"), WebauthnError::Key);
    let get = client_data("webauthn.get", &CHALLENGE, ORIGIN);
    assert_eq!(check_registration(&get, &auth, &spki(&key), COSE_ES256, &expected()).expect_err("type"), WebauthnError::Type);
}

#[test]
fn the_codes_name_the_refusals() {
    assert_eq!(WebauthnError::Signature.code(), "webauthn-signature");
    assert_eq!(WebauthnError::Signature.to_string(), WebauthnError::Signature.code());
}
