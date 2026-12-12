//! ES256 (ECDSA over NIST P-256 with SHA-256) for the protocols that fix it. A WebAuthn
//! authenticator signs with a hardware P-256 key, and an OpenID Connect provider may sign an ID
//! token with it (RFC 7518, section 3.4). Our own signatures use the signature sets of
//! [`crate::sig`], never this.
//!
//! The functions only verify. Nothing here signs, so no key of ours is ES256.
//!
//! A key and a signature are read strictly. A public key is the 65 bytes of an uncompressed SEC1
//! point that lies on the curve. A signature is the 64 bytes `r || s` of a JWS, or its DER form of
//! a WebAuthn assertion, with both numbers in range. Anything else gives `false`.
//!
//! Backend: `p256` 0.14 (RustCrypto).

use p256::ecdsa::signature::Verifier;
use p256::ecdsa::{Signature, VerifyingKey};

/// The length of a public key: `0x04 || x || y`.
pub const ES256_PUBLIC_LEN: usize = 65;
/// The length of a signature as a JWS carries it: `r || s`.
pub const ES256_SIGNATURE_LEN: usize = 64;
/// The longest DER signature: two integers of 33 bytes with their headers, and the sequence header.
pub const ES256_DER_SIGNATURE_MAX_LEN: usize = 72;

/// The key of an uncompressed SEC1 point, or `None` when the bytes are not one that lies on the
/// curve. A compressed point is refused, so that one key has one form.
fn key_of(public_sec1: &[u8]) -> Option<VerifyingKey> {
    if public_sec1.len() != ES256_PUBLIC_LEN || public_sec1.first() != Some(&0x04) {
        return None;
    }
    VerifyingKey::from_sec1_bytes(public_sec1).ok()
}

/// Whether `signature` (`r || s`, 64 bytes) is a signature of `message` under the public key
/// `public_sec1`. Every malformed input gives `false`.
#[must_use]
pub fn es256_verify(public_sec1: &[u8], message: &[u8], signature: &[u8]) -> bool {
    if signature.len() != ES256_SIGNATURE_LEN {
        return false;
    }
    let (Some(key), Ok(signature)) = (key_of(public_sec1), Signature::from_slice(signature)) else {
        return false;
    };
    key.verify(message, &signature).is_ok()
}

/// Whether `signature_der` (the DER sequence of two integers, at most 72 bytes) is a signature of
/// `message` under the public key `public_sec1`. Every malformed input gives `false`.
#[must_use]
pub fn es256_verify_der(public_sec1: &[u8], message: &[u8], signature_der: &[u8]) -> bool {
    if signature_der.len() > ES256_DER_SIGNATURE_MAX_LEN {
        return false;
    }
    let (Some(key), Ok(signature)) = (key_of(public_sec1), Signature::from_der(signature_der)) else {
        return false;
    };
    key.verify(message, &signature).is_ok()
}

#[cfg(test)]
#[path = "es256_test.rs"]
mod es256_test;
