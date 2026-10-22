use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use azlin_proto::raft::{ChunkRef, RaftRequest};
use bytes::Bytes;

use super::*;
use crate::s3d::NodeError;

fn data(len: usize, seed: u8) -> Bytes {
    Bytes::from(
        (0..len)
            .map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed))
            .collect::<Vec<u8>>(),
    )
}

fn placed(id: u8, bytes: &Bytes) -> ChunkRef {
    ChunkRef::placed([id; 16], bytes.len() as u32, *blake3::hash(bytes).as_bytes(), 1)
}

fn client(key: &str) -> Reader {
    Reader::Client {
        bucket: "b".into(),
        key: key.into(),
    }
}

/// A fetch that serves `bytes` and counts its calls and the ranges asked for.
struct Disks {
    bytes: Bytes,
    calls: Arc<AtomicUsize>,
    asked: Arc<std::sync::Mutex<Vec<(usize, usize)>>>,
}

impl Disks {
    fn new(bytes: &Bytes) -> Disks {
        Disks {
            bytes: bytes.clone(),
            calls: Arc::default(),
            asked: Arc::default(),
        }
    }

    fn fetch(
        &self,
    ) -> impl FnOnce(usize, usize) -> std::future::Ready<Result<Bytes, NodeError>> {
        let (bytes, calls, asked) = (self.bytes.clone(), self.calls.clone(), self.asked.clone());
        move |from, len| {
            calls.fetch_add(1, Ordering::SeqCst);
            asked.lock().unwrap().push((from, len));
            std::future::ready(Ok(bytes.slice(from..from + len)))
        }
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

/// A fetch that must not run: the disks are gone.
fn no_disks(_: usize, _: usize) -> std::future::Ready<Result<Bytes, NodeError>> {
    std::future::ready(Err(NodeError::Unavailable("no shard readable".into())))
}

fn joined(parts: Vec<Bytes>) -> Vec<u8> {
    parts.iter().flat_map(|b| b.iter().copied()).collect()
}

async fn read(
    cache: &ObjectCache,
    chunk: &ChunkRef,
    disks: &Disks,
    from: usize,
    len: usize,
    reader: &Reader,
) -> Vec<u8> {
    joined(
        cache
            .read_through(chunk, from, len, reader, false, disks.fetch())
            .await
            .unwrap(),
    )
}

fn key(chunk: &ChunkRef, index: u32) -> BlockKey {
    BlockKey {
        chunk: ChunkKey::of(chunk),
        index,
    }
}

#[tokio::test]
async fn a_second_read_of_a_chunk_is_served_from_memory_with_the_same_bytes() {
    let cache = ObjectCache::new(64 << 20);
    let v1 = data(4 << 20, 1);
    let c = placed(1, &v1);
    let disks = Disks::new(&v1);
    assert_eq!(read(&cache, &c, &disks, 0, v1.len(), &client("k")).await, v1);
    assert_eq!(disks.calls(), 1);
    assert_eq!(read(&cache, &c, &disks, 0, v1.len(), &client("k")).await, v1);
    assert_eq!(disks.calls(), 1, "the second read never reached the disks");
    let j = cache.json();
    assert_eq!(j["hits"], 16);
    assert_eq!(j["misses"], 16);
    assert_eq!(j["hit_ratio"], 0.5);
    assert_eq!(j["hit_bytes"], 4 << 20);
    assert_eq!(j["bytes"], 4 << 20);
}

#[tokio::test]
async fn an_overwrite_after_a_cached_read_returns_the_new_data() {
    let cache = ObjectCache::new(64 << 20);
    let v1 = data(1 << 20, 1);
    let c1 = placed(1, &v1);
    assert_eq!(
        read(&cache, &c1, &Disks::new(&v1), 0, v1.len(), &client("k")).await,
        v1
    );
    // the overwrite's meta names a new chunk: even before its apply reaches the cache, the read
    // of the new version misses and gets the new bytes
    let v2 = data(1 << 20, 2);
    let c2 = placed(2, &v2);
    let disks2 = Disks::new(&v2);
    assert_eq!(read(&cache, &c2, &disks2, 0, v2.len(), &client("k")).await, v2);
    assert_eq!(disks2.calls(), 1);
    // the apply gives back every block filed under the name, the old version's and the new one's
    cache.on_applied(&RaftRequest::Put {
        bucket: "b".into(),
        key: "k".into(),
        meta: Default::default(),
        if_match: None,
        if_none_match_any: false,
        quota_bytes: 0,
    });
    assert!(!cache.contains(&key(&c1, 0)));
    assert!(!cache.contains(&key(&c2, 0)));
    assert_eq!(cache.bytes(), 0);
    assert_eq!(read(&cache, &c2, &disks2, 0, v2.len(), &client("k")).await, v2);
    assert_eq!(disks2.calls(), 2);
}

#[tokio::test]
async fn the_same_chunk_id_with_other_bytes_is_another_entry() {
    // a placed chunk's key carries its BLAKE3, so not even a reused id could serve old bytes
    let cache = ObjectCache::new(64 << 20);
    let v1 = data(300_000, 1);
    let v2 = data(300_000, 2);
    let c1 = placed(7, &v1);
    let c2 = placed(7, &v2);
    assert_eq!(read(&cache, &c1, &Disks::new(&v1), 0, v1.len(), &client("k")).await, v1);
    assert_eq!(read(&cache, &c2, &Disks::new(&v2), 0, v2.len(), &client("k")).await, v2);
}

#[tokio::test]
async fn a_delete_a_completed_upload_a_purge_and_a_restore_give_their_names_blocks_back() {
    let cache = ObjectCache::new(64 << 20);
    let mut chunks = Vec::new();
    for (i, name) in ["del", "mpu", "photos/a", "photos/b", "docs/c"].iter().enumerate() {
        let v = data(BLOCK, i as u8);
        let c = placed(i as u8 + 10, &v);
        read(&cache, &c, &Disks::new(&v), 0, v.len(), &client(name)).await;
        chunks.push(c);
    }
    let in_cache = |i: usize| cache.contains(&key(&chunks[i], 0));
    cache.on_applied(&RaftRequest::Delete {
        bucket: "b".into(),
        key: "del".into(),
        at: 1,
        if_match: None,
    });
    assert!(!in_cache(0));
    cache.on_applied(&RaftRequest::MultipartComplete {
        bucket: "b".into(),
        key: "mpu".into(),
        upload_id: "u".into(),
        parts: vec![],
        at: 1,
        if_match: None,
        if_none_match_any: false,
        quota_bytes: 0,
    });
    assert!(!in_cache(1));
    cache.on_applied(&RaftRequest::Restore {
        bucket: "b".into(),
        prefix: "photos/".into(),
        as_of: 0,
        at: 1,
    });
    assert!(!in_cache(2) && !in_cache(3));
    assert!(in_cache(4), "outside the prefix");
    cache.on_applied(&RaftRequest::BucketPurge {
        bucket: "other".into(),
        at: 1,
    });
    assert!(in_cache(4), "another bucket");
    cache.on_applied(&RaftRequest::BucketPurge {
        bucket: "b".into(),
        at: 1,
    });
    assert!(!in_cache(4));
    assert_eq!(cache.bytes(), 0);
    assert_eq!(cache.json()["invalidations"], 5);
}

#[tokio::test]
async fn a_block_chunk_whose_piece_moved_is_dropped() {
    let cache = ObjectCache::new(64 << 20);
    let v = data(BLOCK, 3);
    let c = ChunkRef {
        id: [5; 16],
        len: v.len() as u32,
        piece_len: 0,
        rot: 0,
        pieces: vec![],
        blake3: [0; 32],
        epoch: 0,
    };
    let disks = Disks::new(&v);
    let got = cache
        .read_through(&c, 0, v.len(), &client("k"), true, disks.fetch())
        .await
        .unwrap();
    assert_eq!(joined(got), v);
    assert!(cache.contains(&key(&c, 0)));
    cache.on_applied(&RaftRequest::PieceRelocated {
        chunk_id: [5; 16],
        slot: 1,
        locator: None,
    });
    assert!(!cache.contains(&key(&c, 0)));
}

#[tokio::test]
async fn a_range_read_reads_and_caches_only_the_blocks_it_touches() {
    let cache = ObjectCache::new(64 << 20);
    let v = data((4 << 20) - 1000, 4);
    let c = placed(4, &v);
    let disks = Disks::new(&v);
    let (from, len) = (300_000, 500_000);
    assert_eq!(
        read(&cache, &c, &disks, from, len, &client("k")).await,
        &v[from..from + len]
    );
    // blocks 1 to 3 (256 KiB to 1 MiB), read in one aligned piece
    assert_eq!(*disks.asked.lock().unwrap(), vec![(BLOCK, 3 * BLOCK)]);
    assert!(!cache.contains(&key(&c, 0)));
    assert!(cache.contains(&key(&c, 1)) && cache.contains(&key(&c, 3)));
    // a range inside them is a hit
    assert_eq!(
        read(&cache, &c, &disks, 600_000, 1234, &client("k")).await,
        &v[600_000..601_234]
    );
    assert_eq!(disks.calls(), 1);
    // a range from the cached blocks into the chunk's short last block reads only what is missing
    let tail = v.len() - 700_000;
    assert_eq!(
        read(&cache, &c, &disks, 700_000, tail, &client("k")).await,
        &v[700_000..]
    );
    assert_eq!(
        disks.asked.lock().unwrap().last(),
        Some(&(4 * BLOCK, v.len() - 4 * BLOCK))
    );
    // a range past the chunk's end is an integrity error, not a panic
    assert!(cache
        .read_through(&c, v.len() - 1, 2, &client("k"), false, disks.fetch())
        .await
        .is_err());
}

#[tokio::test]
async fn the_cache_stays_within_its_budget_and_a_scan_does_not_push_out_hot_blocks() {
    let budget = 40 * BLOCK as u64;
    let cache = ObjectCache::new(budget);
    let hot: Vec<(ChunkRef, Bytes)> = (0..8u8)
        .map(|i| {
            let v = data(BLOCK, i);
            (placed(i, &v), v)
        })
        .collect();
    // the hot blocks are read three times each
    for _ in 0..3 {
        for (c, v) in &hot {
            read(&cache, c, &Disks::new(v), 0, v.len(), &client("hot")).await;
        }
    }
    // a scan of 400 blocks read once each
    for i in 0..400u32 {
        let v = data(BLOCK, (i % 251) as u8);
        let mut c = placed(0, &v);
        c.id = [0xEE; 16];
        c.id[..4].copy_from_slice(&i.to_le_bytes());
        read(&cache, &c, &Disks::new(&v), 0, v.len(), &client("scan")).await;
        assert!(cache.bytes() <= budget, "{} > {budget}", cache.bytes());
    }
    for (c, _) in &hot {
        assert!(cache.contains(&key(c, 0)), "a hot block was pushed out by the scan");
    }
    assert!(cache.json()["evictions"].as_u64().unwrap() >= 360);
}

#[tokio::test]
async fn a_lower_limit_evicts_at_once_and_a_cache_without_budget_holds_nothing() {
    let cache = ObjectCache::new(16 * BLOCK as u64);
    let v = data(4 << 20, 9);
    let c = placed(9, &v);
    read(&cache, &c, &Disks::new(&v), 0, v.len(), &client("k")).await;
    assert_eq!(cache.bytes(), 16 * BLOCK as u64);
    cache.set_limit(4 * BLOCK as u64);
    assert!(cache.bytes() <= 4 * BLOCK as u64);
    cache.set_limit(u64::MAX);
    assert_eq!(cache.limit(), 16 * BLOCK as u64, "never above the budget");

    let off = ObjectCache::new(0);
    let disks = Disks::new(&v);
    assert_eq!(read(&off, &c, &disks, 0, v.len(), &client("k")).await, v);
    assert_eq!(read(&off, &c, &disks, 0, v.len(), &client("k")).await, v);
    assert_eq!(disks.calls(), 2);
    assert_eq!(off.bytes(), 0);
    off.set_admit(true);
    assert!(!off.admitting());
}

#[tokio::test]
async fn a_corrupted_entry_is_detected_dropped_and_read_again_from_the_disks() {
    let cache = ObjectCache::new(64 << 20);
    let v = data(BLOCK, 6);
    let c = placed(6, &v);
    let disks = Disks::new(&v);
    read(&cache, &c, &disks, 0, v.len(), &client("k")).await;
    cache.corrupt_for_test(&key(&c, 0));
    assert_eq!(
        read(&cache, &c, &disks, 0, v.len(), &client("k")).await,
        v,
        "the flipped byte is never served"
    );
    assert_eq!(disks.calls(), 2);
    assert_eq!(cache.json()["corrupt"], 1);
    // read again, the block is sound once more
    assert_eq!(read(&cache, &c, &disks, 0, v.len(), &client("k")).await, v);
    assert_eq!(disks.calls(), 2);
}

#[tokio::test]
async fn a_cached_chunk_is_served_while_its_shards_cannot_be_read() {
    // a degraded chunk is decoded once; after that its reads skip the shards and the decode
    let cache = ObjectCache::new(64 << 20);
    let v = data(1 << 20, 8);
    let c = placed(8, &v);
    read(&cache, &c, &Disks::new(&v), 0, v.len(), &client("k")).await;
    let got = cache
        .read_through(&c, 0, v.len(), &client("k"), false, no_disks)
        .await
        .unwrap();
    assert_eq!(joined(got), v);
}

#[tokio::test]
async fn a_background_read_takes_hits_but_admits_nothing() {
    let cache = ObjectCache::new(64 << 20);
    let v = data(1 << 20, 5);
    let c = placed(5, &v);
    let disks = Disks::new(&v);
    assert_eq!(read(&cache, &c, &disks, 0, v.len(), &Reader::Background).await, v);
    assert_eq!(cache.bytes(), 0);
    read(&cache, &c, &disks, 0, v.len(), &client("k")).await;
    assert_eq!(read(&cache, &c, &disks, 0, v.len(), &Reader::Background).await, v);
    assert_eq!(disks.calls(), 2, "the background read hit");
    // with admission off a client's miss reads exactly its range and leaves nothing behind
    cache.clear();
    cache.set_admit(false);
    let other = Disks::new(&v);
    assert_eq!(read(&cache, &c, &other, 10, 20, &client("k")).await, &v[10..30]);
    assert_eq!(*other.asked.lock().unwrap(), vec![(10, 20)]);
    assert_eq!(cache.bytes(), 0);
}
