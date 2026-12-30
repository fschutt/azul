//! Into how many objects an index is cut.
//!
//! An index of a million chunks has about 30 MB. Whoever saves one file changes a few lines of it and
//! should not have to write all of it again. So the lines are divided by the first bits of the ids: the
//! chunks into 1, 2, 4 ... objects, and the packs too. The ids are hashes, so the objects come out about
//! equally long, 15 to 30 KB each.
//!
//! How many there are follows from the number of the lines alone. So two devices with the same index write
//! the same objects, whatever way each of them came there, and an object that did not change does not have
//! to be stored again.

use core::fmt;

use crate::ids::{ChunkId, PackId};

/// So many lines an object has at most on average.
const LINES: usize = 1024;

/// The most bits by which lines are divided. 16,777,216 lines make 16,384 objects.
const MOST_BITS: u8 = 14;

/// One object of a stored index.
///
/// As a text it is the name under which the repository keeps the object, for example `chunks-03-0005`: the
/// chunks whose ids begin with the three bits 101.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ShardName {
    /// The object that says how many others there are.
    Head,
    /// Some of the packs.
    Packs {
        /// How many bits of the id divide the packs.
        bits: u8,
        /// The value of these bits.
        prefix: u16,
    },
    /// The places of some of the chunks.
    Chunks {
        /// How many bits of the id divide the chunks.
        bits: u8,
        /// The value of these bits.
        prefix: u16,
    },
}

impl fmt::Display for ShardName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ShardName::Head => f.write_str("head"),
            ShardName::Packs { bits, prefix } => write!(f, "packs-{bits:02}-{prefix:04x}"),
            ShardName::Chunks { bits, prefix } => write!(f, "chunks-{bits:02}-{prefix:04x}"),
        }
    }
}

impl ShardName {
    /// The objects for so many packs, in order.
    pub(super) fn of_packs(packs: usize) -> impl Iterator<Item = ShardName> {
        let bits = bits_for(packs);
        prefixes(bits).map(move |prefix| ShardName::Packs { bits, prefix })
    }

    /// The objects for so many places of chunks, in order.
    pub(super) fn of_chunks(chunks: usize) -> impl Iterator<Item = ShardName> {
        let bits = bits_for(chunks);
        prefixes(bits).map(move |prefix| ShardName::Chunks { bits, prefix })
    }

    /// Whether a pack belongs into this object.
    pub(super) fn has_pack(&self, id: &PackId) -> bool {
        match self {
            ShardName::Packs { bits, prefix } => prefix_of(id.as_bytes(), *bits) == *prefix,
            ShardName::Head | ShardName::Chunks { .. } => false,
        }
    }

    /// Whether a chunk belongs into this object.
    pub(super) fn has_chunk(&self, id: &ChunkId) -> bool {
        match self {
            ShardName::Chunks { bits, prefix } => prefix_of(id.as_bytes(), *bits) == *prefix,
            ShardName::Head | ShardName::Packs { .. } => false,
        }
    }

    /// The lowest id that belongs into this object, and the highest.
    pub(super) fn range(&self) -> ([u8; 16], [u8; 16]) {
        let (bits, prefix) = match self {
            ShardName::Head => (0, 0),
            ShardName::Packs { bits, prefix } | ShardName::Chunks { bits, prefix } => {
                (*bits, *prefix)
            }
        };
        let free = 16u32.saturating_sub(u32::from(bits));
        let first = prefix.checked_shl(free).unwrap_or(0);
        let others = u16::MAX.checked_shr(u32::from(bits)).unwrap_or(0);
        let [low_a, low_b] = first.to_be_bytes();
        let [high_a, high_b] = (first | others).to_be_bytes();
        let (mut low, mut high) = ([0u8; 16], [0xffu8; 16]);
        let [a, b, ..] = &mut low;
        (*a, *b) = (low_a, low_b);
        let [a, b, ..] = &mut high;
        (*a, *b) = (high_a, high_b);
        (low, high)
    }
}

/// By how many bits so many lines are divided.
fn bits_for(lines: usize) -> u8 {
    let mut bits = 0u8;
    while bits < MOST_BITS && lines > LINES << bits {
        bits += 1;
    }
    bits
}

fn prefixes(bits: u8) -> impl Iterator<Item = u16> {
    // `bits` is at most 14.
    0..(1u16 << bits)
}

/// The first bits of an id as a number.
fn prefix_of(id: &[u8; 16], bits: u8) -> u16 {
    let [a, b, ..] = *id;
    u16::from_be_bytes([a, b])
        .checked_shr(16u32.saturating_sub(u32::from(bits)))
        .unwrap_or(0)
}
