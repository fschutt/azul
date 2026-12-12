//! Authenticated encryption with 256-bit keys.
//!
//! * XChaCha20-Poly1305 (alg 48, 24-byte nonce): the default of every new write. A random nonce is
//!   safe for any number of messages under one key.
//! * AES-256-GCM (alg 49, 12-byte nonce): only where WebCrypto must read the data. A random nonce
//!   is safe up to 2^32 messages per key; the caller keeps the count or uses a fresh key.
//!
//! The blob a role call returns is `nonce || ciphertext || tag`. The `_with_nonce` forms are for
//! formats that place the nonce themselves (the sealed envelope).

use aes_gcm::aead::{Aead, KeyInit, Payload};
use zeroize::Zeroizing;

use crate::error::CryptoError;
use crate::ids::{AlgId, AES_256_GCM, XCHACHA20_POLY1305};
use crate::limits::{cap, Limits};
use crate::rng::Rng;

/// The key length of both AEADs.
pub const KEY_BYTES: usize = 32;
/// The tag length of both AEADs.
pub const TAG_BYTES: usize = 16;

/// An AEAD of the registry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AeadAlg {
    XChaCha20Poly1305,
    Aes256Gcm,
}

impl AeadAlg {
    /// The id on the wire.
    #[must_use]
    pub const fn id(self) -> AlgId {
        match self {
            AeadAlg::XChaCha20Poly1305 => XCHACHA20_POLY1305,
            AeadAlg::Aes256Gcm => AES_256_GCM,
        }
    }

    /// The algorithm with this id.
    ///
    /// # Errors
    ///
    /// `UnknownAlg` for an id that is not an AEAD of this build.
    pub fn from_id(id: AlgId) -> Result<AeadAlg, CryptoError> {
        match id {
            XCHACHA20_POLY1305 => Ok(AeadAlg::XChaCha20Poly1305),
            AES_256_GCM => Ok(AeadAlg::Aes256Gcm),
            AlgId(other) => Err(CryptoError::UnknownAlg(other)),
        }
    }

    /// The nonce length in bytes.
    #[must_use]
    pub const fn nonce_len(self) -> usize {
        match self {
            AeadAlg::XChaCha20Poly1305 => 24,
            AeadAlg::Aes256Gcm => 12,
        }
    }
}

fn check_key(key: &[u8]) -> Result<(), CryptoError> {
    if key.len() == KEY_BYTES {
        Ok(())
    } else {
        Err(CryptoError::BadKey("aead-key-length"))
    }
}

fn check_nonce(alg: AeadAlg, nonce: &[u8]) -> Result<(), CryptoError> {
    if nonce.len() == alg.nonce_len() {
        Ok(())
    } else {
        Err(CryptoError::Malformed("aead-nonce-length"))
    }
}

/// Encrypts `plaintext` under `key` with the caller's `nonce` and associated data `ad`. Returns
/// `ciphertext || tag`. The caller must never reuse a nonce under a key.
///
/// # Errors
///
/// `BadKey` for a key that is not 32 bytes, `Malformed` for a wrong nonce length.
pub fn aead_seal_with_nonce(alg: AeadAlg, key: &[u8], nonce: &[u8], ad: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, CryptoError> {
    check_key(key)?;
    check_nonce(alg, nonce)?;
    let payload = Payload { msg: plaintext, aad: ad };
    match alg {
        AeadAlg::XChaCha20Poly1305 => {
            let cipher = chacha20poly1305::XChaCha20Poly1305::new_from_slice(key).map_err(|_| CryptoError::BadKey("aead-key-length"))?;
            cipher.encrypt(chacha20poly1305::XNonce::from_slice(nonce), payload).map_err(|_| CryptoError::AuthFailed)
        }
        AeadAlg::Aes256Gcm => {
            let cipher = aes_gcm::Aes256Gcm::new_from_slice(key).map_err(|_| CryptoError::BadKey("aead-key-length"))?;
            cipher.encrypt(aes_gcm::Nonce::from_slice(nonce), payload).map_err(|_| CryptoError::AuthFailed)
        }
    }
}

/// Decrypts `ciphertext || tag` made by [`aead_seal_with_nonce`].
///
/// # Errors
///
/// `AuthFailed` when the tag does not match (wrong key, wrong associated data, altered bytes).
pub fn aead_open_with_nonce(alg: AeadAlg, key: &[u8], nonce: &[u8], ad: &[u8], ciphertext: &[u8]) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
    check_key(key)?;
    check_nonce(alg, nonce)?;
    if ciphertext.len() < TAG_BYTES {
        return Err(CryptoError::AuthFailed);
    }
    let payload = Payload { msg: ciphertext, aad: ad };
    let plain = match alg {
        AeadAlg::XChaCha20Poly1305 => {
            let cipher = chacha20poly1305::XChaCha20Poly1305::new_from_slice(key).map_err(|_| CryptoError::BadKey("aead-key-length"))?;
            cipher.decrypt(chacha20poly1305::XNonce::from_slice(nonce), payload)
        }
        AeadAlg::Aes256Gcm => {
            let cipher = aes_gcm::Aes256Gcm::new_from_slice(key).map_err(|_| CryptoError::BadKey("aead-key-length"))?;
            cipher.decrypt(aes_gcm::Nonce::from_slice(nonce), payload)
        }
    };
    plain.map(Zeroizing::new).map_err(|_| CryptoError::AuthFailed)
}

