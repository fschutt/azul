//! Azlin WebAuthn: the checks of a passkey's answers, made where the answer arrives (planning/architecture.md
//! 7.5, 5.9; CRYPTO-39 of the crypto audit of 2026-12-09).
//!
//! A passkey answers twice. At its registration the browser gives the credential id, the public key (as the
//! SubjectPublicKeyInfo of `getPublicKey()`, so no CBOR is read here) and the client data of type
//! `webauthn.create`. At each use it gives an assertion: the authenticator data, the client data of type
//! `webauthn.get`, and the signature over `authenticator data || SHA-256(client data)`.
//!
//! [`check_registration`] and [`verify_assertion`] check what the WebAuthn standard (Level 3, sections 7.1 and
//! 7.2) asks of a relying party: the type, the challenge and the origin of the client data, the hash of the
//! relying party id and the flags of the authenticator data, and the signature.
//!
//! The hardware key of a passkey is P-256 (ES256), and the authenticator fixes it: these checks are class D
//! (the standard names them) and use `azul_crypto::compat`. This crate names no primitive crate. A login of
//! Azlin never rests on the passkey alone: the passkey's PRF output opens the account's own key (suite 3, with
//! its ML-DSA-87 half), and that key must then sign a fresh challenge. A quantum computer that breaks P-256
//! still does not sign in.

#![forbid(unsafe_code)]

mod question;

pub use question::{AskAgain, NewPasskeyAnswer, NewPasskeyQuestion, NotConfirmed, PasskeyAnswer, PasskeyQuestion};

use azul_crypto::compat::{es256_verify_der, sha256, Rs256Key};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use subtle::ConstantTimeEq;

/// The length of an uncompressed P-256 point: `0x04 || x || y`.
pub const P256_POINT_LEN: usize = 65;
/// The SubjectPublicKeyInfo of a P-256 key, up to the point: SEQUENCE, the algorithm (id-ecPublicKey,
/// prime256v1), the BIT STRING header. Every P-256 key a browser gives starts with these 26 bytes.
const P256_SPKI_PREFIX: [u8; 26] = [
    0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01,
    0x07, 0x03, 0x42, 0x00,
];
/// The COSE id of ES256, as `getPublicKeyAlgorithm()` gives it.
pub const COSE_ES256: i64 = -7;
/// The COSE id of RS256: the keys that Windows Hello makes on computers whose security chip has RSA only.
pub const COSE_RS256: i64 = -257;
/// The fixed head of the authenticator data: the hash of the relying party id, the flags, the counter.
const AUTH_DATA_HEAD: usize = 32 + 1 + 4;
/// The longest client data that is read.
pub const MAX_CLIENT_DATA_BYTES: usize = 16 * 1024;
/// The longest authenticator data that is read (the attested credential data of a registration included).
pub const MAX_AUTH_DATA_BYTES: usize = 16 * 1024;

/// Flag "user present".
const FLAG_UP: u8 = 0x01;
/// Flag "user verified" (a PIN, a fingerprint, a face).
const FLAG_UV: u8 = 0x04;
/// Flag "backup eligible".
const FLAG_BE: u8 = 0x08;
/// Flag "backed up" (the passkey is synced).
const FLAG_BS: u8 = 0x10;

/// Why an answer of a passkey is refused. The name of each is its code for the words of an app.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum WebauthnError {
    #[error("webauthn-client-data")]
    ClientData,
    #[error("webauthn-type")]
    Type,
    #[error("webauthn-challenge")]
    Challenge,
    #[error("webauthn-origin")]
    Origin,
    #[error("webauthn-cross-origin")]
    CrossOrigin,
    #[error("webauthn-auth-data")]
    AuthData,
    #[error("webauthn-rp")]
    RelyingParty,
    #[error("webauthn-not-present")]
    NotPresent,
    #[error("webauthn-not-verified")]
    NotVerified,
    #[error("webauthn-key")]
    Key,
    #[error("webauthn-signature")]
    Signature,
}

impl WebauthnError {
    /// The code of the refusal, for the words of an app.
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            WebauthnError::ClientData => "webauthn-client-data",
            WebauthnError::Type => "webauthn-type",
            WebauthnError::Challenge => "webauthn-challenge",
            WebauthnError::Origin => "webauthn-origin",
            WebauthnError::CrossOrigin => "webauthn-cross-origin",
            WebauthnError::AuthData => "webauthn-auth-data",
            WebauthnError::RelyingParty => "webauthn-rp",
            WebauthnError::NotPresent => "webauthn-not-present",
            WebauthnError::NotVerified => "webauthn-not-verified",
            WebauthnError::Key => "webauthn-key",
            WebauthnError::Signature => "webauthn-signature",
        }
    }
}

/// What the relying party expects of an answer.
#[derive(Debug, Clone, Copy)]
pub struct Expected<'a> {
    /// The relying party id (a domain, `azlin.io`).
    pub rp_id: &'a str,
    /// The origin of the page that asked (`https://app.azlin.io`).
    pub origin: &'a str,
    /// The challenge the page was given, as bytes.
    pub challenge: &'a [u8],
    /// The person must have been verified (a PIN, a fingerprint), not only present.
    pub user_verified: bool,
}

