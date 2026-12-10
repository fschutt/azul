//! The hash seam of the packs, filled by `azlin-crypto`: [`CryptoHasher`] is the [`PackHasher`] an
//! app passes to [`crate::ops::seal`], [`crate::store`] and the rest. It computes every hash of the
//! registry (SHA-256, SHA-384, SHA-512, SHA3-512, BLAKE3-256) and nothing else.

use azul_crypto::hash::{hash, HashAlg};

use crate::algs::AlgId;
use crate::ops::PackHasher;

/// The real hash functions, through `azlin-crypto`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CryptoHasher;

impl PackHasher for CryptoHasher {
    fn digest(&self, alg: AlgId, bytes: &[u8]) -> Option<Vec<u8>> {
        let known = HashAlg::from_id(alg).ok()?;
        Some(hash(known, bytes).bytes)
    }
}

#[cfg(test)]
#[path = "hasher_test.rs"]
mod hasher_test;
