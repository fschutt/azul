//! What this device knows about the chunks from its own experience, kept between two starts.
//!
//! It is one file, `chunks-known`, in the folder of the drive on this device. It has three kinds of lines:
//!
//! - places of chunks that this device has stored or opened itself,
//! - packs that it has stored and that no entry names yet,
//! - packs of the second kind that an entry names now, or that the storage has lost.
//!
//! New lines are written at the end, and each batch of them is sealed. A batch that was cut in half by a power cut ends the reading, and the file is written
//! anew. Without the file no file of the drive is in danger: the device reads some chunks once more before it relies on them, and it uploads a file that was
//! cut off from its start.
//!
//! Example: a film of 20 GB is cut off after 12 GB. The next try cuts it again, finds 3,000 packs here that no entry names, asks the storage whether it still
//! has them, and sends the remaining 8 GB.

use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, Write as _},
    path::{Path, PathBuf},
};

use azlin_content::{
    dedup::{How, Trusted},
    index::{ChunkIndex, ChunkLoc},
    ChunkId, ChunkLen, PackClass, PackEntry, PackId, PackLen, PackName, PackOffset, PackSummary,
};
use azlin_keys::SpaceId;

use crate::{crypto::DriveKey, durable, meta::Sealer as _, time::now_unix};

/// Its name in the folder of the drive.
const FILE: &str = "chunks-known";
const LABEL: &[u8] = b"azlin chunks-known v1";

/// So many places are written down together.
const TOGETHER: usize = 512;
/// The longest batch: a pack of 4 MiB has far fewer chunks than fit into this.
const LONGEST: usize = 4 << 20;
/// The file is not read further than this. It is about six million places, or 6 TB of files.
const MOST: u64 = 256 << 20;
/// A file up to this size is never written anew only to make it smaller.
const SMALL: u64 = 1 << 20;

/// A pack that no entry names is used again for this long. A cleaning takes such packs away when they are 14 days old, and an upload may still run for some
/// days after it has found one here.
const USED_AGAIN: u64 = 10 * 86_400;

const PLACES: u8 = 1;
const STORED: u8 = 2;
const SETTLED: u8 = 3;

type Row = (ChunkId, ChunkLoc, How);

/// What this device knows about the chunks of one space.
pub(super) struct Known {
    trusted: Trusted,
    /// Places that are not in `trusted` yet, and their chunks.
    learned: Vec<Row>,
    learned_of: BTreeSet<ChunkId>,
    /// Places that are not in the file yet.
    to_write: Vec<Row>,
    unnamed: BTreeMap<PackId, Unnamed>,
    in_unnamed: BTreeMap<ChunkId, PackId>,
    file: Option<Notes>,
}

/// A pack that this device has stored and that no entry names.
struct Unnamed {
    pack: PackSummary,
    since: u64,
}

struct Notes {
    path: PathBuf,
    key: DriveKey,
    space: SpaceId,
}

/// The places that this device has written down for a drive. Its file stays as it is: the program that has the drive open writes it.
pub(crate) fn seen_by_this_device(space: SpaceId, folder: Option<&Path>, key: &DriveKey) -> Trusted {
    let mut known = Known::open(space, None, key);
    if let Some(folder) = folder {
        let notes = Notes {
            path: folder.join(FILE),
            key: key.clone(),
            space,
        };
        let (batches, _) = notes.read();
        batches.into_iter().for_each(|batch| known.take_in(batch));
    }
    std::mem::replace(known.trusted(), Trusted::new(space))
}

impl Known {
    /// Reads what an earlier run has written into `folder`. `None` keeps everything in memory.
    pub(super) fn open(space: SpaceId, folder: Option<&Path>, key: &DriveKey) -> Known {
        let mut known = Known {
            trusted: Trusted::new(space),
            learned: Vec::new(),
            learned_of: BTreeSet::new(),
            to_write: Vec::new(),
            unnamed: BTreeMap::new(),
            in_unnamed: BTreeMap::new(),
            file: folder.map(|folder| Notes {
                path: folder.join(FILE),
                key: key.clone(),
                space,
            }),
        };
        let Some(notes) = &known.file else { return known };
        let (batches, read) = notes.read();
        let mut lines = 0;
        for batch in batches {
            lines += batch.lines();
            known.take_in(batch);
        }
        known.forget_old_ones(now_unix());
        // The same place can stand there many times.
        let needed = known.trusted().rows().count() + known.unnamed.len();
        let has_much_of_no_use = read.len > SMALL && lines > needed.saturating_mul(2);
        if read.is_broken || has_much_of_no_use {
            known.write_anew();
        }
        known
    }

