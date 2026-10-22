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

use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use azlin_proto::raft::{ChunkRef, RaftRequest};
use bytes::Bytes;

use crate::s3d::NodeError;

/// The bytes one entry holds (the last block of a chunk may be shorter). 256 KiB: a range GET
/// of a few KiB costs at most one block's read on a miss, and a 4 MiB chunk is 16 entries.
pub const BLOCK: usize = 256 * 1024;
/// What an entry costs beyond its bytes.
pub const ENTRY_OVERHEAD: u64 = 0;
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

/// Everything behind the lock.
#[derive(Default)]
struct Inner {
    map: HashMap<BlockKey, Slot>,
    /// The small FIFO, oldest first: (key, admission id).
    small: VecDeque<(BlockKey, u64)>,
    /// The main FIFO, oldest first.
    main: VecDeque<(BlockKey, u64)>,
    /// Bytes in the small queue's live entries.
    small_bytes: u64,
    /// Bytes in the main queue's live entries.
    main_bytes: u64,
    /// Live entries of the small queue (its length less the stale ones).
    small_live: usize,
    /// Live entries of the main queue.
    main_live: usize,
    /// Keys evicted from the small queue, oldest first, with their sequence number in `ghost_at`.
    ghost: VecDeque<(BlockKey, u64)>,
    /// The ghost queue's live keys and their sequence numbers.
    ghost_at: HashMap<BlockKey, u64>,
    /// Chunks with blocks in the cache.
    chunks: HashMap<ChunkKey, ChunkInfo>,
    /// The chunks filed under each name.
    names: HashMap<Arc<Name>, HashSet<ChunkKey>>,
    /// The byte limit now: the budget, or less under memory pressure.
    limit: u64,
    /// Whether misses are admitted (off under memory pressure).
    admit: bool,
    /// The next admission id.
    next_id: u64,
}

/// Counters for the status, so the owner can size the cache from real traffic.
#[derive(Default)]
struct Counters {
    hits: AtomicU64,
    misses: AtomicU64,
    hit_bytes: AtomicU64,
    miss_bytes: AtomicU64,
    admitted_bytes: AtomicU64,
    evictions: AtomicU64,
    invalidations: AtomicU64,
    corrupt: AtomicU64,
}

/// The node's object cache. Every method takes the lock only for map and queue work; hashing and
/// copying happen outside it.
pub struct ObjectCache {
    /// The byte limit from the budget: the most the cache ever holds.
    budget: u64,
    inner: Mutex<Inner>,
    stats: Counters,
}

