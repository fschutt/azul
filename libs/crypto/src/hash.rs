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

/// A hash computed in pieces, for a file that is read in chunks and never held whole. The result is
/// the same as [`hash`] over the concatenation of the pieces.
pub struct Hasher {
    alg: HashAlg,
    state: HasherState,
}

enum HasherState {
    Sha256(sha2::Sha256),
    Sha384(sha2::Sha384),
    Sha512(sha2::Sha512),
    Sha3_512(sha3::Sha3_512),
    Blake3(Box<blake3::Hasher>),
}

impl Hasher {
    /// A hasher for `alg`.
    #[must_use]
    pub fn new(alg: HashAlg) -> Hasher {
        let state = match alg {
            HashAlg::Sha256 => HasherState::Sha256(sha2::Sha256::new()),
            HashAlg::Sha384 => HasherState::Sha384(sha2::Sha384::new()),
            HashAlg::Sha512 => HasherState::Sha512(sha2::Sha512::new()),
            HashAlg::Sha3_512 => HasherState::Sha3_512(sha3::Sha3_512::new()),
            HashAlg::Blake3 => HasherState::Blake3(Box::new(blake3::Hasher::new())),
        };
        Hasher { alg, state }
    }

    /// A hasher for the algorithm of `role`.
    #[must_use]
    pub fn for_role(role: HashRole) -> Hasher {
        Hasher::new(role.alg())
    }

    /// Adds `data`.
    pub fn update(&mut self, data: &[u8]) {
        match &mut self.state {
            HasherState::Sha256(h) => h.update(data),
            HasherState::Sha384(h) => h.update(data),
            HasherState::Sha512(h) => h.update(data),
            HasherState::Sha3_512(h) => h.update(data),
            HasherState::Blake3(h) => {
                h.update(data);
            }
        }
    }

    /// The digest of everything added.
    #[must_use]
    pub fn finalize(self) -> Digest {
        let bytes = match self.state {
            HasherState::Sha256(h) => h.finalize().to_vec(),
            HasherState::Sha384(h) => h.finalize().to_vec(),
            HasherState::Sha512(h) => h.finalize().to_vec(),
            HasherState::Sha3_512(h) => h.finalize().to_vec(),
            HasherState::Blake3(h) => h.finalize().as_bytes().to_vec(),
        };
        Digest { alg: self.alg.id(), bytes }
    }
}

/// BLAKE3-256 of `data`, as an array. For the stored formats that hold a BLAKE3 hash today: a
/// plaintext hash in a sealed header, a name made from a key text. A new public id uses
/// [`HashRole`] instead.
#[must_use]
pub fn blake3_256(data: &[u8]) -> [u8; 32] {
    *blake3::hash(data).as_bytes()
}

/// A BLAKE3-256 hash computed in pieces. The hash so far can be read at any point, and the hasher
/// goes on. For the stored formats of today, like [`blake3_256`]. A new format uses [`Hasher`].
#[derive(Clone)]
pub struct Blake3Hasher(blake3::Hasher);

impl Default for Blake3Hasher {
    fn default() -> Self {
        Blake3Hasher::new()
    }
}

impl Blake3Hasher {
    /// An empty hasher.
    #[must_use]
    pub fn new() -> Blake3Hasher {
        Blake3Hasher(blake3::Hasher::new())
    }

    /// Adds `data`.
    pub fn update(&mut self, data: &[u8]) {
        self.0.update(data);
    }

    /// The hash of everything added so far.
    #[must_use]
    pub fn snapshot(&self) -> [u8; 32] {
        *self.0.finalize().as_bytes()
    }
}

/// The digest of `data` for `role`.
#[must_use]
pub fn hash_role(role: HashRole, data: &[u8]) -> Digest {
    hash(role.alg(), data)
}

/// SHA-256 of the concatenation of `parts`, without a copy and without an allocation. For the
/// formats that a standard fixes to SHA-256 and that hash many small pieces (the Merkle tree of
/// RFC 9162). A new public id takes a role of this module instead.
#[must_use]
pub fn sha256_parts(parts: &[&[u8]]) -> [u8; 32] {
    let mut h = sha2::Sha256::new();
    parts.iter().for_each(|p| h.update(p));
    let mut out = [0u8; 32];
    out.copy_from_slice(&h.finalize());
    out
}

/// SHA-384 of the concatenation of `parts`, without a copy and without an allocation. For the
/// Merkle tree of algorithm 2 of `azlin-merkle`, which hashes many small pieces.
#[must_use]
pub fn sha384_parts(parts: &[&[u8]]) -> [u8; 48] {
    let mut h = sha2::Sha384::new();
    parts.iter().for_each(|p| h.update(p));
    let mut out = [0u8; 48];
    out.copy_from_slice(&h.finalize());
    out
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

#[cfg(test)]
#[path = "hash_blake3_test.rs"]
mod hash_blake3_test;

#[cfg(test)]
#[path = "hash_sha256_parts_test.rs"]
mod hash_sha256_parts_test;

#[cfg(test)]
#[path = "hash_sha384_parts_test.rs"]
mod hash_sha384_parts_test;
