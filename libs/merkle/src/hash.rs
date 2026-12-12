//! The hash rules of RFC 9162 section 2.1.1 (the CT v2 Merkle tree) for the two tree algorithms of this
//! crate, and the small types the crate speaks in (planning/architecture.md 2.20).
//!
//! A leaf is hashed as `H(0x00 || data)`, a node as `H(0x01 || left || right)`, the empty tree as `H("")`.
//! The two prefixes keep a leaf from ever being read as a node (the second-preimage attack of a tree
//! without them). `H` is the hash of the tree algorithm:
//!
//! | id | name | `H` | hash |
//! |---|---|---|---|
//! | 1 | [`TreeAlg::Sha256`] | SHA-256 | 32 bytes: RFC 9162 and the C2SP texts |
//! | 2 | [`TreeAlg::Sha384`] | SHA-384 | 48 bytes: the tree of a new log |
//!
//! The algorithm of a log is fixed for the life of the log. A [`Hash`] carries its algorithm, so a hash of
//! one tree never meets a hash of another by accident. An id that this build does not know is refused with
//! [`UnknownTreeAlg`]. It is never read as another algorithm.

use core::fmt;

use azul_crypto::hash::{sha256_parts, sha384_parts};

/// The longest hash of any tree algorithm in bytes (SHA-384).
pub const MAX_HASH_LEN: usize = 48;

/// A tree algorithm: the hash that builds a Merkle tree. A small number names it on the wire, like the
/// suite ids of `azlin-crypto`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum TreeAlg {
    /// Id 1. SHA-256, the tree of RFC 9162 and of the C2SP texts (`tlog-checkpoint`, `tlog-witness`,
    /// the tile format). The tree of the old logs and of every log that C2SP witnesses must follow.
    Sha256,
    /// Id 2. SHA-384 with the same leaf and node prefixes. The tree of a new log. No C2SP witness can
    /// follow it, because the C2SP texts carry hashes of 32 bytes.
    Sha384,
}

/// Every tree algorithm of this build, in the order of their ids.
pub static TREE_ALGS: [TreeAlg; 2] = [TreeAlg::Sha256, TreeAlg::Sha384];

/// A tree algorithm id that this build does not know. It is never read as another algorithm.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct UnknownTreeAlg(pub u64);

impl fmt::Display for UnknownTreeAlg {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "the tree algorithm {} is not known to this build",
            self.0
        )
    }
}

impl core::error::Error for UnknownTreeAlg {}

impl TreeAlg {
    /// The algorithm of a new log: the strongest, SHA-384.
    pub const NEW_LOGS: TreeAlg = TreeAlg::Sha384;

    /// The number that names the algorithm on the wire.
    pub const fn id(self) -> u8 {
        match self {
            TreeAlg::Sha256 => 1,
            TreeAlg::Sha384 => 2,
        }
    }

    /// The algorithm with this id, or [`UnknownTreeAlg`]. Never a guess.
    pub fn from_id(id: u64) -> Result<TreeAlg, UnknownTreeAlg> {
        match id {
            1 => Ok(TreeAlg::Sha256),
            2 => Ok(TreeAlg::Sha384),
            other => Err(UnknownTreeAlg(other)),
        }
    }

    /// The name of the algorithm, for people and for logs.
    pub const fn name(self) -> &'static str {
        match self {
            TreeAlg::Sha256 => "SHA-256",
            TreeAlg::Sha384 => "SHA-384",
        }
    }

    /// The length of a hash of this algorithm in bytes.
    pub const fn hash_len(self) -> usize {
        match self {
            TreeAlg::Sha256 => 32,
            TreeAlg::Sha384 => 48,
        }
    }

    /// The hash of the concatenation of `parts`. It allocates nothing.
    fn hash_parts(self, parts: &[&[u8]]) -> Hash {
        match self {
            TreeAlg::Sha256 => Hash::from(sha256_parts(parts)),
            TreeAlg::Sha384 => Hash::from(sha384_parts(parts)),
        }
    }

    /// The plain hash `H(data)` of a document, with no tree prefix. The digest of a release record in a log
    /// of this algorithm is made with it.
    pub fn digest(self, data: &[u8]) -> Hash {
        self.hash_parts(&[data])
    }

    /// The root of the tree with no leaf: `H("")` (RFC 9162 2.1.1, `MTH({})`).
    pub fn empty_root(self) -> Hash {
        self.hash_parts(&[])
    }

    /// The hash of one leaf: `H(0x00 || data)` (RFC 9162 2.1.1, `MTH({d(0)})`).
    pub fn leaf_hash(self, data: &[u8]) -> Hash {
        self.hash_parts(&[&[0x00], data])
    }

    /// The hash of an inner node over its two children: `H(0x01 || left || right)` (RFC 9162 2.1.1). The
    /// result has the algorithm of `self`. The two children must have it too. The verifiers and the tree
    /// check that before they come here, and a caller that mixes them gets a hash of the bytes as given.
    pub fn node_hash(self, left: &Hash, right: &Hash) -> Hash {
        self.hash_parts(&[&[0x01], left.as_bytes(), right.as_bytes()])
    }
}