impl ObjectCache {
    /// A cache of at most `budget` bytes; 0 is off (every read goes to the disks).
    pub fn new(budget: u64) -> ObjectCache {
        ObjectCache {
            budget,
            inner: Mutex::new(Inner {
                limit: budget,
                admit: budget > 0,
                ..Inner::default()
            }),
            stats: Counters::default(),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The limit from the budget.
    pub fn budget(&self) -> u64 {
        self.budget
    }

    /// Bytes held now.
    pub fn bytes(&self) -> u64 {
        let g = self.lock();
        g.small_bytes + g.main_bytes
    }

    /// The limit now.
    pub fn limit(&self) -> u64 {
        self.lock().limit
    }

    /// Whether misses are admitted now.
    pub fn admitting(&self) -> bool {
        self.lock().admit
    }

    /// Sets the limit (never above the budget) and evicts down to it at once.
    pub fn set_limit(&self, limit: u64) {
        let mut g = self.lock();
        g.limit = limit.min(self.budget);
        let evicted = g.evict_to(g.limit);
        drop(g);
        self.stats.evictions.fetch_add(evicted, Ordering::Relaxed);
    }

    /// Turns the admission of misses on or off (never on for a cache without a budget).
    pub fn set_admit(&self, admit: bool) {
        self.lock().admit = admit && self.budget > 0;
    }

    /// The block's bytes, if cached and still matching their hash. A block whose bytes no longer
    /// match is removed and counted as corrupt: the caller reads it from the disks.
    pub fn get(&self, key: &BlockKey) -> Option<Bytes> {
        let (data, hash, id) = {
            let mut g = self.lock();
            let slot = g.map.get_mut(key)?;
            slot.freq = (slot.freq + 1).min(FREQ_MAX);
            (slot.data.clone(), slot.hash, slot.id)
        };
        if blake3::hash(&data).as_bytes() != &hash {
            self.stats.corrupt.fetch_add(1, Ordering::Relaxed);
            log::error!(target: "azlin::cache", "a cached block of chunk {} no longer matches its hash: dropped", azlin_proto::hex(&key.chunk.id));
            let mut g = self.lock();
            if g.map.get(key).is_some_and(|s| s.id == id) {
                g.remove(key);
            }
            return None;
        }
        Some(data)
    }

    /// Admits a block read from the disks, when admission is on and it fits. `data` is copied
    /// into an allocation of its own.
    pub fn insert(&self, key: BlockKey, data: &[u8], reader: &Reader) {
        let Reader::Client { bucket, key: name } = reader else {
            return;
        };
        let len = data.len() as u64;
        {
            let g = self.lock();
            if !g.admit || len == 0 || len > g.limit || g.map.contains_key(&key) {
                return;
            }
        }
        let data = Bytes::copy_from_slice(data);
        let hash = *blake3::hash(&data).as_bytes();
        let mut g = self.lock();
        if !g.admit || len > g.limit || g.map.contains_key(&key) {
            return;
        }
        let room = g.limit - len;
        let evicted = g.evict_to(room);
        let main = g.ghost_at.remove(&key).is_some();
        let id = g.next_id;
        g.next_id += 1;
        g.map.insert(
            key,
            Slot {
                data,
                hash,
                freq: 0,
                main,
                id,
            },
        );
        if main {
            g.main.push_back((key, id));
            g.main_bytes += len;
            g.main_live += 1;
        } else {
            g.small.push_back((key, id));
            g.small_bytes += len;
            g.small_live += 1;
        }
        g.file(key, bucket, name);
        drop(g);
        self.stats.evictions.fetch_add(evicted, Ordering::Relaxed);
        self.stats.admitted_bytes.fetch_add(len, Ordering::Relaxed);
    }

    /// Drops every block filed under `bucket/key`.
    pub fn invalidate_name(&self, bucket: &str, key: &str) {
        let name = Name {
            bucket: bucket.to_string(),
            key: key.to_string(),
        };
        let mut g = self.lock();
        let Some(chunks) = g.names.remove(&name) else {
            return;
        };
        let n = chunks.iter().map(|c| g.remove_chunk(c)).sum::<u64>();
        drop(g);
        self.stats.invalidations.fetch_add(n, Ordering::Relaxed);
    }

    /// Drops every block filed under a name in `bucket` that starts with `prefix` (a bucket's
    /// purge, a restore). These are rare; they walk the names.
    pub fn invalidate_prefix(&self, bucket: &str, prefix: &str) {
        let mut g = self.lock();
        let names: Vec<Arc<Name>> = g
            .names
            .keys()
            .filter(|n| n.bucket == bucket && n.key.starts_with(prefix))
            .cloned()
            .collect();
        let mut n = 0;
        for name in names {
            if let Some(chunks) = g.names.remove(&name) {
                n += chunks.iter().map(|c| g.remove_chunk(c)).sum::<u64>();
            }
        }
        drop(g);
        self.stats.invalidations.fetch_add(n, Ordering::Relaxed);
    }

    /// Drops every block of one chunk.
    pub fn invalidate_chunk(&self, chunk: &ChunkKey) {
        let mut g = self.lock();
        let n = g.remove_chunk(chunk);
        drop(g);
        self.stats.invalidations.fetch_add(n, Ordering::Relaxed);
    }

    /// Drops everything (an installed snapshot replaced the metadata the names came from).
    pub fn clear(&self) {
        let mut g = self.lock();
        let n = g.map.len() as u64;
        let (limit, admit, next_id) = (g.limit, g.admit, g.next_id);
        *g = Inner {
            limit,
            admit,
            next_id,
            ..Inner::default()
        };
        drop(g);
        self.stats.invalidations.fetch_add(n, Ordering::Relaxed);
    }

    /// What an applied Raft entry means for the cache: a name that now points elsewhere (or
    /// nowhere) gives back its blocks, and so does a block chunk whose pieces moved. A retention
    /// tick purges only deleted versions, which no GET reads; their blocks were given back when
    /// they were deleted or overwritten. A placed chunk's heal never changes its bytes (they are
    /// checked against the BLAKE3 in its key) and stays.
    pub fn on_applied(&self, req: &RaftRequest) {
        if self.budget == 0 {
            return;
        }
        match req {
            RaftRequest::Put { bucket, key, .. }
            | RaftRequest::Commit { bucket, key, .. }
            | RaftRequest::Delete { bucket, key, .. }
            | RaftRequest::MultipartComplete { bucket, key, .. } => {
                self.invalidate_name(bucket, key)
            }
            RaftRequest::BucketPurge { bucket, .. } => self.invalidate_prefix(bucket, ""),
            RaftRequest::Restore { bucket, prefix, .. } => self.invalidate_prefix(bucket, prefix),
            RaftRequest::PieceRelocated { chunk_id, .. } => {
                self.invalidate_chunk(&ChunkKey::unplaced(*chunk_id))
            }
            RaftRequest::ColdMoved { moves, .. } => {
                for (id, _) in moves {
                    self.invalidate_chunk(&ChunkKey::unplaced(*id));
                }
            }
            _ => {}
        }
    }

    /// Bytes `from .. from + len` of `chunk`, from the cache where it has them. A miss reads the
    /// blocks it needs through `fetch(offset, len)` (one read, block-aligned, or the whole chunk
    /// when `whole_only`, for chunks that can only be read whole) and admits them for a client
    /// read. A read that may not admit and misses reads exactly its range. The result is the
    /// range in order, in one or more pieces.
    pub async fn read_through<F, Fut>(
        &self,
        chunk: &ChunkRef,
        from: usize,
        len: usize,
        reader: &Reader,
        whole_only: bool,
        fetch: F,
    ) -> Result<Vec<Bytes>, NodeError>
    where
        F: FnOnce(usize, usize) -> Fut,
        Fut: Future<Output = Result<Bytes, NodeError>>,
    {
        let clen = chunk.len as usize;
        let end = from
            .checked_add(len)
            .filter(|e| *e <= clen)
            .ok_or(NodeError::Integrity)?;
        if len == 0 {
            return Ok(Vec::new());
        }
        if self.budget == 0 {
            return Ok(vec![fetch(from, len).await?]);
        }
        let ck = ChunkKey::of(chunk);
        let key = |index: usize| BlockKey {
            chunk: ck,
            index: index as u32,
        };
        let (first, last) = (from / BLOCK, (end - 1) / BLOCK);
        let mut got: Vec<Option<Bytes>> = (first..=last).map(|b| self.get(&key(b))).collect();
        let was_hit: Vec<bool> = got.iter().map(Option::is_some).collect();
        let hits = was_hit.iter().filter(|h| **h).count() as u64;
        let missing: Vec<usize> = (first..=last)
            .zip(got.iter())
            .filter(|(_, g)| g.is_none())
            .map(|(b, _)| b)
            .collect();
        self.stats.hits.fetch_add(hits, Ordering::Relaxed);
        self.stats
            .misses
            .fetch_add(missing.len() as u64, Ordering::Relaxed);
        if let (Some(&m0), Some(&m1)) = (missing.first(), missing.last()) {
            let admit = matches!(reader, Reader::Client { .. }) && self.admitting();
            if !admit {
                let b = fetch(from, len).await?;
                self.stats
                    .miss_bytes
                    .fetch_add(b.len() as u64, Ordering::Relaxed);
                return Ok(vec![b]);
            }
            let (fs, fe) = if whole_only {
                (0, clen)
            } else {
                (m0 * BLOCK, ((m1 + 1) * BLOCK).min(clen))
            };
            let data = fetch(fs, fe - fs).await?;
            if data.len() != fe - fs {
                return Err(NodeError::Integrity);
            }
            self.stats
                .miss_bytes
                .fetch_add(data.len() as u64, Ordering::Relaxed);
            for b in fs / BLOCK..=(fe - 1) / BLOCK {
                let lo = b * BLOCK - fs;
                let hi = (lo + BLOCK).min(data.len());
                let block = data.slice(lo..hi);
                self.insert(key(b), &block, reader);
                if let Some(slot) = b.checked_sub(first).and_then(|i| got.get_mut(i)) {
                    if slot.is_none() {
                        *slot = Some(block);
                    }
                }
            }
        }
        let mut out = Vec::with_capacity(got.len());
        let mut hit_bytes = 0u64;
        for ((b, block), hit) in (first..=last).zip(got).zip(was_hit) {
            let block = block.ok_or(NodeError::Integrity)?;
            let lo = if b == first { from - b * BLOCK } else { 0 };
            let hi = if b == last { end - b * BLOCK } else { block.len() };
            if lo > hi || hi > block.len() {
                return Err(NodeError::Integrity);
            }
            if hit {
                hit_bytes += (hi - lo) as u64;
            }
            out.push(block.slice(lo..hi));
        }
        self.stats
            .hit_bytes
            .fetch_add(hit_bytes, Ordering::Relaxed);
        Ok(out)
    }

    /// The cache's numbers for `/admin/status`.
    pub fn json(&self) -> serde_json::Value {
        let (bytes, entries, limit, admit, chunks) = {
            let g = self.lock();
            (
                g.small_bytes + g.main_bytes,
                g.map.len(),
                g.limit,
                g.admit,
                g.chunks.len(),
            )
        };
        let s = &self.stats;
        let hits = s.hits.load(Ordering::Relaxed);
        let misses = s.misses.load(Ordering::Relaxed);
        let hit_bytes = s.hit_bytes.load(Ordering::Relaxed);
        let miss_bytes = s.miss_bytes.load(Ordering::Relaxed);
        serde_json::json!({
            "budget": self.budget,
            "limit": limit,
            "admitting": admit,
            "bytes": bytes,
            "blocks": entries,
            "chunks": chunks,
            "block_bytes": BLOCK,
            "hits": hits,
            "misses": misses,
            "hit_ratio": ratio(hits, misses),
            "hit_bytes": hit_bytes,
            "miss_bytes": miss_bytes,
            "byte_hit_ratio": ratio(hit_bytes, miss_bytes),
            "admitted_bytes": s.admitted_bytes.load(Ordering::Relaxed),
            "evictions": s.evictions.load(Ordering::Relaxed),
            "invalidations": s.invalidations.load(Ordering::Relaxed),
            "corrupt": s.corrupt.load(Ordering::Relaxed),
        })
    }

    /// Replaces a cached block's bytes but keeps its hash: what a bit flip in RAM looks like.
    #[cfg(test)]
    pub fn corrupt_for_test(&self, key: &BlockKey) {
        let mut g = self.lock();
        if let Some(s) = g.map.get_mut(key) {
            let mut v = s.data.to_vec();
            if let Some(b) = v.first_mut() {
                *b ^= 0x01;
            }
            s.data = Bytes::from(v);
        }
    }

    /// Whether a block is cached (for the tests: no hit counted).
    #[cfg(test)]
    pub fn contains(&self, key: &BlockKey) -> bool {
        self.lock().map.contains_key(key)
    }
}

fn ratio(a: u64, b: u64) -> f64 {
    let all = a.saturating_add(b);
    if all == 0 {
        0.0
    } else {
        a as f64 / all as f64
    }
}

impl Inner {
    fn bytes(&self) -> u64 {
        self.small_bytes + self.main_bytes
    }

    /// Evicts until at most `target` bytes are held; returns how many blocks went.
    fn evict_to(&mut self, target: u64) -> u64 {
        let mut evicted = 0;
        while self.bytes() > target {
            let small_full = self.small_bytes > 0
                && (self.small_bytes >= self.limit / SMALL_SHARE || self.main_bytes == 0);
            let went = if small_full {
                self.evict_small()
            } else {
                self.evict_main()
            };
            match went {
                Some(true) => evicted += 1,
                Some(false) => {}
                None => break,
            }
        }
        evicted
    }

    /// The oldest block of the small queue: to the main queue if it was hit, else out (its key to
    /// the ghost queue). Some(true) when a block left the cache, None when the queue is empty.
    fn evict_small(&mut self) -> Option<bool> {
        let (key, id) = self.small.pop_front()?;
        let Some(slot) = self.map.get_mut(&key).filter(|s| s.id == id && !s.main) else {
            return Some(false);
        };
        let len = slot.data.len() as u64;
        if slot.freq > 0 {
            slot.freq = 0;
            slot.main = true;
            self.small_bytes -= len;
            self.main_bytes += len;
            self.small_live -= 1;
            self.main_live += 1;
            self.main.push_back((key, id));
            return Some(false);
        }
        self.remove(&key);
        self.remember(key);
        Some(true)
    }

    /// The oldest block of the main queue: once more round the queue if it was hit (one chance
    /// less), else out.
    fn evict_main(&mut self) -> Option<bool> {
        let (key, id) = self.main.pop_front()?;
        let Some(slot) = self.map.get_mut(&key).filter(|s| s.id == id && s.main) else {
            return Some(false);
        };
        if slot.freq > 0 {
            slot.freq -= 1;
            self.main.push_back((key, id));
            return Some(false);
        }
        self.remove(&key);
        Some(true)
    }

    /// A key evicted from the small queue, kept as long as the main queue has blocks.
    fn remember(&mut self, key: BlockKey) {
        let seq = self.next_id;
        self.next_id += 1;
        self.ghost_at.insert(key, seq);
        self.ghost.push_back((key, seq));
        let cap = (self.limit / BLOCK as u64).max(64) as usize;
        while self.ghost_at.len() > cap {
            let Some((k, s)) = self.ghost.pop_front() else {
                break;
            };
            if self.ghost_at.get(&k) == Some(&s) {
                self.ghost_at.remove(&k);
            }
        }
        if self.ghost.len() > 2 * self.ghost_at.len() + STALE_SLACK {
            let live = &self.ghost_at;
            self.ghost.retain(|(k, s)| live.get(k) == Some(s));
        }
    }

    /// Removes one block and its bookkeeping. Its queue entry goes stale and is skipped (or
    /// compacted away).
    fn remove(&mut self, key: &BlockKey) -> bool {
        let Some(slot) = self.map.remove(key) else {
            return false;
        };
        let len = slot.data.len() as u64;
        if slot.main {
            self.main_bytes -= len;
            self.main_live -= 1;
        } else {
            self.small_bytes -= len;
            self.small_live -= 1;
        }
        let gone = match self.chunks.get_mut(&key.chunk) {
            Some(c) => {
                c.blocks = c.blocks.saturating_sub(1);
                c.blocks == 0
            }
            None => false,
        };
        if gone {
            if let Some(c) = self.chunks.remove(&key.chunk) {
                if let Some(name) = c.name {
                    if let Some(set) = self.names.get_mut(&name) {
                        set.remove(&key.chunk);
                        if set.is_empty() {
                            self.names.remove(&name);
                        }
                    }
                }
            }
        }
        self.compact();
        true
    }

    /// Drops the stale entries of a queue that has far more of them than live ones.
    fn compact(&mut self) {
        let map = &self.map;
        if self.main.len() > 2 * self.main_live + STALE_SLACK {
            self.main
                .retain(|(k, id)| map.get(k).is_some_and(|s| s.id == *id && s.main));
        }
        if self.small.len() > 2 * self.small_live + STALE_SLACK {
            self.small
                .retain(|(k, id)| map.get(k).is_some_and(|s| s.id == *id && !s.main));
        }
    }

    /// Removes every block of a chunk; returns how many there were.
    fn remove_chunk(&mut self, chunk: &ChunkKey) -> u64 {
        let Some(end) = self.chunks.get(chunk).map(|c| c.end) else {
            return 0;
        };
        let mut n = 0;
        for index in 0..end {
            if self.remove(&BlockKey {
                chunk: *chunk,
                index,
            }) {
                n += 1;
            }
        }
        n
    }

    /// Files a new block under its chunk and its chunk under the reader's name.
    fn file(&mut self, key: BlockKey, bucket: &str, name: &str) {
        if let Some(c) = self.chunks.get_mut(&key.chunk) {
            c.blocks += 1;
            c.end = c.end.max(key.index + 1);
            return;
        }
        let name = Arc::new(Name {
            bucket: bucket.to_string(),
            key: name.to_string(),
        });
        let name = match self.names.get_key_value(&*name) {
            Some((existing, _)) => existing.clone(),
            None => name,
        };
        self.names.entry(name.clone()).or_default().insert(key.chunk);
        self.chunks.insert(
            key.chunk,
            ChunkInfo {
                name: Some(name),
                blocks: 1,
                end: key.index + 1,
            },
        );
    }
}

#[cfg(test)]
#[path = "cache_tests.rs"]
mod tests;
