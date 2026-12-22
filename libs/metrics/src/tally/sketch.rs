//! How many different visitors there were, without a list of them: a HyperLogLog sketch. A hash of a visitor picks one of 4096 registers
//! and the register keeps the longest run of zero bits it has seen. The same visitor changes nothing the second time, and the sketch of
//! several servers is the greater number of each register: a visitor who was on two of them is one.
//!
//! The estimate is the one of Ertl (2017, "New cardinality estimation algorithms for HyperLogLog sketches"), good from one visitor to
//! billions without a table of corrections. Its standard error is 1.04 / 64 = 1.6 %: 95 of 100 estimates are within 3.3 %.
//!
//! This crate makes no hash. The caller hands in 64 bits that look random; for visitors they come from a key that is gone after the day.

/// The registers: 2^12.
pub const REGISTERS: usize = 1 << BITS;
const BITS: u32 = 12;
/// The highest number a register can have: 52 bits are left for the run, and one more when all of them are zero.
pub const HIGHEST: u8 = (64 - BITS + 1) as u8;

/// What a hash does to a sketch: which register, and how high.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mark {
    pub register: u16,
    pub height: u8,
}

/// The mark of a hash.
#[must_use]
pub fn mark(hash: u64) -> Mark {
    let register = u16::try_from(hash >> (64 - BITS)).unwrap_or(0);
    // The bit behind the 52 ends the run.
    let rest = (hash << BITS) | (1 << (BITS - 1));
    Mark { register, height: u8::try_from(rest.leading_zeros() + 1).unwrap_or(HIGHEST) }
}

/// The registers.
#[derive(Clone, PartialEq, Eq)]
pub struct Sketch(Box<[u8; REGISTERS]>);

impl Default for Sketch {
    fn default() -> Sketch {
        Sketch(Box::new([0; REGISTERS]))
    }
}

impl std::fmt::Debug for Sketch {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(out, "Sketch(about {})", self.estimate())
    }
}

impl Sketch {
    /// Raises the register of a mark. Returns whether it grew.
    pub fn raise(&mut self, mark: Mark) -> bool {
        let Some(slot) = self.0.get_mut(usize::from(mark.register)) else { return false };
        let grew = mark.height.min(HIGHEST) > *slot;
        *slot = (*slot).max(mark.height.min(HIGHEST));
        grew
    }

    #[must_use]
    pub fn registers(&self) -> &[u8; REGISTERS] {
        &self.0
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.iter().all(|one| *one == 0)
    }

    /// The union with another sketch: a copy of the same one, or the one of another server for the same day and key. Returns whether
    /// anything grew.
    pub fn join(&mut self, other: &Sketch) -> bool {
        let mut grew = false;
        for (mine, theirs) in self.0.iter_mut().zip(other.0.iter()) {
            grew |= theirs > mine;
            *mine = (*mine).max(*theirs);
        }
        grew
    }

    /// About how many different hashes went in.
    #[must_use]
    pub fn estimate(&self) -> u64 {
        let mut held = [0u32; HIGHEST as usize + 1];
        for register in self.0.iter() {
            held[usize::from((*register).min(HIGHEST))] += 1;
        }
        let m = REGISTERS as f64;
        let mut z = m * tau(1.0 - f64::from(held[usize::from(HIGHEST)]) / m);
        for count in held[1..usize::from(HIGHEST)].iter().rev() {
            z = 0.5 * (z + f64::from(*count));
        }
        z += m * sigma(f64::from(held[0]) / m);
        let estimate = m * m / (2.0 * std::f64::consts::LN_2 * z);
        if estimate.is_finite() { estimate.round() as u64 } else { u64::MAX }
    }

    /// The registers as bytes: the ones that are not zero one by one, or all of them with six bits each, whichever is shorter.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut few = vec![0u8];
        let mut next = 0usize;
        for (at, height) in self.0.iter().enumerate().filter(|(_, height)| **height > 0) {
            super::book::put(&mut few, (at - next) as u64);
            few.push(*height);
            next = at + 1;
            if few.len() > 1 + REGISTERS * 6 / 8 {
                break;
            }
        }
        if few.len() <= REGISTERS * 6 / 8 {
            return few;
        }
        let mut all = Vec::with_capacity(1 + REGISTERS * 6 / 8);
        all.push(1u8);
        for four in self.0.chunks_exact(4) {
            let word = four.iter().fold(0u32, |word, one| (word << 6) | u32::from(*one & 0x3F));
            all.extend_from_slice(&word.to_be_bytes()[1..]);
        }
        all
    }

    /// The sketch of [`Sketch::to_bytes`]; `None` for bytes that are none.
    #[must_use]
    pub fn of_bytes(bytes: &[u8]) -> Option<Sketch> {
        let mut out = Sketch::default();
        let (form, rest) = bytes.split_first()?;
        match form {
            0 => {
                let mut at = 0usize;
                let mut rest = rest;
                while !rest.is_empty() {
                    let skipped = usize::try_from(super::book::take(&mut rest)?).ok()?;
                    let (height, after) = rest.split_first()?;
                    at = at.checked_add(skipped)?;
                    *out.0.get_mut(at)? = Some(*height).filter(|height| (1..=HIGHEST).contains(height))?;
                    (at, rest) = (at + 1, after);
                }
            }
            1 if rest.len() == REGISTERS * 6 / 8 => {
                for (four, three) in out.0.chunks_exact_mut(4).zip(rest.chunks_exact(3)) {
                    let word = u32::from_be_bytes([0, three[0], three[1], three[2]]);
                    for (slot, shift) in four.iter_mut().zip([18, 12, 6, 0]) {
                        *slot = u8::try_from((word >> shift) & 0x3F).ok().filter(|height| *height <= HIGHEST)?;
                    }
                }
            }
            _ => return None,
        }
        Some(out)
    }
}

fn sigma(share: f64) -> f64 {
    if share >= 1.0 {
        return f64::INFINITY;
    }
    let (mut x, mut y, mut z) = (share, 1.0, share);
    loop {
        x *= x;
        let before = z;
        z += x * y;
        y += y;
        if z == before {
            return z;
        }
    }
}

fn tau(share: f64) -> f64 {
    if share <= 0.0 || share >= 1.0 {
        return 0.0;
    }
    let (mut x, mut y, mut z) = (share, 1.0, 1.0 - share);
    loop {
        x = x.sqrt();
        let before = z;
        y *= 0.5;
        z -= (1.0 - x).powi(2) * y;
        if z == before {
            return z / 3.0;
        }
    }
}
