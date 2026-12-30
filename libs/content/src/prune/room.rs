//! How far an account may be filled, and who may fill it.
//!
//! A cleaning gives room back, but first it needs a little: its entry writes a few objects of the index anew, and what
//! is still needed of half-empty packs goes into a new pack before the old ones are deleted. If new files could take
//! the last byte of an account, no cleaning could begin any more, and the account would stay full for ever. So two
//! rooms are kept:
//!
//! | what | who keeps it | who may use it |
//! |---|---|---|
//! | one pack before the end of the plan ([`KEPT_FREE`]) | this program: new files stop there | a new pack of a cleaning |
//! | some room beyond the plan | the storage, for all devices of the account together | entries and the objects of the repository |
//!
//! Two devices can take the last of it at the same moment. One of them then hears that there is none
//! ([`Published::NoRoom`](super::Published::NoRoom), [`StoreAnswer::NoRoom`](super::StoreAnswer::NoRoom)), and
//! leaves everything as it was.

use super::clean::Step;
use crate::{pack::HARD_MAX, units::PackLen};

/// The room that new files leave free before the end of the plan: that of the longest pack.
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

/// How much a place takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Takes {
    /// The device knows of no limit: a bucket at another provider, or a folder.
    Everything,
    /// An account with a plan.
    Plan {
        /// The bytes that are stored.
        used: u64,
        /// The bytes of the plan.
        most: u64,
        /// The bytes beyond the plan that the storage still takes for entries and for objects of the repository.
        beyond: u64,
    },
}

impl Takes {
    /// How many bytes may be written.
    #[must_use]
    pub fn free(&self, write: Write) -> u64 {
        let (used, most, beyond) = match self {
            Takes::Everything => return u64::MAX,
            Takes::Plan { used, most, beyond } => (*used, *most, *beyond),
        };
        let end = match write {
            Write::NewFile => most.saturating_sub(u64::from(KEPT_FREE.get())),
            Write::CleaningPack => most,
            Write::RemovedFile | Write::CleaningEntry => most.saturating_add(beyond),
        };
        end.saturating_sub(used)
    }

    /// Whether `more` bytes may be written.
    #[must_use]
    pub fn room(&self, write: Write, more: u64) -> Room {
        if more <= self.free(write) {
            Room::Enough
        } else {
            Room::Full
        }
    }

    /// So many bytes were stored.
    pub(super) fn stored(&mut self, bytes: u64) {
        match self {
            Takes::Everything => {}
            Takes::Plan { used, .. } => *used = used.saturating_add(bytes),
        }
    }

    /// So many bytes were deleted.
    pub(super) fn deleted(&mut self, bytes: u64) {
        match self {
            Takes::Everything => {}
            Takes::Plan { used, .. } => *used = used.saturating_sub(bytes),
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
