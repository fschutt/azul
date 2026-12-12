//! A small filter of the identifiers of one file. "Usages" asks it which files can hold a name
//! before it reads them. A name that is not in the filter is not in the file. A name that is in
//! the filter may still be missing (a few in a hundred): the file is then read and scanned.
//!
//! The size follows the file: one bit for every 4 bytes of source, rounded up to a power of two,
//! at least 256 bits and at most 1 Mi bits. Two bits are set for every identifier token.

use crate::hash::hash64;
use crate::tok::{Tok, T};

const SEED: u64 = 0x0049_4442_4c4d;
const MIN_WORDS: usize = 4;
const MAX_WORDS: usize = 16 * 1024;

/// The filter of the identifier tokens `toks` of `src`.
pub fn build(src: &[u8], toks: &[Tok]) -> Vec<u64> {
    let words = (src.len() / 256).next_power_of_two().clamp(MIN_WORDS, MAX_WORDS);
    let mask = (words * 64 - 1) as u64;
    let mut bits = vec![0u64; words];
    for t in toks {
        if t.kind != T::Ident {
            continue;
        }
        let Some(name) = src.get(t.start as usize..t.end as usize) else { continue };
        let (a, b) = positions(name, mask);
        bits[(a >> 6) as usize] |= 1 << (a & 63);
        bits[(b >> 6) as usize] |= 1 << (b & 63);
    }
    bits
}

/// May the file that has the filter `bits` hold the identifier `name`? An empty filter (a file
/// that has none) answers yes.
pub fn may_contain(bits: &[u64], name: &[u8]) -> bool {
    if bits.is_empty() || !bits.len().is_power_of_two() {
        return true;
    }
    let mask = (bits.len() * 64 - 1) as u64;
    let (a, b) = positions(name, mask);
    ((bits[(a >> 6) as usize] >> (a & 63)) & 1) == 1 && ((bits[(b >> 6) as usize] >> (b & 63)) & 1) == 1
}

#[inline]
fn positions(name: &[u8], mask: u64) -> (u64, u64) {
    let h = hash64(name, SEED);
    (h & mask, (h >> 32) & mask)
}

#[cfg(test)]
#[path = "bloom_test.rs"]
mod tests;
