//! The one place of this crate that names a hash algorithm.
//!
//! No other module of the crate says "SHA". A pin, a manifest line and a cache key all carry a [`HashAlg`] and go through
//! [`hash_bytes`] and [`hash_file`]. The numbers are those of the algorithm registry of the crypto audit of 2026-12-09
//! (hash 32 = SHA-256, 33 = SHA-384). `azlin-crypto` takes the primitives over when it lands: only the two function bodies
//! below change, no number and no stored line.
//!
//! The strong default is SHA-384. SHA-256 exists here for one compatibility reason only: the hosting service of the
//! model files (Hugging Face) states the SHA-256 of every large file, and the pin tool checks our SHA-384 against it
//! once, when a pin is made. The store itself never checks a file with SHA-256.

use std::{fmt, io, path::Path};

/// A hash algorithm, by its number in the registry of algorithms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HashAlg {
    /// 32. Only for the compatibility reason in the module's text.
    Sha256,
    /// 33. The default for every pin and every key of a cache.
    Sha384,
}

impl HashAlg {
    /// The strongest algorithm this crate uses.
    pub const DEFAULT: HashAlg = HashAlg::Sha384;

    /// The number written in stored lines.
    #[must_use]
    pub fn id(self) -> u16 {
        match self {
            HashAlg::Sha256 => 32,
            HashAlg::Sha384 => 33,
        }
    }

    /// The algorithm of a stored number. An unknown number is an error, never a guess.
    #[must_use]
    pub fn from_id(id: u16) -> Option<HashAlg> {
        match id {
            32 => Some(HashAlg::Sha256),
            33 => Some(HashAlg::Sha384),
            _ => None,
        }
    }

    /// The length of a digest in lowercase hex digits.
    #[must_use]
    pub fn hex_len(self) -> usize {
        match self {
            HashAlg::Sha256 => 64,
            HashAlg::Sha384 => 96,
        }
    }
}

/// The digest of a file or a text, with the number of the algorithm that made it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Digest {
    pub alg: HashAlg,
    /// Lowercase hex.
    pub hex: String,
}

/// A digest that cannot be read back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DigestError {
    /// No `number:hex` shape.
    Shape,
    /// A number that is not in the registry.
    UnknownAlg(u16),
    /// The hex has the wrong length or a character that is not a lowercase hex digit.
    Hex,
}

impl DigestError {
    /// The key the app speaks.
    #[must_use]
    pub fn key(&self) -> &'static str {
        match self {
            DigestError::Shape | DigestError::Hex => "ai-digest-malformed",
            DigestError::UnknownAlg(_) => "ai-digest-unknown-algorithm",
        }
    }
}

impl fmt::Display for Digest {
    /// `33:` and 96 hex digits.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.alg.id(), self.hex)
    }
}

impl Digest {
    /// Reads `number:hex` back. The length must match the algorithm.
    ///
    /// # Errors
    /// [`DigestError`] for a line that is not what [`Digest`]'s `Display` writes.
    pub fn parse(line: &str) -> Result<Digest, DigestError> {
        let (id, hex) = line.split_once(':').ok_or(DigestError::Shape)?;
        let id: u16 = id.parse().map_err(|_| DigestError::Shape)?;
        let alg = HashAlg::from_id(id).ok_or(DigestError::UnknownAlg(id))?;
        if hex.len() != alg.hex_len() || !hex.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
            return Err(DigestError::Hex);
        }
        Ok(Digest { alg, hex: hex.to_string() })
    }
}

/// The digest of `data`.
#[must_use]
pub fn hash_bytes(alg: HashAlg, data: &[u8]) -> Digest {
    let hex = match alg {
        HashAlg::Sha256 => azul_storage::sigv4::sha256_hex(data),
        HashAlg::Sha384 => azul_storage::sigv4::sha384_hex(data),
    };
    Digest { alg, hex }
}

/// The digest of the file at `path`, read in pieces.
///
/// # Errors
/// The I/O error of opening or reading the file.
pub fn hash_file(alg: HashAlg, path: &Path) -> io::Result<Digest> {
    let file = std::fs::File::open(path)?;
    let hex = match alg {
        HashAlg::Sha256 => azul_storage::sigv4::sha256_hex_of(file)?,
        HashAlg::Sha384 => azul_storage::sigv4::sha384_hex_of(file)?,
    };
    Ok(Digest { alg, hex })
}

#[cfg(test)]
#[path = "digest_test.rs"]
mod digest_test;
