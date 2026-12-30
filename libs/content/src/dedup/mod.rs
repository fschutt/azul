//! Storing equal content once.
//!
//! Before a device seals a chunk it asks whether the space has it already ([`Work::look_up`]). A copy of a
//! large film so costs a few lines, and a file in which one page has changed costs that page.
//!
//! # From the chunks to the entry
//!
//! A [`Work`] is what one device adds to a space: the packs that it has stored, and the chunks that its new
//! files name. When it is ready, the index of the newest entry is taken, the work is put on top of it
//! ([`Work::on_top_of`]), and both go into the next entry.
//!
//! If somebody else was faster with his entry, only this last step is done again, with the index of that
//! entry. The packs are stored already and stay as they are.
//!
//! Example: Bob's laptop finds that pack 7 has a chunk of his file already, and stores the rest in pack 20.
//! Then he closes the lid. Meanwhile Anna's computer cleans up and takes pack 7 out. After two weeks Bob
//! opens the laptop. The index of the newest entry has no place for his chunk any more, so the work comes
//! back with [`OnTop::StoreAgain`]. The laptop still has the file, stores the chunk in a new pack, and tries
//! once more. Without this step his file would name a chunk that is gone.
//!
//! # Two spaces
//!
//! Equal files of two spaces are stored twice. The id of a chunk is made with a secret key of the space, so a
//! chunk of one space is not found in the other, and a [`Work`] answers no question about another space's
//! index at all. If the files were joined, a member of one space could find out what lies in the other.

use core::fmt;
use std::collections::{BTreeMap, BTreeSet};

use azlin_keys::SpaceId;

use crate::{
    ids::{ChunkId, PackId, PackSummary},
    index::{ChunkIndex, ChunkLoc, EntryAt, NotAdded, OtherSpace, PackChange, PackIs, Safe},
};

#[cfg(test)]
mod dedup_test;

/// The most packs that one entry brings: 1,000, which is about 4 GB of new content. `head_set` takes 1,025 names,
/// and the objects of the entry itself are among them.
pub const MOST_NEW_PACKS: usize = 1_000;

/// Whether a chunk has to be stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Have {
    /// The space has it, at this place.
    Yes(ChunkLoc),
    /// It has to be sealed and stored.
    No,
}

/// What a device adds to a space.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Work {
    space: SpaceId,
    /// The entry of the newest index that this work has seen.
    seen: Option<EntryAt>,
    packs: BTreeMap<PackId, Own>,
    /// Where the chunks lie in these packs.
    own: BTreeMap<ChunkId, ChunkLoc>,
    /// Every chunk that the new files name, stored now or long ago.
    uses: BTreeSet<ChunkId>,
}

/// A pack that this device has stored.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Own {
    pack: PackSummary,
    /// The newest entry that the work had seen when the pack was stored. Whoever took the pack for a broken
    /// upload has done so with a later one.
    since: Option<EntryAt>,
}

/// A work on top of an index.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OnTop {
    /// This goes into the entry.
    Ready {
        /// The index of the entry.
        index: Box<ChunkIndex>,
        /// Which packs the files need from now on.
        change: PackChange,
    },
    /// These chunks have no place any more. The device seals and stores them again, and then puts the work on
    /// top once more.
    StoreAgain(BTreeSet<ChunkId>),
}

/// Why a pack does not belong to a work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotOurs {
    /// It is stored in another space.
    OtherSpace,
    /// The proof is for another pack.
    OtherPack,
}

impl fmt::Display for NotOurs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotOurs::OtherSpace => f.write_str("the pack is stored in another space"),
            NotOurs::OtherPack => f.write_str("the storage has confirmed another pack"),
        }
    }
}

impl std::error::Error for NotOurs {}

/// Why a work does not go on top of an index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotOnTop {
    /// The index belongs to another space.
    OtherSpace,
    /// The index does not have the number before the entry.
    OtherEntry,
    /// The new files need more than [`MOST_NEW_PACKS`] new packs. They are divided among several entries, each
    /// with a work of its own.
    TooManyPacks,
    /// The index does not take a pack of the work.
    NotAdded(NotAdded),
}

impl fmt::Display for NotOnTop {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotOnTop::OtherSpace => f.write_str("the index belongs to another space"),
            NotOnTop::OtherEntry => f.write_str("the index is newer than the entry"),
            NotOnTop::TooManyPacks => {
                write!(f, "one entry brings at most {MOST_NEW_PACKS} new packs")
            }
            NotOnTop::NotAdded(why) => write!(f, "a new pack does not go in: {why}"),
        }
    }
}

