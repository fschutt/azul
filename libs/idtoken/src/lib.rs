//! Azlin idtoken: strict checking of an identity provider's ID token (planning/architecture.md 7.3, 7.6; CRYPTO-41).
//!
//! An ID token is not ours. The identity provider defines it and signs it with RS256, ES256 or EdDSA, and the provider's key is what
//! this crate checks it with. We cannot choose a suite for it, so these checks are class D and come from `azul_crypto::compat`. This
//! crate names no primitive crate. What we sign after a good token is ours and uses the roles of `azlin-crypto`.
//!
//! [`verify`] checks, in this order: the form (three parts, within the caps), the algorithm against the list of three, that the key of
//! the header is one of the provider's and is for that algorithm, the signature, and then the claims: the issuer that the admin
//! pinned, the audience, the authorised party, the end, the time it was made, and the nonce of this sign-in. A token without an
//! audience, an end or a nonce is refused, and `alg: none` is no algorithm. The error names the first check that failed.

#![forbid(unsafe_code)]

use azul_crypto::compat::{ed25519_verify_strict, es256_verify, Rs256Key, ES256_PUBLIC_LEN};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use serde_json::{Map, Value};
use subtle::ConstantTimeEq;

/// The longest ID token that is read. Providers put group lists in it, so it is generous.
pub const MAX_TOKEN_BYTES: usize = 64 * 1024;
/// The longest key set that is read.
pub const MAX_JWKS_BYTES: usize = 256 * 1024;
/// The most keys of a key set that are kept.
pub const MAX_KEYS: usize = 64;
/// How far the clock of the provider may be off, in seconds.
pub const LEEWAY_SECONDS: u64 = 120;

/// Why a token is refused. The name of each is its code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum IdTokenError {
    #[error("idtoken-form")]
    Form,
    #[error("idtoken-keys")]
    Keys,
    #[error("idtoken-algorithm")]
    Algorithm,
    /// The key that the header names is not in the set: the set may be old, so the caller may fetch it once more.
    #[error("idtoken-unknown-key")]
    UnknownKey,
    #[error("idtoken-signature")]
    Signature,
    #[error("idtoken-issuer")]
    Issuer,
    #[error("idtoken-audience")]
    Audience,
    #[error("idtoken-expired")]
    Expired,
    #[error("idtoken-future")]
    Future,
    #[error("idtoken-nonce")]
    Nonce,
    #[error("idtoken-subject")]
    Subject,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Algorithm {
    Rs256,
    Es256,
    EdDsa,
}

