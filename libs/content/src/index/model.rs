//! The index of one space, what it can be asked, and the few ways in which it changes.

use core::{fmt, num::NonZeroU64};
use std::collections::{BTreeMap, BTreeSet};

use azlin_keys::SpaceId;

use super::{
    shard::{Cut, ShardName},
    stored::Stored,
};
use crate::{
    ids::{ChunkId, ChunkRef, PackClass, PackEntry, PackId, PackName, PackSummary},
    pack::{self, pack_id, PackHeader},
    prune::LiveChunks,
    units::{ChunkLen, PackLen, PackOffset},
};

/// The most places of chunks that one index has: 16,777,216. Together they are about 16 TiB of files.
pub const MOST_CHUNKS: usize = 1 << 24;

/// How many of the packs that are gone from the storage an index still names. Above it the older half is
/// forgotten.
const MOST_GONE: usize = 65_536;

/// How many of them a stored index may name. To forget half of them changes every object with packs, and a cleaning
/// of a full account has no room for that. So it can wait.
pub(super) const MOST_GONE_STORED: usize = 2 * MOST_GONE;

/// The number of an entry of the space's log, the one that its head has.
///
/// Along the log it only rises, and every device sees the same one. So "taken out with entry 91" says when
/// that was without anybody's clock.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EntryAt(NonZeroU64);

impl EntryAt {
    /// The number of the first entry of a space.
    pub const FIRST: EntryAt = EntryAt(NonZeroU64::MIN);

    /// The entry with this number; `None` for 0, which no entry has.
    #[must_use]
    pub const fn new(number: u64) -> Option<EntryAt> {
        match NonZeroU64::new(number) {
            Some(number) => Some(EntryAt(number)),
            None => None,
        }
    }

    /// The number.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0.get()
    }

    /// The entry after this one; `None` at the largest number.
    #[must_use]
    pub const fn next(self) -> Option<EntryAt> {
        match self.0.checked_add(1) {
            Some(number) => Some(EntryAt(number)),
            None => None,
        }
    }
}

impl fmt::Display for EntryAt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl fmt::Debug for EntryAt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "EntryAt({})", self.0)
    }
}

/// Where the sealed bytes of a chunk are.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ChunkLoc {
    /// The pack.
    pub pack: PackId,
    /// Where they begin in the pack.
    pub offset: PackOffset,
    /// How long they are.
    pub stored_len: ChunkLen,
}

impl ChunkLoc {
    /// The line that the trailer of the pack has for this chunk.
    #[must_use]
    pub const fn line(&self, id: ChunkId) -> PackEntry {
        PackEntry {
            id,
            offset: self.offset,
            length: self.stored_len,
        }
    }
}

/// What the index knows of a pack besides its chunks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PackInfo {
    /// The BLAKE3 hash of its bytes. Its first half is the id.
    pub name: PackName,
    /// How long it is.
    pub len: PackLen,
    /// What its chunks are.
    pub class: PackClass,
    /// How many chunks it has.
    pub chunks: u32,
}

impl PackInfo {
    /// The id of the pack.
    #[must_use]
    pub fn id(&self) -> PackId {
        pack_id(&self.name)
    }

    /// Whether a chunk can lie there: behind the header and within the pack.
    pub(super) fn holds(&self, line: &PackEntry) -> bool {
        line.offset.as_usize() >= PackHeader::LEN
            && line.end().is_some_and(|end| end.get() <= self.len.get())
    }
}

/// Whether the files may use a pack. The states come in this order, and none goes back.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PackState {
    /// The files use it, and new files may use its chunks too.
    Live,
    /// No file needs it. The storage may still have it.
    Retired {
        /// The entry that took it out.
        at: EntryAt,
    },
}

