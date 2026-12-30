//! An index as objects of the repository, and back.
//!
//! Each object is one item of deterministic CBOR, so an index has exactly one form. The repository seals
//! and stores them. They hold names and lengths and no key.
//!
//! ```text
//! head      { 1: 1, 2: space, 3: entry, 4: packs, 5: gone, 6: places of chunks, 7: forgotten up to,
//!             8: SHA-384 over the hashes of all other objects,
//!             9: number of objects with packs, 10: number of objects with chunks }
//! packs-*   { 1: 1, 2: [[hash, length, class, chunks, taken out by (0: in use)], ...],
//!             3: [[id, taken out by], ...] }
//! chunks-*  { 1: 1, 2: [id of a pack, ...], 3: [[chunk, which of these packs, offset, length], ...] }
//! ```
//!
//! A line of a chunk ends with one more item, the number 1, when a device has found that the pack does not have
//! the chunk at this place.
//!
//! The lines stand in the order of their ids, and each stands once.
//!
//! # What is compared
//!
//! The head says how many lines there are, and has a hash over the SHA-384 of each other object. So one that is
//! missing, or that belongs to the index of last week, is noticed. Then there is no index at all ([`NotOpened`]). Half
//! an index would be worse than none: a device would take the files whose chunks are missing in it for
//! damaged, or their packs for garbage.

use core::fmt;
use std::collections::{BTreeMap, BTreeSet};

use azlin_cbor::{decode, encode, IntMap, IntMapBuilder, Limits, Value};
use azlin_keys::SpaceId;
use azul_crypto::hash::{HashRole, Hasher};

use super::{
    model::{
        ChunkIndex, EntryAt, Lies, Named, PackInfo, PackIs, PackState, Row, MOST_CHUNKS,
        MOST_GONE_STORED,
    },
    shard::{Cut, ShardName},
    stored::{Kept, Objects, Stored},
};
use crate::{
    ids::{ChunkId, PackClass, PackEntry, PackId, PackName},
    pack::{HARD_MAX, MAX_CHUNKS},
    units::{ChunkLen, PackLen, PackOffset},
};

/// The form that this program writes.
const FORM: u64 = 1;

/// The last item in the line of a place that is false.
const FALSELY: u64 = 1;

/// The length of the hash over the objects.
const SUM: usize = 48;

/// Where the objects of a stored index come from: the state of the files that a signed entry leads to.
pub trait Shards {
    /// The opened bytes of one object. It lies in that state under this name.
    ///
    /// # Errors
    ///
    /// [`NotRead`]. An object that was not read has no bytes: whoever gives an empty text instead makes the
    /// index fail too, with a less helpful sentence.
    fn bytes(&self, name: ShardName) -> Result<Vec<u8>, NotRead>;
}

/// Why something was not read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NotRead {
    /// It does not exist.
    NotThere,
    /// It may exist: there is no connection, or no key that opens it.
    NotKnown,
}

impl fmt::Display for NotRead {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            NotRead::NotThere => "it is not there",
            NotRead::NotKnown => "it could not be read",
        })
    }
}

impl std::error::Error for NotRead {}

/// What is wrong with the bytes of an object.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Fault {
    /// They are not in the form of the module's text.
    Form,
    /// The lines are not in order, or one stands twice.
    Order,
    /// A line belongs into another object.
    OtherShard,
    /// A chunk lies in a pack that the index does not have, or beyond the end of its pack.
    Place,
    /// The number of lines is not the one that the head or the pack says.
    Count,
    /// More lines than an index may have.
    TooMany,
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Fault::Form => "its bytes do not have the form of an index",
            Fault::Order => "its lines are not in order",
            Fault::OtherShard => "it has a line that belongs into another object",
            Fault::Place => "it has a chunk outside of any pack",
            Fault::Count => "it has more or fewer lines than it says",
            Fault::TooMany => "it has more lines than an index may have",
        })
    }
}