/// What the authenticator data says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Flags {
    pub user_verified: bool,
    /// The passkey may be synced to other devices of the person.
    pub backup_eligible: bool,
    /// The passkey is synced.
    pub backed_up: bool,
    /// The counter of the authenticator; 0 when it keeps none (synced passkeys).
    pub sign_count: u32,
}

/// The P-256 point of the SubjectPublicKeyInfo `spki` (what `getPublicKey()` gives for ES256).
///
/// # Errors
///
/// [`WebauthnError::Key`] for anything else than an uncompressed P-256 key.
pub fn p256_point_of_spki(spki: &[u8]) -> Result<[u8; P256_POINT_LEN], WebauthnError> {
    let point = spki.strip_prefix(P256_SPKI_PREFIX.as_slice()).ok_or(WebauthnError::Key)?;
    let point: [u8; P256_POINT_LEN] = point.try_into().map_err(|_| WebauthnError::Key)?;
    if point[0] != 0x04 {
        return Err(WebauthnError::Key);
    }
    Ok(point)
}

/// Checks the client data `client_data_json` of an answer of type `kind` against `expected`.
fn check_client_data(client_data_json: &[u8], kind: &str, expected: &Expected<'_>) -> Result<(), WebauthnError> {
    if client_data_json.len() > MAX_CLIENT_DATA_BYTES {
        return Err(WebauthnError::ClientData);
    }
    let data: serde_json::Value = serde_json::from_slice(client_data_json).map_err(|_| WebauthnError::ClientData)?;
    let field = |name: &str| data.get(name).and_then(serde_json::Value::as_str);
    if field("type") != Some(kind) {
        return Err(WebauthnError::Type);
    }
    let challenge = field("challenge").and_then(|c| URL_SAFE_NO_PAD.decode(c).ok()).ok_or(WebauthnError::Challenge)?;
    if challenge.len() != expected.challenge.len() || !bool::from(challenge.as_slice().ct_eq(expected.challenge)) {
        return Err(WebauthnError::Challenge);
    }
    if field("origin") != Some(expected.origin) {
        return Err(WebauthnError::Origin);
    }
    if data.get("crossOrigin").and_then(serde_json::Value::as_bool) == Some(true) {
        return Err(WebauthnError::CrossOrigin);
    }
    Ok(())
}

/// Checks the head of the authenticator data `auth_data` against `expected` and reads its flags.
///
/// # Errors
///
/// [`WebauthnError::AuthData`] for data shorter than its head or too long, [`WebauthnError::RelyingParty`] for the
/// hash of another relying party, [`WebauthnError::NotPresent`] without the person's touch,
/// [`WebauthnError::NotVerified`] when `expected` asks for a verified person and the data says none.
pub fn check_auth_data(auth_data: &[u8], expected: &Expected<'_>) -> Result<Flags, WebauthnError> {
    if auth_data.len() < AUTH_DATA_HEAD || auth_data.len() > MAX_AUTH_DATA_BYTES {
        return Err(WebauthnError::AuthData);
    }
    let rp_hash = sha256(expected.rp_id.as_bytes());
    if !bool::from(auth_data[..32].ct_eq(&rp_hash)) {
        return Err(WebauthnError::RelyingParty);
    }
    let flags = auth_data[32];
    if flags & FLAG_UP == 0 {
        return Err(WebauthnError::NotPresent);
    }
    if expected.user_verified && flags & FLAG_UV == 0 {
        return Err(WebauthnError::NotVerified);
    }
    let sign_count = u32::from_be_bytes([auth_data[33], auth_data[34], auth_data[35], auth_data[36]]);
    Ok(Flags { user_verified: flags & FLAG_UV != 0, backup_eligible: flags & FLAG_BE != 0, backed_up: flags & FLAG_BS != 0, sign_count })
}

/// Checks a registration: the client data of type `webauthn.create`, the authenticator data, and that the key is
/// an ES256 key. Returns the point to keep beside the credential id, and the flags.
///
/// The attestation statement is not read: a passkey of Azlin opens a key the person already holds, it does not
/// prove which maker built the authenticator (attestation "none").
///
/// # Errors
///
/// The refusal of the first check that fails.
pub fn check_registration(
    client_data_json: &[u8],
    auth_data: &[u8],
    public_key_spki: &[u8],
    public_key_alg: i64,
    expected: &Expected<'_>,
) -> Result<([u8; P256_POINT_LEN], Flags), WebauthnError> {
    check_client_data(client_data_json, "webauthn.create", expected)?;
    let flags = check_auth_data(auth_data, expected)?;
    if public_key_alg != COSE_ES256 {
        return Err(WebauthnError::Key);
    }
    Ok((p256_point_of_spki(public_key_spki)?, flags))
}

