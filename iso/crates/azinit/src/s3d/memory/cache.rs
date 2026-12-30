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
//! What stays is decided by two rules.
//!
//! - Fairness between drives. The server sees only ciphertext under random keys, so the one thing
//!   it knows of a read's owner is its bucket (a drive). Each bucket's blocks form a share; a
//!   bucket may borrow what others leave unused, and room is always taken from the bucket that
//!   holds the most. A drive streaming a lot therefore evicts its own blocks, never another
//!   drive's that stay within their share.
//! - Disk time saved per byte held. An HDD read costs a seek (about 8 ms) whatever its size, so a
//!   cached 64 KiB block of a pack object saves about as much as a cached 4 MiB chunk. Each block
//!   carries the cost of the read that brought it in, in seeks per MiB: a range read of one pack
//!   block costs one seek for 64 KiB, a small object four seeks (its four data shards) for a few
//!   KiB, a large sequential read four seeks for 4 MiB. Eviction is GreedyDual-Size-Frequency:
//!   the block with the lowest `clock + hits x cost per MiB` goes, and the clock rises to it, so
//!   blocks nobody reads age out. A new block displaces a block of a bucket over its share only
//!   when it is worth at least as much (its hits, remembered past its eviction, times its cost),
//!   so a large read once through admits nothing over hot pack blocks and small objects, and is
//!   kept only once it is read again and again. Hit counts halve now and then, so old fame fades.
//!
//! The cache never buffers a write: PUTs are synced to the disks before they are acknowledged,
//! exactly as without it. Its numbers are counters per bucket; object keys are never logged or
//! shown.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use azlin_proto::placement::DATA_SHARDS;
use azlin_proto::raft::{ChunkRef, RaftRequest};
use bytes::Bytes;

use crate::s3d::NodeError;

/// The bytes one entry holds (the last block of a chunk may be shorter): 64 KiB, the block an
/// encrypted drive reads from a pack object, and the block the shards' own checks cover.
pub const BLOCK: usize = 64 * 1024;
/// What an entry costs beyond its bytes (its map slot, its place in the eviction order, its
/// share of the bookkeeping), counted against the limit so the limit is the memory held.
pub const ENTRY_OVERHEAD: u64 = 256;
/// The most hits a block's count rises to.
const FREQ_MAX: u32 = 15;
/// The bytes an HDD streams in the time of one seek (8 ms at 200 MB/s): a read's cost is its
/// seeks plus its bytes in these units.
const SEEK_BYTES: f64 = 1_600_000.0;
/// A remote chunk's read in seeks: one request to the remote store, about 50 ms.
const REMOTE_SEEKS: f64 = 6.0;
/// The fewest events (hits and admissions) between two halvings of the hit counts; more on a
/// big cache (eight per entry).
const AGE_EVERY_MIN: u64 = 4096;
/// Stale entries a ghost queue may hold beyond its live ones before it is compacted.
const STALE_SLACK: usize = 1024;
/// The buckets `/admin/status` lists (the busiest first).
const DRIVES_SHOWN: usize = 50;
const MIB: f64 = 1_048_576.0;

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
    /// A client's GET of `bucket/key`: misses are admitted into the bucket's share and filed
    /// under the name, so an overwrite or a delete of the name gives their memory back.
    Client { bucket: String, key: String },
    /// Background work that reads every object once (the off-site copy): it takes hits but
    /// admits nothing, so it cannot push out what clients read.
    Background,
    /// A read that proves the disks (the storage canary's bucket): it takes no hit and admits
    /// nothing. The canary reads its objects again 15 minutes later and in a sample of the older
    /// ones; from the cache those reads proved the cache, and a shard that rotted or vanished
    /// under an old object stayed invisible to it (REVIEW28 B1-4).
    Verify,
}

/// An object name, for the invalidation by name. Never logged or shown.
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
    /// The share (bucket) it is counted in.
    part: u32,
    /// Hits, the admission's included, at most [`FREQ_MAX`]; halved at each aging.
    freq: u32,
    /// What reading it again would cost the disks, in seeks per MiB of the read that brought it.
    per_mib: f64,
    /// The clock when it was admitted or last hit.
    base: f64,
    /// Its eviction priority `base + freq * per_mib`, as ordered bits (see [`order_bits`]).
    pri: u64,
    /// Unique per admission: ties in `pri` go to the older entry.
    id: u64,
}

