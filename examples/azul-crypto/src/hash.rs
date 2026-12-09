//! Hashes. A content id always carries its algorithm: [`Digest`] is `{alg, bytes}`.
//!
//! Public ids, Merkle trees, release manifests, model pins and forge ids use SHA-384 (192 bits of
//! collision resistance). BLAKE3 stays for keyed and KDF uses only. SHA-256 stays readable (and is
//! mandated by a few protocols, see [`crate::compat`]), but a new public id never uses it.

use sha2::Digest as _;

use crate::error::CryptoError;
use crate::ids::{AlgId, BLAKE3_256, SHA256, SHA384, SHA3_512, SHA512};

/// A hash algorithm of the registry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HashAlg {
    Sha256,
    Sha384,
    Sha512,
    Sha3_512,
    /// Keyed and KDF uses only.
    Blake3,
}

impl HashAlg {
    /// The id on the wire.
    #[must_use]
    pub const fn id(self) -> AlgId {
        match self {
            HashAlg::Sha256 => SHA256,
            HashAlg::Sha384 => SHA384,
            HashAlg::Sha512 => SHA512,
            HashAlg::Sha3_512 => SHA3_512,
            HashAlg::Blake3 => BLAKE3_256,
        }
    }

    /// The algorithm with this id.
    ///
    /// # Errors
    ///
    /// `UnknownAlg` for an id that is not a hash of this build.
    pub fn from_id(id: AlgId) -> Result<HashAlg, CryptoError> {
        match id {
            SHA256 => Ok(HashAlg::Sha256),
            SHA384 => Ok(HashAlg::Sha384),
            SHA512 => Ok(HashAlg::Sha512),
            SHA3_512 => Ok(HashAlg::Sha3_512),
            BLAKE3_256 => Ok(HashAlg::Blake3),
            AlgId(other) => Err(CryptoError::UnknownAlg(other)),
        }
    }

    /// The digest length in bytes.
    #[must_use]
    pub const fn digest_len(self) -> usize {
        match self {
            HashAlg::Sha256 | HashAlg::Blake3 => 32,
            HashAlg::Sha384 => 48,
            HashAlg::Sha512 | HashAlg::Sha3_512 => 64,
        }
    }

    /// The name, for people.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            HashAlg::Sha256 => "SHA-256",
            HashAlg::Sha384 => "SHA-384",
            HashAlg::Sha512 => "SHA-512",
            HashAlg::Sha3_512 => "SHA3-512",
            HashAlg::Blake3 => "BLAKE3-256",
        }
    }

    /// Whether a NEW public id may use it (a hash that is not for ids stays readable).
    #[must_use]
    pub const fn for_ids(self) -> bool {
        matches!(self, HashAlg::Sha384 | HashAlg::Sha512 | HashAlg::Sha3_512)
    }
}

/// A digest and the algorithm that made it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Digest {
    pub alg: AlgId,
    pub bytes: Vec<u8>,
}

/// The longest digest this crate carries (SHA-512 and SHA3-512).
pub const MAX_DIGEST_BYTES: usize = 64;

impl Digest {
    /// Whether the digest has the length its algorithm says. An algorithm this build does not know
    /// passes when it is not absurdly long (it is carried, not judged).
    #[must_use]
    pub fn well_formed(&self) -> bool {
        self.bytes.len() <= MAX_DIGEST_BYTES
            && HashAlg::from_id(self.alg).map_or(true, |alg| alg.digest_len() == self.bytes.len())
    }

    /// Whether this algorithm may be used for an id written today.
    #[must_use]
    pub fn is_for_new_ids(&self) -> bool {
        HashAlg::from_id(self.alg).is_ok_and(HashAlg::for_ids)
    }
}

/// What a hash is used for. The role picks the algorithm; no call site names one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HashRole {
    /// The content id of a file, a pack, a model, a release artifact.
    Content,
    /// An id anyone can compute (a key id, a record id).
    Id,
    /// A transcript hash (a handshake, a signature preimage digest).
    Transcript,
    /// Keyed and KDF uses only: BLAKE3-256. For a public id use another role.
    Keyed,
}

impl HashRole {
    /// The algorithm of this role.
    #[must_use]
    pub const fn alg(self) -> HashAlg {
        match self {
            HashRole::Content | HashRole::Id | HashRole::Transcript => HashAlg::Sha384,
            HashRole::Keyed => HashAlg::Blake3,
        }
    }
}

