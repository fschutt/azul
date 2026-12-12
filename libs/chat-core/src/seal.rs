//! A blob sealed at rest, through azlin-crypto's roles: derive a key for this use from the device's secret, seal with the
//! default suite's AEAD under an AZX header (kind file, format 1, the suite, the key's id). The header is bound into the
//! associated data with a context that says where the blob belongs, so a segment moved to another place does not open.
//! A suite the build does not know, a header of a newer format, another key or a changed byte is an error, never a guess.

use std::fmt;

use azul_crypto::aead::{aead_open, aead_seal, AeadAlg};
use azul_crypto::header::{Header, HeaderError, Kind, HEADER_BYTES};
use azul_crypto::kdf::{kdf, Context};
use azul_crypto::limits::Limits;
use azul_crypto::registry;
use azul_crypto::rng::OsRng;
use azul_crypto::{CryptoError, KeyId, Secret};

/// 32 secret bytes for `purpose` from `secret`: the history key of a device that has no keyring and no other device (a test run
/// with an identity file), where the history key cannot be kept apart from the identity.
pub fn derive_bytes(secret: &[u8], purpose: &'static str) -> Result<[u8; 32], SealError> {
    let mut bytes = [0u8; 32];
    kdf(&Context(purpose), &[secret], &mut bytes)?;
    Ok(bytes)
}

/// The newest layout of a sealed blob this build reads and writes.
pub const FORMAT: u8 = 1;

/// A key of this device for one use.
pub struct SealKey {
    key: Secret<32>,
    id: KeyId,
}

/// Why a blob did not seal or open.
#[derive(Debug)]
pub enum SealError {
    Crypto(CryptoError),
    Header(HeaderError),
    /// The blob is under another key than this one (another device, or the secret changed).
    OtherKey,
    /// No suite of this build can seal.
    NoSuite,
}

impl fmt::Display for SealError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SealError::Crypto(e) => write!(f, "{e}"),
            SealError::Header(e) => write!(f, "{e}"),
            SealError::OtherKey => write!(f, "sealed under another key"),
            SealError::NoSuite => write!(f, "no suite to seal with"),
        }
    }
}

impl std::error::Error for SealError {}

impl From<CryptoError> for SealError {
    fn from(e: CryptoError) -> SealError {
        SealError::Crypto(e)
    }
}

impl From<HeaderError> for SealError {
    fn from(e: HeaderError) -> SealError {
        SealError::Header(e)
    }
}

impl SealKey {
    /// The key for `purpose` (a label that separates the uses: the store, the backup) from `secret`, which is the device's
    /// secret (the seed of its identity, from the keyring or its private file) or the history key of the drive's vault.
    pub fn derive(secret: &[u8], purpose: &'static str) -> Result<SealKey, SealError> {
        let mut bytes = [0u8; 32];
        kdf(&Context(purpose), &[secret], &mut bytes)?;
        let mut id = [0u8; 16];
        kdf(&Context("azchat/seal/key-id/v1"), &[&bytes], &mut id)?;
        Ok(SealKey { key: Secret::new(bytes), id: KeyId(id) })
    }

    /// The id the header names (it says nothing about the key).
    pub fn id(&self) -> KeyId {
        self.id
    }

    /// A second copy of the key (a thread that runs the backup holds its own).
    #[must_use]
    pub fn duplicate(&self) -> SealKey {
        SealKey { key: self.key.duplicate(), id: self.id }
    }
}

fn associated(header: &[u8], context: &str) -> Vec<u8> {
    let mut ad = header.to_vec();
    ad.extend_from_slice(context.as_bytes());
    ad
}

/// `plain` sealed for `context` (where the blob belongs, e.g. the path of the segment).
pub fn seal(key: &SealKey, context: &str, plain: &[u8]) -> Result<Vec<u8>, SealError> {
    let suite = registry::default_suite(false, false, false).ok_or(SealError::NoSuite)?;
    let alg = AeadAlg::from_id(suite.aead)?;
    let header = Header::new(Kind::File, FORMAT, suite.id, key.id).to_bytes();
    let sealed = aead_seal(alg, key.key.expose(), &associated(&header, context), plain, &Limits::default(), &mut OsRng)?;
    let mut out = header.to_vec();
    out.extend_from_slice(&sealed);
    Ok(out)
}

/// The plain bytes of a blob made by [`seal`] for the same `context`.
pub fn open(key: &SealKey, context: &str, blob: &[u8]) -> Result<Vec<u8>, SealError> {
    let header = Header::from_bytes(blob)?;
    let suite = registry::suite(header.suite)?;
    header.accepted(Kind::File, FORMAT, &[suite.id])?;
    if header.key_id != key.id {
        return Err(SealError::OtherKey);
    }
    let alg = AeadAlg::from_id(suite.aead)?;
    let plain = aead_open(alg, key.key.expose(), &associated(&blob[..HEADER_BYTES], context), &blob[HEADER_BYTES..], &Limits::default())?;
    Ok(plain.to_vec())
}

#[cfg(test)]
#[path = "seal_test.rs"]
mod seal_test;
