//! Storing equal content once.
//!
//! Before a device seals a chunk it asks whether the space has it already ([`Work::look_up`]). A copy of a
//! large film so costs a few lines, and a file in which one page has changed costs that page.
//!
//! # What "stored already" means
//!
//! The index repeats what each member has said about his packs. When a device relies on it and does not store a
//! chunk, its own copy may soon be the only right one, and it goes too: the person edits the file, or frees the
//! room on the disk. So a chunk counts as stored only when this device has stored it itself or has opened it once
//! ([`Trusted`]). [`Have`] tells the cases apart:
//!
//! | answer | what the device does |
//! |---|---|
//! | [`Have::MineStored`], [`Have::OpenedOnce`] | the file names the chunk, and no byte is sent |
//! | [`Have::OnlyNamedByOthers`] | it reads the pack and opens the chunk ([`Work::check`]) |
//! | [`Have::New`] | it seals and stores the chunk |
//!
//! Example: Anna's film came with Bob's pack 7. Her laptop has shown the film to her, so it has opened each chunk
//! once. She puts a copy of it into another folder, and no byte is sent. Carl's laptop has never read pack 7. It
//! reads it once before his copy of the film relies on it.
//!
//! If the bytes in pack 7 were not the chunk, [`Checked::False`] says so. The device stores its own copy, and the
//! next entry names the place, so that no other device reads there ([`FalsePlace`]).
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
//! back with [`OnTop::NotYet`]. The laptop still has the file, stores the chunk in a new pack, and tries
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
    chunk::{identity, KChunk},
    codec::Compressor,
    error::ChunkError,
    ids::{ChunkId, PackId, PackSummary},
    index::{
        ChunkIndex, ChunkLoc, EntryAt, FalsePlace, NotAdded, OtherSpace, PackChange, PackIs, Safe,
    },
    limits::MAX_CHUNK,
    pack::pack_name,
    units::ChunkLen,
};

mod trusted;

#[cfg(test)]
mod dedup_test;

pub use trusted::{How, Trusted};

/// The most packs that one entry brings: 1,000, which is about 4 GB of new content. `head_set` takes 1,025 names,
/// and the objects of the entry itself are among them.
pub const MOST_NEW_PACKS: usize = 1_000;

/// Whether a chunk has to be stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Have {
    /// This device has stored it itself, at this place.
    MineStored(ChunkLoc),
    /// This device has read it at this place once, and it opened.
    OpenedOnce(ChunkLoc),
    /// Somebody says that it is at this place. Before the file relies on it, the device reads the pack
    /// ([`Work::check`]). It may store the chunk itself instead, which is right too.
    OnlyNamedByOthers(ChunkLoc),
    /// It has to be sealed and stored.
    New,
}

/// A pack that was read because of a chunk in it.
#[derive(Clone, Copy, Debug)]
pub struct ReadPack<'a> {
    /// The place of the chunk.
    pub place: ChunkLoc,
    /// All bytes of the pack.
    pub bytes: &'a [u8],
}

/// What a pack has at the place of a chunk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Checked {
    /// The chunk. From now on the place is [`Have::OpenedOnce`].
    Right,
    /// Something else. The device stores the chunk itself, and the next entry names the place.
    False,
    /// This program cannot tell, because a newer one may have written it. The device stores the chunk itself, and
    /// nobody is blamed.
    CannotTell(ChunkError),
}

/// Why a chunk was not checked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotChecked {
    /// The work, the index and the places of this device do not belong to the same space.
    OtherSpace,
    /// The index does not say that this content is at this place.
    NoSuchPlace,
    /// These are not the bytes of the pack. The server that sent them is at fault, or the connection, and not the
    /// member who stored the pack. Another server may have the right ones.
    OtherBytes,
    /// The content is empty or longer than a chunk can be.
    NoChunk,
}

impl fmt::Display for NotChecked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            NotChecked::OtherSpace => "the index belongs to another space",
            NotChecked::NoSuchPlace => "the index does not name this content at this place",
            NotChecked::OtherBytes => "the bytes that came are not those of the pack",
            NotChecked::NoChunk => "the content is empty or too long for one chunk",
        })
    }
}

