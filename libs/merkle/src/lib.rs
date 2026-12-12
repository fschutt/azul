//! Azlin Merkle: the RFC 9162 Merkle tree of the transparency log, its inclusion and consistency proofs and
//! their verifiers (planning/architecture.md 2.20, 1.4 rules 1-4; build unit S45, lane W1-S45b).
//!
//! RFC 9162 sections 2.1.1 - 2.1.4 (the CT v2 tree): a leaf is `H(0x00 || data)`, a node
//! `H(0x01 || left || right)`, and the tree of `n` leaves splits at `k`, the largest power of two
//! below `n`. Architecture 2.20: every signed release is appended to Azlin's public log, and nodes,
//! AzWorkspace and the apps install a release only with an inclusion proof under a witnessed checkpoint.
//! This crate is the tree and the proofs, nothing else: the signed notes, checkpoints, cosigners and the
//! release record are `azlin-tlog`'s (S45c), which codes against the API below.
//!
//! # Tree algorithms
//!
//! `H` is the hash of the tree algorithm ([`TreeAlg`]). Two are numbered:
//!
//! | id | algorithm | hash | used by |
//! |---|---|---|---|
//! | 1 | SHA-256 (RFC 9162) | 32 bytes | old logs, and every log that a C2SP witness must follow |
//! | 2 | SHA-384, same prefixes `0x00` and `0x01` | 48 bytes | every new log |
//!
//! The hash of a log is fixed for the life of the log. A tree is made for one algorithm
//! ([`Tree::with_alg`]), and it refuses a hash of another one. A [`struct@Hash`] has the width of its
//! algorithm and carries the algorithm, so the verifiers compare the algorithm of the leaf, of every
//! proof hash and of the root before they hash anything. An id that this build does not know is
//! [`UnknownTreeAlg`], and nothing guesses it. [`Tree::new`], [`leaf_hash`] and [`empty_root`] are the
//! algorithm 1 forms: RFC 9162 and C2SP interop, the form of the old logs.
//!
//! The C2SP texts (`tlog-checkpoint`, `tlog-witness`, the tile format) carry hashes of 32 bytes, so no C2SP
//! witness can follow a log of algorithm 2. The consequence is written down in the docs of `azlin-tlog`.
//!
//! - [`struct@Hash`], [`TreeAlg`], [`LeafIndex`], [`TreeSize`]: the vocabulary. [`leaf_hash`], [`node_hash`],
//!   [`empty_root`] and the methods of [`TreeAlg`]: the hash rules.
//! - [`LeafStore`] (the seam to the disk: three methods, no way to change or remove a leaf) and
//!   [`MemStore`]; [`Tree`] over a store, with [`Tree::root`], [`Tree::root_at`],
//!   [`Tree::inclusion_proof`] and [`Tree::consistency_proof`].
//! - [`verify_inclusion`] and [`verify_consistency`]: pure functions, used by nodes, AzCtl, AzWorkspace,
//!   the apps' updater and (as wasm) the `drive.azlin.io` service worker; hence the hash role of
//!   `azlin-crypto` is the only dependency, and the crate itself is `no_std` with `alloc`.
//! - Limits ([`MAX_PROOF_HASHES`], [`MAX_LEAVES`], [`MAX_HASH_LEN`]) are checked before any work, and every
//!   failure is a typed error ([`StoreError`], [`TreeError`], [`ProofError`], [`HashLengthError`]).
//!
//! ```
//! use azlin_merkle::{verify_consistency, verify_inclusion, MemStore, Tree, TreeSize};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let mut tree = Tree::new(MemStore::new())?;
//! for release in [&b"node image 1"[..], b"drive bundle 7", b"azdrive 0.3.0"] {
//!     tree.append(release)?;
//! }
//! let checkpoint_root = tree.root()?;
//! let leaf = azlin_merkle::leaf_hash(b"drive bundle 7");
//! let proof = tree.inclusion_proof(azlin_merkle::LeafIndex(1), tree.size())?;
//! // The caller compares `proof.size` with the checkpoint's size, then:
//! verify_inclusion(&leaf, &proof, &checkpoint_root)?;
//!
//! // Later the log has grown: the old checkpoint must be a prefix of the new one.
//! tree.append(b"azdrive 0.3.1")?;
//! let consistency = tree.consistency_proof(TreeSize(3), tree.size())?;
//! verify_consistency(&consistency, &checkpoint_root, &tree.root()?)?;
//! # Ok(())
//! # }
//! ```
//!
//! The tree of a new log uses algorithm 2:
//!
//! ```
//! use azlin_merkle::{verify_inclusion, LeafIndex, MemStore, Tree, TreeAlg};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let alg = TreeAlg::NEW_LOGS;
//! let mut tree = Tree::with_alg(alg, MemStore::new())?;
//! tree.append(b"azdrive 0.3.0")?;
//! tree.append(b"azdrive 0.3.1")?;
//! let root = tree.root()?;
//! assert_eq!(root.as_bytes().len(), 48);
//! let proof = tree.inclusion_proof(LeafIndex(1), tree.size())?;
//! // The leaf hash, the proof and the root have one algorithm, or the verifier refuses.
//! verify_inclusion(&alg.leaf_hash(b"azdrive 0.3.1"), &proof, &root)?;
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]
#![cfg_attr(not(test), no_std)]

extern crate alloc;

mod hash;
mod proof;
mod store;
mod tree;

#[cfg(test)]
mod reference;
#[cfg(test)]
mod tests;

pub use hash::{
    empty_root, leaf_hash, node_hash, Hash, HashLengthError, LeafIndex, TreeAlg, TreeSize,
    UnknownTreeAlg, MAX_HASH_LEN, TREE_ALGS,
};
pub use proof::{
    verify_consistency, verify_inclusion, ConsistencyProof, InclusionProof, ProofError,
    MAX_PROOF_HASHES,
};
pub use store::{LeafStore, MemStore, StoreError};
pub use tree::{Tree, TreeError, MAX_LEAVES};