impl fmt::Display for TreeAlg {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (tree algorithm {})", self.name(), self.id())
    }
}

/// Why bytes are no hash of a tree algorithm. Never a string.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct HashLengthError {
    /// The algorithm whose width was asked for; `None` when the width was matched against all of them.
    pub alg: Option<TreeAlg>,
    /// The number of bytes that were given.
    pub got: usize,
}

impl fmt::Display for HashLengthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.alg {
            Some(alg) => write!(
                f,
                "a {} tree hash has {} bytes, not {}",
                alg.name(),
                alg.hash_len(),
                self.got
            ),
            None => write!(f, "no tree algorithm has a hash of {} bytes", self.got),
        }
    }
}

impl core::error::Error for HashLengthError {}

/// A Merkle tree hash: the hash of a leaf, of a node, or of the empty tree. It has the width of its tree
/// algorithm (32 bytes for SHA-256, 48 for SHA-384) and it knows the algorithm. Nothing here is secret: a
/// hash is public data, so it is `Copy`, comparable and printable; `Debug` and `Display` both print the
/// lower-case hex digits and nothing else. Two hashes of two algorithms are never equal.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Hash {
    alg: TreeAlg,
    /// The hash, then zero bytes. The zeros are part of the comparison, so they must stay zero.
    bytes: [u8; MAX_HASH_LEN],
}

impl Hash {
    /// A hash of the algorithm `alg` from exactly the number of bytes the algorithm gives.
    pub fn new(alg: TreeAlg, bytes: &[u8]) -> Result<Hash, HashLengthError> {
        if bytes.len() != alg.hash_len() {
            return Err(HashLengthError {
                alg: Some(alg),
                got: bytes.len(),
            });
        }
        let mut out = [0u8; MAX_HASH_LEN];
        for (slot, byte) in out.iter_mut().zip(bytes) {
            *slot = *byte;
        }
        Ok(Hash { alg, bytes: out })
    }

    /// A hash from bytes whose width names the algorithm: 32 bytes are SHA-256, 48 bytes are SHA-384. The
    /// widths of the algorithms of this build are all different, and a test keeps it so. For a hash that
    /// belongs to a tree whose algorithm is known, use [`Hash::new`].
    pub fn from_slice(bytes: &[u8]) -> Result<Hash, HashLengthError> {
        let alg = TREE_ALGS
            .iter()
            .copied()
            .find(|alg| alg.hash_len() == bytes.len())
            .ok_or(HashLengthError {
                alg: None,
                got: bytes.len(),
            })?;
        Hash::new(alg, bytes)
    }

    /// The tree algorithm of this hash.
    pub fn alg(&self) -> TreeAlg {
        self.alg
    }

    /// The bytes of the hash: as many as the algorithm gives.
    pub fn as_bytes(&self) -> &[u8] {
        self.bytes.get(..self.alg.hash_len()).unwrap_or_default()
    }
}

impl From<[u8; 32]> for Hash {
    /// A SHA-256 tree hash.
    fn from(bytes: [u8; 32]) -> Hash {
        let mut out = [0u8; MAX_HASH_LEN];
        for (slot, byte) in out.iter_mut().zip(bytes) {
            *slot = byte;
        }
        Hash {
            alg: TreeAlg::Sha256,
            bytes: out,
        }
    }
}

impl From<[u8; 48]> for Hash {
    /// A SHA-384 tree hash.
    fn from(bytes: [u8; 48]) -> Hash {
        Hash {
            alg: TreeAlg::Sha384,
            bytes,
        }
    }
}

impl fmt::Display for Hash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for byte in self.as_bytes() {
            write!(f, "{byte:02x}")?;
        }
        Ok(())
    }
}

impl fmt::Debug for Hash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

/// The position of a leaf in the tree, counted from 0 in the order the leaves were appended.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct LeafIndex(pub u64);

/// The number of leaves a tree (or a prefix of a tree) holds.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct TreeSize(pub u64);

/// The root of the tree with no leaf under algorithm 1: `SHA-256("")` (RFC 9162 2.1.1, `MTH({})`). For
/// another algorithm use [`TreeAlg::empty_root`].
pub fn empty_root() -> Hash {
    TreeAlg::Sha256.empty_root()
}

/// The hash of one leaf under algorithm 1: `SHA-256(0x00 || data)` (RFC 9162 2.1.1, `MTH({d(0)})`). For
/// another algorithm use [`TreeAlg::leaf_hash`].
pub fn leaf_hash(data: &[u8]) -> Hash {
    TreeAlg::Sha256.leaf_hash(data)
}

/// The hash of an inner node over its two children: `H(0x01 || left || right)` (RFC 9162 2.1.1), with the
/// algorithm of `left`.
pub fn node_hash(left: &Hash, right: &Hash) -> Hash {
    left.alg().node_hash(left, right)
}