/// What the index says about a pack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackIs<'a> {
    /// The files use it.
    Live(&'a PackInfo),
    /// An entry has taken it out.
    Retired {
        /// The pack.
        info: &'a PackInfo,
        /// The entry.
        at: EntryAt,
    },
    /// An entry has taken it out, and the index does not know any more what lay in it. The storage has said that
    /// it is gone, or a broken upload had left it and no entry ever used it.
    Gone {
        /// The entry that took it out.
        at: EntryAt,
    },
    /// No entry has brought it. It can be on its way, or a broken upload left it.
    NotListed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Row {
    pub(super) info: PackInfo,
    pub(super) state: PackState,
}

/// Where a chunk lies in a pack that is known already.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Lies {
    pub(super) offset: PackOffset,
    pub(super) len: ChunkLen,
    pub(super) named: Named,
}

/// Whether a pack has the chunk that its list names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Named {
    /// As far as anybody knows.
    AsSaid,
    /// A device has read the pack, and there was something else at this place.
    Falsely,
}

/// A place at which a pack does not have the chunk that its list names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FalsePlace {
    /// The chunk.
    pub chunk: ChunkId,
    /// The pack.
    pub pack: PackId,
}

/// The index of one space.
///
/// It changes only through [`Work`](crate::dedup::Work), when a device adds files, and through
/// [`Cleaning`](crate::prune::Cleaning), which takes packs out:
///
/// ```compile_fail,E0624
/// use azlin_content::index::{ChunkIndex, EntryAt};
/// fn by_hand(index: &mut ChunkIndex, at: EntryAt) {
///     // This would take out packs that somebody needs.
///     index.retire(&Default::default(), at);
/// }
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChunkIndex {
    pub(super) space: SpaceId,
    /// The entry that wrote it. `None` in a new space.
    pub(super) at: Option<EntryAt>,
    pub(super) packs: BTreeMap<PackId, Row>,
    /// The packs that were taken out and of which only that is known, each with the entry that took it out.
    pub(super) gone: BTreeMap<PackId, EntryAt>,
    /// Packs that were taken out up to this entry may be missing in `gone`.
    pub(super) forgotten: Option<EntryAt>,
    /// Every place of every chunk, the packs that were taken out included as long as the storage has them.
    /// Two devices can store the same chunk at the same time, so a chunk can have several.
    pub(super) chunks: BTreeMap<(ChunkId, PackId), Lies>,
    /// Into how many objects `packs` and `gone` are divided.
    pub(super) cut_packs: Cut,
    /// Into how many objects `chunks` is divided.
    pub(super) cut_chunks: Cut,
    /// What the storage has of these objects.
    pub(super) stored: Stored,
}

impl ChunkIndex {
    /// The index of a space that has no entry yet.
    ///
    /// A space that has one has an index too. When that one cannot be read, this is no way out: all files
    /// would seem to be without content.
    #[must_use]
    pub const fn of_a_new_space(space: SpaceId) -> ChunkIndex {
        ChunkIndex {
            space,
            at: None,
            packs: BTreeMap::new(),
            gone: BTreeMap::new(),
            forgotten: None,
            chunks: BTreeMap::new(),
            cut_packs: Cut::ONE,
            cut_chunks: Cut::ONE,
            stored: Stored::none(),
        }
    }

    /// The space.
    #[must_use]
    pub const fn space(&self) -> SpaceId {
        self.space
    }

    /// The entry that wrote it. `None` in a new space. An entry that changes no pack leaves the index as it
    /// is, so the head can have a higher number.
    #[must_use]
    pub const fn at(&self) -> Option<EntryAt> {
        self.at
    }

    /// Where a chunk is, in a pack that the files use. `None`: it has to be stored.
    ///
    /// With several copies it is always the one in the pack with the lowest id, on every device.
    #[must_use]
    pub fn place(&self, id: &ChunkId) -> Option<ChunkLoc> {
        self.copies(id).find_map(|(place, state)| match state {
            PackState::Live => Some(place),
            PackState::Retired { .. } => None,
        })
    }