/// Why there is no index. The files stay as they are then: no device uploads or deletes on the word of an
/// index that it could not read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NotOpened {
    /// An object of it was not read.
    NotRead {
        /// Which one.
        shard: ShardName,
        /// Why.
        why: NotRead,
    },
    /// A newer program wrote it.
    Newer {
        /// Which object.
        shard: ShardName,
        /// The number of its form.
        form: u64,
    },
    /// An object is damaged.
    Damaged {
        /// Which one.
        shard: ShardName,
        /// What is wrong.
        fault: Fault,
    },
    /// It is the index of another space.
    OtherSpace,
    /// The objects are not of one index: at least one is older or newer than the head.
    Mixed,
}

impl fmt::Display for NotOpened {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the index of the chunks was not opened: ")?;
        match self {
            NotOpened::NotRead { shard, why } => write!(f, "{shard}: {why}"),
            NotOpened::Newer { shard, form } => {
                write!(
                    f,
                    "{shard}: a newer version of this program wrote it (form {form})"
                )
            }
            NotOpened::Damaged { shard, fault } => write!(f, "{shard}: {fault}"),
            NotOpened::OtherSpace => f.write_str("it belongs to another space"),
            NotOpened::Mixed => f.write_str("its parts were not written together"),
        }
    }
}

impl std::error::Error for NotOpened {}

/// Why an index was not written: its bytes would be longer than the codec allows. The files are not
/// changed then.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotSaved;

impl fmt::Display for NotSaved {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the index of the chunks is too long to be written")
    }
}

impl std::error::Error for NotSaved {}

impl ChunkIndex {
    /// All objects of this index: their names and their bytes, the head first. An entry writes only those that
    /// changed ([`ChunkIndex::for_entry`]); this is for an index that was made again from the packs, and for a copy.
    ///
    /// # Errors
    ///
    /// [`NotSaved`].
    pub fn save(&self) -> Result<Vec<(ShardName, Vec<u8>)>, NotSaved> {
        Ok(self.objects_beside(&Stored::none())?.write)
    }

    /// The objects that the storage does not have as they are now, and the head.
    pub(crate) fn objects(&self) -> Result<Objects, NotSaved> {
        self.objects_beside(&self.stored)
    }

    fn objects_beside(&self, stored: &Stored) -> Result<Objects, NotSaved> {
        let mut write = Vec::new();
        let mut kept = BTreeMap::new();
        let mut sum = Sum::new();
        for name in self.cut_packs.packs().chain(self.cut_chunks.chunks()) {
            let object = match stored.unchanged(&name) {
                Some(object) => object.clone(),
                None => {
                    let bytes = match name {
                        ShardName::Packs { .. } => self.write_packs(&name)?,
                        ShardName::Chunks { .. } => self.write_chunks(&name)?,
                        ShardName::Head => return Err(NotSaved),
                    };
                    let object = Kept::of(&bytes);
                    write.push((name, bytes));
                    object
                }
            };
            sum.add(&name, &object);
            kept.insert(name, object);
        }
        let head = IntMapBuilder::new()
            .put(1, Value::Uint(FORM))
            .put(2, Value::Bytes(self.space.as_bytes().to_vec()))
            .put(3, Value::Uint(number_of(self.at)))
            .put(4, Value::Uint(self.packs.len() as u64))
            .put(5, Value::Uint(self.gone.len() as u64))
            .put(6, Value::Uint(self.chunks.len() as u64))
            .put(7, Value::Uint(number_of(self.forgotten)))
            .put(8, Value::Bytes(sum.finish()))
            .put(9, Value::Uint(u64::from(self.cut_packs.get())))
            .put(10, Value::Uint(u64::from(self.cut_chunks.get())))
            .build()
            .map_err(|_| NotSaved)?;
        let head = encode(&head, &Limits::HEADER).map_err(|_| NotSaved)?;
        let gone = stored.others_than(&kept);
        let replaced = write.iter().map(|(name, _)| name).chain(&gone);
        let before = replaced.map(|name| stored.len_of(name)).sum();
        write.insert(0, (ShardName::Head, head));
        Ok(Objects {
            cut: (self.cut_packs, self.cut_chunks),
            gone,
            write,
            kept,
            before,
        })
    }

