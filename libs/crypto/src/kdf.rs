//! Key derivation and MACs. One call per job; no call site names a hash.
//!
//! * [`kdf`]: HKDF-SHA-512 over a typed [`Context`] and length-prefixed input parts.
//! * [`hkdf_sha512`]: the raw HKDF for protocols that fix salt and info (the sealing combiner).
//! * [`mac`]: HMAC-SHA-512 (new formats). [`mac_sha256`] is for protocols that mandate SHA-256.
//! * [`blake3_derive_key`] and [`blake3_keyed`]: the BLAKE3 KDF and keyed mode of the stored formats
//!   that exist today (suite 1). Reading them stays; new formats use [`kdf`].
//! * [`Blake3Derive`], [`Blake3Keyed`] and [`Blake3Stream`]: the same modes as streams, for the
//!   formats that feed the hasher field by field or read more than 32 bytes. The bytes are the
//!   ones the crate gives.

use hmac::{Hmac, Mac};
use zeroize::{Zeroize, Zeroizing};

use crate::error::CryptoError;

/// A KDF context: a registered, domain-separating label. Two uses of a key never share a context.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Context(pub &'static str);

/// HKDF-SHA-512 can produce at most 255 blocks of 64 bytes.
pub const MAX_KDF_OUTPUT: usize = 255 * 64;

const KDF_SALT: &[u8] = b"azul-crypto/1 kdf";

/// Derives `out.len()` bytes from `ikm` (each part length-prefixed, so `["ab","c"]` and
/// `["a","bc"]` differ) for `context`.
///
/// # Errors
///
/// `TooLarge` when `out` is longer than [`MAX_KDF_OUTPUT`].
pub fn kdf(context: &Context, ikm: &[&[u8]], out: &mut [u8]) -> Result<(), CryptoError> {
    let mut joined = Zeroizing::new(Vec::new());
    for part in ikm {
        joined.extend_from_slice(&(part.len() as u64).to_be_bytes());
        joined.extend_from_slice(part);
    }
    hkdf_sha512(KDF_SALT, &joined, context.0.as_bytes(), out)
}

/// HKDF-SHA-512 (RFC 5869) with a caller-fixed `salt` and `info`.
///
/// # Errors
///
/// `TooLarge` when `out` is longer than [`MAX_KDF_OUTPUT`].
pub fn hkdf_sha512(salt: &[u8], ikm: &[u8], info: &[u8], out: &mut [u8]) -> Result<(), CryptoError> {
    let hk = hkdf::Hkdf::<sha2::Sha512>::new(Some(salt), ikm);
    hk.expand(info, out)
        .map_err(|_| CryptoError::TooLarge { what: "kdf-output", len: out.len(), max: MAX_KDF_OUTPUT })
}

/// HMAC-SHA-512 of `data` under `key` (any key length).
///
/// # Errors
///
/// `BadKey` if the MAC implementation refuses the key (it accepts every length, so this does not
/// happen; the error exists so no call can panic).
pub fn mac(key: &[u8], data: &[u8]) -> Result<[u8; 64], CryptoError> {
    let mut m = <Hmac<sha2::Sha512> as Mac>::new_from_slice(key).map_err(|_| CryptoError::BadKey("hmac-key"))?;
    m.update(data);
    let mut out = [0u8; 64];
    out.copy_from_slice(&m.finalize().into_bytes());
    Ok(out)
}

/// HMAC-SHA-256, for protocols that mandate it (SigV4, webhooks, pairing proofs).
///
/// # Errors
///
/// As [`mac`].
pub fn mac_sha256(key: &[u8], data: &[u8]) -> Result<[u8; 32], CryptoError> {
    let mut m = <Hmac<sha2::Sha256> as Mac>::new_from_slice(key).map_err(|_| CryptoError::BadKey("hmac-key"))?;
    m.update(data);
    let mut out = [0u8; 32];
    out.copy_from_slice(&m.finalize().into_bytes());
    Ok(out)
}

/// BLAKE3 `derive_key` (the KDF mode) as the stored formats of today use it.
#[must_use]
pub fn blake3_derive_key(context: &str, ikm: &[u8]) -> Zeroizing<[u8; 32]> {
    Zeroizing::new(blake3::derive_key(context, ikm))
}