    pub(super) const fn space(&self) -> SpaceId {
        self.trusted.space()
    }

    /// The places that this device has seen itself.
    pub(super) fn trusted(&mut self) -> &mut Trusted {
        if !self.learned.is_empty() {
            self.learned_of.clear();
            let new = std::mem::take(&mut self.learned);
            let all: Vec<Row> = self.trusted.rows().chain(new).collect();
            self.trusted = Trusted::of_rows(self.trusted.space(), all);
        }
        &mut self.trusted
    }

    /// [`Known::trusted`] for a question about one chunk. What was learned about others stays aside, so a long upload beside many downloads does not put
    /// everything together again for each chunk.
    pub(super) fn trusted_about(&mut self, id: &ChunkId) -> &mut Trusted {
        if self.learned_of.contains(id) {
            self.trusted()
        } else {
            &mut self.trusted
        }
    }

    /// [`Known::trusted`] for something that is only entered, such as a pack that was stored.
    pub(super) fn trusted_to_enter(&mut self) -> &mut Trusted {
        &mut self.trusted
    }

    /// This device has opened chunks at these places.
    pub(super) fn has_seen(&mut self, rows: impl IntoIterator<Item = Row>) {
        for row in rows {
            self.learn(row);
            self.to_write.push(row);
        }
        if self.to_write.len() >= TOGETHER {
            self.write_down();
        }
    }

    /// This device has stored the pack, and no entry names it yet. Its places come into [`Known::trusted`] with the proof of the storage.
    pub(super) fn has_stored(&mut self, pack: &PackSummary) {
        self.write(&Batch::Stored(now_unix(), pack.clone()));
        self.enter_unnamed(pack.clone(), now_unix());
    }

    /// The pack that this device has stored for this chunk and that no entry names.
    pub(super) fn unnamed_with(&self, id: &ChunkId) -> Option<&PackSummary> {
        let pack = self.in_unnamed.get(id)?;
        self.unnamed.get(pack).map(|unnamed| &unnamed.pack)
    }

    /// An entry names these packs now, or the storage has lost them.
    pub(super) fn are_settled(&mut self, packs: impl IntoIterator<Item = PackId>) {
        let packs: Vec<PackId> = packs.into_iter().filter(|pack| self.unnamed.contains_key(pack)).collect();
        if packs.is_empty() {
            return;
        }
        for pack in &packs {
            self.settle(pack);
        }
        self.write(&Batch::Settled(packs));
    }

    /// The storage does not have this pack any more, so its chunks are not at these places.
    pub(super) fn is_lost(&mut self, pack: &PackId) {
        self.are_settled([*pack]);
        let left: Vec<Row> = self.trusted().rows().filter(|(_, place, _)| place.pack != *pack).collect();
        self.trusted = Trusted::of_rows(self.trusted.space(), left);
        self.to_write.retain(|(_, place, _)| place.pack != *pack);
        self.write_anew();
    }

    /// Writes the places down that were learned since the last time.
    pub(super) fn write_down(&mut self) {
        let rows = std::mem::take(&mut self.to_write);
        for part in rows.chunks(TOGETHER) {
            self.write(&Batch::Places(part.to_vec()));
        }
    }

    /// Forgets the places that no file uses any more, after a cleaning.
    pub(super) fn keep_only(&mut self, index: &ChunkIndex) {
        let before = self.trusted().rows().count();
        self.trusted.keep_only(index);
        if self.trusted.rows().count() != before {
            self.write_anew();
        }
    }

    fn learn(&mut self, row: Row) {
        self.learned_of.insert(row.0);
        self.learned.push(row);
    }

