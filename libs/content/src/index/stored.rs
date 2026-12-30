//! Which objects of an index the storage has already, and what an entry has to write.
//!
//! The index remembers for each object how long it is and what hash it has, and which of them have a line that has
//! changed since. So an entry that takes 200 packs out of a space with a million chunks writes a few of the 8,000
//! objects, and does not even read the others. [`Bill`] says before that how much it will be.

use std::collections::{BTreeMap, BTreeSet};

use azul_crypto::hash::{HashRole, Hasher};

use super::{
    model::ChunkIndex,
    shard::{Cut, ShardName},
    wire::NotSaved,
};
use crate::{
    ids::{ChunkId, PackId},
    pack::REPO_PAD,
};

/// The most that an entry has besides its index: its own text with the signature, and the head of the index.
const ENTRY: u64 = 4 * 1024;

/// What one name takes in a list of names, at most.
const NAME: u64 = 64;

/// What a pack with one object of the repository has besides the object and the padding, at most.
const AROUND: u64 = 256;

/// How much room an object of the repository takes, if it is stored alone.
fn alone(len: u64) -> u64 {
    let step = u64::from(REPO_PAD.get().max(1));
    len.saturating_add(AROUND)
        .div_ceil(step)
        .saturating_mul(step)
}

/// The lists of names that stand above some objects. Whoever changes an object changes the list of its folder, and
/// the list of the folders.
#[derive(Clone, Debug, Default)]
struct Lists(BTreeSet<(u8, ShardName)>);

impl Lists {
    /// How much room the lists above this object take that were not counted yet.
    fn above(&mut self, name: &ShardName, cut: Cut) -> u64 {
        let mut room = 0u64;
        let mut list = *name;
        let mut names = u64::from(cut.get());
        for above in 0..2 {
            list = list.folder();
            if self.0.insert((above, list)) {
                let bytes = names.min(ShardName::IN_FOLDER).saturating_mul(NAME);
                room = room.saturating_add(alone(bytes));
            }
            names = names.div_ceil(ShardName::IN_FOLDER);
        }
        room
    }
}

/// An object as the storage has it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Kept {
    /// Its SHA-384.
    pub(super) sum: Vec<u8>,
    /// How long it is.
    pub(super) len: u64,
}

impl Kept {
    pub(super) fn of(bytes: &[u8]) -> Kept {
        let mut hasher = Hasher::for_role(HashRole::Id);
        hasher.update(bytes);
        Kept {
            sum: hasher.finalize().bytes,
            len: bytes.len() as u64,
        }
    }
}

/// The objects of an index that the storage has.
#[derive(Clone, Debug)]
pub(super) struct Stored {
    kept: BTreeMap<ShardName, Kept>,
    /// Those of them in which a line has changed since.
    changed: BTreeSet<ShardName>,
}

/// This is no part of what an index says. The one that was read and the one that was made on this device are equal
/// when their lines are.
impl PartialEq for Stored {
    fn eq(&self, _: &Stored) -> bool {
        true
    }
}

impl Eq for Stored {}

impl Stored {
    /// The storage has none of them.
    pub(super) const fn none() -> Stored {
        Stored {
            kept: BTreeMap::new(),
            changed: BTreeSet::new(),
        }
    }

    pub(super) fn all(kept: BTreeMap<ShardName, Kept>) -> Stored {
        Stored {
            kept,
            changed: BTreeSet::new(),
        }
    }

    /// A line of this object changes.
    pub(super) fn change(&mut self, name: ShardName) {
        self.changed.insert(name);
    }

    /// Any line may have changed.
    pub(super) fn change_all(&mut self) {
        self.changed.extend(self.kept.keys().copied());
    }

    /// The object, if the storage has it as it is now.
    pub(super) fn unchanged(&self, name: &ShardName) -> Option<&Kept> {
        if self.changed.contains(name) {
            None
        } else {
            self.kept.get(name)
        }
    }

    /// The names that the storage has and that are not among these.
    pub(super) fn others_than(&self, names: &BTreeMap<ShardName, Kept>) -> Vec<ShardName> {
        let names_it = |name: &&ShardName| !names.contains_key(name);
        self.kept.keys().filter(names_it).copied().collect()
    }

    /// How long the object is in the storage.
    pub(super) fn len_of(&self, name: &ShardName) -> u64 {
        self.kept.get(name).map_or(0, |kept| kept.len)
    }

    /// How long the longest object with packs is.
    fn longest_of_packs(&self) -> u64 {
        let lengths = self.kept.iter().map(|(name, kept)| match name {
            ShardName::Packs { .. } => kept.len,
            ShardName::Head | ShardName::Chunks { .. } => 0,
        });
        lengths.max().unwrap_or(0)
    }
}

/// What an entry writes of its index: the objects that are not the same as before.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Objects {
    pub(super) cut: (Cut, Cut),
    /// The names and the bytes, the head first.
    pub write: Vec<(ShardName, Vec<u8>)>,
    /// Names that the index does not have any more. The others keep theirs, also those that were written anew.
    pub gone: Vec<ShardName>,
    /// All objects that the index has with this entry, besides the head.
    pub(super) kept: BTreeMap<ShardName, Kept>,
    /// The length of the objects that are replaced, and of those in `gone`.
    pub(super) before: u64,
}