/// Encrypts `plaintext` with a fresh random nonce. Returns `nonce || ciphertext || tag`.
///
/// # Errors
///
/// `TooLarge` over `limits.max_plaintext` or `limits.max_context`, `Rng` when the source fails.
pub fn aead_seal(alg: AeadAlg, key: &[u8], ad: &[u8], plaintext: &[u8], limits: &Limits, rng: &mut dyn Rng) -> Result<Vec<u8>, CryptoError> {
    cap("plaintext", plaintext.len(), limits.max_plaintext)?;
    cap("context", ad.len(), limits.max_context)?;
    let mut nonce = vec![0u8; alg.nonce_len()];
    rng.fill(&mut nonce)?;
    let body = aead_seal_with_nonce(alg, key, &nonce, ad, plaintext)?;
    nonce.extend_from_slice(&body);
    Ok(nonce)
}

/// Bytes of the prefix of a segment nonce. It is the 24-byte nonce of XChaCha20-Poly1305 without
/// the 4-byte counter and the 1-byte flag.
pub const STREAM_PREFIX_BYTES: usize = 19;

/// The nonce of segment `index` of a segmented object: the 19-byte `prefix`, the segment number
/// (4 bytes, big endian) and one byte that is 1 for the last segment and 0 for every other.
///
/// This is the STREAM construction (BE32) of the AEAD papers. The last-segment byte makes a
/// cut-off object fail: a reader that finds no segment with the flag knows bytes are missing.
/// Seal each segment with [`aead_seal_with_nonce`] under this nonce; the caller never uses one
/// `(prefix, index)` pair twice under a key.
#[must_use]
pub fn stream_nonce(prefix: &[u8; STREAM_PREFIX_BYTES], index: u32, last: bool) -> [u8; 24] {
    let mut nonce = [0u8; 24];
    nonce[..STREAM_PREFIX_BYTES].copy_from_slice(prefix);
    nonce[STREAM_PREFIX_BYTES..STREAM_PREFIX_BYTES + 4].copy_from_slice(&index.to_be_bytes());
    nonce[23] = u8::from(last);
    nonce
}

/// Decrypts a blob made by [`aead_seal`].
///
/// # Errors
///
/// `TooLarge` over `limits.max_envelope`, `AuthFailed` for a bad tag.
pub fn aead_open(alg: AeadAlg, key: &[u8], ad: &[u8], blob: &[u8], limits: &Limits) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
    cap("sealed", blob.len(), limits.max_envelope)?;
    cap("context", ad.len(), limits.max_context)?;
    let split = alg.nonce_len();
    let (nonce, body) = blob.split_at_checked(split).ok_or(CryptoError::Malformed("aead-blob-short"))?;
    aead_open_with_nonce(alg, key, nonce, ad, body)
}

#[cfg(test)]
#[path = "aead_test.rs"]
mod aead_test;

#[cfg(test)]
#[path = "aead_stream_test.rs"]
mod aead_stream_test;