    fn take_in(&mut self, batch: Batch) {
        match batch {
            Batch::Places(rows) => rows.into_iter().for_each(|row| self.learn(row)),
            Batch::Stored(since, pack) => {
                for line in &pack.entries {
                    let place = ChunkLoc {
                        pack: pack.id,
                        offset: line.offset,
                        stored_len: line.length,
                    };
                    self.learn((line.id, place, How::MineStored));
                }
                self.enter_unnamed(pack, since);
            }
            Batch::Settled(packs) => {
                for pack in &packs {
                    self.settle(pack);
                }
            }
        }
    }

    fn enter_unnamed(&mut self, pack: PackSummary, since: u64) {
        for line in &pack.entries {
            self.in_unnamed.insert(line.id, pack.id);
        }
        self.unnamed.insert(pack.id, Unnamed { pack, since });
    }

    fn settle(&mut self, id: &PackId) {
        let Some(settled) = self.unnamed.remove(id) else { return };
        for line in &settled.pack.entries {
            if self.in_unnamed.get(&line.id) == Some(id) {
                self.in_unnamed.remove(&line.id);
            }
        }
    }

    /// Packs from an upload that nobody went on with. The clock can have been set back since, so a time in the future is old, too.
    fn forget_old_ones(&mut self, now: u64) {
        let old = |unnamed: &Unnamed| now.checked_sub(unnamed.since).is_none_or(|age| age > USED_AGAIN);
        let old: Vec<PackId> = self.unnamed.iter().filter(|(_, unnamed)| old(unnamed)).map(|(id, _)| *id).collect();
        for pack in &old {
            self.settle(pack);
        }
    }

    fn write(&self, batch: &Batch) {
        if let Some(notes) = &self.file {
            notes.add(batch);
        }
    }

    fn write_anew(&mut self) {
        self.to_write.clear();
        let rows: Vec<Row> = self.trusted().rows().collect();
        let Some(notes) = &self.file else { return };
        let mut bytes = Vec::new();
        for part in rows.chunks(TOGETHER) {
            notes.seal(&Batch::Places(part.to_vec()), &mut bytes);
        }
        for unnamed in self.unnamed.values() {
            notes.seal(&Batch::Stored(unnamed.since, unnamed.pack.clone()), &mut bytes);
        }
        // drop: the file only saves work, and the old one stays when the new one cannot be written
        let _ = durable::replace_cache_private(&notes.path, &bytes);
    }
}

/// How the reading of the file ended.
struct Read {
    len: u64,
    /// A part at the end does not open.
    is_broken: bool,
}

impl Notes {
    fn context(&self) -> Vec<u8> {
        [LABEL, self.space.as_bytes()].concat()
    }

    fn seal(&self, batch: &Batch, into: &mut Vec<u8>) {
        let Ok(sealed) = self.key.seal(&self.context(), &batch.to_bytes()) else { return };
        let Ok(len) = u32::try_from(sealed.len()) else { return };
        into.extend_from_slice(&len.to_le_bytes());
        into.extend_from_slice(&sealed);
    }

    fn add(&self, batch: &Batch) {
        let mut bytes = Vec::new();
        self.seal(batch, &mut bytes);
        // drop: the file only saves work
        let _ = self.add_bytes(&bytes);
    }

    fn add_bytes(&self, bytes: &[u8]) -> io::Result<()> {
        match std::fs::OpenOptions::new().append(true).open(&self.path) {
            Ok(mut file) => file.write_all(bytes),
            Err(why) if why.kind() == io::ErrorKind::NotFound => durable::replace_cache_private(&self.path, bytes),
            Err(why) => Err(why),
        }
    }

    fn read(&self) -> (Vec<Batch>, Read) {
        let nothing = Read { len: 0, is_broken: false };
        let bytes = match self.bytes() {
            Ok(bytes) => bytes,
            Err(_) => return (Vec::new(), nothing),
        };
        let mut batches = Vec::new();
        let mut rest = bytes.as_slice();
        while !rest.is_empty() {
            let Some((batch, after)) = self.next(rest) else { break };
            batches.push(batch);
            rest = after;
        }
        let read = Read {
            len: bytes.len() as u64,
            is_broken: !rest.is_empty(),
        };
        (batches, read)
    }