/// The digest of `data` under `alg`.
#[must_use]
pub fn hash(alg: HashAlg, data: &[u8]) -> Digest {
    hash_parts(alg, &[data])
}

/// The digest of the concatenation of `parts` (no copy).
#[must_use]
pub fn hash_parts(alg: HashAlg, parts: &[&[u8]]) -> Digest {
    let bytes = match alg {
        HashAlg::Sha256 => {
            let mut h = sha2::Sha256::new();
            parts.iter().for_each(|p| h.update(p));
            h.finalize().to_vec()
        }
        HashAlg::Sha384 => {
            let mut h = sha2::Sha384::new();
            parts.iter().for_each(|p| h.update(p));
            h.finalize().to_vec()
        }
        HashAlg::Sha512 => {
            let mut h = sha2::Sha512::new();
            parts.iter().for_each(|p| h.update(p));
            h.finalize().to_vec()
        }
        HashAlg::Sha3_512 => {
            let mut h = sha3::Sha3_512::new();
            parts.iter().for_each(|p| h.update(p));
            h.finalize().to_vec()
        }
        HashAlg::Blake3 => {
            let mut h = blake3::Hasher::new();
            parts.iter().for_each(|p| {
                h.update(p);
            });
            h.finalize().as_bytes().to_vec()
        }
    };
    Digest { alg: alg.id(), bytes }
}

/// A hash of data that arrives in pieces: a file read in blocks, a download. The result equals
/// [`hash`] over the concatenation of the pieces. It holds one block of state, never the data.
pub struct HashStream {
    state: StreamState,
}

enum StreamState {
    Sha256(sha2::Sha256),
    Sha384(sha2::Sha384),
    Sha512(sha2::Sha512),
    Sha3_512(sha3::Sha3_512),
    Blake3(Box<blake3::Hasher>),
}

impl HashStream {
    /// A new stream for `alg`.
    #[must_use]
    pub fn new(alg: HashAlg) -> HashStream {
        let state = match alg {
            HashAlg::Sha256 => StreamState::Sha256(sha2::Sha256::new()),
            HashAlg::Sha384 => StreamState::Sha384(sha2::Sha384::new()),
            HashAlg::Sha512 => StreamState::Sha512(sha2::Sha512::new()),
            HashAlg::Sha3_512 => StreamState::Sha3_512(sha3::Sha3_512::new()),
            HashAlg::Blake3 => StreamState::Blake3(Box::new(blake3::Hasher::new())),
        };
        HashStream { state }
    }

    /// A new stream for the algorithm of `role`.
    #[must_use]
    pub fn for_role(role: HashRole) -> HashStream {
        HashStream::new(role.alg())
    }

    /// Adds the next piece.
    pub fn update(&mut self, piece: &[u8]) {
        match &mut self.state {
            StreamState::Sha256(h) => h.update(piece),
            StreamState::Sha384(h) => h.update(piece),
            StreamState::Sha512(h) => h.update(piece),
            StreamState::Sha3_512(h) => h.update(piece),
            StreamState::Blake3(h) => {
                h.update(piece);
            }
        }
    }

    /// The digest of everything added.
    #[must_use]
    pub fn finalize(self) -> Digest {
        match self.state {
            StreamState::Sha256(h) => Digest { alg: SHA256, bytes: h.finalize().to_vec() },
            StreamState::Sha384(h) => Digest { alg: SHA384, bytes: h.finalize().to_vec() },
            StreamState::Sha512(h) => Digest { alg: SHA512, bytes: h.finalize().to_vec() },
            StreamState::Sha3_512(h) => Digest { alg: SHA3_512, bytes: h.finalize().to_vec() },
            StreamState::Blake3(h) => Digest { alg: BLAKE3_256, bytes: h.finalize().as_bytes().to_vec() },
        }
    }
}

/// The digest of `data` for `role`.
#[must_use]
pub fn hash_role(role: HashRole, data: &[u8]) -> Digest {
    hash(role.alg(), data)
}

/// SHA-384 of `data`: the default hash of public ids.
#[must_use]
pub fn sha384(data: &[u8]) -> [u8; 48] {
    let mut out = [0u8; 48];
    out.copy_from_slice(&sha2::Sha384::digest(data));
    out
}

/// SHA-512 of `data`.
#[must_use]
pub fn sha512(data: &[u8]) -> [u8; 64] {
    let mut out = [0u8; 64];
    out.copy_from_slice(&sha2::Sha512::digest(data));
    out
}

#[cfg(test)]
#[path = "hash_test.rs"]
mod hash_test;