/// An assertion as the browser gives it.
#[derive(Debug, Clone, Copy)]
pub struct Assertion<'a> {
    pub auth_data: &'a [u8],
    pub client_data_json: &'a [u8],
    /// The ES256 signature as DER, as WebAuthn carries it (for RS256 the bytes of the signature).
    pub signature_der: &'a [u8],
}

/// Verifies an assertion of the passkey whose key is `point` against `expected`. Returns the flags; a counter that
/// went backwards is for the caller to judge (synced passkeys keep 0).
///
/// # Errors
///
/// The refusal of the first check that fails.
pub fn verify_assertion(point: &[u8; P256_POINT_LEN], assertion: &Assertion<'_>, expected: &Expected<'_>) -> Result<Flags, WebauthnError> {
    check_client_data(assertion.client_data_json, "webauthn.get", expected)?;
    let flags = check_auth_data(assertion.auth_data, expected)?;
    let mut signed = Vec::with_capacity(assertion.auth_data.len() + 32);
    signed.extend_from_slice(assertion.auth_data);
    signed.extend_from_slice(&sha256(assertion.client_data_json));
    if !es256_verify_der(point, &signed, assertion.signature_der) {
        return Err(WebauthnError::Signature);
    }
    Ok(flags)
}

/// [`check_registration`] for a relying party that takes the keys of Windows Hello too: ES256 or RS256 (RSA of 2048 to 4096 bits). The key is
/// kept as its SubjectPublicKeyInfo, as `getPublicKey()` gives it, and [`verify_assertion_of`] reads from it which of the two it is.
///
/// # Errors
///
/// The refusal of the first check that fails; [`WebauthnError::Key`] for a key that is not the one its algorithm says.
pub fn check_registration_of(client_data_json: &[u8], auth_data: &[u8], public_key_spki: &[u8], public_key_alg: i64, expected: &Expected<'_>) -> Result<Flags, WebauthnError> {
    check_client_data(client_data_json, "webauthn.create", expected)?;
    let flags = check_auth_data(auth_data, expected)?;
    match public_key_alg {
        COSE_ES256 => p256_point_of_spki(public_key_spki).map(|_| flags),
        COSE_RS256 => Rs256Key::public_bits(public_key_spki).map(|_| flags).map_err(|_| WebauthnError::Key),
        _ => Err(WebauthnError::Key),
    }
}

/// [`verify_assertion`] for a key that [`check_registration_of`] took.
///
/// # Errors
///
/// The refusal of the first check that fails.
pub fn verify_assertion_of(public_key_spki: &[u8], assertion: &Assertion<'_>, expected: &Expected<'_>) -> Result<Flags, WebauthnError> {
    if let Ok(point) = p256_point_of_spki(public_key_spki) {
        return verify_assertion(&point, assertion, expected);
    }
    check_client_data(assertion.client_data_json, "webauthn.get", expected)?;
    let flags = check_auth_data(assertion.auth_data, expected)?;
    let mut signed = Vec::with_capacity(assertion.auth_data.len() + 32);
    signed.extend_from_slice(assertion.auth_data);
    signed.extend_from_slice(&sha256(assertion.client_data_json));
    if !Rs256Key::verify(public_key_spki, &signed, assertion.signature_der) {
        return Err(WebauthnError::Signature);
    }
    Ok(flags)
}

/// For whom a passkey answers: the domain it was made for, and the programs that may ask it.
#[derive(Debug, Clone, Copy)]
pub struct Party<'a> {
    /// The relying party id (a domain, `azlin.io`).
    pub rp_id: &'a str,
    /// The origins that may ask. A browser, a phone and a desktop app each name themselves in another way, so there
    /// are several.
    pub origins: &'a [String],
}

/// Whether the passkey with this key said yes to `challenge`, and a person was verified (finger, face or PIN). An
/// answer without that is refused, because every program that can reach the passkey gets one by asking.
///
/// # Errors
///
/// The refusal of the first check that fails; [`WebauthnError::Origin`] when none of the origins asked.
pub fn says_yes(public_key_spki: &[u8], assertion: &Assertion<'_>, challenge: &[u8], party: &Party<'_>) -> Result<(), WebauthnError> {
    let mut refusal = WebauthnError::Origin;
    for origin in party.origins {
        let expected = Expected { rp_id: party.rp_id, origin, challenge, user_verified: true };
        match verify_assertion_of(public_key_spki, assertion, &expected) {
            Ok(_) => return Ok(()),
            Err(WebauthnError::Origin) => {}
            Err(other) => {
                refusal = other;
                break;
            }
        }
    }
    Err(refusal)
}

/// Whether this is a public key that [`says_yes`] can check: P-256, or RSA of 2048 to 4096 bits.
///
/// # Errors
///
/// [`WebauthnError::Key`].
pub fn usable_key(public_key_spki: &[u8]) -> Result<(), WebauthnError> {
    if p256_point_of_spki(public_key_spki).is_ok() {
        return Ok(());
    }
    Rs256Key::public_bits(public_key_spki).map(|_| ()).map_err(|_| WebauthnError::Key)
}

#[cfg(test)]
#[path = "lib_test.rs"]
mod lib_test;