    /// Reads a stored index.
    ///
    /// # Errors
    ///
    /// [`NotOpened`], as soon as one object is missing or wrong. There is no half an index and no empty one
    /// in its place.
    pub fn open(space: SpaceId, shards: &dyn Shards) -> Result<ChunkIndex, NotOpened> {
        let read = |shard: ShardName| {
            let read = shards.bytes(shard);
            read.map_err(|why| NotOpened::NotRead { shard, why })
        };
        let head = Head::read(&read(ShardName::Head)?)?;
        if head.space != space {
            return Err(NotOpened::OtherSpace);
        }
        let mut index = ChunkIndex {
            at: head.at,
            forgotten: head.forgotten,
            cut_packs: head.cut_packs,
            cut_chunks: head.cut_chunks,
            ..ChunkIndex::of_a_new_space(space)
        };
        let mut sum = Sum::new();
        let mut kept = BTreeMap::new();
        for shard in head.cut_packs.packs() {
            let bytes = read(shard)?;
            let object = Kept::of(&bytes);
            sum.add(&shard, &object);
            kept.insert(shard, object);
            index.read_packs(&shard, &bytes, &head)?;
        }
        for shard in head.cut_chunks.chunks() {
            let bytes = read(shard)?;
            let object = Kept::of(&bytes);
            sum.add(&shard, &object);
            kept.insert(shard, object);
            index.read_chunks(&shard, &bytes, &head)?;
        }
        if sum.finish() != head.sum {
            return Err(NotOpened::Mixed);
        }
        index.stored = Stored::all(kept);
        if index.is_whole(&head) {
            Ok(index)
        } else {
            Err(damaged(&ShardName::Head, Fault::Count))
        }
    }

    /// Whether it has as many lines as the head says, and each pack as many chunks as its line says.
    fn is_whole(&self, head: &Head) -> bool {
        let mut chunks: BTreeMap<PackId, u32> = BTreeMap::new();
        for (_, pack) in self.chunks.keys() {
            let count = chunks.entry(*pack).or_insert(0);
            *count = count.saturating_add(1);
        }
        let as_many = |(id, row): (&PackId, &Row)| chunks.get(id) == Some(&row.info.chunks);
        self.packs.len() == head.packs
            && self.gone.len() == head.gone
            && self.chunks.len() == head.chunks
            && self.packs.iter().all(as_many)
    }

    fn write_packs(&self, name: &ShardName) -> Result<Vec<u8>, NotSaved> {
        let (low, high) = name.range();
        let range = PackId::from_bytes(low)..=PackId::from_bytes(high);
        let rows = self.packs.range(range.clone()).map(|(_, row)| {
            let taken_out_by = match row.state {
                PackState::Live => None,
                PackState::Retired { at } => Some(at),
            };
            Value::Array(vec![
                Value::Bytes(row.info.name.as_bytes().to_vec()),
                Value::Uint(u64::from(row.info.len.get())),
                Value::Uint(u64::from(row.info.class.byte())),
                Value::Uint(u64::from(row.info.chunks)),
                Value::Uint(number_of(taken_out_by)),
            ])
        });
        let gone = self.gone.range(range).map(|(id, at)| {
            Value::Array(vec![
                Value::Bytes(id.as_bytes().to_vec()),
                Value::Uint(at.get()),
            ])
        });
        written(rows.collect(), gone.collect())
    }

