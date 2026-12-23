//! A board handed from one computer of a session to another: a COPY. What arrives is a board of its own there, beside the ones that are there
//! already; nothing of the other's is written over, and nothing goes back.
//!
//! It goes in three steps. The sender OFFERS it (its name, its size, its hash); nothing of it leaves before the person at the other side has
//! said yes (an own computer says yes by itself, its person has just sent it). The receiver then ASKS for it a stretch at a time, so that
//! neither side has more under way than a stretch; and what does not have the size and the hash that were offered is thrown away.
//!
//! Pure: bytes and offsets, no link and no clock. `session.rs` carries the frames and says who may.

use azul_crypto::ct::ct_eq;
use azul_crypto::hash::{hash, HashAlg};

use crate::limits::{GIFT_PART_BYTES, GIFT_STRETCH_PARTS, MAX_GIFT_BYTES};

/// The hash a gift is offered with.
#[must_use]
pub fn hash_of(bytes: &[u8]) -> [u8; 32] {
    let digest = hash(HashAlg::Sha256, bytes).bytes;
    let mut out = [0u8; 32];
    for (to, from) in out.iter_mut().zip(digest.iter()) {
        *to = *from;
    }
    out
}

/// The parts of `bytes` from `from` on that one asking gets: where each begins and what it is.
#[must_use]
pub fn stretch(bytes: &[u8], from: usize) -> Vec<(usize, &[u8])> {
    let Some(rest) = bytes.get(from..) else {
        return Vec::new();
    };
    rest.chunks(GIFT_PART_BYTES).take(GIFT_STRETCH_PARTS).enumerate().map(|(i, part)| (from + i * GIFT_PART_BYTES, part)).collect()
}

/// What a part made of a gift that comes in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// More of this stretch is on its way.
    Wait,
    /// The stretch is whole: the next one is to be asked for, from here.
    Ask(usize),
    /// All of it is here, and it is what was offered.
    Whole(Vec<u8>),
    /// It is not what was offered.
    Broken(&'static str),
}

/// A gift that comes in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Incoming {
    size: usize,
    hash: [u8; 32],
    got: Vec<u8>,
    /// How far was asked for.
    asked: usize,
}

impl Incoming {
    /// A gift of `size` bytes with `hash` (`None`: there is none of that size).
    #[must_use]
    pub fn new(size: u32, hash: [u8; 32]) -> Option<Self> {
        let size = usize::try_from(size).ok().filter(|n| (1..=MAX_GIFT_BYTES).contains(n))?;
        // (the memory is taken as the bytes come: a size is only a word)
        Some(Incoming { size, hash, got: Vec::new(), asked: 0 })
    }

    /// Asks for the next stretch: where it begins.
    pub fn ask(&mut self) -> usize {
        self.asked = (self.got.len() + GIFT_PART_BYTES * GIFT_STRETCH_PARTS).min(self.size);
        self.got.len()
    }

    /// How much is here, in percent.
    #[must_use]
    pub fn percent(&self) -> u8 {
        u8::try_from(self.got.len() * 100 / self.size).unwrap_or(100)
    }

    /// The part at `from` came.
    pub fn take(&mut self, from: u32, part: &[u8]) -> Step {
        // the parts come in order, each where the one before ended, and none that was not asked for
        if usize::try_from(from) != Ok(self.got.len()) {
            return Step::Broken("a part that does not follow the one before");
        }
        if part.is_empty() || part.len() > GIFT_PART_BYTES || self.got.len() + part.len() > self.asked {
            return Step::Broken("a part nobody asked for");
        }
        self.got.extend_from_slice(part);
        if self.got.len() < self.asked {
            return Step::Wait;
        }
        if self.got.len() < self.size {
            return Step::Ask(self.ask());
        }
        let bytes = std::mem::take(&mut self.got);
        if ct_eq(&hash_of(&bytes), &self.hash) {
            Step::Whole(bytes)
        } else {
            Step::Broken("the bytes are not the ones that were offered")
        }
    }
}

#[cfg(test)]
#[path = "session_gift_test.rs"]
mod session_gift_test;