impl std::error::Error for NotOnTop {}

impl Work {
    /// Begins with the index that the device knows. It does not have to be the newest one.
    #[must_use]
    pub const fn new(index: &ChunkIndex) -> Work {
        Work {
            space: index.space(),
            seen: index.at(),
            packs: BTreeMap::new(),
            own: BTreeMap::new(),
            uses: BTreeSet::new(),
        }
    }

    /// The space.
    #[must_use]
    pub const fn space(&self) -> SpaceId {
        self.space
    }

    /// Whether a chunk of a new file is stored already, in the space or in a pack of this work. The file will
    /// name it, so from now on the work watches that it keeps its place.
    ///
    /// # Errors
    ///
    /// The index belongs to another space.
    pub fn look_up(&mut self, index: &ChunkIndex, id: &ChunkId) -> Result<Have, OtherSpace> {
        if index.space() != self.space {
            return Err(OtherSpace);
        }
        self.seen = self.seen.max(index.at());
        self.uses.insert(*id);
        let place = index.place(id).or_else(|| self.own.get(id).copied());
        Ok(match place {
            Some(place) => Have::Yes(place),
            None => Have::No,
        })
    }

    /// Takes up a pack that this device has stored. `proof` says that enough servers have it.
    ///
    /// # Errors
    ///
    /// [`NotOurs`].
    pub fn stored(&mut self, pack: PackSummary, proof: &dyn Safe) -> Result<(), NotOurs> {
        if proof.space() != self.space {
            return Err(NotOurs::OtherSpace);
        }
        if proof.pack() != pack.id {
            return Err(NotOurs::OtherPack);
        }
        for line in &pack.entries {
            let place = ChunkLoc {
                pack: pack.id,
                offset: line.offset,
                stored_len: line.length,
            };
            self.uses.insert(line.id);
            self.own.insert(line.id, place);
        }
        let since = self.seen;
        self.packs.insert(pack.id, Own { pack, since });
        Ok(())
    }

    /// Says that no new file names this chunk any more, because the person has removed the file again before
    /// it was sent.
    pub fn not_needed(&mut self, id: &ChunkId) {
        self.uses.remove(id);
    }

    /// Puts the work on top of the index of the newest entry. `at` is the number of the entry that brings it.
    ///
    /// A pack of this work goes in when a new file needs a chunk of it that has no place in the index. A pack
    /// that somebody has taken out meanwhile does not come back.
    ///
    /// # Errors
    ///
    /// [`NotOnTop`].
    pub fn on_top_of(&mut self, newest: &ChunkIndex, at: EntryAt) -> Result<OnTop, NotOnTop> {
        if newest.space() != self.space {
            return Err(NotOnTop::OtherSpace);
        }
        if newest.at().is_some_and(|newest| newest >= at) {
            return Err(NotOnTop::OtherEntry);
        }
        self.seen = self.seen.max(newest.at());
        let mut without: BTreeSet<ChunkId> = self
            .uses
            .iter()
            .filter(|id| newest.place(id).is_none())
            .copied()
            .collect();
        let mut add = Vec::new();
        for (id, Own { pack, since }) in &self.packs {
            let may_go_in = match newest.pack(id) {
                // In the first case its chunks have a place already, in the others it does not come back.
                PackIs::Live(_) | PackIs::Retired { .. } | PackIs::Gone { .. } => false,
                // The index may have forgotten that somebody took it for a broken upload and deleted it.
                PackIs::NotListed => !newest.forgot_after(*since),
            };
            if may_go_in && pack.entries.iter().any(|line| without.contains(&line.id)) {
                for line in &pack.entries {
                    without.remove(&line.id);
                }
                add.push(pack.clone());
            }
        }
        if !without.is_empty() {
            return Ok(OnTop::StoreAgain(without));
        }
        if add.len() > MOST_NEW_PACKS {
            return Err(NotOnTop::TooManyPacks);
        }
        let mut index = Box::new(newest.clone());
        let mut change = PackChange {
            needs: Vec::new(),
            freed: Vec::new(),
        };
        if !add.is_empty() {
            change = index
                .write_entry(at, &add, &BTreeSet::new(), &BTreeSet::new())
                .map_err(NotOnTop::NotAdded)?;
        }
        Ok(OnTop::Ready { index, change })
    }
}
