//! The 64-bit hash of the index: wyhash style (multiply two 64-bit words, fold the 128-bit
//! product). It names file contents and keys the string tables. Not a cryptographic hash.

const P0: u64 = 0xa076_1d64_78bd_642f;
const P1: u64 = 0xe703_7ed1_a0b4_28db;
const P2: u64 = 0x8ebc_6af0_9c88_c6e3;
const P3: u64 = 0x5899_65cc_7537_4cc3;

#[inline(always)]
fn mum(a: u64, b: u64) -> u64 {
    let r = (a as u128).wrapping_mul(b as u128);
    (r as u64) ^ ((r >> 64) as u64)
}

#[inline(always)]
fn r64(b: &[u8], at: usize) -> u64 {
    let mut w = [0u8; 8];
    w.copy_from_slice(&b[at..at + 8]);
    u64::from_le_bytes(w)
}

/// A 64-bit hash of `data` under `seed`. The same bytes and seed always give the same value, on
/// every platform (the cache files store it).
pub fn hash64(data: &[u8], seed: u64) -> u64 {
    let len = data.len();
    let mut h = seed ^ P0 ^ (len as u64).wrapping_mul(P3);
    let mut at = 0usize;
    while at + 16 <= len {
        h = mum(r64(data, at) ^ P1, r64(data, at + 8) ^ h);
        at += 16;
    }
    let rest = len - at;
    let (a, b) = if rest >= 8 {
        let mut w = [0u8; 8];
        let tail = &data[at + 8..];
        w[..tail.len()].copy_from_slice(tail);
        (r64(data, at), u64::from_le_bytes(w))
    } else {
        let mut w = [0u8; 8];
        w[..rest].copy_from_slice(&data[at..]);
        (u64::from_le_bytes(w), 0)
    };
    mum(a ^ P1, b ^ h) ^ mum(h ^ P2, (len as u64) ^ P3)
}

#[cfg(test)]
#[path = "hash_test.rs"]
mod tests;