    fn write_chunks(&self, name: &ShardName) -> Result<Vec<u8>, NotSaved> {
        let (low, high) = name.range();
        let from = (ChunkId::from_bytes(low), PackId::from_bytes([0; 16]));
        let to = (ChunkId::from_bytes(high), PackId::from_bytes([0xff; 16]));
        let lines = || self.chunks.range(from..=to);
        // Each line names its pack by its place in this list, which has two or three bytes instead of 17.
        let packs: BTreeSet<PackId> = lines().map(|((_, pack), _)| *pack).collect();
        let place_of: BTreeMap<PackId, u64> = packs.iter().copied().zip(0u64..).collect();
        let mut rows = Vec::new();
        for ((chunk, pack), lies) in lines() {
            let mut row = vec![
                Value::Bytes(chunk.as_bytes().to_vec()),
                Value::Uint(*place_of.get(pack).ok_or(NotSaved)?),
                Value::Uint(u64::from(lies.offset.get())),
                Value::Uint(u64::from(lies.len.get())),
            ];
            match lies.named {
                Named::AsSaid => {}
                Named::Falsely => row.push(Value::Uint(FALSELY)),
            }
            rows.push(Value::Array(row));
        }
        let packs = packs.iter().map(|id| Value::Bytes(id.as_bytes().to_vec()));
        written(packs.collect(), rows)
    }

    fn read_packs(&mut self, name: &ShardName, bytes: &[u8], head: &Head) -> Result<(), NotOpened> {
        let wrong = |fault| damaged(name, fault);
        let parts = Parts::read(name, bytes, head.packs.saturating_add(head.gone))?;
        let mut last = None;
        for row in parts.first()? {
            let row = pack_row(row).ok_or(wrong(Fault::Form))?;
            let id = row.info.id();
            in_order(&mut last, id).map_err(wrong)?;
            if !name.has_pack(&id) {
                return Err(wrong(Fault::OtherShard));
            }
            self.packs.insert(id, row);
        }
        let mut last = None;
        for row in parts.second()? {
            let (id, at) = gone_row(row).ok_or(wrong(Fault::Form))?;
            in_order(&mut last, id).map_err(wrong)?;
            if !name.has_pack(&id) {
                return Err(wrong(Fault::OtherShard));
            }
            match self.pack(&id) {
                PackIs::NotListed => {}
                PackIs::Live(_) | PackIs::Retired { .. } | PackIs::Gone { .. } => {
                    return Err(wrong(Fault::Order));
                }
            }
            self.gone.insert(id, at);
        }
        Ok(())
    }

    fn read_chunks(
        &mut self,
        name: &ShardName,
        bytes: &[u8],
        head: &Head,
    ) -> Result<(), NotOpened> {
        let wrong = |fault| damaged(name, fault);
        let parts = Parts::read(name, bytes, head.chunks)?;
        let mut packs = Vec::new();
        let mut last = None;
        for id in parts.first()? {
            let id = PackId::from_bytes(sixteen(id).ok_or(wrong(Fault::Form))?);
            in_order(&mut last, id).map_err(wrong)?;
            packs.push(id);
        }
        let mut used = BTreeSet::new();
        let mut last = None;
        for row in parts.second()? {
            let (chunk, pack, lies) = chunk_row(row).ok_or(wrong(Fault::Form))?;
            let pack = *packs.get(pack).ok_or(wrong(Fault::Place))?;
            in_order(&mut last, (chunk, pack)).map_err(wrong)?;
            if !name.has_chunk(&chunk) {
                return Err(wrong(Fault::OtherShard));
            }
            let line = PackEntry {
                id: chunk,
                offset: lies.offset,
                length: lies.len,
            };
            match self.packs.get(&pack) {
                Some(row) if row.info.holds(&line) => {}
                Some(_) | None => return Err(wrong(Fault::Place)),
            }
            used.insert(pack);
            self.chunks.insert((chunk, pack), lies);
        }
        // A pack without a line would be a second form of the same index.
        if used.len() == packs.len() {
            Ok(())
        } else {
            Err(wrong(Fault::Form))
        }
    }
}

/// What the head says.
struct Head {
    space: SpaceId,
    at: Option<EntryAt>,
    packs: usize,
    gone: usize,
    chunks: usize,
    forgotten: Option<EntryAt>,
    sum: Vec<u8>,
    cut_packs: Cut,
    cut_chunks: Cut,
}