    fn bytes(&self) -> io::Result<Vec<u8>> {
        use io::Read as _;
        let file = std::fs::File::open(&self.path)?;
        let mut bytes = Vec::new();
        file.take(MOST).read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    fn next<'a>(&self, bytes: &'a [u8]) -> Option<(Batch, &'a [u8])> {
        let (len, rest) = bytes.split_first_chunk::<4>()?;
        let len = usize::try_from(u32::from_le_bytes(*len)).ok().filter(|len| *len <= LONGEST)?;
        let (sealed, rest) = rest.split_at_checked(len)?;
        let plain = self.key.open(&self.context(), sealed).ok()?;
        Some((Batch::read(&plain)?, rest))
    }
}

/// What is written down in one go.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Batch {
    Places(Vec<Row>),
    /// When, in seconds since 1970, and which.
    Stored(u64, PackSummary),
    Settled(Vec<PackId>),
}

impl Batch {
    fn lines(&self) -> usize {
        match self {
            Batch::Places(rows) => rows.len(),
            Batch::Stored(_, _) => 1,
            Batch::Settled(packs) => packs.len(),
        }
    }

    fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        match self {
            Batch::Places(rows) => {
                out.push(PLACES);
                for (id, place, how) in rows {
                    out.extend_from_slice(id.as_bytes());
                    out.extend_from_slice(place.pack.as_bytes());
                    out.extend_from_slice(&place.offset.get().to_le_bytes());
                    out.extend_from_slice(&place.stored_len.get().to_le_bytes());
                    out.push(match how {
                        How::OpenedOnce => 0,
                        How::MineStored => 1,
                    });
                }
            }
            Batch::Stored(since, pack) => {
                out.push(STORED);
                out.extend_from_slice(&since.to_le_bytes());
                out.extend_from_slice(pack.name.as_bytes());
                out.extend_from_slice(&pack.len.get().to_le_bytes());
                out.push(pack.class.byte());
                for line in &pack.entries {
                    out.extend_from_slice(line.id.as_bytes());
                    out.extend_from_slice(&line.offset.get().to_le_bytes());
                    out.extend_from_slice(&line.length.get().to_le_bytes());
                }
            }
            Batch::Settled(packs) => {
                out.push(SETTLED);
                for pack in packs {
                    out.extend_from_slice(pack.as_bytes());
                }
            }
        }
        out
    }

    fn read(bytes: &[u8]) -> Option<Batch> {
        let mut bytes = Bytes(bytes);
        let [kind] = bytes.take()?;
        match kind {
            PLACES => {
                let mut rows = Vec::new();
                while !bytes.0.is_empty() {
                    let id = ChunkId::from_bytes(bytes.take()?);
                    let place = ChunkLoc {
                        pack: PackId::from_bytes(bytes.take()?),
                        offset: PackOffset::new(bytes.number()?),
                        stored_len: ChunkLen::new(bytes.number()?)?,
                    };
                    let how = match bytes.take()? {
                        [0] => How::OpenedOnce,
                        [1] => How::MineStored,
                        [_] => return None,
                    };
                    rows.push((id, place, how));
                }
                Some(Batch::Places(rows))
            }
            STORED => {
                let since = u64::from_le_bytes(bytes.take()?);
                let name = PackName::from_bytes(bytes.take()?);
                let len = PackLen::new(bytes.number()?);
                let [class] = bytes.take()?;
                let class = PackClass::from_byte(class)?;
                let mut entries = Vec::new();
                while !bytes.0.is_empty() {
                    entries.push(PackEntry {
                        id: ChunkId::from_bytes(bytes.take()?),
                        offset: PackOffset::new(bytes.number()?),
                        length: ChunkLen::new(bytes.number()?)?,
                    });
                }
                let id = azlin_content::pack::pack_id(&name);
                let pack = PackSummary { id, name, len, class, entries };
                Some(Batch::Stored(since, pack))
            }
            SETTLED => {
                let mut packs = Vec::new();
                while !bytes.0.is_empty() {
                    packs.push(PackId::from_bytes(bytes.take()?));
                }
                Some(Batch::Settled(packs))
            }
            _ => None,
        }
    }
}

struct Bytes<'a>(&'a [u8]);

impl Bytes<'_> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (first, rest) = self.0.split_first_chunk::<N>()?;
        self.0 = rest;
        Some(*first)
    }

    fn number(&mut self) -> Option<u32> {
        self.take().map(u32::from_le_bytes)
    }
}

#[cfg(test)]
#[path = "known_test.rs"]
mod tests;
