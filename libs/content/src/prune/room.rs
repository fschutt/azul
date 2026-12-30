//! How far an account may be filled.
//!
//! A cleaning gives room back, but first it needs a little: its entry writes a few objects of the index anew. If new
//! files could take the last byte of an account, no cleaning could begin any more, and the account would stay full
//! for ever. So the room of one pack ([`KEPT_FREE`]) is kept for the entries that make room.

use super::clean::Step;
use crate::{pack::HARD_MAX, units::PackLen};

/// The room that new files leave free: that of the longest pack.
///
/// The index of about 130,000 chunks, 130 GB of files, fits in it as a whole. In a larger space an entry writes only the
/// objects anew in which a line has changed.
pub const KEPT_FREE: PackLen = HARD_MAX;

/// What something is written for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Write {
    /// A new file or a new version: its packs, the objects of the index, and the entry.
    NewFile,
    /// The entry that says that a person has removed files, with the objects that belong to it.
    RemovedFile,
    /// A new pack into which a cleaning copies what is still needed of old ones.
    CleaningPack,
    /// The entry of a cleaning, with the objects of the index.
    CleaningEntry,
}

/// Whether there is room for a write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Room {
    /// It fits.
    Enough,
    /// The account is full for this kind of write.
    Full,
}

impl Write {
    /// How much this kind of write leaves free.
    const fn leaves_free(self) -> PackLen {
        match self {
            // A new pack of a cleaning comes before the old ones go. If it took the last room, there would be none
            // for the entry that lets them go.
            Write::NewFile | Write::CleaningPack => KEPT_FREE,
            Write::RemovedFile | Write::CleaningEntry => PackLen::ZERO,
        }
    }

    /// Whether `more` bytes may be written, in an account that has `used` of its `most` bytes.
    #[must_use]
    pub fn room(self, used: u64, more: u64, most: u64) -> Room {
        let then = used
            .saturating_add(more)
            .saturating_add(u64::from(self.leaves_free().get()));
        if then <= most {
            Room::Enough
        } else {
            Room::Full
        }
    }
}

impl Step<'_> {
    /// What the step writes, if it writes at all.
    #[must_use]
    pub const fn write(&self) -> Option<Write> {
        match self {
            Step::Publish { .. } => Some(Write::CleaningEntry),
            Step::Store(_) => Some(Write::CleaningPack),
            Step::Read(_) | Step::Delete(_) | Step::Done(_) => None,
        }
    }
}