    /// Every place of a chunk in a pack that the files use, the one of [`ChunkIndex::place`] first.
    ///
    /// Almost always it is one. When the bytes there do not open, the next one may.
    pub fn places(&self, id: &ChunkId) -> impl Iterator<Item = ChunkLoc> + '_ {
        self.copies(id).filter_map(|(place, state)| match state {
            PackState::Live => Some(place),
            PackState::Retired { .. } => None,
        })
    }

    /// Where the content of a piece of a file is now.
    ///
    /// The piece names a pack itself, the one of the day when the file was saved. That pack may have been
    /// cleaned up since. The length of the sealed bytes can be another one too, when another device has
    /// compressed the same chunk differently, and the length from here is the one to read.
    #[must_use]
    pub fn place_of(&self, piece: &ChunkRef) -> Option<ChunkLoc> {
        self.place(&piece.id())
    }

    /// Every place of a chunk, in the order of the packs. A place that is known to be false is none.
    pub(crate) fn copies(&self, id: &ChunkId) -> impl Iterator<Item = (ChunkLoc, PackState)> + '_ {
        let from = (*id, PackId::from_bytes([0; PackId::LEN]));
        let to = (*id, PackId::from_bytes([0xff; PackId::LEN]));
        self.chunks
            .range(from..=to)
            .filter_map(move |((_, pack), lies)| {
                let row = match lies.named {
                    Named::AsSaid => self.packs.get(pack)?,
                    Named::Falsely => return None,
                };
                let place = ChunkLoc {
                    pack: *pack,
                    offset: lies.offset,
                    stored_len: lies.len,
                };
                Some((place, row.state))
            })
    }

    /// What the index says about a pack.
    #[must_use]
    pub fn pack(&self, id: &PackId) -> PackIs<'_> {
        match (self.packs.get(id), self.gone.get(id)) {
            (Some(Row { info, state }), _) => match state {
                PackState::Live => PackIs::Live(info),
                PackState::Retired { at } => PackIs::Retired { info, at: *at },
            },
            (None, Some(at)) => PackIs::Gone { at: *at },
            (None, None) => PackIs::NotListed,
        }
    }

    /// The object of the stored index in which this pack stands, or would stand.
    pub(crate) fn object_of(&self, pack: &PackId) -> ShardName {
        self.cut_packs.of_pack(pack)
    }

    /// All packs that the storage may have, in the order of their ids.
    pub fn packs(&self) -> impl Iterator<Item = (&PackInfo, PackState)> + '_ {
        self.packs.values().map(|row| (&row.info, row.state))
    }

    /// For tests: the same index at a later entry, after it has forgotten what was taken out up to `forgotten`.
    #[cfg(test)]
    pub(crate) fn written_long_after(&self, at: EntryAt, forgotten: EntryAt) -> ChunkIndex {
        let mut later = self.clone();
        later.at = Some(at);
        later.forget(forgotten);
        later
    }

    /// The chunks that these packs have, by the index. It is one walk over all chunks.
    pub(crate) fn chunks_in(&self, packs: &BTreeSet<PackId>) -> BTreeMap<PackId, Vec<ChunkId>> {
        let mut chunks: BTreeMap<PackId, Vec<ChunkId>> = BTreeMap::new();
        if packs.is_empty() {
            return chunks;
        }
        for (chunk, pack) in self.chunks.keys() {
            if packs.contains(pack) {
                chunks.entry(*pack).or_default().push(*chunk);
            }
        }
        chunks
    }

    /// For tests: the chunks of a pack.
    #[cfg(test)]
    pub(crate) fn lines_of(&self, pack: &PackId) -> Vec<PackEntry> {
        let places = self
            .chunks
            .iter()
            .filter(|((_, lies_in), _)| lies_in == pack);
        places
            .map(|((id, _), lies)| PackEntry {
                id: *id,
                offset: lies.offset,
                length: lies.len,
            })
            .collect()
    }

    /// The chunks that a kept version of a file needs and that lie in no pack of this index, not even in one
    /// that was taken out.
    ///
    /// In a healthy space there is none.
    #[must_use]
    pub fn holes(&self, live: &LiveChunks) -> BTreeSet<ChunkId> {
        live.iter()
            .filter(|id| self.copies(id).next().is_none())
            .copied()
            .collect()
    }

    /// The chunks that a kept version of a file needs and that lie in no pack which the files use: the
    /// [`ChunkIndex::holes`], and those that only a pack has that was taken out.
    ///
    /// After two states were brought together ([`ChunkIndex::merged`]) there can be some. A device that still
    /// has the file on its disk stores them again. The others are copied by the next cleaning, as long as the
    /// storage has the old pack.
    #[must_use]
    pub fn without_place(&self, live: &LiveChunks) -> BTreeSet<ChunkId> {
        live.iter()
            .filter(|id| self.place(id).is_none())
            .copied()
            .collect()
    }

    /// Which packs the files need with this index and did not need with `before`, and the other way round.
    /// `head_set` says both in the open, because the storage cannot read the index.
    ///
    /// # Errors
    ///
    /// The two belong to different spaces.
    pub fn change_from(&self, before: &ChunkIndex) -> Result<PackChange, OtherSpace> {
        if self.space != before.space {
            return Err(OtherSpace);
        }
        let only_in = |a: &ChunkIndex, b: &ChunkIndex| {
            a.packs()
                .filter(|(info, state)| {
                    *state == PackState::Live && !matches!(b.pack(&info.id()), PackIs::Live(_))
                })
                .map(|(info, _)| info.name)
                .collect()
        };
        Ok(PackChange {
            needs: only_in(self, before),
            freed: only_in(before, self),
        })
    }

    /// Adds a pack with its chunks.
    pub(crate) fn add(&mut self, pack: &PackSummary) -> Result<Added, NotAdded> {
        let info = self.sound(pack)?;
        match self.pack(&pack.id) {
            PackIs::Live(known) if *known == info => return Ok(Added::Already),
            PackIs::Live(_) => return Err(NotAdded::OtherBytes),
            PackIs::Retired { .. } | PackIs::Gone { .. } => return Err(NotAdded::WasTakenOut),
            PackIs::NotListed => {}
        }
        if self.chunks.len().saturating_add(pack.entries.len()) > MOST_CHUNKS {
            return Err(NotAdded::TooMany);
        }
        for line in &pack.entries {
            let lies = Lies {
                offset: line.offset,
                len: line.length,
                named: Named::AsSaid,
            };
            self.chunks.insert((line.id, pack.id), lies);
            self.stored.change(self.cut_chunks.of_chunk(&line.id));
        }
        self.stored.change(self.cut_packs.of_pack(&pack.id));
        let state = PackState::Live;
        self.packs.insert(pack.id, Row { info, state });
        Ok(Added::New)
    }

    /// Whether a pack can be what it says. Its trailer comes from any member of the space.
    fn sound(&self, pack: &PackSummary) -> Result<PackInfo, NotAdded> {
        let chunks = u32::try_from(pack.entries.len()).map_err(|_| NotAdded::Lines)?;
        let info = PackInfo {
            name: pack.name,
            len: pack.len,
            class: pack.class,
            chunks,
        };
        if info.id() != pack.id {
            return Err(NotAdded::OtherName);
        }
        let ids: BTreeSet<ChunkId> = pack.entries.iter().map(|line| line.id).collect();
        let fits = chunks > 0
            && chunks <= pack::MAX_CHUNKS
            && pack.len <= pack::HARD_MAX
            && ids.len() == pack.entries.len()
            && pack.entries.iter().all(|line| info.holds(line));
        if fits {
            Ok(info)
        } else {
            Err(NotAdded::Lines)
        }
    }

    /// Takes packs out, and returns the hashes of those that were in use until now. A pack that was taken out
    /// before keeps its entry.
    pub(crate) fn retire(&mut self, packs: &BTreeSet<PackId>, at: EntryAt) -> Vec<PackName> {
        let mut freed = Vec::new();
        for pack in packs {
            if let Some(row) = self.packs.get_mut(pack) {
                match row.state {
                    PackState::Live => {
                        row.state = PackState::Retired { at };
                        freed.push(row.info.name);
                        self.stored.change(self.cut_packs.of_pack(pack));
                    }
                    PackState::Retired { .. } => {}
                }
            }
        }
        freed
    }

    /// Keeps of these packs only that they were taken out: of those that the storage has no more, and of those
    /// that no entry ever used. The latter count as taken out by the entry `at`. One that is still in use stays
    /// as it is.
    pub(crate) fn note_gone(&mut self, packs: &BTreeSet<PackId>, at: EntryAt) {
        let mut left = BTreeSet::new();
        for pack in packs {
            let at = match self.pack(pack) {
                PackIs::Live(_) | PackIs::Gone { .. } => continue,
                PackIs::Retired { at, .. } => at,
                PackIs::NotListed => at,
            };
            self.gone.insert(*pack, at);
            self.stored.change(self.cut_packs.of_pack(pack));
            if self.packs.remove(pack).is_some() {
                left.insert(*pack);
            }
        }
        for (pack, chunks) in self.chunks_in(&left) {
            for chunk in chunks {
                self.chunks.remove(&(chunk, pack));
                self.stored.change(self.cut_chunks.of_chunk(&chunk));
            }
        }
    }

    /// How many packs more may be noted as gone, before the index has to forget some.
    pub(crate) fn may_note(&self) -> usize {
        MOST_GONE_STORED.saturating_sub(self.gone.len())
    }

    /// Whether the list of the packs that are gone is too long.
    pub(crate) fn should_forget(&self) -> bool {
        self.gone.len() > MOST_GONE
    }

    /// Keeps the list of the packs that are gone short. This can change every object with packs.
    pub(crate) fn forget_the_oldest(&mut self) {
        if !self.should_forget() {
            return;
        }
        let mut ats: Vec<EntryAt> = self.gone.values().copied().collect();
        ats.sort_unstable();
        if let Some(up_to) = ats.get(ats.len() / 2).copied() {
            self.forget(up_to);
        }
    }

    /// Whether the index may have forgotten a pack that was taken out after this entry. `None` is the time before
    /// the first entry.
    pub(crate) fn forgot_after(&self, entry: Option<EntryAt>) -> bool {
        self.forgotten > entry
    }

    /// Forgets the packs that are gone and were taken out up to this entry.
    pub(super) fn forget(&mut self, up_to: EntryAt) {
        let (stored, cut) = (&mut self.stored, self.cut_packs);
        self.gone.retain(|pack, at| {
            let stays = *at > up_to;
            if !stays {
                stored.change(cut.of_pack(pack));
            }
            stays
        });
        self.forgotten = self.forgotten.max(Some(up_to));
    }

    /// Divides the lines anew, after an entry with new files or a merge. It is done step by step
    /// ([`shard`](super::shard)), so the entry does not write much more than for its own lines.
    pub(crate) fn divide(&mut self) {
        let packs = self.packs.len().saturating_add(self.gone.len());
        self.cut_packs = self.cut_packs.for_lines(packs);
        self.cut_chunks = self.cut_chunks.for_lines(self.chunks.len());
    }

    /// Notes with the entry `at` which places are false, and returns those that were not noted before. The
    /// caller makes sure that each of these chunks has a place that is right.
    ///
    /// A note stays until the pack is gone. From now on no file is read from there, and a cleaning does not take
    /// the place for a second copy.
    pub(crate) fn note_false(
        &mut self,
        places: impl IntoIterator<Item = FalsePlace>,
        at: EntryAt,
    ) -> Vec<FalsePlace> {
        let mut new = Vec::new();
        for place in places {
            match self.chunks.get_mut(&(place.chunk, place.pack)) {
                Some(lies) if lies.named == Named::AsSaid => {
                    lies.named = Named::Falsely;
                    self.stored.change(self.cut_chunks.of_chunk(&place.chunk));
                    new.push(place);
                }
                Some(_) | None => {}
            }
        }
        if !new.is_empty() {
            self.at = Some(at);
        }
        new
    }

    /// The places that are known to be false.
    pub(super) fn false_places(&self) -> impl Iterator<Item = FalsePlace> + '_ {
        self.chunks
            .iter()
            .filter(|(_, lies)| lies.named == Named::Falsely)
            .map(|((chunk, pack), _)| FalsePlace {
                chunk: *chunk,
                pack: *pack,
            })
    }

    /// Makes this the index that the entry `at` writes: with the packs of `add`, without those of `retire`,
    /// and of `gone` only with the note that they were taken out.
    ///
    /// The new packs come first. A chunk that moves from an old pack into a new one so has a place all the
    /// time. After an error the index is of no use any more.
    ///
    /// The objects are not divided anew. An entry with new files calls [`ChunkIndex::divide`] after this.
    pub(crate) fn write_entry(
        &mut self,
        at: EntryAt,
        add: &[PackSummary],
        retire: &BTreeSet<PackId>,
        gone: &BTreeSet<PackId>,
    ) -> Result<PackChange, NotAdded> {
        let mut needs = Vec::new();
        for pack in add {
            match self.add(pack)? {
                Added::New => needs.push(pack.name),
                Added::Already => {}
            }
        }
        let mut freed = self.retire(retire, at);
        self.note_gone(gone, at);
        needs.sort_unstable();
        freed.sort_unstable();
        self.at = Some(at);
        Ok(PackChange { needs, freed })
    }
}

