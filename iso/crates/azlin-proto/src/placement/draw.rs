//! The straw2 draw in integer math only.
//!
//! Each candidate gets a cost `-log2(u) / weight` from a uniform `u` of its own hash; the lowest
//! cost wins. This is weighted rendezvous hashing (Ceph's straw2): a candidate wins with a chance
//! proportional to its weight, and a change to one candidate's weight moves data only to or from
//! that candidate. The logarithm is computed by repeated squaring in fixed point and costs are
//! compared by cross-multiplying, so x86, ARM and wasm compute bit-identical placements; floating
//! point could round differently on one of them, and readers would then look in the wrong place.

use std::cmp::Ordering;

/// The level a draw is for, mixed into the hash so a datacenter's draws are independent of a
/// disk's with the same number.
pub const LEVEL_DC: u8 = 1;
pub const LEVEL_SERVER: u8 = 2;
pub const LEVEL_DISK: u8 = 3;

const SEED_A: u64 = 0x9E37_79B9_7F4A_7C15;
const SEED_B: u64 = 0xD1B5_4A32_D192_ED03;

/// The splitmix64 finaliser: every input bit reaches every output bit.
pub fn mix64(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// The hash of one (group, position, level, item) draw.
pub fn hash64(pg: u32, pos: u8, level: u8, item: u32) -> u64 {
    let a = mix64(((u64::from(pg) << 32) | u64::from(item)) ^ SEED_A);
    let b = mix64(((u64::from(level) << 8) | u64::from(pos)) ^ SEED_B);
    mix64(a.wrapping_add(b))
}

/// `-log2(x / 2^32)` in 32.32 fixed point, for `x` in `1..=2^32` (0 and larger values are
/// clamped into that range). The integer part is the bit length; each of the 32 squarings of the
/// mantissa yields one fractional bit. The result is at most `32 << 32`.
pub fn neg_log2_q32(x: u64) -> u64 {
    let x = x.clamp(1, 1 << 32);
    // x >= 1, so leading_zeros <= 63 and ip <= 32
    let ip = 63 - x.leading_zeros();
    // the mantissa x / 2^ip in [1, 2), held as m * 2^62: below 2^63, so m * m fits in 128 bits
    let mut m: u128 = u128::from(x) << (62 - ip);
    let mut frac: u64 = 0;
    for _ in 0..32 {
        m = (m * m) >> 62;
        frac <<= 1;
        if m >= 1 << 63 {
            m >>= 1;
            frac |= 1;
        }
    }
    (32u64 << 32).saturating_sub((u64::from(ip) << 32) | frac)
}

/// The draw's cost before the weight: `-log2(u)` for the top 32 bits of the hash as `u`.
pub fn cost(pg: u32, pos: u8, level: u8, item: u32) -> u64 {
    let u = hash64(pg, pos, level, item) >> 32;
    neg_log2_q32(u + 1)
}

/// One scored candidate: the lower `cost / weight`, the better. `weight` is never 0 (a weightless
/// candidate never draws).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Score {
    pub cost: u64,
    pub weight: u64,
}

impl Score {
    pub fn of(pg: u32, pos: u8, level: u8, item: u32, weight: u64) -> Score {
        Score {
            cost: cost(pg, pos, level, item),
            weight: weight.max(1),
        }
    }

    /// Compares `cost / weight` exactly: `a/b < c/d` iff `a*d < c*b` (both weights positive; the
    /// products stay below 2^102).
    pub fn cmp_cost(&self, other: &Score) -> Ordering {
        let l = u128::from(self.cost) * u128::from(other.weight);
        let r = u128::from(other.cost) * u128::from(self.weight);
        l.cmp(&r)
    }
}
