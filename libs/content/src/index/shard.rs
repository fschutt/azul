//! Into how many objects an index is cut.
//!
//! An index of a million chunks has about 50 MB. Whoever saves one file changes a few lines of it and must not
//! have to write all of it again. A cleaning has the same need: in a full account there is no room for a second
//! copy of the index. So the lines are divided by the first bits of the ids: the chunks into 1, 2, 3 ... objects,
//! and the packs too. The ids are hashes, so the objects come out about equally long, 6 to 12 KB each.
//!
//! # When there are more lines
//!
//! One object after the other is cut in two. Example: with three objects the lines are divided by one bit, and
//! those of bit 0 by a second one:
//!
//! ```text
//! 1 object    all
//! 2 objects   0      1
//! 3 objects   00 01  1
//! 4 objects   00 01  10 11
//! ```
//!
//! So 128 more lines cost one more cut, and there is never a day on which the whole index is written anew. How many
//! objects there are stands in the head. Only an entry with new files changes the number, a cleaning never does.

use core::fmt;

use crate::ids::{ChunkId, PackId};

/// So many lines an object has on average, when all of them are cut equally often.
const LINES: usize = 128;

/// The most objects for the chunks, and for the packs: 65,536. With them 16,777,216 lines make 256 lines each.
const MOST: u32 = 1 << 16;

/// The number of objects may be this many times too large before it goes down again. Without that a space with
/// files that come and go would cut the same object and join it again every day.
const LOOSE: u32 = 4;

/// So many cuts one entry takes back at most.
const JOINED_AT_ONCE: u32 = 64;

/// By how many bits the objects of one folder are divided.
const FOLDER_BITS: u32 = 7;

/// One object of a stored index.
///
/// As a text it is the name under which the repository keeps the object, for example `chunks-03/000/05`: the
/// chunks whose ids begin with the three bits 101. The text has the form of a path with at most 128 names in a
/// folder. So the lists of names, if the repository keeps one for each folder, stay short too.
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
        let (kind, bits, prefix) = match self {
            ShardName::Head => return f.write_str("head"),
            ShardName::Packs { bits, prefix } => ("packs", bits, prefix),
            ShardName::Chunks { bits, prefix } => ("chunks", bits, prefix),
        };
        let folder = prefix.checked_shr(FOLDER_BITS).unwrap_or(0);
        let in_it = prefix & !u16::MAX.checked_shl(FOLDER_BITS).unwrap_or(0);
        write!(f, "{kind}-{bits:02}/{folder:03x}/{in_it:02x}")
    }
}

impl ShardName {
    /// The most objects in one folder.
    pub(super) const IN_FOLDER: u64 = 1 << FOLDER_BITS;

    /// The folder of the object: the same for up to 128 objects.
    pub(super) const fn folder(&self) -> ShardName {
        match self {
            ShardName::Head => ShardName::Head,
            ShardName::Packs { bits, prefix } => ShardName::Packs {
                bits: *bits,
                prefix: *prefix >> FOLDER_BITS,
            },
            ShardName::Chunks { bits, prefix } => ShardName::Chunks {
                bits: *bits,
                prefix: *prefix >> FOLDER_BITS,
            },
        }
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

/// Into how many objects the packs are divided, or the chunks: 1 to 65,536.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Cut(u32);

impl Cut {
    /// All lines in one object.
    pub(super) const ONE: Cut = Cut(1);

    /// The number that a stored head says; `None` when it is none that an index can have.
    pub(super) fn new(objects: u64) -> Option<Cut> {
        let objects = u32::try_from(objects).ok()?;
        (1..=MOST).contains(&objects).then_some(Cut(objects))
    }

    /// The number of objects.
    pub(super) const fn get(self) -> u32 {
        self.0
    }

    /// So many objects that each has at most 128 lines on average.
    fn enough_for(lines: usize) -> Cut {
        let objects = u32::try_from(lines.div_ceil(LINES)).unwrap_or(MOST);
        Cut(objects.clamp(1, MOST))
    }

    /// The number for an entry after which there are so many lines. New lines bring the cuts that they need. When
    /// most lines are gone, a few of the cuts are taken back with each entry.
    pub(super) fn for_lines(self, lines: usize) -> Cut {
        let enough = Cut::enough_for(lines);
        let loose = Cut(enough.0.saturating_mul(LOOSE).min(MOST));
        let joined = Cut(self.0.saturating_sub(JOINED_AT_ONCE));
        self.max(enough).min(loose.max(joined))
    }

    /// The bits that divide all lines, and how many of the prefixes are divided by one more.
    fn bits(self) -> (u8, u32) {
        let bits = self.0.checked_ilog2().unwrap_or(0);
        let more = self.0.saturating_sub(1u32 << bits.min(16));
        (u8::try_from(bits).unwrap_or(16), more)
    }

    /// The bits and the prefix of the object in which a line with this id stands.
    fn part_of(self, id: &[u8; 16]) -> (u8, u16) {
        let (bits, more) = self.bits();
        let prefix = prefix_of(id, bits);
        if u32::from(prefix) < more {
            let bits = bits.saturating_add(1);
            (bits, prefix_of(id, bits))
        } else {
            (bits, prefix)
        }
    }

    /// The bits and the prefixes of all objects.
    fn parts(self) -> impl Iterator<Item = (u8, u16)> {
        let (bits, more) = self.bits();
        let cut_again =
            (0..more.saturating_mul(2)).map(move |prefix| (bits.saturating_add(1), prefix));
        let others = (more..1u32 << bits.min(16)).map(move |prefix| (bits, prefix));
        // A prefix has at most 16 bits.
        cut_again
            .chain(others)
            .filter_map(|(bits, prefix)| Some((bits, u16::try_from(prefix).ok()?)))
    }

    /// The object in which a pack stands.
    pub(super) fn of_pack(self, id: &PackId) -> ShardName {
        let (bits, prefix) = self.part_of(id.as_bytes());
        ShardName::Packs { bits, prefix }
    }

    /// The object in which the places of a chunk stand.
    pub(super) fn of_chunk(self, id: &ChunkId) -> ShardName {
        let (bits, prefix) = self.part_of(id.as_bytes());
        ShardName::Chunks { bits, prefix }
    }

    /// All objects with packs.
    pub(super) fn packs(self) -> impl Iterator<Item = ShardName> {
        self.parts()
            .map(|(bits, prefix)| ShardName::Packs { bits, prefix })
    }

    /// All objects with places of chunks.
    pub(super) fn chunks(self) -> impl Iterator<Item = ShardName> {
        self.parts()
            .map(|(bits, prefix)| ShardName::Chunks { bits, prefix })
    }
}

/// The first bits of an id as a number.
fn prefix_of(id: &[u8; 16], bits: u8) -> u16 {
    let [a, b, ..] = *id;
    u16::from_be_bytes([a, b])
        .checked_shr(16u32.saturating_sub(u32::from(bits)))
        .unwrap_or(0)
}
