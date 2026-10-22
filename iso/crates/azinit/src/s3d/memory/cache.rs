//! The object cache: chunk bytes as GETs read them, in blocks of [`BLOCK`], held in RAM.
//!
//! A block's key is its chunk's identity and its place in the chunk. A chunk id is drawn once per
//! write and never names other bytes; a placed chunk's key carries its BLAKE3 as well. An
//! overwrite or a delete therefore can never be served stale bytes: the new version's meta names
//! other chunks, and the read misses. The invalidation the state machine calls after each apply
//! ([`ObjectCache::on_applied`]) only gives the memory back early.
//!
//! Each entry keeps the BLAKE3 of its bytes, checked on every hit: a block that changed in RAM is
//! dropped and read again from the disks, never served.
//!
//! Admission and eviction follow S3-FIFO: a new block enters a small FIFO (a tenth of the cache)
//! and moves to the main FIFO only when it was hit while there. A long sequential read (a backup,
//! the off-site copy) passes through the small queue without touching the hot blocks in the main
//! one. Blocks evicted from the small queue are remembered by key in a ghost queue; one read
//! again soon goes straight to the main queue. The main queue gives each block a second chance
//! per hit (at most three).
//!
//! The cache never buffers a write: PUTs are synced to the disks before they are acknowledged,
//! exactly as without it.

use std::future::Future;
use std::sync::Arc;

use azlin_proto::raft::{ChunkRef, RaftRequest};
use bytes::Bytes;

use crate::s3d::NodeError;

/// The bytes one entry holds (the last block of a chunk may be shorter). 256 KiB: a range GET
/// of a few KiB costs at most one block's read on a miss, and a 4 MiB chunk is 16 entries.
pub const BLOCK: usize = 256 * 1024;
/// The small FIFO's share of the limit: one tenth, as S3-FIFO proposes.
const SMALL_SHARE: u64 = 10;
/// The most a block's hit count rises: the main queue's chances to stay.
const FREQ_MAX: u8 = 3;
/// A queue is compacted when it holds this many more stale entries (invalidated blocks) than
/// live ones, so invalidations without evictions cannot grow it without bound.
const STALE_SLACK: usize = 1024;

/// A chunk's identity in the cache.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ChunkKey {
    /// The chunk id from the object's meta.
    pub id: [u8; 16],
    /// The chunk's BLAKE3 for a placed chunk; zero for block and remote chunks, whose ids alone
    /// are unique per write.
    pub content: [u8; 32],
}

impl ChunkKey {
    pub fn of(chunk: &ChunkRef) -> ChunkKey {
        ChunkKey {
            id: chunk.id,
            content: chunk.blake3,
        }
    }

    /// A block or remote chunk's key: the only chunks whose pieces move through the Raft log.
    fn unplaced(id: [u8; 16]) -> ChunkKey {
        ChunkKey {
            id,
            content: [0; 32],
        }
    }
}

/// One block of a chunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BlockKey {
    pub chunk: ChunkKey,
    /// The block's index in the chunk: bytes `index * BLOCK ..`.
    pub index: u32,
}

/// Who reads, which decides what a miss may bring in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reader {
    /// A client's GET of `bucket/key`: misses are admitted and filed under the name, so an
    /// overwrite or a delete of the name gives their memory back.
    Client { bucket: String, key: String },
    /// Background work that reads every object once (the off-site copy): it takes hits but
    /// admits nothing, so it cannot push out what clients read.
    Background,
}

/// An object name, for the invalidation by name.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Name {
    bucket: String,
    key: String,
}

/// One cached block.
struct Slot {
    /// The block's bytes, in an allocation of their own (never a slice of a larger buffer, which
    /// would keep the whole buffer alive behind a small entry).
    data: Bytes,
    /// BLAKE3 of `data` when it was admitted, checked on every hit.
    hash: [u8; 32],
    /// Hits since it entered its queue (S3-FIFO's frequency), at most [`FREQ_MAX`].
    freq: u8,
    /// In the main queue; else the small one.
    main: bool,
    /// Unique per admission: a queue entry whose id differs is stale (the block was removed and
    /// maybe admitted again).
    id: u64,
}

/// What the cache knows of a chunk it holds blocks of.
struct ChunkInfo {
    /// The name the blocks were read under (the first reader's).
    name: Option<Arc<Name>>,
    /// Blocks of the chunk in the cache.
    blocks: u32,
    /// One past the highest block index admitted: the range the removal of the chunk walks.
    end: u32,
}

/// The node's object cache (not yet: every read goes to the disks).
pub struct ObjectCache {
    /// The byte limit from the budget.
    budget: u64,
}

#[allow(dead_code)]
impl ObjectCache {
    pub fn new(budget: u64) -> ObjectCache {
        ObjectCache { budget }
    }
    pub fn budget(&self) -> u64 {
        self.budget
    }
    pub fn bytes(&self) -> u64 {
        0
    }
    pub fn limit(&self) -> u64 {
        self.budget
    }
    pub fn admitting(&self) -> bool {
        false
    }
    pub fn set_limit(&self, _limit: u64) {}
    pub fn set_admit(&self, _admit: bool) {}
    pub fn get(&self, _key: &BlockKey) -> Option<Bytes> {
        None
    }
    pub fn insert(&self, _key: BlockKey, _data: &[u8], _reader: &Reader) {}
    pub fn invalidate_name(&self, _bucket: &str, _key: &str) {}
    pub fn invalidate_prefix(&self, _bucket: &str, _prefix: &str) {}
    pub fn invalidate_chunk(&self, _chunk: &ChunkKey) {}
    pub fn clear(&self) {}
    pub fn on_applied(&self, _req: &RaftRequest) {}
    pub async fn read_through<F, Fut>(
        &self,
        _chunk: &ChunkRef,
        from: usize,
        len: usize,
        _reader: &Reader,
        _whole_only: bool,
        fetch: F,
    ) -> Result<Vec<Bytes>, NodeError>
    where
        F: FnOnce(usize, usize) -> Fut,
        Fut: Future<Output = Result<Bytes, NodeError>>,
    {
        Ok(vec![fetch(from, len).await?])
    }
    pub fn json(&self) -> serde_json::Value {
        serde_json::json!({})
    }
    #[cfg(test)]
    pub fn corrupt_for_test(&self, _key: &BlockKey) {}
    #[cfg(test)]
    pub fn contains(&self, _key: &BlockKey) -> bool {
        false
    }
}

#[cfg(test)]
#[path = "cache_tests.rs"]
mod tests;
