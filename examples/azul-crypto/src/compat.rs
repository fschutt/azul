//! Compatibility helpers: the things a protocol outside our control fixes.
//!
//! Each is visible here, by name, so the source gate has one place to look and a reader sees why
//! the weaker primitive is used. None of these is a default for our own ends.

use crate::hash::{hash, HashAlg};
use crate::registry::{SUITE_COMPAT_SSH_MLKEM768X25519, SUITE_COMPAT_SSH_SNTRUP761X25519};
use crate::ids::SuiteId;

/// The PKCE `S256` code challenge (RFC 7636): `BASE64URL(SHA-256(verifier))` without padding.
/// RFC 7636 fixes SHA-256, so this is a compatibility use, not a hash role.
#[must_use]
pub fn pkce_s256_challenge(verifier: &str) -> String {
    base64url_nopad(&hash(HashAlg::Sha256, verifier.as_bytes()).bytes)
}

/// Base64url without padding (RFC 4648 section 5).
#[must_use]
pub fn base64url_nopad(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(chunk.get(1).copied().unwrap_or(0));
        let b2 = u32::from(chunk.get(2).copied().unwrap_or(0));
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(char::from(ALPHABET[((n >> 18) & 63) as usize]));
        out.push(char::from(ALPHABET[((n >> 12) & 63) as usize]));
        if chunk.len() > 1 {
            out.push(char::from(ALPHABET[((n >> 6) & 63) as usize]));
        }
        if chunk.len() > 2 {
            out.push(char::from(ALPHABET[(n & 63) as usize]));
        }
    }
    out
}

/// The OpenSSH key-exchange names with a post-quantum part, strongest first, and the
/// compatibility suite that names each in a [`crate::policy::PeerRule`] and in the log. OpenSSH
/// 8.5 to 9.8 gave the sntrup exchange the name with `@openssh.com`. There is no ML-KEM-1024
/// exchange in a released OpenSSH, so these are the best a client can offer today.
pub static SSH_KEX: [(&str, SuiteId); 3] = [
    ("mlkem768x25519-sha256", SUITE_COMPAT_SSH_MLKEM768X25519),
    ("sntrup761x25519-sha512", SUITE_COMPAT_SSH_SNTRUP761X25519),
    ("sntrup761x25519-sha512@openssh.com", SUITE_COMPAT_SSH_SNTRUP761X25519),
];

#[cfg(test)]
#[path = "compat_test.rs"]
mod compat_test;