impl Head {
    fn read(bytes: &[u8]) -> Result<Head, NotOpened> {
        let name = ShardName::Head;
        let form = |_| damaged(&name, Fault::Form);
        let value = decode(bytes, &Limits::HEADER).map_err(|_| damaged(&name, Fault::Form))?;
        let mut map = IntMap::new(&value).map_err(form)?;
        our_form(&name, map.req_u64(1).map_err(form)?)?;
        let space = SpaceId::from_bytes(map.req_bytes_n::<16>(2).map_err(form)?);
        let at = EntryAt::new(map.req_u64(3).map_err(form)?);
        let mut count = |key: u64, most: usize| {
            let lines = map.req_u64(key).map_err(|_| damaged(&name, Fault::Form))?;
            match usize::try_from(lines) {
                Ok(lines) if lines <= most => Ok(lines),
                Ok(_) | Err(_) => Err(damaged(&name, Fault::TooMany)),
            }
        };
        // A pack has at least one chunk, so there are never more packs than places.
        let packs = count(4, MOST_CHUNKS)?;
        let gone = count(5, MOST_GONE_STORED)?;
        let chunks = count(6, MOST_CHUNKS)?;
        let forgotten = EntryAt::new(map.req_u64(7).map_err(form)?);
        let sum = map.req_bytes_n::<SUM>(8).map_err(form)?.to_vec();
        let mut cut = |key: u64| {
            let objects = map.req_u64(key).map_err(form)?;
            Cut::new(objects).ok_or(damaged(&name, Fault::Form))
        };
        let (cut_packs, cut_chunks) = (cut(9)?, cut(10)?);
        no_other_field(&name, map)?;
        Ok(Head {
            space,
            at,
            packs,
            gone,
            chunks,
            forgotten,
            sum,
            cut_packs,
            cut_chunks,
        })
    }
}

/// The two lists of an object that is no head.
struct Parts {
    name: ShardName,
    value: Value,
}

impl Parts {
    /// `lines`: how many lines all objects of this kind have together, by the head. This one cannot have
    /// more, and memory is taken for no more.
    fn read(name: &ShardName, bytes: &[u8], lines: usize) -> Result<Parts, NotOpened> {
        let form = |_| damaged(name, Fault::Form);
        let value = decode(bytes, &limits(lines)).map_err(|_| damaged(name, Fault::Form))?;
        let mut map = IntMap::new(&value).map_err(form)?;
        our_form(name, map.req_u64(1).map_err(form)?)?;
        map.req_array(2).map_err(form)?;
        map.req_array(3).map_err(form)?;
        no_other_field(name, map)?;
        Ok(Parts { name: *name, value })
    }

    fn list(&self, key: u64) -> Result<&[Value], NotOpened> {
        let form = |_| damaged(&self.name, Fault::Form);
        let mut map = IntMap::new(&self.value).map_err(form)?;
        map.req_array(key).map_err(form)
    }

    fn first(&self) -> Result<&[Value], NotOpened> {
        self.list(2)
    }

    fn second(&self) -> Result<&[Value], NotOpened> {
        self.list(3)
    }
}

/// The hash over the hashes of the objects.
struct Sum(Hasher);

impl Sum {
    fn new() -> Sum {
        Sum(Hasher::for_role(HashRole::Id))
    }

    fn add(&mut self, name: &ShardName, object: &Kept) {
        // A name has no line break in it, and a hash has always the same length.
        self.0.update(format!("{name}\n").as_bytes());
        self.0.update(&object.sum);
    }

    fn finish(self) -> Vec<u8> {
        self.0.finalize().bytes
    }
}

const fn damaged(shard: &ShardName, fault: Fault) -> NotOpened {
    NotOpened::Damaged {
        shard: *shard,
        fault,
    }
}

