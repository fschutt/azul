//! The algorithm ids and the content id of everything the forge hashes.
//!
//! ONE NUMBER SPACE. The ids are the ones of the crypto audit (briefs/crypto_audit_2026-12-09.md,
//! section 0.3) and they are `azlin-crypto`'s ([`azul_crypto::ids`]): signatures 1 to 4, hashes 32
//! to 36. This file re-exports the ones the forge's formats name and keeps what is the forge's
//! own: the content id [`HashId`]. The algorithms, the suites and the signature sets are
//! `azlin-crypto`'s: a signature is made and checked with [`azul_crypto::sig`], a hash with
//! [`azul_crypto::hash`] (the seam to this crate's packs is [`crate::hasher::CryptoHasher`]).
//!
//! RULE: no algorithm is hard-coded in a stored or wire format. A hash carries its algorithm id,
//! so a later hash can be accepted without rewriting the old ids. Nothing has a fixed size: a digest
//! is a vector with a cap that says so ([`crate::limits`]).

use azul_crypto::hash::{HashAlg, HashRole};
use serde::{Deserialize, Serialize};

pub use azul_crypto::ids::{
    AlgId, BLAKE3_256, ED25519, ML_DSA_65, ML_DSA_87, SHA256, SHA384, SHA3_512, SHA512,
    SLH_DSA_SHAKE_256S,
};

use crate::limits::MAX_DIGEST_BYTES;

/// The hash new content ids use: SHA-384 (collision resistance of 192 bits, which public ids need).
#[must_use]
pub fn default_hash() -> HashAlg {
    HashRole::Content.alg()
}

/// A content id: the algorithm's id and the digest. The algorithm is part of the id, so a later
/// hash can be accepted without rewriting the old ones.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct HashId {
    pub alg: AlgId,
    pub digest: Vec<u8>,
}

impl HashId {
    /// Whether the digest has the length its algorithm says and is not absurdly long. An algorithm
    /// this build does not know passes the length check (it is carried, not judged).
    #[must_use]
    pub fn well_formed(&self) -> bool {
        self.digest.len() <= MAX_DIGEST_BYTES
            && match HashAlg::from_id(self.alg) {
                Ok(known) => known.digest_len() == self.digest.len(),
                Err(_) => true,
            }
    }

    /// Whether this algorithm may be used for an id written today (not only read).
    #[must_use]
    pub fn is_for_new_ids(&self) -> bool {
        HashAlg::from_id(self.alg).is_ok_and(HashAlg::for_ids)
    }
}

#[cfg(test)]
#[path = "algs_test.rs"]
mod algs_test;
