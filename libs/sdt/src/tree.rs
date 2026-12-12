//! The hash tree over the stored blocks (section 2.9): `leaf_k = H(0x00 || stored block k)`,
//! `node = H(0x01 || left || right)`, an odd node moves up unchanged, the tree is stored level by level
//! with the leaves first. The tree of no blocks has the hash of nothing as its root, as in RFC 9162.

use crate::suite::{Suite, DIGEST_BYTES};

/// The levels of the tree: `levels[0]` are the leaves, the last level is the root alone. No leaves, no
/// levels.
#[must_use]
pub fn levels(suite: Suite, leaves: Vec<[u8; DIGEST_BYTES]>) -> Vec<Vec<[u8; DIGEST_BYTES]>> {
    if leaves.is_empty() {
        return Vec::new();
    }
    let mut all = vec![leaves];
    while let Some(last) = all.last() {
        if last.len() == 1 {
            break;
        }
        let next: Vec<[u8; DIGEST_BYTES]> = last
            .chunks(2)
            .map(|pair| match pair {
                [left, right] => suite.node(left, right),
                [only] => *only,
                _ => [0u8; DIGEST_BYTES],
            })
            .collect();
        all.push(next);
    }
    all
}

/// The root of the tree.
#[must_use]
pub fn root(suite: Suite, levels: &[Vec<[u8; DIGEST_BYTES]>]) -> [u8; DIGEST_BYTES] {
    levels.last().and_then(|level| level.first()).copied().unwrap_or_else(|| suite.digest(&[]))
}

/// The bytes of TREE: every level in order, the leaves first.
#[must_use]
pub fn to_bytes(levels: &[Vec<[u8; DIGEST_BYTES]>]) -> Vec<u8> {
    let mut out = Vec::with_capacity(levels.iter().map(|level| level.len() * DIGEST_BYTES).sum());
    for level in levels {
        for hash in level {
            out.extend_from_slice(hash);
        }
    }
    out
}

/// How many hashes a tree over `leaf_count` leaves stores (all levels).
#[must_use]
pub fn stored_hashes(leaf_count: u64) -> u64 {
    let mut total = 0u64;
    let mut width = leaf_count;
    while width > 0 {
        total += width;
        if width == 1 {
            break;
        }
        width = width.div_ceil(2);
    }
    total
}

#[cfg(test)]
#[path = "tree_test.rs"]
mod tests;