impl Slot {
    fn value(&self) -> f64 {
        f64::from(self.freq) * self.per_mib
    }

    fn reprice(&mut self) {
        self.pri = order_bits(self.base + self.value());
    }
}

/// A non-negative f64 as bits that order as the numbers do.
fn order_bits(x: f64) -> u64 {
    x.max(0.0).to_bits()
}

/// One bucket's share.
struct Part {
    /// The bucket, for the counters.
    bucket: Arc<str>,
    /// Bytes its blocks are charged (with [`ENTRY_OVERHEAD`]).
    bytes: u64,
    /// Its blocks by eviction priority, lowest first.
    order: BTreeMap<(u64, u64), BlockKey>,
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

/// One bucket's counters.
#[derive(Debug, Clone, Copy, Default, serde::Serialize)]
struct DriveStats {
    hits: u64,
    misses: u64,
    hit_bytes: u64,
    miss_bytes: u64,
    admitted: u64,
    rejected: u64,
    evicted: u64,
}

/// Everything behind the lock.
#[derive(Default)]
struct Inner {
    map: HashMap<BlockKey, Slot>,
    /// The shares, by number.
    parts: HashMap<u32, Part>,
    /// Each bucket's share number.
    part_of: HashMap<Arc<str>, u32>,
    /// (bytes, share): the largest share is the last; room is taken from it.
    by_size: BTreeSet<(u64, u32)>,
    /// The next share number.
    next_part: u32,
    /// Bytes charged in all shares.
    bytes: u64,
    /// GreedyDual's clock: the priority of the last evicted block.
    clock: f64,
    /// Hit counts of blocks evicted or turned away, by key, with their sequence number: a block
    /// read again soon enters with its count.
    ghost: HashMap<BlockKey, (u32, u64)>,
    /// The ghost's keys, oldest first.
    ghost_order: VecDeque<(BlockKey, u64)>,
    /// Chunks with blocks in the cache.
    chunks: HashMap<ChunkKey, ChunkInfo>,
    /// The chunks filed under each name.
    names: HashMap<Arc<Name>, HashSet<ChunkKey>>,
    /// Counters per bucket; kept when its blocks are gone.
    drives: HashMap<Arc<str>, DriveStats>,
    /// The byte limit now: the budget, or less under memory pressure.
    limit: u64,
    /// Whether misses are admitted (off under memory pressure).
    admit: bool,
    /// The next admission id or ghost sequence number.
    next_id: u64,
    /// Hits and admissions since the last aging.
    events: u64,
}

/// Counters for the status, so the owner can size the cache from real traffic.
#[derive(Default)]
struct Counters {
    hits: AtomicU64,
    misses: AtomicU64,
    hit_bytes: AtomicU64,
    miss_bytes: AtomicU64,
    admitted_bytes: AtomicU64,
    rejected: AtomicU64,
    evictions: AtomicU64,
    invalidations: AtomicU64,
    corrupt: AtomicU64,
}

/// How an admission went.
enum Admitted {
    /// In, after evicting this many blocks.
    Yes(u64),
    /// Turned away: worth less than what it would have displaced.
    Rejected,
    /// Not tried: admission off, already there, or larger than the limit.
    Skipped,
}

/// The node's object cache. Every method takes the lock only for map and order work; hashing and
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

    /// Bytes held now, the entries' overhead included.
    pub fn bytes(&self) -> azlin_proto::units::ByteSize {
        azlin_proto::units::ByteSize::new(self.lock().bytes)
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
        let mut evicted = 0;
        while g.bytes > g.limit && g.evict_one().is_some() {
            evicted += 1;
        }
        drop(g);
        self.stats.evictions.fetch_add(evicted, Ordering::Relaxed);
    }

    /// Turns the admission of misses on or off (never on for a cache without a budget).
    pub fn set_admit(&self, admit: bool) {
        self.lock().admit = admit && self.budget > 0;
    }