impl Objects {
    /// How much room they take, at most: each stored alone, with the lists of their names and with the entry itself.
    #[must_use]
    pub fn room(&self) -> u64 {
        let mut lists = Lists::default();
        let (packs, chunks) = self.cut;
        let mut room = ENTRY;
        for (name, bytes) in &self.write {
            let lists = match name {
                // It counts to the entry.
                ShardName::Head => continue,
                ShardName::Packs { .. } => lists.above(name, packs),
                ShardName::Chunks { .. } => lists.above(name, chunks),
            };
            room = room
                .saturating_add(lists)
                .saturating_add(alone(bytes.len() as u64));
        }
        room
    }

    /// About how much more is stored once the objects are deleted that the entry replaces.
    pub(crate) fn stays(&self) -> u64 {
        let new = self.write.iter().map(|(name, bytes)| match name {
            ShardName::Head => ENTRY,
            ShardName::Packs { .. } | ShardName::Chunks { .. } => bytes.len() as u64,
        });
        new.sum::<u64>().saturating_sub(self.before)
    }
}

/// An index together with what the entry that brings it has to write.
///
/// The two belong together. When the entry is refused, this is thrown away, and the work begins again with the newest
/// index. When the entry is the head, [`ForEntry::is_head`] gives the index out, and it knows what the storage has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForEntry {
    index: ChunkIndex,
    objects: Objects,
}

impl ForEntry {
    /// What the entry has to write.
    #[must_use]
    pub const fn objects(&self) -> &Objects {
        &self.objects
    }

    /// The index.
    #[must_use]
    pub const fn index(&self) -> &ChunkIndex {
        &self.index
    }

    /// The storage has the objects, and the entry is the head now.
    #[must_use]
    pub fn is_head(self) -> ChunkIndex {
        let mut index = self.index;
        index.has_stored(self.objects);
        index
    }
}

impl ChunkIndex {
    /// Works out what the entry with this index has to write.
    ///
    /// # Errors
    ///
    /// [`NotSaved`].
    pub fn for_entry(self) -> Result<ForEntry, NotSaved> {
        let objects = self.objects()?;
        Ok(ForEntry {
            index: self,
            objects,
        })
    }

    /// What was worked out for this index, and not changed since, is stored now.
    pub(crate) fn has_stored(&mut self, objects: Objects) {
        self.stored = Stored::all(objects.kept);
    }
}

/// What an entry of a cleaning will write, worked out before a single object is made. It is never less than
/// [`Objects::room`] in the end.
#[derive(Clone, Debug, Default)]
pub(crate) struct Bill {
    /// The objects of the index in which a line changes.
    objects: BTreeSet<ShardName>,
    lists: Lists,
    /// The room of all of them.
    room: u64,
    /// The room of the objects in which packs will stand that are not made yet.
    of_new_packs: u64,
    /// How many lines come, change or go.
    lines: u64,
}

impl Bill {
    /// The most that one line adds, in the index and in the entry that names the pack.
    const LINE: u64 = 128;

    /// The line of this pack comes, changes or goes.
    pub(crate) fn pack(&mut self, index: &ChunkIndex, id: &PackId) {
        self.lines = self.lines.saturating_add(1);
        self.object(index, index.cut_packs.of_pack(id));
    }

    /// The line of a pack comes that is not made yet, so nobody knows in which object it will stand.
    pub(crate) fn new_pack(&mut self, index: &ChunkIndex) {
        let longest = index.stored.longest_of_packs();
        let list = alone(ShardName::IN_FOLDER.saturating_mul(NAME));
        self.lines = self.lines.saturating_add(1);
        self.of_new_packs = self
            .of_new_packs
            .saturating_add(changed(longest))
            .saturating_add(list.saturating_mul(2));
    }

    /// A place of this chunk comes or goes.
    pub(crate) fn chunk(&mut self, index: &ChunkIndex, id: &ChunkId) {
        self.lines = self.lines.saturating_add(1);
        self.object(index, index.cut_chunks.of_chunk(id));
    }

    /// Every object with packs is written anew.
    pub(crate) fn all_packs(&mut self, index: &ChunkIndex) {
        for name in index.cut_packs.packs() {
            self.object(index, name);
        }
    }

    fn object(&mut self, index: &ChunkIndex, name: ShardName) {
        if !self.objects.insert(name) {
            return;
        }
        let cut = match name {
            ShardName::Head => return,
            ShardName::Packs { .. } => index.cut_packs,
            ShardName::Chunks { .. } => index.cut_chunks,
        };
        let lists = self.lists.above(&name, cut);
        self.room = self
            .room
            .saturating_add(lists)
            .saturating_add(changed(index.stored.len_of(&name)));
    }

    /// Takes the other bill in: one entry does both.
    pub(crate) fn add(&mut self, index: &ChunkIndex, other: &Bill) {
        for name in &other.objects {
            self.object(index, *name);
        }
        self.lines = self.lines.saturating_add(other.lines);
        self.of_new_packs = self.of_new_packs.saturating_add(other.of_new_packs);
    }

    /// All that the entry writes, at most.
    pub(crate) fn written(&self) -> u64 {
        self.room
            .saturating_add(self.of_new_packs)
            .saturating_add(self.stays())
    }

    /// How much more is stored after the entry, at most, once the objects are gone that it replaces.
    pub(crate) fn stays(&self) -> u64 {
        ENTRY.saturating_add(self.lines.saturating_mul(Self::LINE))
    }
}

/// The room of an object of this length after a change, without the new lines. They can make one more step of padding
/// necessary.
fn changed(len: u64) -> u64 {
    alone(len).saturating_add(u64::from(REPO_PAD.get()))
}