/// BLAKE3 keyed hash as the stored formats of today use it.
#[must_use]
pub fn blake3_keyed(key: &[u8; 32], data: &[u8]) -> [u8; 32] {
    *blake3::keyed_hash(key, data).as_bytes()
}

/// BLAKE3 `derive_key` as an incremental hasher. A stored format of today feeds it field by field
/// (the state hash of a space chain, the key of an Azlin envelope of suite 1). `finish` gives the
/// 32 bytes, `finish_into` as many as the caller asks for. The state is wiped when the value drops.
pub struct Blake3Derive(blake3::Hasher);

impl Blake3Derive {
    /// A hasher for `context`. The context is the domain: two contexts never give the same key.
    #[must_use]
    pub fn new(context: &str) -> Blake3Derive {
        Blake3Derive(blake3::Hasher::new_derive_key(context))
    }

    /// Feeds `data`.
    pub fn update(&mut self, data: &[u8]) {
        self.0.update(data);
    }

    /// The first 32 bytes of the output.
    #[must_use]
    pub fn finish(&self) -> Zeroizing<[u8; 32]> {
        let mut hash = self.0.finalize();
        let out = Zeroizing::new(*hash.as_bytes());
        hash.zeroize();
        out
    }

    /// Fills `out` from the extendable output. The first 32 bytes are those of [`Blake3Derive::finish`].
    pub fn finish_into(&self, out: &mut [u8]) {
        let mut reader = self.0.finalize_xof();
        reader.fill(out);
        reader.zeroize();
    }
}

impl Drop for Blake3Derive {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

/// BLAKE3 keyed hash as an incremental hasher. A stored format of today feeds it field by field:
/// the identity of an AZL2 chunk is the keyed hash of its plaintext, and its nonce is the keyed
/// hash of the codec byte and the stored bytes. `finish` gives the 32 bytes, `finish_into` as many
/// as the caller asks for. The state is wiped when the value drops.
pub struct Blake3Keyed(blake3::Hasher);

impl Blake3Keyed {
    /// A hasher under the 32-byte `key`.
    #[must_use]
    pub fn new(key: &[u8; 32]) -> Blake3Keyed {
        Blake3Keyed(blake3::Hasher::new_keyed(key))
    }

    /// Feeds `data`.
    pub fn update(&mut self, data: &[u8]) {
        self.0.update(data);
    }

    /// The first 32 bytes of the output, the keyed hash of everything fed.
    #[must_use]
    pub fn finish(&self) -> Zeroizing<[u8; 32]> {
        let mut hash = self.0.finalize();
        let out = Zeroizing::new(*hash.as_bytes());
        hash.zeroize();
        out
    }

    /// Fills `out` from the extendable output. The first 32 bytes are those of [`Blake3Keyed::finish`].
    pub fn finish_into(&self, out: &mut [u8]) {
        let mut reader = self.0.finalize_xof();
        reader.fill(out);
        reader.zeroize();
    }
}

impl Drop for Blake3Keyed {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

/// The extendable output of the BLAKE3 keyed hash of a label, read in pieces: the same bytes
/// however the reads are cut. For a seeded stream of bytes that tests replay, never for a key.
pub struct Blake3Stream(blake3::OutputReader);

impl Blake3Stream {
    /// The stream of `label` under the 32-byte `key`.
    #[must_use]
    pub fn keyed(key: &[u8; 32], label: &[u8]) -> Blake3Stream {
        let mut hasher = blake3::Hasher::new_keyed(key);
        hasher.update(label);
        let reader = hasher.finalize_xof();
        hasher.zeroize();
        Blake3Stream(reader)
    }

    /// Fills `out` with the next bytes of the stream.
    pub fn fill(&mut self, out: &mut [u8]) {
        self.0.fill(out);
    }
}

impl Drop for Blake3Stream {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

#[cfg(test)]
#[path = "kdf_test.rs"]
mod kdf_test;

#[cfg(test)]
#[path = "kdf_blake3_test.rs"]
mod kdf_blake3_test;

#[cfg(test)]
#[path = "kdf_blake3_keyed_test.rs"]
mod kdf_blake3_keyed_test;