impl std::error::Error for NotChecked {}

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
    /// The places at which this device has found something else.
    falsely: BTreeSet<FalsePlace>,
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
        /// The index of the entry. [`ChunkIndex::for_entry`] says which objects of it are written.
        index: Box<ChunkIndex>,
        /// Which packs the files need from now on.
        change: PackChange,
        /// The places that this device has found false. The index has them, and the entry names them too. The log
        /// says which entry has brought the pack.
        falsely: Vec<FalsePlace>,
    },
    /// Something has to be done first. Then the work is put on top once more.
    NotYet {
        /// These chunks are at a place that this device has never read, for example because somebody has
        /// cleaned up meanwhile. It reads them there, or stores them again.
        check: BTreeMap<ChunkId, ChunkLoc>,
        /// These chunks have no place any more. It seals and stores them again.
        store: BTreeSet<ChunkId>,
    },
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
            falsely: BTreeSet::new(),
        }
    }

    /// The space.
    #[must_use]
    pub const fn space(&self) -> SpaceId {
        self.space
    }

    /// Whether a chunk of a new file is stored already, in the space or in a pack of this work. The file will
    /// name it, so from now on the work watches that it has a place on which this device can rely.
    ///
    /// # Errors
    ///
    /// The index or the places of this device belong to another space.
    pub fn look_up(
        &mut self,
        index: &ChunkIndex,
        trusted: &Trusted,
        id: &ChunkId,
    ) -> Result<Have, OtherSpace> {
        if index.space() != self.space || trusted.space() != self.space {
            return Err(OtherSpace);
        }
        self.seen = self.seen.max(index.at());
        self.uses.insert(*id);
        Ok(match self.own_place(index, id) {
            Some(own) => Have::MineStored(own),
            None => self.best_place(index, trusted, id),
        })
    }

    /// The place in a pack of this work that no entry has brought yet.
    fn own_place(&self, index: &ChunkIndex, id: &ChunkId) -> Option<ChunkLoc> {
        let place = self.own.get(id)?;
        let own = self.packs.get(&place.pack)?;
        may_go_in(index, own).then_some(*place)
    }

    /// The best place in the index. One that this device knows goes before one that others have named.
    fn best_place(&self, index: &ChunkIndex, trusted: &Trusted, id: &ChunkId) -> Have {
        let mut best: Option<(Option<How>, ChunkLoc)> = None;
        for place in index.places(id) {
            let falsely = FalsePlace {
                chunk: *id,
                pack: place.pack,
            };
            let how = trusted.how(id, &place);
            if !self.falsely.contains(&falsely) && best.is_none_or(|(known, _)| how > known) {
                best = Some((how, place));
            }
        }
        match best {
            Some((Some(How::MineStored), place)) => Have::MineStored(place),
            Some((Some(How::OpenedOnce), place)) => Have::OpenedOnce(place),
            Some((None, place)) => Have::OnlyNamedByOthers(place),
            None => Have::New,
        }
    }

    /// Reads a chunk at a place that others have named. `content` is what this device has on its disk.
    ///
    /// The whole pack is needed, because only its hash shows that these are the bytes which the member has stored.
    /// Many chunks of a file mostly lie in the same pack, and it is read once for all of them.
    ///
    /// # Errors
    ///
    /// [`NotChecked`]. The chunk then still counts as [`Have::OnlyNamedByOthers`].
    pub fn check(
        &mut self,
        index: &ChunkIndex,
        trusted: &mut Trusted,
        key: &KChunk,
        content: &[u8],
        read: ReadPack<'_>,
        c: &dyn Compressor,
    ) -> Result<Checked, NotChecked> {
        let ReadPack { place, bytes } = read;
        if index.space() != self.space || trusted.space() != self.space {
            return Err(NotChecked::OtherSpace);
        }
        let raw_len = ChunkLen::from_len(content.len())
            .filter(|len| *len <= MAX_CHUNK)
            .ok_or(NotChecked::NoChunk)?;
        let (full, id) = identity(key, content);
        let info = match index.pack(&place.pack) {
            PackIs::Live(info) | PackIs::Retired { info, .. } => info,
            PackIs::Gone { .. } | PackIs::NotListed => return Err(NotChecked::NoSuchPlace),
        };
        if !index.copies(&id).any(|(named, _)| named == place) {
            return Err(NotChecked::NoSuchPlace);
        }
        if pack_name(bytes) != info.name {
            return Err(NotChecked::OtherBytes);
        }
        let from = place.offset.as_usize();
        let to = from.saturating_add(place.stored_len.as_usize());
        // A place beyond the end of the pack has no bytes, and these do not open.
        let sealed = bytes.get(from..to).unwrap_or(&[]);
        let why = match trusted.open(key, &full, &place, sealed, raw_len, c) {
            Ok(_) => return Ok(Checked::Right),
            Err(why) => why,
        };
        match why {
            ChunkError::Truncated
            | ChunkError::TooLong
            | ChunkError::Auth
            | ChunkError::LengthMismatch
            | ChunkError::ContentMismatch
            | ChunkError::IdMismatch
            | ChunkError::EmptyChunk => {
                self.falsely.insert(FalsePlace {
                    chunk: id,
                    pack: place.pack,
                });
                Ok(Checked::False)
            }
            ChunkError::BadCodec(_) | ChunkError::Codec(_) => Ok(Checked::CannotTell(why)),
        }
    }

    /// Takes up a pack that this device has made and stored. `proof` says that enough servers have it.
    ///
    /// # Errors
    ///
    /// [`NotOurs`].
    pub fn stored(
        &mut self,
        trusted: &mut Trusted,
        pack: PackSummary,
        proof: &dyn Safe,
    ) -> Result<(), NotOurs> {
        if proof.space() != self.space || trusted.space() != self.space {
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
        trusted.stored(&pack);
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
    /// A pack of this work goes in when a new file needs a chunk of it that has no place in the index on which this
    /// device can rely. A pack that somebody has taken out meanwhile does not come back.
    ///
    /// # Errors
    ///
    /// [`NotOnTop`].
    pub fn on_top_of(
        &mut self,
        newest: &ChunkIndex,
        trusted: &Trusted,
        at: EntryAt,
    ) -> Result<OnTop, NotOnTop> {
        if newest.space() != self.space || trusted.space() != self.space {
            return Err(NotOnTop::OtherSpace);
        }
        if newest.at().is_some_and(|newest| newest >= at) {
            return Err(NotOnTop::OtherEntry);
        }
        self.seen = self.seen.max(newest.at());
        let mut check = BTreeMap::new();
        let mut store = BTreeSet::new();
        for id in &self.uses {
            match self.best_place(newest, trusted, id) {
                Have::MineStored(_) | Have::OpenedOnce(_) => {}
                Have::OnlyNamedByOthers(place) => {
                    check.insert(*id, place);
                }
                Have::New => {
                    store.insert(*id);
                }
            }
        }
        let mut add = Vec::new();
        for own in self.packs.values() {
            let pack = &own.pack;
            let is_needed = |id: &ChunkId| store.contains(id) || check.contains_key(id);
            if may_go_in(newest, own) && pack.entries.iter().any(|line| is_needed(&line.id)) {
                for line in &pack.entries {
                    store.remove(&line.id);
                    check.remove(&line.id);
                }
                add.push(pack.clone());
            }
        }
        if !store.is_empty() || !check.is_empty() {
            return Ok(OnTop::NotYet { check, store });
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
            index.divide();
        }
        // Each chunk that a new file names has a place on which this device relies. Of the others it does not know
        // one, and the false place may be the only one that the index has. That is left for the device that needs it.
        let falsely = self
            .falsely
            .iter()
            .filter(|place| self.uses.contains(&place.chunk));
        let falsely = index.note_false(falsely.copied(), at);
        Ok(OnTop::Ready {
            index,
            change,
            falsely,
        })
    }
}

/// Whether a pack that this device has stored may still go into the index.
fn may_go_in(index: &ChunkIndex, own: &Own) -> bool {
    match index.pack(&own.pack.id) {
        // It is there already, and what the index says about its chunks counts.
        PackIs::Live(_) => false,
        // It does not come back.
        PackIs::Retired { .. } | PackIs::Gone { .. } => false,
        // The index may have forgotten that somebody took it for a broken upload and deleted it.
        PackIs::NotListed => !index.forgot_after(own.since),
    }
}
