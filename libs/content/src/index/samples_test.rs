//! Packs, indexes and files for the tests of the index, of the deduplication and of the cleaning.
//!
//! [`pack`] makes only what the index knows of a pack. Real packs with real bytes are in [`Sealer`].

use std::collections::{BTreeMap, BTreeSet};

use azlin_keys::{Epoch, Secret, SeededEntropy, SpaceId};

use super::{ChunkIndex, EntryAt, NotRead, Objects, Safe, ShardName, Shards};
use crate::{
    chunk::{identity, seal_chunk, KChunk},
    codec::{CompressPolicy, StoredOnly},
    ids::{ChunkId, PackClass, PackEntry, PackId, PackName, PackSummary, SealedChunk},
    pack::{pack_id, AddOutcome, PackBuilder, PackGeometry, Padding, SealKey, SealedPack},
    prune::LiveChunks,
    units::{ChunkLen, PackLen, PackOffset},
};

pub(crate) fn space(number: u8) -> SpaceId {
    SpaceId::from_bytes([number; 16])
}

pub(crate) fn entry(number: u64) -> EntryAt {
    EntryAt::new(number).unwrap()
}

pub(crate) fn chunk(number: u16) -> ChunkId {
    let mut id = [0x11; 16];
    // The first bits decide into which object of a stored index a chunk comes.
    id[..2].copy_from_slice(&number.wrapping_mul(40_503).to_be_bytes());
    id[2..4].copy_from_slice(&number.to_be_bytes());
    ChunkId::from_bytes(id)
}

pub(crate) fn name(number: u16) -> PackName {
    let mut hash = [0x22; 32];
    hash[..2].copy_from_slice(&number.wrapping_mul(40_503).to_be_bytes());
    hash[2..4].copy_from_slice(&number.to_be_bytes());
    PackName::from_bytes(hash)
}

pub(crate) fn id(number: u16) -> PackId {
    pack_id(&name(number))
}

/// A pack of `len` bytes with these chunks, each with its length.
pub(crate) fn pack(number: u16, len: u32, chunks: &[(u16, u32)]) -> PackSummary {
    let mut offset = 24;
    let mut entries = Vec::new();
    for (chunk_number, length) in chunks {
        entries.push(PackEntry {
            id: chunk(*chunk_number),
            offset: PackOffset::new(offset),
            length: ChunkLen::new(*length).unwrap(),
        });
        offset += length;
    }
    PackSummary {
        id: id(number),
        name: name(number),
        len: PackLen::new(len),
        class: PackClass::Content,
        entries,
    }
}

/// An index of space 7 with these packs in use, written by entry `at`.
pub(crate) fn index(at: u64, packs: &[PackSummary]) -> ChunkIndex {
    let mut index = ChunkIndex::of_a_new_space(space(7));
    index
        .write_entry(entry(at), packs, &BTreeSet::new(), &BTreeSet::new())
        .unwrap();
    index.divide();
    index
}

/// What files with these chunks need after entry `at`.
pub(crate) fn live(at: u64, chunks: impl IntoIterator<Item = ChunkId>) -> LiveChunks {
    LiveChunks::made_of(space(7), entry(at), chunks)
}

/// A proof that a pack is stored.
pub(crate) struct Proof {
    pub(crate) space: SpaceId,
    pub(crate) pack: PackId,
}

impl Safe for Proof {
    fn space(&self) -> SpaceId {
        self.space
    }

    fn pack(&self) -> PackId {
        self.pack
    }
}

/// The objects of a stored index.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Stored(pub(crate) BTreeMap<ShardName, Vec<u8>>);

impl Shards for Stored {
    fn bytes(&self, name: ShardName) -> Result<Vec<u8>, NotRead> {
        self.0.get(&name).cloned().ok_or(NotRead::NotThere)
    }
}

impl Stored {
    /// Does what an entry says about the objects. The names stand for the bytes that they have in the newest entry.
    pub(crate) fn take(&mut self, objects: &Objects) {
        for (name, bytes) in &objects.write {
            self.0.insert(*name, bytes.clone());
        }
        for name in &objects.gone {
            assert!(self.0.remove(name).is_some(), "{name}");
        }
    }
}

/// Seals real chunks and real packs for one space.
pub(crate) struct Sealer {
    pub(crate) space: SpaceId,
    pub(crate) key: KChunk,
    pub(crate) ent: SeededEntropy,
    pub(crate) geometry: PackGeometry,
}

/// Packs of at most 16 KiB, in steps of 1 KiB.
pub(crate) const SMALL: PackGeometry = PackGeometry {
    target: PackLen::new(16 * 1024),
    hard_max: PackLen::new(20 * 1024),
    pad_step: PackLen::new(1024),
    max_chunks: 64,
};

pub(crate) fn seal_key(epoch: u32) -> SealKey {
    SealKey {
        epoch: Epoch::new(epoch).unwrap(),
        key: Secret::from_bytes([epoch as u8; 32]),
    }
}

impl Sealer {
    pub(crate) fn new(space: SpaceId) -> Sealer {
        let mut key = [0x5a; 32];
        key[..16].copy_from_slice(space.as_bytes());
        let key = KChunk::from_secret(Secret::from_bytes(key));
        let ent = SeededEntropy::from_u64(1);
        let geometry = SMALL;
        Sealer {
            space,
            key,
            ent,
            geometry,
        }
    }

    pub(crate) fn id(&self, content: &[u8]) -> ChunkId {
        identity(&self.key, content).1
    }

    pub(crate) fn seal(&self, content: &[u8]) -> (ChunkId, SealedChunk) {
        let (meta, sealed) = seal_chunk(
            &self.space,
            &self.key,
            content,
            &StoredOnly,
            CompressPolicy::plan(),
        )
        .unwrap();
        (meta.id, sealed)
    }

    /// One pack with these contents, sealed with the key of an epoch.
    pub(crate) fn pack(&mut self, epoch: u32, contents: &[Vec<u8>]) -> SealedPack {
        let chunks = contents.iter().map(|content| self.seal(content)).collect();
        self.pack_that_says(epoch, chunks)
    }

    /// One pack with a list of the member's choice: under an id there can be other bytes than the id says.
    pub(crate) fn pack_that_says(
        &mut self,
        epoch: u32,
        chunks: Vec<(ChunkId, SealedChunk)>,
    ) -> SealedPack {
        let key = seal_key(epoch);
        let class = PackClass::Content;
        let mut builder = PackBuilder::new(self.space, class, key, self.geometry, Padding::Buckets);
        for (id, sealed) in chunks {
            assert_eq!(builder.add(id, &sealed), Ok(AddOutcome::Fits));
        }
        builder.finish(true, &mut self.ent).unwrap()
    }
}
