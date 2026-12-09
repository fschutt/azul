//! Compatibility helpers: the things a protocol outside our control fixes.
//!
//! Each is visible here, by name, so the source gate has one place to look and a reader sees why
//! the weaker primitive is used. None of these is a default for our own ends.

use zeroize::Zeroizing;

use crate::error::CryptoError;
use crate::hash::{hash, HashAlg};
use crate::ids::SuiteId;
use crate::registry::{SUITE_COMPAT_SSH_MLKEM768X25519, SUITE_COMPAT_SSH_SNTRUP761X25519};
use crate::rng::Rng;

pub use crate::rs256::{Rs256Key, RS256_DEFAULT_BITS, RS256_MAX_BITS, RS256_MAX_PKCS8_LEN, RS256_MAX_SPKI_LEN, RS256_MIN_BITS};

/// An Ed25519 key pair, for the protocols that fix the algorithm (an OpenSSH key file). Our own
/// signatures use the signature sets of [`crate::sig`], never this.
pub struct Ed25519Pair {
    seed: Zeroizing<[u8; 32]>,
    public: [u8; 32],
}

impl Ed25519Pair {
    /// The 32-byte seed (the private key of RFC 8032). Store it only sealed.
    #[must_use]
    pub fn seed(&self) -> Zeroizing<[u8; 32]> {
        self.seed.clone()
    }

    /// The 32-byte public key.
    #[must_use]
    pub fn public(&self) -> [u8; 32] {
        self.public
    }
}

impl core::fmt::Debug for Ed25519Pair {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Ed25519Pair(..)")
    }
}

/// The key pair of a seed (RFC 8032 section 5.1.5).
#[must_use]
pub fn ed25519_from_seed(seed: &[u8; 32]) -> Ed25519Pair {
    let key = ed25519_dalek::SigningKey::from_bytes(seed);
    Ed25519Pair { seed: Zeroizing::new(*seed), public: key.verifying_key().to_bytes() }
}

/// A new key pair from the caller's random source.
///
/// # Errors
///
/// `Rng` when the source fails.
pub fn ed25519_generate(rng: &mut dyn Rng) -> Result<Ed25519Pair, CryptoError> {
    let mut seed = Zeroizing::new([0u8; 32]);
    rng.fill(&mut *seed)?;
    Ok(ed25519_from_seed(&seed))
}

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