fn our_form(shard: &ShardName, form: u64) -> Result<(), NotOpened> {
    match form {
        FORM => Ok(()),
        0 => Err(damaged(shard, Fault::Form)),
        form => Err(NotOpened::Newer {
            shard: *shard,
            form,
        }),
    }
}

fn no_other_field(shard: &ShardName, map: IntMap<'_>) -> Result<(), NotOpened> {
    match map.finish() {
        Ok(others) if others.is_empty() => Ok(()),
        Ok(_) | Err(_) => Err(damaged(shard, Fault::Form)),
    }
}

/// Room for `lines` lines of the longest kind: an array with five items, one of them 32 bytes long. The
/// list of packs beside them has at most as many.
fn limits(lines: usize) -> Limits {
    let lines = u32::try_from(lines.max(1)).unwrap_or(u32::MAX);
    Limits {
        max_input: lines.saturating_mul(80).saturating_add(64),
        max_depth: 3,
        max_items: lines.max(8),
        max_total_items: lines.saturating_mul(8).saturating_add(16),
        max_text: 48,
    }
}

fn written(first: Vec<Value>, second: Vec<Value>) -> Result<Vec<u8>, NotSaved> {
    let limits = limits(first.len().saturating_add(second.len()));
    let value = IntMapBuilder::new()
        .put(1, Value::Uint(FORM))
        .put(2, Value::Array(first))
        .put(3, Value::Array(second))
        .build()
        .map_err(|_| NotSaved)?;
    encode(&value, &limits).map_err(|_| NotSaved)
}

const fn number_of(at: Option<EntryAt>) -> u64 {
    match at {
        Some(at) => at.get(),
        None => 0,
    }
}

/// Each id comes after the one before.
fn in_order<T: Ord + Copy>(last: &mut Option<T>, id: T) -> Result<(), Fault> {
    if last.is_some_and(|last| last >= id) {
        return Err(Fault::Order);
    }
    *last = Some(id);
    Ok(())
}

fn sixteen(value: &Value) -> Option<[u8; 16]> {
    value.as_bytes()?.try_into().ok()
}

fn short(value: &Value) -> Option<u32> {
    u32::try_from(value.as_uint()?).ok()
}

fn pack_row(row: &Value) -> Option<Row> {
    let [name, len, class, chunks, taken_out_by] = row.as_array()? else {
        return None;
    };
    let info = PackInfo {
        name: PackName::from_bytes(name.as_bytes()?.try_into().ok()?),
        len: PackLen::new(short(len)?),
        class: PackClass::from_byte(u8::try_from(class.as_uint()?).ok()?)?,
        chunks: short(chunks)?,
    };
    if info.len > HARD_MAX || info.chunks == 0 || info.chunks > MAX_CHUNKS {
        return None;
    }
    let state = match EntryAt::new(taken_out_by.as_uint()?) {
        None => PackState::Live,
        Some(at) => PackState::Retired { at },
    };
    Some(Row { info, state })
}

fn gone_row(row: &Value) -> Option<(PackId, EntryAt)> {
    let [id, at] = row.as_array()? else {
        return None;
    };
    Some((
        PackId::from_bytes(sixteen(id)?),
        EntryAt::new(at.as_uint()?)?,
    ))
}

fn chunk_row(row: &Value) -> Option<(ChunkId, usize, Lies)> {
    let (chunk, pack, offset, len, named) = match row.as_array()? {
        [chunk, pack, offset, len] => (chunk, pack, offset, len, Named::AsSaid),
        [chunk, pack, offset, len, Value::Uint(FALSELY)] => {
            (chunk, pack, offset, len, Named::Falsely)
        }
        _ => return None,
    };
    let lies = Lies {
        offset: PackOffset::new(short(offset)?),
        len: ChunkLen::new(short(len)?)?,
        named,
    };
    let pack = usize::try_from(pack.as_uint()?).ok()?;
    Some((ChunkId::from_bytes(sixteen(chunk)?), pack, lies))
}