/// What a new head says about the packs.
///
/// The hashes are what `head_set` needs for its names: the id in the name of a pack is the first half of
/// its hash ([`pack_id`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackChange {
    /// The packs that the files need now and did not need before, in the order of their hashes.
    pub needs: Vec<PackName>,
    /// The packs that no file needs any more. Only these may be deleted later.
    pub freed: Vec<PackName>,
}

impl PackChange {
    /// Whether the packs are the same as before.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.needs.is_empty() && self.freed.is_empty()
    }
}

/// Says that a pack is safe in the storage, so it may take the place of another copy.
///
/// The word of one server is not enough for that: its disk can be full. For an Azlin storage it is the type
/// `Stored` of the client library that stands behind this, which is made only when enough different servers
/// have signed that they hold their parts. For a bucket at another provider it is the answer to the upload.
pub trait Safe {
    /// The space.
    fn space(&self) -> SpaceId;

    /// The pack.
    fn pack(&self) -> PackId;
}

/// What became of a pack that was added.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Added {
    /// It is new in the index.
    New,
    /// The index has it already.
    Already,
}

/// Two things that belong to different spaces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OtherSpace;

impl fmt::Display for OtherSpace {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("they belong to two different spaces")
    }
}

impl std::error::Error for OtherSpace {}

/// Why a pack does not go into the index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotAdded {
    /// It lies in another space.
    OtherSpace,
    /// The id is not the first half of the hash.
    OtherName,
    /// The list of its chunks cannot be true: it is empty, has a chunk twice, or a chunk reaches beyond the
    /// pack.
    Lines,
    /// The index has another pack under this id.
    OtherBytes,
    /// An entry has taken it out. The content has to be stored in a new pack.
    WasTakenOut,
    /// The index would have more than [`MOST_CHUNKS`] places.
    TooMany,
}

impl fmt::Display for NotAdded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotAdded::OtherSpace => f.write_str("the pack belongs to another space"),
            NotAdded::OtherName => f.write_str("the id of the pack does not fit its hash"),
            NotAdded::Lines => f.write_str("the list of the chunks does not fit the pack"),
            NotAdded::OtherBytes => f.write_str("the index has another pack with this id already"),
            NotAdded::WasTakenOut => {
                f.write_str("this pack was taken out, so its content has to be stored again")
            }
            NotAdded::TooMany => write!(f, "an index has at most {MOST_CHUNKS} chunks"),
        }
    }
}

impl std::error::Error for NotAdded {}