impl Algorithm {
    fn named(name: &str) -> Option<Algorithm> {
        match name {
            "RS256" => Some(Algorithm::Rs256),
            "ES256" => Some(Algorithm::Es256),
            "EdDSA" => Some(Algorithm::EdDsa),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
enum Public {
    /// The SubjectPublicKeyInfo of an RSA key.
    Rsa(Vec<u8>),
    P256([u8; ES256_PUBLIC_LEN]),
    Ed25519([u8; 32]),
}

#[derive(Debug, Clone)]
struct Key {
    id: Option<String>,
    public: Public,
}

impl Key {
    fn fits(&self, algorithm: Algorithm) -> bool {
        matches!((&self.public, algorithm), (Public::Rsa(_), Algorithm::Rs256) | (Public::P256(_), Algorithm::Es256) | (Public::Ed25519(_), Algorithm::EdDsa))
    }

    fn verifies(&self, message: &[u8], signature: &[u8]) -> bool {
        match &self.public {
            Public::Rsa(spki) => Rs256Key::verify(spki, message, signature),
            Public::P256(point) => es256_verify(point, message, signature),
            Public::Ed25519(public) => signature.try_into().is_ok_and(|signature: &[u8; 64]| ed25519_verify_strict(public, message, signature)),
        }
    }
}

/// The keys of a provider that this crate can use (`jwks_uri`).
#[derive(Debug, Clone, Default)]
pub struct KeySet {
    keys: Vec<Key>,
}

impl KeySet {
    /// Reads a JWK set. A key of another type, for encryption, or of a form that is not read is left out.
    ///
    /// # Errors
    ///
    /// [`IdTokenError::Keys`] for text that is no key set, one over the cap, and a set with no key that can be used.
    pub fn parse(bytes: &[u8]) -> Result<KeySet, IdTokenError> {
        if bytes.len() > MAX_JWKS_BYTES {
            return Err(IdTokenError::Keys);
        }
        let set: Value = serde_json::from_slice(bytes).map_err(|_| IdTokenError::Keys)?;
        let list = set.get("keys").and_then(Value::as_array).ok_or(IdTokenError::Keys)?;
        let keys: Vec<Key> = list.iter().filter_map(key_of).take(MAX_KEYS).collect();
        if keys.is_empty() {
            return Err(IdTokenError::Keys);
        }
        Ok(KeySet { keys })
    }
}

fn bytes_of(jwk: &Value, name: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(jwk.get(name)?.as_str()?).ok()
}

fn key_of(jwk: &Value) -> Option<Key> {
    let text = |name: &str| jwk.get(name).and_then(Value::as_str);
    if text("use").is_some_and(|word| word != "sig") {
        return None;
    }
    let public = match (text("kty")?, text("crv")) {
        ("RSA", _) if text("alg").is_none_or(|alg| alg == "RS256") => {
            let spki = rsa_spki(&bytes_of(jwk, "n")?, &bytes_of(jwk, "e")?)?;
            Rs256Key::public_bits(&spki).ok()?;
            Public::Rsa(spki)
        }
        ("EC", Some("P-256")) => {
            let (x, y) = (bytes_of(jwk, "x")?, bytes_of(jwk, "y")?);
            if x.len() != 32 || y.len() != 32 {
                return None;
            }
            let mut point = [4u8; ES256_PUBLIC_LEN];
            point[1..33].copy_from_slice(&x);
            point[33..].copy_from_slice(&y);
            Public::P256(point)
        }
        ("OKP", Some("Ed25519")) => Public::Ed25519(bytes_of(jwk, "x")?.try_into().ok()?),
        _ => return None,
    };
    Some(Key { id: text("kid").map(str::to_string), public })
}

fn der(tag: u8, body: &[u8]) -> Option<Vec<u8>> {
    let mut out = vec![tag];
    let len = u16::try_from(body.len()).ok()?;
    let [high, low] = len.to_be_bytes();
    match len {
        0..=127 => out.push(low),
        128..=255 => out.extend_from_slice(&[0x81, low]),
        _ => out.extend_from_slice(&[0x82, high, low]),
    }
    out.extend_from_slice(body);
    Some(out)
}

fn der_unsigned(number: &[u8]) -> Option<Vec<u8>> {
    let first = number.iter().position(|byte| *byte != 0)?;
    let mut body = Vec::with_capacity(number.len() + 1);
    if number[first] & 0x80 != 0 {
        body.push(0);
    }
    body.extend_from_slice(&number[first..]);
    der(0x02, &body)
}

/// The SubjectPublicKeyInfo of an RSA key from its two numbers.
fn rsa_spki(modulus: &[u8], exponent: &[u8]) -> Option<Vec<u8>> {
    if modulus.len() > 1024 || exponent.len() > 8 {
        return None;
    }
    let key = der(0x30, &[der_unsigned(modulus)?, der_unsigned(exponent)?].concat())?;
    let mut bits = vec![0u8];
    bits.extend_from_slice(&key);
    // The algorithm: rsaEncryption, with NULL parameters.
    let algorithm = [0x30, 0x0d, 0x06, 0x09, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01, 0x05, 0x00];
    der(0x30, &[algorithm.to_vec(), der(0x03, &bits)?].concat())
}

/// What this sign-in expects of the token.
#[derive(Debug, Clone, Copy)]
pub struct Expected<'a> {
    /// The issuer that the admin pinned, character by character.
    pub issuer: &'a str,
    /// The client id of the site at the provider.
    pub audience: &'a str,
    /// The nonce that this sign-in sent.
    pub nonce: &'a str,
    /// Seconds since 1970.
    pub now: u64,
}

/// A token that passed every check.
#[derive(Debug, Clone, PartialEq)]
pub struct IdToken {
    /// The person at this issuer: never empty, at most 255 characters (OpenID Connect Core, section 2).
    pub subject: String,
    claims: Map<String, Value>,
}

impl IdToken {
    /// The claims.
    #[must_use]
    pub fn claims(&self) -> &Map<String, Value> {
        &self.claims
    }

    /// A claim by its name.
    #[must_use]
    pub fn claim(&self, name: &str) -> Option<&Value> {
        self.claims.get(name)
    }
}

/// Checks `token` against the keys of the provider and `expected`.
///
/// # Errors
///
/// The refusal of the first check that fails.
pub fn verify(token: &str, keys: &KeySet, expected: &Expected<'_>) -> Result<IdToken, IdTokenError> {
    if token.len() > MAX_TOKEN_BYTES {
        return Err(IdTokenError::Form);
    }
    let mut parts = token.split('.');
    let (Some(head), Some(body), Some(signature), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else { return Err(IdTokenError::Form) };
    let object = |text: &str| -> Result<Map<String, Value>, IdTokenError> {
        let bytes = URL_SAFE_NO_PAD.decode(text).map_err(|_| IdTokenError::Form)?;
        serde_json::from_slice(&bytes).map_err(|_| IdTokenError::Form)
    };
    let header = object(head)?;
    let algorithm = header.get("alg").and_then(Value::as_str).and_then(Algorithm::named).ok_or(IdTokenError::Algorithm)?;
    if header.contains_key("crit") {
        return Err(IdTokenError::Form);
    }
    let id = header.get("kid").and_then(Value::as_str);
    let signature = URL_SAFE_NO_PAD.decode(signature).map_err(|_| IdTokenError::Form)?;
    let signed = &token.as_bytes()[..head.len() + 1 + body.len()];
    // A token with a key id is checked with that key only; one without is checked with every key of its algorithm.
    let mut found = false;
    let mut verified = false;
    for key in keys.keys.iter().filter(|key| key.fits(algorithm) && (id.is_none() || key.id.as_deref() == id)) {
        found = true;
        verified = verified || key.verifies(signed, &signature);
    }
    if !found {
        return Err(IdTokenError::UnknownKey);
    }
    if !verified {
        return Err(IdTokenError::Signature);
    }
    let claims = object(body)?;
    let text = |name: &str| claims.get(name).and_then(Value::as_str);
    if text("iss") != Some(expected.issuer) {
        return Err(IdTokenError::Issuer);
    }
    let audiences: Vec<&str> = match claims.get("aud") {
        Some(Value::String(one)) => vec![one.as_str()],
        Some(Value::Array(many)) => many.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    };
    let party = text("azp");
    if !audiences.contains(&expected.audience) || party.is_some_and(|party| party != expected.audience) || (audiences.len() > 1 && party.is_none()) {
        return Err(IdTokenError::Audience);
    }
    // A time is a number of seconds; some providers write it with a fraction.
    let time = |name: &str| claims.get(name).and_then(|value| value.as_u64().or_else(|| value.as_f64().filter(|time| (0.0..1e12).contains(time)).map(|time| time as u64)));
    if time("exp").is_none_or(|end| end.saturating_add(LEEWAY_SECONDS) <= expected.now) {
        return Err(IdTokenError::Expired);
    }
    let latest = expected.now.saturating_add(LEEWAY_SECONDS);
    if time("iat").is_none_or(|made| made > latest) || time("nbf").is_some_and(|from| from > latest) {
        return Err(IdTokenError::Future);
    }
    if expected.nonce.is_empty() || !text("nonce").is_some_and(|nonce| bool::from(nonce.as_bytes().ct_eq(expected.nonce.as_bytes()))) {
        return Err(IdTokenError::Nonce);
    }
    let subject = text("sub").filter(|subject| !subject.is_empty() && subject.len() <= 255).ok_or(IdTokenError::Subject)?.to_string();
    Ok(IdToken { subject, claims })
}

#[cfg(test)]
#[path = "lib_test.rs"]
mod lib_test;