    /// The block's bytes, if cached and still matching their hash; a hit raises its count. A
    /// block whose bytes no longer match is removed and counted as corrupt: the caller reads it
    /// from the disks.
    pub fn get(&self, key: &BlockKey) -> Option<Bytes> {
        let (data, hash, id) = {
            let mut g = self.lock();
            let found = g.touch(key)?;
            g.tick();
            found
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

    /// Offers a block a client read from the disks, worth `per_mib` seeks per MiB. It is copied
    /// into an allocation of its own and admitted when it fits, or when it is worth at least as
    /// much as what it displaces.
    fn offer(&self, key: BlockKey, data: &[u8], per_mib: f64, bucket: &str, name: &str) {
        {
            let g = self.lock();
            if !g.admit || data.is_empty() || g.map.contains_key(&key) {
                return;
            }
        }
        let data = Bytes::copy_from_slice(data);
        let hash = *blake3::hash(&data).as_bytes();
        let len = data.len() as u64;
        let mut g = self.lock();
        let outcome = g.admit_block(key, data, hash, per_mib, bucket, name);
        g.tick();
        drop(g);
        match outcome {
            Admitted::Yes(evicted) => {
                self.stats.evictions.fetch_add(evicted, Ordering::Relaxed);
                self.stats.admitted_bytes.fetch_add(len, Ordering::Relaxed);
            }
            Admitted::Rejected => {
                self.stats.rejected.fetch_add(1, Ordering::Relaxed);
            }
            Admitted::Skipped => {}
        }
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

    /// Drops every block (an installed snapshot replaced the metadata the names came from); the
    /// counters stay.
    pub fn clear(&self) {
        let mut g = self.lock();
        let n = g.map.len() as u64;
        let fresh = Inner {
            limit: g.limit,
            admit: g.admit,
            next_id: g.next_id,
            clock: g.clock,
            drives: std::mem::take(&mut g.drives),
            ..Inner::default()
        };
        *g = fresh;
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
            // a share's write invalidates as the write inside it
            RaftRequest::Charged { inner, .. }
            | RaftRequest::PutIfMoved { inner }
            | RaftRequest::PutIfAbsent { inner }
            | RaftRequest::Asked { inner, .. }
            | RaftRequest::Proposed { inner, .. } => self.on_applied(inner),
            RaftRequest::Registry { objects, .. } => {
                if let Some(objects) = objects {
                    self.on_applied(objects);
                }
            }
            RaftRequest::Batch { requests } => {
                requests.iter().for_each(|req| self.on_applied(req));
            }
            RaftRequest::Put { bucket, key, .. }
            | RaftRequest::Commit { bucket, key, .. }
            | RaftRequest::Delete { bucket, key, .. }
            | RaftRequest::DeleteMoved { bucket, key, .. }
            | RaftRequest::MultipartComplete { bucket, key, .. } => {
                self.invalidate_name(bucket, key)
            }
            RaftRequest::BucketPurge { bucket, .. }
            | RaftRequest::PurgeBucketPage { bucket, .. } => self.invalidate_prefix(bucket, ""),
            RaftRequest::Restore { bucket, prefix, .. }
            | RaftRequest::RestorePage { bucket, prefix, .. } => {
                self.invalidate_prefix(bucket, prefix)
            }
            RaftRequest::PieceRelocated { chunk_id, .. }
            | RaftRequest::PieceMissing { chunk_id, .. } => {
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
    /// when `whole_only`, for chunks that can only be read whole) and offers them for a client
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
        if matches!(reader, Reader::Verify) {
            // straight from the disks, whatever the cache holds; nothing is offered to it
            let b = fetch(from, len).await?;
            self.stats.misses.fetch_add(1, Ordering::Relaxed);
            self.stats
                .miss_bytes
                .fetch_add(b.len() as u64, Ordering::Relaxed);
            return Ok(vec![b]);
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
        let mut fetched = 0u64;
        if let (Some(&m0), Some(&m1)) = (missing.first(), missing.last()) {
            let client = match reader {
                Reader::Client { bucket, key: name } if self.admitting() => Some((bucket, name)),
                _ => None,
            };
            let Some((bucket, name)) = client else {
                let b = fetch(from, len).await?;
                self.count(reader, hits, missing.len() as u64, 0, b.len() as u64);
                return Ok(vec![b]);
            };
            let (fs, fe) = if whole_only {
                (0, clen)
            } else {
                (m0 * BLOCK, ((m1 + 1) * BLOCK).min(clen))
            };
            let data = fetch(fs, fe - fs).await?;
            if data.len() != fe - fs {
                return Err(NodeError::Integrity);
            }
            fetched = data.len() as u64;
            let per_mib = read_cost(chunk, fs, fe - fs) * MIB / (fe - fs) as f64;
            for b in fs / BLOCK..=(fe - 1) / BLOCK {
                let lo = b * BLOCK - fs;
                let hi = (lo + BLOCK).min(data.len());
                let block = data.slice(lo..hi);
                self.offer(key(b), &block, per_mib, bucket, name);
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
            let hi = if b == last {
                end - b * BLOCK
            } else {
                block.len()
            };
            if lo > hi || hi > block.len() {
                return Err(NodeError::Integrity);
            }
            if hit {
                hit_bytes += (hi - lo) as u64;
            }
            out.push(block.slice(lo..hi));
        }
        self.count(reader, hits, missing.len() as u64, hit_bytes, fetched);
        Ok(out)
    }

    /// Adds a read's blocks and bytes to the node's counters and its bucket's.
    fn count(&self, reader: &Reader, hits: u64, misses: u64, hit_bytes: u64, miss_bytes: u64) {
        let s = &self.stats;
        s.hits.fetch_add(hits, Ordering::Relaxed);
        s.misses.fetch_add(misses, Ordering::Relaxed);
        s.hit_bytes.fetch_add(hit_bytes, Ordering::Relaxed);
        s.miss_bytes.fetch_add(miss_bytes, Ordering::Relaxed);
        if let Reader::Client { bucket, .. } = reader {
            let mut g = self.lock();
            if let Some(d) = g.drive(bucket) {
                d.hits += hits;
                d.misses += misses;
                d.hit_bytes += hit_bytes;
                d.miss_bytes += miss_bytes;
            }
        }
    }

    /// The cache's numbers for `/admin/status`: the node's, and the busiest buckets'. Counters
    /// only: no object key is ever in them.
    pub fn json(&self) -> serde_json::Value {
        let (bytes, entries, limit, admit, chunks, drives) = {
            let g = self.lock();
            let mut drives: Vec<(Arc<str>, DriveStats, u64)> = g
                .drives
                .iter()
                .map(|(b, d)| {
                    let held = g
                        .part_of
                        .get(b)
                        .and_then(|p| g.parts.get(p))
                        .map_or(0, |p| p.bytes);
                    (b.clone(), *d, held)
                })
                .collect();
            drives.sort_by_key(|(_, d, held)| std::cmp::Reverse((d.hits + d.misses, *held)));
            drives.truncate(DRIVES_SHOWN);
            (
                g.bytes,
                g.map.len(),
                g.limit,
                g.admit,
                g.chunks.len(),
                drives,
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
            "rejected": s.rejected.load(Ordering::Relaxed),
            "evictions": s.evictions.load(Ordering::Relaxed),
            "invalidations": s.invalidations.load(Ordering::Relaxed),
            "corrupt": s.corrupt.load(Ordering::Relaxed),
            "drives": drives.iter().map(|(bucket, d, held)| serde_json::json!({
                "bucket": &**bucket,
                "bytes": held,
                "hits": d.hits,
                "misses": d.misses,
                "hit_ratio": ratio(d.hits, d.misses),
                "hit_bytes": d.hit_bytes,
                "miss_bytes": d.miss_bytes,
                "admitted": d.admitted,
                "rejected": d.rejected,
                "evicted": d.evicted,
            })).collect::<Vec<_>>(),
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

/// The disk time a read of `len` bytes from `from` of `chunk` costs, in seeks: a placed chunk's
/// range touches as many data shards as it spans (a small object all four, a pack block one), a
/// block chunk is read whole from its data pieces, a remote chunk in one request; plus the bytes
/// in [`SEEK_BYTES`].
fn read_cost(chunk: &ChunkRef, from: usize, len: usize) -> f64 {
    let seeks = if chunk.is_placed() {
        let (Ok(off), Ok(n)) = (u32::try_from(from), u32::try_from(len)) else {
            return DATA_SHARDS as f64;
        };
        azlin_proto::shard::data_ranges(chunk.len, DATA_SHARDS as u8, off, n)
            .len()
            .max(1) as f64
    } else if crate::s3d::remote::is_remote(chunk) {
        REMOTE_SEEKS
    } else {
        DATA_SHARDS as f64
    };
    seeks + len as f64 / SEEK_BYTES
}

fn ratio(a: u64, b: u64) -> f64 {
    let all = a.saturating_add(b);
    if all == 0 {
        0.0
    } else {
        a as f64 / all as f64
    }
}

fn charge(len: usize) -> u64 {
    len as u64 + ENTRY_OVERHEAD
}

impl Inner {
    /// `bucket`'s counters, made when it has none (always Some).
    fn drive(&mut self, bucket: &str) -> Option<&mut DriveStats> {
        if !self.drives.contains_key(bucket) {
            self.drives.insert(Arc::from(bucket), DriveStats::default());
        }
        self.drives.get_mut(bucket)
    }

    /// A hit: the block's count rises and its priority starts from the clock again. Returns its
    /// bytes, hash and id for the check outside the lock.
    fn touch(&mut self, key: &BlockKey) -> Option<(Bytes, [u8; 32], u64)> {
        let clock = self.clock;
        let slot = self.map.get_mut(key)?;
        let old = (slot.pri, slot.id);
        slot.freq = (slot.freq + 1).min(FREQ_MAX);
        slot.base = clock;
        slot.reprice();
        let new = (slot.pri, slot.id);
        let found = (slot.data.clone(), slot.hash, slot.id);
        if let Some(p) = self.parts.get_mut(&slot.part) {
            p.order.remove(&old);
            p.order.insert(new, *key);
        }
        Some(found)
    }

    /// Counts one event; ages the counts when enough have passed.
    fn tick(&mut self) {
        self.events += 1;
        let every = (8 * self.map.len() as u64).max(AGE_EVERY_MIN);
        if self.events >= every {
            self.events = 0;
            self.age();
        }
    }

    /// Halves every hit count (a cached block keeps at least one) and reorders.
    fn age(&mut self) {
        for p in self.parts.values_mut() {
            p.order.clear();
        }
        for (key, slot) in self.map.iter_mut() {
            slot.freq = (slot.freq / 2).max(1);
            slot.reprice();
            if let Some(p) = self.parts.get_mut(&slot.part) {
                p.order.insert((slot.pri, slot.id), *key);
            }
        }
        self.ghost.retain(|_, (f, _)| {
            *f /= 2;
            *f > 0
        });
        self.compact_ghost();
    }

    /// The block room would be taken from: the lowest of the largest share. With its value.
    fn victim(&self) -> Option<(BlockKey, f64)> {
        let (_, part) = self.by_size.last()?;
        let (_, key) = self.parts.get(part)?.order.iter().next()?;
        let slot = self.map.get(key)?;
        Some((*key, slot.value()))
    }

    /// Evicts the victim; the clock rises to its priority and its count is remembered.
    fn evict_one(&mut self) -> Option<BlockKey> {
        let (key, _) = self.victim()?;
        let bucket = self
            .map
            .get(&key)
            .and_then(|s| self.parts.get(&s.part))
            .map(|p| p.bucket.clone());
        let slot = self.remove(&key)?;
        self.clock = self.clock.max(f64::from_bits(slot.pri));
        self.remember(key, slot.freq);
        if let Some(b) = bucket {
            if let Some(d) = self.drive(&b) {
                d.evicted += 1;
            }
        }
        Some(key)
    }

    /// Admits a block into `bucket`'s share. While it does not fit, room comes from the largest
    /// share; a bucket within its share always gets it, one over its share only by displacing a
    /// block worth no more than itself.
    fn admit_block(
        &mut self,
        key: BlockKey,
        data: Bytes,
        hash: [u8; 32],
        per_mib: f64,
        bucket: &str,
        name: &str,
    ) -> Admitted {
        let cost = charge(data.len());
        if !self.admit || cost > self.limit || self.map.contains_key(&key) {
            return Admitted::Skipped;
        }
        let freq = (self.ghost.remove(&key).map_or(0, |(f, _)| f) + 1).min(FREQ_MAX);
        let value = f64::from(freq) * per_mib;
        let mut evicted = 0;
        while self.bytes + cost > self.limit {
            let mine = self
                .part_of
                .get(bucket)
                .and_then(|p| self.parts.get(p))
                .map_or(0, |p| p.bytes);
            let shares = self.parts.len() as u64 + u64::from(!self.part_of.contains_key(bucket));
            let fair = self.limit / shares.max(1);
            let Some((_, victim_value)) = self.victim() else {
                return Admitted::Skipped;
            };
            if mine + cost > fair && victim_value > value {
                self.remember(key, freq);
                if let Some(d) = self.drive(bucket) {
                    d.rejected += 1;
                }
                return Admitted::Rejected;
            }
            if self.evict_one().is_none() {
                return Admitted::Skipped;
            }
            evicted += 1;
        }
        let part = self.part_for(bucket);
        let id = self.next_id;
        self.next_id += 1;
        let mut slot = Slot {
            data,
            hash,
            part,
            freq,
            per_mib,
            base: self.clock,
            pri: 0,
            id,
        };
        slot.reprice();
        if let Some(p) = self.parts.get_mut(&part) {
            p.order.insert((slot.pri, id), key);
        }
        self.map.insert(key, slot);
        self.resize(part, cost as i64);
        self.file(key, bucket, name);
        if let Some(d) = self.drive(bucket) {
            d.admitted += 1;
        }
        Admitted::Yes(evicted)
    }

    /// `bucket`'s share number, made when it has none.
    fn part_for(&mut self, bucket: &str) -> u32 {
        if let Some(p) = self.part_of.get(bucket) {
            return *p;
        }
        let id = self.next_part;
        self.next_part = self.next_part.wrapping_add(1);
        let bucket: Arc<str> = Arc::from(bucket);
        self.part_of.insert(bucket.clone(), id);
        self.parts.insert(
            id,
            Part {
                bucket,
                bytes: 0,
                order: BTreeMap::new(),
            },
        );
        self.by_size.insert((0, id));
        id
    }

    /// Changes a share's bytes by `delta`; a share left empty is dropped.
    fn resize(&mut self, part: u32, delta: i64) {
        let Some(p) = self.parts.get_mut(&part) else {
            return;
        };
        self.by_size.remove(&(p.bytes, part));
        p.bytes = p.bytes.saturating_add_signed(delta);
        self.bytes = self.bytes.saturating_add_signed(delta);
        if p.bytes == 0 && p.order.is_empty() {
            let bucket = p.bucket.clone();
            self.parts.remove(&part);
            self.part_of.remove(&bucket);
        } else {
            self.by_size.insert((p.bytes, part));
        }
    }

    /// A key evicted or turned away, with its count, kept for about as many blocks as the cache
    /// holds.
    fn remember(&mut self, key: BlockKey, freq: u32) {
        let seq = self.next_id;
        self.next_id += 1;
        self.ghost.insert(key, (freq, seq));
        self.ghost_order.push_back((key, seq));
        let cap = (self.limit / BLOCK as u64).max(1024) as usize;
        while self.ghost.len() > cap {
            let Some((k, s)) = self.ghost_order.pop_front() else {
                break;
            };
            if self.ghost.get(&k).is_some_and(|(_, at)| *at == s) {
                self.ghost.remove(&k);
            }
        }
        self.compact_ghost();
    }

    fn compact_ghost(&mut self) {
        if self.ghost_order.len() > 2 * self.ghost.len() + STALE_SLACK {
            let live = &self.ghost;
            self.ghost_order
                .retain(|(k, s)| live.get(k).is_some_and(|(_, at)| at == s));
        }
    }

    /// Removes one block and its bookkeeping.
    fn remove(&mut self, key: &BlockKey) -> Option<Slot> {
        let slot = self.map.remove(key)?;
        if let Some(p) = self.parts.get_mut(&slot.part) {
            p.order.remove(&(slot.pri, slot.id));
        }
        self.resize(slot.part, -(charge(slot.data.len()) as i64));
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
        Some(slot)
    }

    /// Removes every block of a chunk; returns how many there were.
    fn remove_chunk(&mut self, chunk: &ChunkKey) -> u64 {
        let Some(end) = self.chunks.get(chunk).map(|c| c.end) else {
            return 0;
        };
        let mut n = 0;
        for index in 0..end {
            if self
                .remove(&BlockKey {
                    chunk: *chunk,
                    index,
                })
                .is_some()
            {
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
        self.names
            .entry(name.clone())
            .or_default()
            .insert(key.chunk);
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
