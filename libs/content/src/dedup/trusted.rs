//! Which places of chunks this device knows from its own experience.
//!
//! The list of the chunks in a pack was written by the member who stored the pack, and the index repeats it. So
//! "chunk 5 lies in pack 7" is what somebody says. This device knows it when it has stored the chunk there
//! itself, or when it has read and opened it there once.

use std::collections::BTreeMap;

use azlin_keys::SpaceId;
use zeroize::Zeroizing;

use crate::{
    chunk::{open_chunk, KChunk, OpenAs},
    codec::Compressor,
    error::ChunkError,
    ids::{ChunkId, Full, PackId, PackSummary},
    index::{ChunkIndex, ChunkLoc},
    units::ChunkLen,
};

/// How this device knows that a chunk is at a place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum How {
    /// It has read the chunk there and opened it.
    OpenedOnce,
    /// It has stored the chunk there itself.
    MineStored,
}

/// The places that this device knows from its own experience.
///
/// This belongs into the local database of the device, beside its copy of the index. It never goes into the
/// shared index: there it would again be only what somebody says.
///
/// When it is lost, no file is in danger. The device reads some chunks once more before it relies on them.
///
/// A place comes into it only when a pack was stored ([`Work::stored`](super::Work::stored)) or a chunk was opened
/// ([`Trusted::open`]):
///
/// ```compile_fail,E0624
/// use azlin_content::{dedup::Trusted, PackSummary};
/// fn believes(trusted: &mut Trusted, pack: &PackSummary) {
///     trusted.stored(pack);
/// }
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trusted {
    space: SpaceId,
    /// A pack never changes its bytes. So a chunk that was once at a place in it is always there.
    places: BTreeMap<(ChunkId, PackId), (ChunkLoc, How)>,
}

impl Trusted {
    /// A device that has no experience with this space yet.
    #[must_use]
    pub const fn new(space: SpaceId) -> Trusted {
        Trusted {
            space,
            places: BTreeMap::new(),
        }
    }

    /// What the device has written down with [`Trusted::rows`].
    #[must_use]
    pub fn of_rows(
        space: SpaceId,
        rows: impl IntoIterator<Item = (ChunkId, ChunkLoc, How)>,
    ) -> Trusted {
        let mut trusted = Trusted::new(space);
        for (id, place, how) in rows {
            trusted.enter(id, place, how);
        }
        trusted
    }

    /// Everything that is in it, for the local database.
    pub fn rows(&self) -> impl Iterator<Item = (ChunkId, ChunkLoc, How)> + '_ {
        self.places
            .iter()
            .map(|((id, _), (place, how))| (*id, *place, *how))
    }

    /// The space.
    #[must_use]
    pub const fn space(&self) -> SpaceId {
        self.space
    }

    /// How this device knows that the chunk is there. `None`: it has never seen it there.
    #[must_use]
    pub fn how(&self, id: &ChunkId, place: &ChunkLoc) -> Option<How> {
        match self.places.get(&(*id, place.pack)) {
            // The index can name another place in the same pack than the one that this device has read.
            Some((known, how)) if known == place => Some(*how),
            Some(_) | None => None,
        }
    }

    /// Opens a chunk of a file as [`open_chunk`] does for a member, and enters the place when it was the right
    /// one. Whoever reads a file for a person reads through this, so the experience comes by itself.
    ///
    /// # Errors
    ///
    /// The chunk does not open. The place is not entered then.
    pub fn open(
        &mut self,
        key: &KChunk,
        full: &Full,
        place: &ChunkLoc,
        sealed: &[u8],
        raw_len: ChunkLen,
        c: &dyn Compressor,
    ) -> Result<Zeroizing<Vec<u8>>, ChunkError> {
        let id = full.chunk_id();
        let who = OpenAs::Member(key);
        let content = open_chunk(&self.space, full, &id, sealed, raw_len, who, c)?;
        if sealed.len() == place.stored_len.as_usize() {
            self.enter(id, *place, How::OpenedOnce);
        }
        Ok(content)
    }

    /// Enters the chunks of a pack that this device has made and stored.
    pub(crate) fn stored(&mut self, pack: &PackSummary) {
        for line in &pack.entries {
            let place = ChunkLoc {
                pack: pack.id,
                offset: line.offset,
                stored_len: line.length,
            };
            self.enter(line.id, place, How::MineStored);
        }
    }

    fn enter(&mut self, id: ChunkId, place: ChunkLoc, how: How) {
        let row = self.places.entry((id, place.pack)).or_insert((place, how));
        if row.0 == place {
            row.1 = row.1.max(how);
        } else {
            *row = (place, how);
        }
    }

    /// Forgets the places that the files do not use any more, so that this does not grow for ever.
    pub fn keep_only(&mut self, index: &ChunkIndex) {
        if index.space() == self.space {
            self.places
                .retain(|(id, _), (place, _)| index.places(id).any(|used| used == *place));
        }
    }
}
