use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use azlin_proto::raft::{ChunkRef, QuotaCheck, RaftRequest};
use bytes::Bytes;

use super::*;
use crate::s3d::NodeError;

/// What one full block is charged against the limit.
const ENTRY: u64 = BLOCK as u64 + ENTRY_OVERHEAD;

fn data(len: usize, seed: u8) -> Bytes {
    Bytes::from(
        (0..len)
            .map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed))
            .collect::<Vec<u8>>(),
    )
}

fn placed(id: u8, bytes: &Bytes) -> ChunkRef {
    ChunkRef::placed(
        [id; 16],
        bytes.len() as u32,
        *blake3::hash(bytes).as_bytes(),
        1,
    )
}

/// A placed chunk with a 4-byte number in its id, for many distinct chunks.
fn numbered(tag: u8, n: u32, bytes: &Bytes) -> ChunkRef {
    let mut c = placed(tag, bytes);
    c.id[..4].copy_from_slice(&n.to_le_bytes());
    c
}

fn client(key: &str) -> Reader {
    Reader::Client {
        bucket: "b".into(),
        key: key.into(),
    }
}

fn drive(bucket: &str, key: &str) -> Reader {
    Reader::Client {
        bucket: bucket.into(),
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

    fn fetch(&self) -> impl FnOnce(usize, usize) -> std::future::Ready<Result<Bytes, NodeError>> {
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

/// Reads a whole chunk of `bytes`.
async fn read_all(cache: &ObjectCache, chunk: &ChunkRef, bytes: &Bytes, reader: &Reader) {
    let got = read(cache, chunk, &Disks::new(bytes), 0, bytes.len(), reader).await;
    assert_eq!(got, *bytes);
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
    assert_eq!(
        read(&cache, &c, &disks, 0, v1.len(), &client("k")).await,
        v1
    );
    assert_eq!(disks.calls(), 1);
    assert_eq!(
        read(&cache, &c, &disks, 0, v1.len(), &client("k")).await,
        v1
    );
    assert_eq!(disks.calls(), 1, "the second read never reached the disks");
    let j = cache.json();
    assert_eq!(j["hits"], 64);
    assert_eq!(j["misses"], 64);
    assert_eq!(j["hit_ratio"], 0.5);
    assert_eq!(j["hit_bytes"], 4 << 20);
    assert_eq!(j["bytes"], 64 * ENTRY);
}

#[tokio::test]
async fn an_overwrite_after_a_cached_read_returns_the_new_data() {
    let cache = ObjectCache::new(64 << 20);
    let v1 = data(1 << 20, 1);
    let c1 = placed(1, &v1);
    read_all(&cache, &c1, &v1, &client("k")).await;
    // the overwrite's meta names a new chunk: even before its apply reaches the cache, the read
    // of the new version misses and gets the new bytes
    let v2 = data(1 << 20, 2);
    let c2 = placed(2, &v2);
    let disks2 = Disks::new(&v2);
    assert_eq!(
        read(&cache, &c2, &disks2, 0, v2.len(), &client("k")).await,
        v2
    );
    assert_eq!(disks2.calls(), 1);
    // the apply gives back every block filed under the name, the old version's and the new one's
    cache.on_applied(&RaftRequest::Put {
        bucket: "b".into(),
        key: "k".into(),
        meta: Default::default(),
        if_match: None,
        if_none_match_any: false,
        quota: QuotaCheck::of_quota(None),
    });
    assert!(!cache.contains(&key(&c1, 0)));
    assert!(!cache.contains(&key(&c2, 0)));
    assert_eq!(cache.bytes().get(), 0);
    assert_eq!(
        read(&cache, &c2, &disks2, 0, v2.len(), &client("k")).await,
        v2
    );
    assert_eq!(disks2.calls(), 2);
}

#[tokio::test]
async fn the_same_chunk_id_with_other_bytes_is_another_entry() {
    // a placed chunk's key carries its BLAKE3, so not even a reused id could serve old bytes
    let cache = ObjectCache::new(64 << 20);
    let v1 = data(300_000, 1);
    let v2 = data(300_000, 2);
    read_all(&cache, &placed(7, &v1), &v1, &client("k")).await;
    read_all(&cache, &placed(7, &v2), &v2, &client("k")).await;
}

#[tokio::test]
async fn a_delete_a_completed_upload_a_purge_and_a_restore_give_their_names_blocks_back() {
    let cache = ObjectCache::new(64 << 20);
    let mut chunks = Vec::new();
    for (i, name) in ["del", "mpu", "photos/a", "photos/b", "docs/c"]
        .iter()
        .enumerate()
    {
        let v = data(BLOCK, i as u8);
        let c = placed(i as u8 + 10, &v);
        read_all(&cache, &c, &v, &client(name)).await;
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
        quota: QuotaCheck::of_quota(None),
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
    assert_eq!(cache.bytes().get(), 0);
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

/// A write as the group applies it, in every form it takes: bare, `Charged` for a share,
/// `PutIfAbsent` and `PutIfMoved` for the off-site restore and the move, and wrapped in `Proposed`
/// once the group speaks protocol 6 (every write then). The cache looks through each wrapper.
fn forms_of(write: &RaftRequest) -> Vec<(&'static str, RaftRequest)> {
    let proposed = |inner: RaftRequest| RaftRequest::Proposed {
        id: [9; 16],
        from: 1,
        at: 1,
        inner: Box::new(inner),
    };
    let charged = |inner: RaftRequest| RaftRequest::Charged {
        share: "s".into(),
        cap_bytes: 0,
        inner: Box::new(inner),
    };
    let if_absent = |inner: RaftRequest| RaftRequest::PutIfAbsent {
        inner: Box::new(inner),
    };
    let if_moved = |inner: RaftRequest| RaftRequest::PutIfMoved {
        inner: Box::new(inner),
    };
    vec![
        ("bare", write.clone()),
        ("Proposed", proposed(write.clone())),
        ("Charged", charged(write.clone())),
        ("PutIfAbsent", if_absent(write.clone())),
        ("PutIfMoved", if_moved(write.clone())),
        (
            "Proposed(Charged(PutIfAbsent))",
            proposed(charged(if_absent(write.clone()))),
        ),
    ]
}

/// REVIEW28 B5-TS5: `on_applied` was tested for Put, Delete, MultipartComplete, Restore,
/// BucketPurge and PieceRelocated bare, never for `Proposed` (the form EVERY write takes once the
/// group speaks protocol 6), `DeleteMoved`, `PutIfAbsent`, `RestorePage`, `PurgeBucketPage` or
/// `PieceMissing`; a removed recursion failed no test, and the effect (memory only, the keys keep
/// reads correct) cannot fail visibly either. Each form of a write that names a key gives back
/// that name's blocks and no other name's.
#[tokio::test]
async fn every_form_a_write_takes_gives_back_the_blocks_of_the_name_it_writes() {
    let put = RaftRequest::Put {
        bucket: "b".into(),
        key: "k".into(),
        meta: Default::default(),
        if_match: None,
        if_none_match_any: false,
        quota: QuotaCheck::of_quota(None),
    };
    let delete_moved = RaftRequest::DeleteMoved {
        bucket: "b".into(),
        key: "k".into(),
        at: 1,
    };
    let mut cases = forms_of(&put);
    cases.extend(forms_of(&delete_moved));
    for (form, req) in cases {
        let cache = ObjectCache::new(64 << 20);
        let (mine, theirs) = (data(BLOCK, 1), data(BLOCK, 2));
        let (c_mine, c_theirs) = (placed(1, &mine), placed(2, &theirs));
        read_all(&cache, &c_mine, &mine, &client("k")).await;
        read_all(&cache, &c_theirs, &theirs, &client("other")).await;
        assert!(cache.contains(&key(&c_mine, 0)), "{form}: setup");
        cache.on_applied(&req);
        assert!(
            !cache.contains(&key(&c_mine, 0)),
            "{form}: {req:?} left the name's blocks in the cache"
        );
        assert!(
            cache.contains(&key(&c_theirs, 0)),
            "{form}: another name's blocks went too"
        );
    }
}

/// B5-TS5, the writes that name a prefix or a bucket: `RestorePage` and `PurgeBucketPage` (the
/// paged forms of Restore and BucketPurge that the group applies a page at a time), bare and
/// wrapped in `Proposed`, give back the prefix's or the bucket's blocks and nothing outside.
#[tokio::test]
async fn the_paged_restore_and_purge_give_back_their_prefix_and_bucket_in_every_form() {
    let restore_page = RaftRequest::RestorePage {
        bucket: "b".into(),
        prefix: "photos/".into(),
        as_of: 0,
        at: 1,
        after: None,
        limit: 10,
    };
    let purge_page = RaftRequest::PurgeBucketPage {
        bucket: "b".into(),
        at: 1,
        limit: 10,
    };
    for (what, write, kept_in_bucket) in [
        ("RestorePage", restore_page, true),
        ("PurgeBucketPage", purge_page, false),
    ] {
        for (form, req) in forms_of(&write) {
            let cache = ObjectCache::new(64 << 20);
            let mut chunks = Vec::new();
            for (i, (bucket, name)) in [("b", "photos/a"), ("b", "docs/c"), ("other", "photos/a")]
                .iter()
                .enumerate()
            {
                let v = data(BLOCK, i as u8);
                let c = placed(i as u8 + 20, &v);
                read_all(&cache, &c, &v, &drive(bucket, name)).await;
                chunks.push(c);
            }
            let in_cache = |i: usize| cache.contains(&key(&chunks[i], 0));
            cache.on_applied(&req);
            assert!(!in_cache(0), "{what} {form}: the prefix's blocks stay");
            assert_eq!(
                in_cache(1),
                kept_in_bucket,
                "{what} {form}: the rest of the bucket"
            );
            assert!(in_cache(2), "{what} {form}: another bucket's blocks went");
        }
    }
}

/// B5-TS5, the writes that name a block chunk: `PieceMissing` (marked missing, so the chunk's
/// cached blocks may no longer be right), `PieceRelocated` and `ColdMoved`, bare and in
/// `Proposed`, drop the chunk's blocks; a no-op entry, bare or wrapped, drops nothing.
#[tokio::test]
async fn a_block_chunk_s_blocks_go_with_a_missing_or_moved_piece_in_every_form() {
    let block_chunk = |id: u8| ChunkRef {
        id: [id; 16],
        len: BLOCK as u32,
        piece_len: 0,
        rot: 0,
        pieces: vec![],
        blake3: [0; 32],
        epoch: 0,
    };
    let moved = RaftRequest::ColdMoved {
        slot: 1,
        moves: vec![(
            [5; 16],
            azlin_proto::raft::Locator {
                disk: "d".into(),
                volume: 1,
                offset: 0,
                len: 1,
                blake3: [0; 32],
            },
        )],
    };
    let missing = RaftRequest::PieceMissing {
        chunk_id: [5; 16],
        slot: 1,
        k: 2,
    };
    let relocated = RaftRequest::PieceRelocated {
        chunk_id: [5; 16],
        slot: 1,
        locator: None,
    };
    let noop = RaftRequest::Noop;
    for (what, write, drops) in [
        ("ColdMoved", moved, true),
        ("PieceMissing", missing, true),
        ("PieceRelocated", relocated, true),
        ("Noop", noop, false),
    ] {
        for (form, req) in forms_of(&write) {
            // the form is a write's wrapper, which the cache looks through
            if what == "Noop" && form != "bare" && form != "Proposed" {
                continue;
            }
            let cache = ObjectCache::new(64 << 20);
            let v = data(BLOCK, 3);
            let (c, other) = (block_chunk(5), block_chunk(6));
            let disks = Disks::new(&v);
            for chunk in [&c, &other] {
                let got = cache
                    .read_through(chunk, 0, v.len(), &client("k"), true, disks.fetch())
                    .await
                    .unwrap();
                assert_eq!(joined(got), v);
            }
            assert!(cache.contains(&key(&c, 0)), "{what} {form}: setup");
            cache.on_applied(&req);
            assert_eq!(
                cache.contains(&key(&c, 0)),
                !drops,
                "{what} {form}: the chunk's blocks"
            );
            assert!(
                cache.contains(&key(&other, 0)),
                "{what} {form}: another chunk's blocks went too"
            );
        }
    }
}

#[tokio::test]
async fn a_range_read_reads_and_caches_only_the_64_kib_blocks_it_touches() {
    let cache = ObjectCache::new(64 << 20);
    let v = data((4 << 20) - 1000, 4);
    let c = placed(4, &v);
    let disks = Disks::new(&v);
    let (from, len) = (300_000, 500_000);
    assert_eq!(
        read(&cache, &c, &disks, from, len, &client("k")).await,
        &v[from..from + len]
    );
    // blocks 4 to 12 (256 KiB to 832 KiB), read in one aligned piece
    assert_eq!(*disks.asked.lock().unwrap(), vec![(4 * BLOCK, 9 * BLOCK)]);
    assert!(!cache.contains(&key(&c, 3)));
    assert!(cache.contains(&key(&c, 4)) && cache.contains(&key(&c, 12)));
    // a range inside them is a hit
    assert_eq!(
        read(&cache, &c, &disks, 600_000, 1234, &client("k")).await,
        &v[600_000..601_234]
    );
    assert_eq!(disks.calls(), 1);
    // a range from the cached blocks into the chunk's short last block reads only what is missing
    assert_eq!(
        read(&cache, &c, &disks, 700_000, v.len() - 700_000, &client("k")).await,
        &v[700_000..]
    );
    assert_eq!(
        disks.asked.lock().unwrap().last(),
        Some(&(13 * BLOCK, v.len() - 13 * BLOCK))
    );
    // a range past the chunk's end is an integrity error, not a panic
    assert!(cache
        .read_through(&c, v.len() - 1, 2, &client("k"), false, disks.fetch())
        .await
        .is_err());
}

#[tokio::test]
async fn the_cache_stays_within_its_budget_and_a_scan_does_not_push_out_blocks_that_stay_hot() {
    let budget = 40 * ENTRY;
    let cache = ObjectCache::new(budget);
    let hot: Vec<(ChunkRef, Bytes)> = (0..8u32)
        .map(|i| {
            let v = data(BLOCK, i as u8);
            (numbered(1, i, &v), v)
        })
        .collect();
    for _ in 0..3 {
        for (c, v) in &hot {
            read_all(&cache, c, v, &client("hot")).await;
        }
    }
    // a scan of 400 blocks read once each, while the hot blocks keep being read
    for i in 0..400u32 {
        let v = data(BLOCK, (i % 251) as u8);
        read_all(&cache, &numbered(2, i, &v), &v, &client("scan")).await;
        assert!(
            cache.bytes().get() <= budget,
            "{} > {budget}",
            cache.bytes().get()
        );
        if i % 20 == 19 {
            for (c, v) in &hot {
                read_all(&cache, c, v, &client("hot")).await;
            }
        }
    }
    for (c, _) in &hot {
        assert!(
            cache.contains(&key(c, 0)),
            "a hot block was pushed out by the scan"
        );
    }
    let j = cache.json();
    let gone = j["evictions"].as_u64().unwrap() + j["rejected"].as_u64().unwrap();
    assert!(gone >= 360, "{j}");
}

#[tokio::test]
async fn a_scan_by_one_drive_does_not_evict_another_drives_hot_blocks() {
    let budget = 40 * ENTRY;
    let cache = ObjectCache::new(budget);
    // drive A reads its eight blocks twice
    let a: Vec<(ChunkRef, Bytes)> = (0..8u32)
        .map(|i| {
            let v = data(BLOCK, i as u8);
            (numbered(1, i, &v), v)
        })
        .collect();
    for _ in 0..2 {
        for (c, v) in &a {
            read_all(&cache, c, v, &drive("drive-a", "x")).await;
        }
    }
    // drive B streams 200 blocks, twice over: its blocks are read again too, so a policy that
    // looks only at recency and hits would let them push out drive A's
    for _ in 0..2 {
        for i in 0..200u32 {
            let v = data(BLOCK, (i % 251) as u8);
            read_all(&cache, &numbered(2, i, &v), &v, &drive("drive-b", "y")).await;
            assert!(cache.bytes().get() <= budget);
        }
    }
    for (c, _) in &a {
        assert!(
            cache.contains(&key(c, 0)),
            "drive A lost a block to drive B's stream"
        );
    }
    // drive B took what drive A left unused, no more
    let j = cache.json();
    let b = j["drives"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["bucket"] == "drive-b")
        .unwrap()
        .clone();
    assert!(b["bytes"].as_u64().unwrap() <= budget - 8 * ENTRY, "{b}");
    assert!(b["evicted"].as_u64().unwrap() > 0, "{b}");
}

#[tokio::test]
async fn under_a_budget_small_hot_blocks_survive_and_a_large_one_time_read_does_not() {
    let budget = 48 * ENTRY;
    let cache = ObjectCache::new(budget);
    // a pack object: 48 of its 64 KiB blocks read by range, twice each (one seek per block)
    let pack = data(4 << 20, 1);
    let p = placed(1, &pack);
    let disks = Disks::new(&pack);
    for _ in 0..2 {
        for i in 0..48 {
            read(&cache, &p, &disks, i * BLOCK, BLOCK, &client("pack")).await;
        }
    }
    assert_eq!(cache.bytes().get(), budget);
    // a small object (four seeks for 10 KB) read twice
    let small = data(10_000, 2);
    let s = placed(2, &small);
    read_all(&cache, &s, &small, &client("small")).await;
    read_all(&cache, &s, &small, &client("small")).await;
    assert!(
        cache.contains(&key(&s, 0)),
        "a small object is worth a pack block"
    );
    // a large object read once through: 8 MiB in two whole chunks, four seeks per 4 MiB
    let big: Vec<(ChunkRef, Bytes)> = (0..2u32)
        .map(|i| {
            let v = data(4 << 20, 10 + i as u8);
            (numbered(3, i, &v), v)
        })
        .collect();
    for (c, v) in &big {
        read_all(&cache, c, v, &client("big")).await;
    }
    for i in 0..48u32 {
        if i == 0 {
            continue; // the one the small object took
        }
        assert!(
            cache.contains(&key(&p, i)),
            "pack block {i} was pushed out by a one-time read"
        );
    }
    for (c, _) in &big {
        assert!(
            (0..64).all(|i| !cache.contains(&key(c, i))),
            "a block of a one-time large read was kept"
        );
    }
    assert!(cache.json()["rejected"].as_u64().unwrap() >= 128);
    assert!(cache.bytes().get() <= budget);
}

#[tokio::test]
async fn a_large_object_read_again_and_again_displaces_one_time_reads() {
    let budget = 64 * ENTRY;
    let cache = ObjectCache::new(budget);
    let once = data(4 << 20, 1);
    let o = placed(1, &once);
    read_all(&cache, &o, &once, &client("once")).await;
    assert_eq!(cache.bytes().get(), budget);
    let again = data(4 << 20, 2);
    let a = placed(2, &again);
    for _ in 0..3 {
        read_all(&cache, &a, &again, &client("again")).await;
    }
    let kept = (0..64).filter(|i| cache.contains(&key(&a, *i))).count();
    assert_eq!(kept, 64, "the object read three times holds the cache");
}

#[tokio::test]
async fn the_status_counts_per_drive_and_never_names_an_object() {
    let cache = ObjectCache::new(64 << 20);
    let v = data(BLOCK, 1);
    let c = placed(1, &v);
    let secret = "a7f3c9e1-random-object-key";
    read_all(&cache, &c, &v, &drive("drive-a", secret)).await;
    read_all(&cache, &c, &v, &drive("drive-a", secret)).await;
    read_all(&cache, &placed(2, &v), &v, &drive("drive-b", "another-key")).await;
    let j = cache.json();
    let text = j.to_string();
    assert!(
        !text.contains(secret) && !text.contains("another-key"),
        "{text}"
    );
    let drives = j["drives"].as_array().unwrap();
    let a = drives.iter().find(|d| d["bucket"] == "drive-a").unwrap();
    assert_eq!(a["hits"], 1);
    assert_eq!(a["misses"], 1);
    assert_eq!(a["hit_ratio"], 0.5);
    assert_eq!(a["bytes"], ENTRY);
    let b = drives.iter().find(|d| d["bucket"] == "drive-b").unwrap();
    assert_eq!(b["misses"], 1);
}

#[tokio::test]
async fn a_lower_limit_evicts_at_once_and_a_cache_without_budget_holds_nothing() {
    let cache = ObjectCache::new(16 * ENTRY);
    let v = data(4 << 20, 9);
    let c = placed(9, &v);
    read_all(&cache, &c, &v, &client("k")).await;
    assert_eq!(cache.bytes().get(), 16 * ENTRY);
    cache.set_limit(4 * ENTRY);
    assert!(cache.bytes().get() <= 4 * ENTRY);
    cache.set_limit(u64::MAX);
    assert_eq!(cache.limit(), 16 * ENTRY, "never above the budget");

    let off = ObjectCache::new(0);
    let disks = Disks::new(&v);
    assert_eq!(read(&off, &c, &disks, 0, v.len(), &client("k")).await, v);
    assert_eq!(read(&off, &c, &disks, 0, v.len(), &client("k")).await, v);
    assert_eq!(disks.calls(), 2);
    assert_eq!(off.bytes().get(), 0);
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
    read_all(&cache, &c, &v, &client("k")).await;
    let got = cache
        .read_through(&c, 0, v.len(), &client("k"), false, no_disks)
        .await
        .unwrap();
    assert_eq!(joined(got), v);
}

/// REVIEW28 B1-4: the canary's reads came from the cache after the first one, so a shard that
/// rotted under an old canary object stayed invisible. A verify read goes to the disks for a block
/// the cache holds, and admits nothing.
#[tokio::test]
async fn b1_4_a_verify_read_goes_to_the_disks_for_a_cached_block_and_admits_nothing() {
    let cache = ObjectCache::new(64 << 20);
    let v = data(1 << 20, 7);
    let c = placed(7, &v);
    // a client's read admitted the chunk
    read_all(&cache, &c, &v, &client("k")).await;
    assert!(cache.bytes().get() > 0, "the setup: the chunk is cached");
    let disks = Disks::new(&v);
    let got = read(&cache, &c, &disks, 0, v.len(), &Reader::Verify).await;
    assert_eq!(got, v);
    assert_eq!(
        disks.calls(),
        1,
        "B1-4: a verify read was served from the cache"
    );
    // another chunk, uncached: read from the disks, and not kept
    let other = data(1 << 20, 9);
    let c2 = placed(9, &other);
    let d2 = Disks::new(&other);
    assert_eq!(
        read(&cache, &c2, &d2, 0, other.len(), &Reader::Verify).await,
        other
    );
    assert!(
        cache.get(&key(&c2, 0)).is_none(),
        "a verify read admitted its block"
    );
    // and a disk that fails is an error, never an answer from memory
    let e = cache
        .read_through(&c, 0, v.len(), &Reader::Verify, false, no_disks)
        .await;
    assert!(
        e.is_err(),
        "the cache answered a verify read the disks could not"
    );
}

#[tokio::test]
async fn a_background_read_takes_hits_but_admits_nothing() {
    let cache = ObjectCache::new(64 << 20);
    let v = data(1 << 20, 5);
    let c = placed(5, &v);
    let disks = Disks::new(&v);
    assert_eq!(
        read(&cache, &c, &disks, 0, v.len(), &Reader::Background).await,
        v
    );
    assert_eq!(cache.bytes().get(), 0);
    read(&cache, &c, &disks, 0, v.len(), &client("k")).await;
    assert_eq!(
        read(&cache, &c, &disks, 0, v.len(), &Reader::Background).await,
        v
    );
    assert_eq!(disks.calls(), 2, "the background read hit");
    // with admission off a client's miss reads exactly its range and leaves nothing behind
    cache.clear();
    cache.set_admit(false);
    let other = Disks::new(&v);
    assert_eq!(
        read(&cache, &c, &other, 10, 20, &client("k")).await,
        &v[10..30]
    );
    assert_eq!(*other.asked.lock().unwrap(), vec![(10, 20)]);
    assert_eq!(cache.bytes().get(), 0);
}
