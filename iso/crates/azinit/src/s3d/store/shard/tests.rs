use super::*;
use crate::s3d::store::faults::{CrashArm, DiskFault, EioRule, PowerCut, TornWrite};
use azlin_proto::shard::data_ranges;
use azlin_proto::units::Millis;
use ed25519_dalek::SigningKey;

pub(super) fn key() -> SigningKey {
    SigningKey::from_bytes(&[7; 32])
}

pub(super) fn cfg() -> ShardConfig {
    ShardConfig {
        volume_bytes: 256 * 1024,
        preallocate: true,
        queue_bytes: 16 << 20,
        queue_wait: Duration::from_secs(2),
        read: ReadConfig {
            threads: 2,
            queue: 64,
            direct: false,
            ..ReadConfig::default()
        },
        index: IndexConfig { cache_kib: 1024 },
        // these tests are about the store; the gate has its own below
        burnin: BurnInGate::Off,
    }
}

pub(super) fn specs(root: &Path, ids: &[u32]) -> Vec<DiskSpec> {
    ids.iter()
        .map(|&id| DiskSpec {
            id,
            dir: root.join(format!("azlin-data{id}")),
            index: None,
            tag: String::new(),
        })
        .collect()
}

pub(super) fn open(root: &Path, ids: &[u32], cfg: ShardConfig) -> ShardStore {
    ShardStore::open(specs(root, ids), key(), Arc::new(Faults::default()), cfg).unwrap()
}

/// The tests' placement groups: the first two bytes of the chunk id. The store takes the PG it is
/// given; the map's placement computes the real one.
pub(super) fn pg_of(chunk: &[u8; 16]) -> u32 {
    u32::from(chunk[0]) | (u32::from(chunk[1] & 0x3f) << 8)
}

pub(super) fn chunk(n: u32) -> [u8; 16] {
    let h = blake3::hash(&n.to_le_bytes());
    let mut c = [0u8; 16];
    c.copy_from_slice(&h.as_bytes()[..16]);
    c
}

/// A shard's bytes, made from its chunk and position, so a reader can tell them from any others.
pub(super) fn payload(chunk: &[u8; 16], pos: u8, len: usize) -> Vec<u8> {
    let mut h = blake3::Hasher::new();
    h.update(chunk);
    h.update(&[pos]);
    let mut out = vec![0u8; len];
    h.finalize_xof().fill(&mut out);
    out
}

pub(super) fn put_req(disk: u32, chunk: [u8; 16], pos: u8, bytes: &[u8]) -> PutShard {
    PutShard {
        from: 9,
        disk,
        key: ShardKey {
            pg: pg_of(&chunk),
            chunk,
            pos,
        },
        bucket: 4,
        epoch: 21,
        k: 4,
        m: 2,
        blake3: *blake3::hash(bytes).as_bytes(),
        chunk_len: (4 * bytes.len()) as u32,
        chunk_blake3: [3; 32],
    }
}

pub(super) async fn put(
    store: &ShardStore,
    disk: u32,
    chunk: [u8; 16],
    pos: u8,
    len: usize,
) -> Receipt {
    let bytes = payload(&chunk, pos, len);
    let req = put_req(disk, chunk, pos, &bytes);
    store.put(&req, Bytes::from(bytes)).await.unwrap()
}

pub(super) fn skey(chunk: [u8; 16], pos: u8) -> ShardKey {
    ShardKey {
        pg: pg_of(&chunk),
        chunk,
        pos,
    }
}

#[tokio::test]
async fn a_put_is_durable_and_answered_with_a_receipt_the_node_key_verifies() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path(), &[1], cfg());
    let c = chunk(1);
    let r = put(&store, 1, c, 2, 30_000).await;
    assert_eq!(
        (r.epoch, r.bucket, r.chunk, r.pos, r.disk),
        (21, 4, c, 2, 1)
    );
    let bytes = payload(&c, 2, 30_000);
    assert_eq!(r.len, 30_000);
    assert_eq!(r.blake3, *blake3::hash(&bytes).as_bytes());
    assert_eq!(r.verify(&key().verifying_key()), Ok(()));
    let (info, got) = store.get(Some(1), &skey(c, 2), None).await.unwrap();
    assert_eq!(&got[..], &bytes[..]);
    assert_eq!(
        (info.disk, info.bucket, info.epoch, info.k, info.m),
        (1, 4, 21, 4, 2)
    );
    assert_eq!(
        info.chunk_blake3,
        Some([3; 32]),
        "a whole read has the chunk's hash"
    );
    assert_eq!(info.chunk_len, Some(120_000));
    let any = store.get(None, &skey(c, 2), None).await.unwrap();
    assert_eq!(any.0.disk, 1, "found without naming the disk");
    let has = store.has(None, &skey(c, 2)).await.unwrap().unwrap();
    assert!(has.same_shard(&r), "has answers with a fresh receipt");
    assert!(store.has(None, &skey(c, 3)).await.unwrap().is_none());
    let missing = store.get(Some(1), &skey(c, 3), None).await;
    assert!(matches!(missing, Err(GetError::Missing)), "{missing:?}");
}

#[tokio::test]
async fn a_repeat_with_the_same_bytes_gets_its_receipt_again_and_other_bytes_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path(), &[1], cfg());
    let c = chunk(2);
    let first = put(&store, 1, c, 0, 5000).await;
    let bytes = payload(&c, 0, 5000);
    let mut again = put_req(1, c, 0, &bytes);
    again.epoch = 22;
    let second = store.put(&again, Bytes::from(bytes)).await.unwrap();
    assert!(second.same_shard(&first), "the same receipt");
    assert_eq!(
        second.epoch, 21,
        "the epoch the shard was first placed under"
    );
    let other = payload(&c, 9, 5000);
    let refused = store
        .put(&put_req(1, c, 0, &other), Bytes::from(other))
        .await;
    match refused {
        Err(PutError::Conflict(h)) => assert_eq!(h, first.blake3, "the hash it holds"),
        e => panic!("{e:?}"),
    }
    let dump = String::from_utf8(store.index_dump(1).await.unwrap()).unwrap();
    assert_eq!(dump.matches("shard ").count(), 1, "one needle:\n{dump}");
}

#[tokio::test]
async fn a_put_that_does_not_match_its_claims_is_refused_before_anything_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path(), &[1], cfg());
    let c = chunk(3);
    let bytes = payload(&c, 0, 1000);
    let mut wrong_hash = put_req(1, c, 0, &bytes);
    wrong_hash.blake3 = [0; 32];
    let r = store.put(&wrong_hash, Bytes::from(bytes.clone())).await;
    assert!(matches!(r, Err(PutError::Bad(_))), "{r:?}");
    let mut bad_code = put_req(1, c, 0, &bytes);
    bad_code.k = 0;
    let r = store.put(&bad_code, Bytes::from(bytes.clone())).await;
    assert!(matches!(r, Err(PutError::Bad(_))), "{r:?}");
    let mut outside = put_req(1, c, 6, &bytes);
    outside.key.pos = 6;
    let r = store.put(&outside, Bytes::from(bytes.clone())).await;
    assert!(
        matches!(r, Err(PutError::Bad(_))),
        "position 6 of a 4+2 code: {r:?}"
    );
    let r = store
        .put(&put_req(5, c, 0, &bytes), Bytes::from(bytes))
        .await;
    assert!(matches!(r, Err(PutError::UnknownDisk)), "{r:?}");
    let dump = String::from_utf8(store.index_dump(1).await.unwrap()).unwrap();
    assert!(!dump.contains("shard "), "nothing written:\n{dump}");
}

#[tokio::test]
async fn shards_fill_volumes_one_after_another_and_all_read_back() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path(), &[1], cfg());
    let mut receipts = Vec::new();
    for i in 0..30 {
        receipts.push(put(&store, 1, chunk(100 + i), 1, 20_000).await);
    }
    let vols = volume::volume_numbers(&volume::shard_dir(&dir.path().join("azlin-data1"))).unwrap();
    assert!(vols.len() >= 2, "volumes rotate at 256 KiB: {vols:?}");
    for (i, r) in receipts.iter().enumerate() {
        let (_, got) = store.get(Some(1), &skey(r.chunk, 1), None).await.unwrap();
        assert_eq!(&got[..], &payload(&chunk(100 + i as u32), 1, 20_000)[..]);
    }
}

#[tokio::test]
async fn a_deleted_shard_is_gone_and_stays_gone_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let c = chunk(4);
    {
        let store = open(dir.path(), &[1], cfg());
        put(&store, 1, c, 0, 3000).await;
        put(&store, 1, chunk(5), 0, 3000).await;
        assert!(store.delete(1, &skey(c, 0)).await.unwrap(), "killed");
        assert!(
            !store.delete(1, &skey(c, 0)).await.unwrap(),
            "nothing left to kill"
        );
        let gone = store.get(Some(1), &skey(c, 0), None).await;
        assert!(matches!(gone, Err(GetError::Missing)), "{gone:?}");
    }
    let store = open(dir.path(), &[1], cfg());
    assert!(store.has(Some(1), &skey(c, 0)).await.unwrap().is_none());
    assert!(store
        .has(Some(1), &skey(chunk(5), 0))
        .await
        .unwrap()
        .is_some());
    let again = put(&store, 1, c, 0, 3000).await;
    assert_eq!(again.chunk, c, "a deleted shard may be written again");
}

/// The per-disk index is only a cache of the needle headers: deleted with all its files, it is
/// rebuilt from the volumes, row for row, with the same digests and volume counts.
#[tokio::test]
async fn the_index_rebuilds_byte_identically_from_the_needles() {
    let dir = tempfile::tempdir().unwrap();
    let before = {
        let store = open(dir.path(), &[1], cfg());
        for i in 0..40u32 {
            let len = 1000 + (i as usize * 7919) % 70_000;
            put(&store, 1, chunk(200 + i), (i % 6) as u8, len).await;
        }
        for i in [3u32, 9, 17, 31] {
            let k = skey(chunk(200 + i), (i % 6) as u8);
            assert!(store.delete(1, &k).await.unwrap());
        }
        put(&store, 1, chunk(209), 3, 4444).await;
        store.index_dump(1).await.unwrap()
    };
    let shards = dir.path().join("azlin-data1").join(volume::SHARD_DIR);
    for name in ["index.db", "index.db-wal", "index.db-shm"] {
        let _ = std::fs::remove_file(shards.join(name));
    }
    let store = open(dir.path(), &[1], cfg());
    let after = store.index_dump(1).await.unwrap();
    assert_eq!(
        String::from_utf8_lossy(&after),
        String::from_utf8_lossy(&before),
        "the rebuilt index"
    );
    let (_, got) = store
        .get(Some(1), &skey(chunk(209), 3), None)
        .await
        .unwrap();
    assert_eq!(&got[..], &payload(&chunk(209), 3, 4444)[..]);
}

#[tokio::test]
async fn a_corrupt_needle_is_found_on_read_and_the_other_shards_still_read() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (chunk(6), chunk(7));
    {
        let store = open(dir.path(), &[1], cfg());
        put(&store, 1, a, 0, 200_000).await;
        put(&store, 1, b, 0, 1000).await;
        let (path, offset, _) = store.locate(1, &skey(a, 0)).await.unwrap();
        use std::io::{Seek, SeekFrom, Write};
        let mut f = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        let at = offset + azlin_proto::needle::shard_payload_at(200_000) + 70_000;
        f.seek(SeekFrom::Start(at)).unwrap();
        f.write_all(b"rot").unwrap();
        let (_, fine) = store
            .get(Some(1), &skey(a, 0), Some((10, 100)))
            .await
            .unwrap();
        assert_eq!(
            &fine[..],
            &payload(&a, 0, 200_000)[10..110],
            "block 0 is intact"
        );
        let block = store.get(Some(1), &skey(a, 0), Some((65_536, 100))).await;
        assert!(
            matches!(block, Err(GetError::Corrupt)),
            "block 1: {block:?}"
        );
        let (_, other) = store.get(Some(1), &skey(b, 0), None).await.unwrap();
        assert_eq!(
            &other[..],
            &payload(&b, 0, 1000)[..],
            "the other shard reads whole"
        );
    }
    let shards = dir.path().join("azlin-data1").join(volume::SHARD_DIR);
    for name in ["index.db", "index.db-wal", "index.db-shm"] {
        let _ = std::fs::remove_file(shards.join(name));
    }
    let store = open(dir.path(), &[1], cfg());
    let rebuilt = store.get(Some(1), &skey(a, 0), None).await;
    assert!(
        matches!(rebuilt, Err(GetError::Missing)),
        "a rebuild checks the newest volumes and leaves a broken shard out: {rebuilt:?}"
    );
    let (_, other) = store.get(Some(1), &skey(b, 0), None).await.unwrap();
    assert_eq!(
        &other[..],
        &payload(&b, 0, 1000)[..],
        "the rebuilt index serves the sound shard byte for byte"
    );
}

/// Small files live in 4 MiB pack objects. Reading one is a few KiB of one data shard: one read of
/// one 64 KiB block on one disk, and no decoding while the data shards are healthy.
#[tokio::test]
async fn a_small_range_read_touches_one_shard_on_one_disk() {
    let dir = tempfile::tempdir().unwrap();
    let mut c = cfg();
    c.volume_bytes = 8 << 20;
    let store = open(dir.path(), &[1, 2, 3, 4, 5, 6], c);
    let data = payload(&[1; 16], 0, 4 << 20);
    let layout = crate::s3d::ec::Layout::new(4, 2);
    let shards = crate::s3d::ec::encode(layout, &data).unwrap();
    let id = chunk(8);
    for (pos, shard) in shards.iter().enumerate() {
        let mut req = put_req(pos as u32 + 1, id, pos as u8, shard);
        req.chunk_len = data.len() as u32;
        store.put(&req, Bytes::from(shard.clone())).await.unwrap();
    }
    let (off, len) = ((3 << 19) as u32, 10_000u32);
    let ranges = data_ranges(data.len() as u32, 4, off, len);
    assert_eq!(ranges.len(), 1, "inside one data shard");
    let r = ranges[0];
    let disk = u32::from(r.pos) + 1;
    let (_, got) = store
        .get(Some(disk), &skey(id, r.pos), Some((r.offset, r.len)))
        .await
        .unwrap();
    assert_eq!(&got[..], &data[off as usize..(off + len) as usize]);
    for s in store.stats() {
        if s.disk == disk {
            assert_eq!((s.read.reads, s.read.preads), (1, 1), "disk {}", s.disk);
            assert_eq!(s.read.bytes, ByteSize::new(65_536), "one block");
        } else {
            assert_eq!(s.read.reads, 0, "disk {} is not touched", s.disk);
        }
    }
}

#[tokio::test]
async fn shards_of_a_pg_are_listed_in_chunk_order_with_their_digest() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path(), &[1], cfg());
    let mut ids = Vec::new();
    for i in 0..5u8 {
        let mut c = [0u8; 16];
        c[0] = 0x21;
        c[1] = 0x01;
        c[2] = 50 - i;
        ids.push(c);
        put(&store, 1, c, 0, 2000).await;
    }
    put(&store, 1, chunk(9), 0, 2000).await;
    let pg = pg_of(&ids[0]);
    let page = store.list_pg(1, pg, None, 3).await.unwrap();
    let got: Vec<u8> = page.entries.iter().map(|e| e.chunk[2]).collect();
    assert_eq!(got, vec![46, 47, 48]);
    assert!(page.more);
    let last = page.entries.last().map(|e| (e.chunk, e.pos));
    let rest = store.list_pg(1, pg, last, 3).await.unwrap();
    assert_eq!(rest.entries.len(), 2);
    assert!(!rest.more);
    let mut want = PgDigest::default();
    for c in &ids {
        want.add(c);
    }
    assert_eq!(store.digest(1, pg).await.unwrap(), want);
}

/// Each disk takes at most its queue of bytes; past that a put waits a moment and is then told
/// to go elsewhere, so a slow disk cannot fill the server's memory.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn writes_beyond_a_disk_s_queue_are_answered_busy_and_its_memory_stays_bounded() {
    let dir = tempfile::tempdir().unwrap();
    let mut c = cfg();
    c.volume_bytes = 16 << 20;
    c.queue_bytes = 1 << 20;
    c.queue_wait = Duration::from_millis(50);
    let store = Arc::new(open(dir.path(), &[1], c));
    let slow = DiskFault {
        slow_io_ms: Some(Millis::new(300)),
        ..Default::default()
    };
    store.faults().set("azlin-data1", slow);
    let tasks: Vec<_> = (0..30u32)
        .map(|i| {
            let store = store.clone();
            tokio::spawn(async move {
                let id = chunk(300 + i);
                let bytes = payload(&id, 0, 100_000);
                let req = put_req(1, id, 0, &bytes);
                store.put(&req, Bytes::from(bytes)).await
            })
        })
        .collect();
    let mut busy = 0;
    let mut stored = Vec::new();
    for (i, t) in tasks.into_iter().enumerate() {
        match t.await.unwrap() {
            Ok(_) => stored.push(chunk(300 + i as u32)),
            Err(PutError::Busy(_)) => busy += 1,
            Err(e) => panic!("{e:?}"),
        }
    }
    // the disk's own high-water mark: no sample can miss a moment (TESTREVIEW27
    // shard/tests.rs:415)
    let peak = store.stats()[0].queued_peak_bytes;
    assert!(peak > ByteSize::new(0), "the mark counts the puts");
    assert!(
        peak <= ByteSize::new(1 << 20),
        "at most the queue's bytes wait: {peak:?}"
    );
    assert!(busy > 0, "past the queue a put is told to go elsewhere");
    assert!(!stored.is_empty());
    // every put that was answered Ok reads back as it was sent
    store.faults().clear();
    for id in &stored {
        let (_, got) = store.get(Some(1), &skey(*id, 0), None).await.unwrap();
        assert_eq!(
            &got[..],
            &payload(id, 0, 100_000)[..],
            "{}",
            azlin_proto::hex(id)
        );
    }
}

#[tokio::test]
async fn a_disk_whose_writes_fail_takes_no_more_shards_but_still_serves_reads() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path(), &[1], cfg());
    let c = chunk(10);
    put(&store, 1, c, 0, 1000).await;
    let fail = DiskFault {
        fail_writes: true,
        ..Default::default()
    };
    store.faults().set("azlin-data1", fail);
    let id = chunk(11);
    let bytes = payload(&id, 0, 1000);
    let r = store
        .put(&put_req(1, id, 0, &bytes), Bytes::from(bytes.clone()))
        .await;
    assert!(matches!(r, Err(PutError::Busy(_))), "{r:?}");
    store.faults().clear();
    let r = store
        .put(&put_req(1, id, 0, &bytes), Bytes::from(bytes))
        .await;
    assert!(
        matches!(r, Err(PutError::Busy(_))),
        "failed until the operator acts: {r:?}"
    );
    assert!(store.stats()[0].failed);
    let (_, got) = store.get(Some(1), &skey(c, 0), None).await.unwrap();
    assert_eq!(
        &got[..],
        &payload(&c, 0, 1000)[..],
        "what it holds is still read"
    );
}

/// A chaos test's `mark_disk_failed` marks the shard disk failed the way a failed write does,
/// so the PG engine takes it out at once instead of after the next write to it.
#[tokio::test]
async fn a_disk_a_test_marks_failed_takes_no_more_shards_and_still_serves_reads() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path(), &[1, 2], cfg());
    let c = chunk(20);
    put(&store, 1, c, 0, 1000).await;
    assert!(store.mark_failed("azlin-data1"));
    assert!(!store.mark_failed("azlin-data9"), "no such disk");
    let failed: Vec<u32> = store
        .stats()
        .iter()
        .filter(|s| s.failed)
        .map(|s| s.disk)
        .collect();
    assert_eq!(failed, vec![1]);
    let id = chunk(21);
    let bytes = payload(&id, 0, 1000);
    let r = store
        .put(&put_req(1, id, 0, &bytes), Bytes::from(bytes))
        .await;
    assert!(r.is_err(), "{r:?}");
    let (_, got) = store.get(Some(1), &skey(c, 0), None).await.unwrap();
    assert_eq!(&got[..], &payload(&c, 0, 1000)[..]);
}

#[tokio::test]
async fn a_disk_opened_under_another_map_id_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    {
        let store = open(dir.path(), &[1], cfg());
        put(&store, 1, chunk(12), 0, 1000).await;
    }
    let moved = vec![DiskSpec {
        id: 2,
        dir: dir.path().join("azlin-data1"),
        index: None,
        tag: String::new(),
    }];
    let r = ShardStore::open(moved, key(), Arc::new(Faults::default()), cfg());
    assert!(
        r.is_err(),
        "map disk 1's shards must never be served as disk 2's"
    );
    let none = ShardStore::open(vec![], key(), Arc::new(Faults::default()), cfg()).unwrap();
    assert!(
        none.disk_ids().is_empty(),
        "a server with no disks in the map yet"
    );
}

#[tokio::test]
async fn the_index_may_live_on_another_device_than_its_disk() {
    let dir = tempfile::tempdir().unwrap();
    let ssd = tempfile::tempdir().unwrap();
    let spec = vec![DiskSpec {
        id: 1,
        dir: dir.path().join("azlin-data1"),
        index: Some(ssd.path().join("disk1.db")),
        tag: String::new(),
    }];
    let store = ShardStore::open(spec, key(), Arc::new(Faults::default()), cfg()).unwrap();
    put(&store, 1, chunk(13), 0, 1000).await;
    assert!(ssd.path().join("disk1.db").exists());
    let on_disk = dir
        .path()
        .join("azlin-data1")
        .join(volume::SHARD_DIR)
        .join("index.db");
    assert!(!on_disk.exists());
}

fn on_ssd(root: &Path, ssd: &Path) -> Vec<DiskSpec> {
    vec![DiskSpec {
        id: 1,
        dir: root.join("azlin-data1"),
        index: Some(ssd.join("disk1.db")),
        tag: String::new(),
    }]
}

fn lose_ssd(ssd: &Path) {
    for name in ["disk1.db", "disk1.db-wal", "disk1.db-shm"] {
        let _ = std::fs::remove_file(ssd.join(name));
    }
}

/// The indexes live on the server's one SSD. When it dies, every disk's index comes back from its
/// copy on the disk itself and the volumes written since: minutes, where a scan of a full 16 TB
/// disk takes about a day.
#[tokio::test]
async fn an_index_lost_with_the_ssd_comes_back_from_its_copy_and_the_volumes_written_since() {
    let dir = tempfile::tempdir().unwrap();
    let ssd = tempfile::tempdir().unwrap();
    let open_ssd = || {
        ShardStore::open(
            on_ssd(dir.path(), ssd.path()),
            key(),
            Arc::new(Faults::default()),
            cfg(),
        )
        .unwrap()
    };
    let before = {
        let store = open_ssd();
        assert_eq!(store.stats()[0].opened, Opened::Rebuilt, "a new disk");
        for i in 0..20u32 {
            put(&store, 1, chunk(400 + i), 0, 9000 + i as usize * 1000).await;
        }
        let copied = store.copy_index(1).await.unwrap();
        assert!(copied > 0);
        for i in 20..40u32 {
            put(&store, 1, chunk(400 + i), 0, 9000 + i as usize * 1000).await;
        }
        for i in [2u32, 25] {
            assert!(store.delete(1, &skey(chunk(400 + i), 0)).await.unwrap());
        }
        store.index_dump(1).await.unwrap()
    };
    {
        let store = open_ssd();
        assert_eq!(
            store.stats()[0].opened,
            Opened::Kept,
            "a clean restart keeps it"
        );
    }
    lose_ssd(ssd.path());
    let store = open_ssd();
    assert_eq!(store.stats()[0].opened, Opened::FromCopy);
    let after = store.index_dump(1).await.unwrap();
    assert_eq!(
        String::from_utf8_lossy(&after),
        String::from_utf8_lossy(&before)
    );
    let (_, got) = store
        .get(Some(1), &skey(chunk(439), 0), None)
        .await
        .unwrap();
    assert_eq!(
        &got[..],
        &payload(&chunk(439), 0, 9000 + 39 * 1000)[..],
        "written after the copy"
    );
}

#[tokio::test]
async fn a_broken_index_copy_is_not_used_and_the_index_is_rebuilt_from_the_volumes() {
    let dir = tempfile::tempdir().unwrap();
    let ssd = tempfile::tempdir().unwrap();
    let open_ssd = || {
        ShardStore::open(
            on_ssd(dir.path(), ssd.path()),
            key(),
            Arc::new(Faults::default()),
            cfg(),
        )
        .unwrap()
    };
    let before = {
        let store = open_ssd();
        for i in 0..10u32 {
            put(&store, 1, chunk(500 + i), 1, 7000).await;
        }
        store.copy_index(1).await.unwrap();
        store.index_dump(1).await.unwrap()
    };
    let copy = dir
        .path()
        .join("azlin-data1")
        .join(volume::SHARD_DIR)
        .join(INDEX_COPY);
    std::fs::write(&copy, vec![0x77; 20_000]).unwrap();
    lose_ssd(ssd.path());
    let store = open_ssd();
    assert_eq!(store.stats()[0].opened, Opened::Rebuilt);
    let after = store.index_dump(1).await.unwrap();
    assert_eq!(
        String::from_utf8_lossy(&after),
        String::from_utf8_lossy(&before)
    );
}

// ---- kill -9 during group commits ----------------------------------------------------------------

const CRASH_DIR: &str = "AZLIN_SHARD_CRASH_DIR";
const CRASH_ROUND: &str = "AZLIN_SHARD_CRASH_ROUND";

fn crash_cfg() -> ShardConfig {
    let mut c = cfg();
    c.volume_bytes = 1 << 20;
    c
}

/// The child of the crash test: writes shards from 16 tasks on 2 disks until it is killed, and
/// prints each receipt the moment it has it. Without the environment variable it does nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "run by kill_9_during_group_commits_loses_no_receipted_shard"]
async fn crash_child_writes_shards_until_killed() {
    let Ok(root) = std::env::var(CRASH_DIR) else {
        return;
    };
    let round: u32 = std::env::var(CRASH_ROUND).unwrap().parse().unwrap();
    let store = Arc::new(open(Path::new(&root), &[1, 2], crash_cfg()));
    let out = Arc::new(std::sync::Mutex::new(std::io::stdout()));
    let tasks: Vec<_> = (0..16u32)
        .map(|t| {
            let (store, out) = (store.clone(), out.clone());
            tokio::spawn(async move {
                for n in 0..100_000u32 {
                    let id = chunk(round * 10_000_000 + t * 100_000 + n);
                    let len = 1 + (blake3::hash(&id).as_bytes()[0] as usize) * 700;
                    let bytes = payload(&id, (n % 6) as u8, len);
                    let req = put_req(1 + (n % 2), id, (n % 6) as u8, &bytes);
                    if let Ok(r) = store.put(&req, Bytes::from(bytes)).await {
                        use std::io::Write;
                        let mut o = out.lock().unwrap();
                        writeln!(o, "RECEIPT {}", azlin_proto::hex(&r.encode())).unwrap();
                        o.flush().unwrap();
                    }
                }
            })
        })
        .collect();
    for t in tasks {
        let _ = t.await;
    }
}

/// `kill -9` while 16 writers keep the group commits busy, four times in a row on the same disks:
/// every shard a receipt was printed for is there afterwards, with its bytes, and the index the
/// restarts recovered equals one rebuilt from the needles.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn kill_9_during_group_commits_loses_no_receipted_shard() {
    use std::io::BufRead;
    let dir = tempfile::tempdir().unwrap();
    let exe = std::env::current_exe().unwrap();
    let mut receipts: Vec<Receipt> = Vec::new();
    for round in 0..4u32 {
        let mut child = std::process::Command::new(&exe)
            .args([
                "--exact",
                "s3d::store::shard::tests::crash_child_writes_shards_until_killed",
                "--ignored",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(CRASH_DIR, dir.path())
            .env(CRASH_ROUND, round.to_string())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, rx) = std::sync::mpsc::channel::<Receipt>();
        let lines = std::thread::spawn(move || {
            for line in std::io::BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if let Some(hex) = line.strip_prefix("RECEIPT ") {
                    let bytes = azlin_proto::hex_decode(hex).unwrap();
                    let _ = tx.send(Receipt::decode(&bytes).unwrap());
                }
            }
        });
        let want = 40 + 25 * round as usize;
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        let mut seen = 0;
        while seen < want && std::time::Instant::now() < deadline {
            if let Ok(r) = rx.recv_timeout(Duration::from_millis(100)) {
                receipts.push(r);
                seen += 1;
            }
        }
        child.kill().unwrap();
        child.wait().unwrap();
        lines.join().unwrap();
        receipts.extend(rx.try_iter());
        assert!(seen >= want, "round {round}: only {seen} receipts in 60 s");

        let store = open(dir.path(), &[1, 2], crash_cfg());
        for r in &receipts {
            assert_eq!(r.verify(&key().verifying_key()), Ok(()));
            let k = skey(r.chunk, r.pos);
            let got = store.get(Some(r.disk), &k, None).await;
            let (_, bytes) = got.unwrap_or_else(|e| panic!("round {round}: {r:?} lost: {e:?}"));
            assert_eq!(*blake3::hash(&bytes).as_bytes(), r.blake3);
            assert_eq!(&bytes[..], &payload(&r.chunk, r.pos, r.len as usize)[..]);
        }
    }
    let store = open(dir.path(), &[1, 2], crash_cfg());
    let live = [
        store.index_dump(1).await.unwrap(),
        store.index_dump(2).await.unwrap(),
    ];
    drop(store);
    for d in [1, 2] {
        let shards = dir
            .path()
            .join(format!("azlin-data{d}"))
            .join(volume::SHARD_DIR);
        for name in ["index.db", "index.db-wal", "index.db-shm"] {
            let _ = std::fs::remove_file(shards.join(name));
        }
    }
    let store = open(dir.path(), &[1, 2], crash_cfg());
    for (i, d) in [1u32, 2].iter().enumerate() {
        let rebuilt = store.index_dump(*d).await.unwrap();
        assert_eq!(
            String::from_utf8_lossy(&rebuilt),
            String::from_utf8_lossy(&live[i]),
            "disk {d}: the index the restarts kept equals the rebuilt one"
        );
    }
}

// ---- the fault layer on the shard store ------------------------------------------------------

/// One lying disk: its fdatasync says yes and does nothing, so a power cut takes a shard it had
/// already receipted. The store reopens without it and what came before the lie is intact. This
/// is why the ack rule wants 5 receipts on 5 different disks: one lying disk loses one shard of a
/// chunk, never the chunk.
#[tokio::test]
async fn a_lying_fsync_loses_receipted_shards_at_a_power_cut_and_the_disk_reopens_without_them() {
    let dir = tempfile::tempdir().unwrap();
    let before = chunk(40);
    let lost = chunk(41);
    {
        let store = open(dir.path(), &[1], cfg());
        put(&store, 1, before, 0, 20_000).await;
        let lie = DiskFault {
            lying_fsync: true,
            ..Default::default()
        };
        store.faults().set("azlin-data1", lie);
        let r = put(&store, 1, lost, 0, 20_000).await;
        assert_eq!(
            r.verify(&key().verifying_key()),
            Ok(()),
            "receipted under the lie"
        );
        let cuts = store.faults().power_cut(&PowerCut::default());
        assert!(
            !cuts.is_empty(),
            "the tail the disk lied about is cut: {cuts:?}"
        );
    }
    let store = open(dir.path(), &[1], cfg());
    let (_, got) = store.get(Some(1), &skey(before, 0), None).await.unwrap();
    assert_eq!(
        &got[..],
        &payload(&before, 0, 20_000)[..],
        "the shard from before the lie is intact"
    );
    let gone = store.get(Some(1), &skey(lost, 0), None).await;
    assert!(
        matches!(gone, Err(GetError::Missing) | Err(GetError::Corrupt)),
        "an index entry past the volume's end is a missing shard, not an I/O error: {gone:?}"
    );
}

/// A write that lands only in part fails its put and the disk; after a reopen the torn needle is
/// never served and the disk takes shards again.
#[tokio::test]
async fn a_torn_shard_write_fails_the_put_and_is_never_served_after_a_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let whole = chunk(42);
    let torn = chunk(43);
    {
        let store = open(dir.path(), &[1], cfg());
        put(&store, 1, whole, 0, 9_000).await;
        let tear = DiskFault {
            torn_write: Some(TornWrite {
                after_writes: 0,
                keep_bytes: Some(ByteSize::new(300)),
                crash: false,
            }),
            ..Default::default()
        };
        store.faults().set("azlin-data1", tear);
        let bytes = payload(&torn, 0, 9_000);
        let r = store
            .put(&put_req(1, torn, 0, &bytes), Bytes::from(bytes))
            .await;
        assert!(matches!(r, Err(PutError::Busy(_))), "{r:?}");
        assert!(store.stats()[0].failed, "a failed write fails the disk");
    }
    let store = open(dir.path(), &[1], cfg());
    let (_, got) = store.get(Some(1), &skey(whole, 0), None).await.unwrap();
    assert_eq!(&got[..], &payload(&whole, 0, 9_000)[..]);
    let r = store.get(Some(1), &skey(torn, 0), None).await;
    assert!(
        matches!(r, Err(GetError::Missing) | Err(GetError::Corrupt)),
        "{r:?}"
    );
    put(&store, 1, chunk(44), 0, 9_000).await;
}

/// A crash between a batch's sync and its answers: no receipt went out, but the shard is on
/// the disk. After the restart the writer's retry of the same shard gets its receipt and the
/// same bytes, so a crash there costs a retry, never the shard.
#[tokio::test]
async fn a_crash_after_the_sync_and_before_the_answer_costs_a_retry_never_the_shard() {
    let dir = tempfile::tempdir().unwrap();
    let id = chunk(45);
    {
        let store = open(dir.path(), &[1], cfg());
        let arm = CrashArm {
            point: "after_fsync".into(),
            after: 0,
        };
        store.faults().arm_crash(arm).unwrap();
        let bytes = payload(&id, 0, 5_000);
        let r = store
            .put(&put_req(1, id, 0, &bytes), Bytes::from(bytes))
            .await;
        assert!(r.is_err(), "no receipt for a batch that crashed: {r:?}");
    }
    let store = open(dir.path(), &[1], cfg());
    // there before any retry: the retry below writes it again if it were lost
    let held = store.has(Some(1), &skey(id, 0)).await.unwrap();
    assert!(held.is_some(), "the synced shard survived the crash");
    let (_, got) = store.get(Some(1), &skey(id, 0), None).await.unwrap();
    assert_eq!(
        &got[..],
        &payload(&id, 0, 5_000)[..],
        "with its bytes, before any retry"
    );
    let again = put(&store, 1, id, 0, 5_000).await;
    assert_eq!(
        again.blake3,
        *blake3::hash(&payload(&id, 0, 5_000)).as_bytes()
    );
    let (_, got) = store.get(Some(1), &skey(id, 0), None).await.unwrap();
    assert_eq!(&got[..], &payload(&id, 0, 5_000)[..]);
}

// ---- REVIEW28 B6-2: the ordinary batch's fdatasync -------------------------------------------------

/// "A receipt only after fdatasync" for the ordinary batch (REVIEW28 B6-2, K13). No other test can
/// see a missing sync: kill -9 leaves the page cache, the lying-fsync test writes its control shard
/// with tracking off, the crash-after-the-sync test reopens with no power cut, and R06's reopen
/// syncs the volume itself (recover.rs) before its cut. Here no disk lies and no crash is armed; the
/// fault layer only records each write no real sync has covered. With a receipt in hand nothing may
/// be recorded, and the power cut that follows must take nothing: the shard reads back after the
/// reopen. A writer that answers a batch it did not sync (a job kind that leaves `wrote` false,
/// `sync_via` dropped from `commit`, a sync that bypasses the fault layer) leaves the volume's tail
/// recorded: the first assertion fails.
#[tokio::test]
async fn a_receipted_shard_survives_a_power_cut_on_a_disk_that_does_not_lie() {
    let dir = tempfile::tempdir().unwrap();
    let faults = Arc::new(Faults::default());
    faults.set_track_unsynced(true);
    let id = chunk(70);
    {
        let store =
            ShardStore::open(specs(dir.path(), &[1]), key(), faults.clone(), cfg()).unwrap();
        let r = put(&store, 1, id, 0, 20_000).await;
        assert_eq!(r.verify(&key().verifying_key()), Ok(()));
        assert_eq!(
            faults.status().unsynced_files,
            0,
            "the receipt went out while a write of its batch was in the page cache only"
        );
        assert_eq!(
            faults.unsynced_at_answer(),
            0,
            "the receipt was answered while a write of its batch was not yet synced"
        );
        let cuts = faults.power_cut(&PowerCut::default());
        assert!(
            cuts.is_empty(),
            "the power cut found writes no fdatasync covered: {cuts:?}"
        );
    }
    // the power is back: a fresh fault layer, the disk as the cut left it
    let store = open(dir.path(), &[1], cfg());
    let (_, got) = store
        .get(Some(1), &skey(id, 0), None)
        .await
        .expect("a receipted shard survives the power cut");
    assert_eq!(&got[..], &payload(&id, 0, 20_000)[..]);
}

/// The same for a delete: its tombstone is a needle like any other, and a delete answered before
/// the batch's fdatasync is a shard of a deleted chunk that comes back with the power.
#[tokio::test]
async fn a_receipted_delete_survives_a_power_cut_on_a_disk_that_does_not_lie() {
    let dir = tempfile::tempdir().unwrap();
    let faults = Arc::new(Faults::default());
    faults.set_track_unsynced(true);
    let (gone, kept) = (chunk(71), chunk(72));
    {
        let store =
            ShardStore::open(specs(dir.path(), &[1]), key(), faults.clone(), cfg()).unwrap();
        put(&store, 1, gone, 0, 5_000).await;
        put(&store, 1, kept, 0, 5_000).await;
        assert!(store.delete(1, &skey(gone, 0)).await.unwrap(), "killed");
        assert_eq!(
            faults.status().unsynced_files,
            0,
            "the delete was answered before its tombstone was synced"
        );
        assert_eq!(
            faults.unsynced_at_answer(),
            0,
            "the delete was answered while its tombstone was not yet synced"
        );
        let cuts = faults.power_cut(&PowerCut::default());
        assert!(
            cuts.is_empty(),
            "the power cut found writes no fdatasync covered: {cuts:?}"
        );
    }
    let store = open(dir.path(), &[1], cfg());
    assert!(
        store.has(Some(1), &skey(gone, 0)).await.unwrap().is_none(),
        "the deleted shard came back with the power"
    );
    let (_, got) = store.get(Some(1), &skey(kept, 0), None).await.unwrap();
    assert_eq!(&got[..], &payload(&kept, 0, 5_000)[..]);
}

/// X-DELTA-NODE-DATA-25: a forget rewrites a needle's header (`void`) with a plain `pwrite` and
/// syncs it with a plain `fdatasync`, outside the fault layer, so no power cut, lying disk or write
/// error ever acted on it and the tracker could not see a void answered before its sync. The
/// rewrite is a write of the disk now: a power cut armed for the next write fires at it. RED by
/// reasoning: on the old code the armed cut waits for a write that never comes through the fault
/// layer, the forget is answered `Ok(true)`, and the assertion that it failed does not hold.
#[tokio::test]
async fn x_delta_node_data_25_the_void_rewrite_is_a_write_of_the_fault_layer() {
    let dir = tempfile::tempdir().unwrap();
    let faults = Arc::new(Faults::default());
    let store = ShardStore::open(specs(dir.path(), &[1]), key(), faults.clone(), cfg()).unwrap();
    let c = chunk(73);
    put(&store, 1, c, 0, 5_000).await;
    faults.arm_power_cut(PowerCut::default());
    let forgotten = store.forget(1, &skey(c, 0), None).await;
    assert!(
        forgotten.is_err(),
        "the cut armed for the next write did not meet the void rewrite: {forgotten:?}"
    );
}

/// X-DELTA-NODE-DATA-25 (the follow-up of REVIEW28 B6-2's void gap): a forget answered is a
/// void that was synced first. The tracker reads no unsynced file at the moment of the answer, a
/// power cut takes nothing, and after the reopen the shard is still absent while its neighbour
/// reads. A writer that answers a forget before it syncs the voided volume (the `voided` sync
/// dropped from `commit`, or taken through a plain `fdatasync`) leaves the volume's tail
/// recorded: the first assertion fails.
#[tokio::test]
async fn x_delta_node_data_25_a_forgotten_shard_stays_forgotten_after_a_power_cut() {
    let dir = tempfile::tempdir().unwrap();
    let faults = Arc::new(Faults::default());
    faults.set_track_unsynced(true);
    let (bad, kept) = (chunk(74), chunk(75));
    {
        let store =
            ShardStore::open(specs(dir.path(), &[1]), key(), faults.clone(), cfg()).unwrap();
        put(&store, 1, bad, 0, 5_000).await;
        put(&store, 1, kept, 0, 5_000).await;
        assert!(
            store.forget(1, &skey(bad, 0), None).await.unwrap(),
            "voided"
        );
        assert_eq!(
            faults.status().unsynced_files,
            0,
            "the forget was answered before the voided needle was synced"
        );
        assert_eq!(
            faults.unsynced_at_answer(),
            0,
            "the forget was answered while the voided needle was not yet synced"
        );
        let cuts = faults.power_cut(&PowerCut::default());
        assert!(
            cuts.is_empty(),
            "the power cut found writes no fdatasync covered: {cuts:?}"
        );
    }
    let store = open(dir.path(), &[1], cfg());
    assert!(
        store.has(Some(1), &skey(bad, 0)).await.unwrap().is_none(),
        "the forgotten shard came back with the power"
    );
    let (_, got) = store.get(Some(1), &skey(kept, 0), None).await.unwrap();
    assert_eq!(&got[..], &payload(&kept, 0, 5_000)[..]);
}

/// A read that hits a bad sector is an I/O error, never other bytes.
#[tokio::test]
async fn a_bad_sector_under_a_shard_is_an_error_never_other_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path(), &[1], cfg());
    let id = chunk(46);
    put(&store, 1, id, 0, 12_000).await;
    let bad = DiskFault {
        read_eio: Some(crate::s3d::store::faults::EioRule {
            ranges: vec![(0, 1 << 30)],
            ..Default::default()
        }),
        ..Default::default()
    };
    store.faults().set("azlin-data1", bad);
    let r = store.get(Some(1), &skey(id, 0), None).await;
    assert!(r.is_err(), "{r:?}");
    store.faults().clear();
    let (_, got) = store.get(Some(1), &skey(id, 0), None).await.unwrap();
    assert_eq!(&got[..], &payload(&id, 0, 12_000)[..]);
}

// ---- the burn-in gate ------------------------------------------------------------------------

const NODE: u64 = 7;

/// A disk spec named by `tag`, on a store that checks this node's burn-in markers.
fn gated(root: &Path, id: u32, tag: &str) -> ShardStore {
    let spec = vec![DiskSpec {
        id,
        dir: root.join(format!("azlin-data{id}")),
        index: None,
        tag: tag.into(),
    }];
    let cfg = ShardConfig {
        burnin: BurnInGate::Node(NODE),
        ..cfg()
    };
    ShardStore::open(spec, key(), Arc::new(Faults::default()), cfg).unwrap()
}

/// Writes the marker of a burn-in of `node` for `tag` with `result`, signed with `signer`.
fn mark(
    root: &Path,
    id: u32,
    node: u64,
    tag: &str,
    result: azlin_proto::inventory::BurnInResult,
    signer: &SigningKey,
) {
    use azlin_proto::disklife::burnin::{Marker, MARKER_FILE};
    let record = azlin_proto::inventory::BurnInRecord {
        serial: "ZL2ABC12".into(),
        tag: tag.into(),
        model: "WDC WUH721816ALE6L4".into(),
        capacity_bytes: 16_000_000_000_000,
        node_id: node,
        run_id: "br_test".into(),
        started_at: 1000,
        finished_at: 300_000,
        result,
        smart_before: Default::default(),
        smart_after: Default::default(),
        reason: String::new(),
    };
    let sig = azlin_proto::keys::ed::sign_b64(signer, &record.msg());
    let m = Marker { v: 1, record, sig };
    let dir = root.join(format!("azlin-data{id}"));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(MARKER_FILE), serde_json::to_vec(&m).unwrap()).unwrap();
}

async fn try_put(store: &ShardStore, disk: u32, n: u32) -> Result<Receipt, PutError> {
    let c = chunk(n);
    let bytes = payload(&c, 0, 4096);
    store
        .put(&put_req(disk, c, 0, &bytes), Bytes::from(bytes))
        .await
}

#[tokio::test]
async fn a_disk_this_node_never_burned_in_takes_no_shards() {
    let dir = tempfile::tempdir().unwrap();
    let store = gated(dir.path(), 1, "aaaabbbbccccdddd");
    let r = try_put(&store, 1, 1).await;
    assert!(matches!(r, Err(PutError::NotBurnedIn(_))), "{r:?}");
    let why = store.burnin_refusal(1).unwrap();
    assert!(why.contains("burn-in"), "{why}");
    let stats = store.stats();
    assert_eq!(stats[0].burnin.as_deref(), Some(why.as_str()));
    // the burn-in passes and leaves its marker: the disk takes shards without a restart
    mark(
        dir.path(),
        1,
        NODE,
        "aaaabbbbccccdddd",
        azlin_proto::inventory::BurnInResult::Passed,
        &key(),
    );
    assert_eq!(store.recheck_burnin(1), None);
    try_put(&store, 1, 1).await.unwrap();
    assert_eq!(store.stats()[0].burnin, None);
}

#[tokio::test]
async fn a_marker_of_another_node_disk_key_or_a_failed_run_does_not_count() {
    use azlin_proto::inventory::BurnInResult::{Failed, Passed};
    let other = SigningKey::from_bytes(&[8; 32]);
    let cases: [(u64, &str, azlin_proto::inventory::BurnInResult, &SigningKey); 4] = [
        (8, "aaaabbbbccccdddd", Passed, &key()),
        (NODE, "ffffffffffffffff", Passed, &key()),
        (NODE, "aaaabbbbccccdddd", Passed, &other),
        (NODE, "aaaabbbbccccdddd", Failed, &key()),
    ];
    for (node, tag, result, signer) in cases {
        let dir = tempfile::tempdir().unwrap();
        mark(dir.path(), 1, node, tag, result, signer);
        let store = gated(dir.path(), 1, "aaaabbbbccccdddd");
        assert!(
            store.burnin_refusal(1).is_some(),
            "node {node}, tag {tag}, {result:?}"
        );
        assert!(matches!(
            try_put(&store, 1, 2).await,
            Err(PutError::NotBurnedIn(_))
        ));
    }
}

#[tokio::test]
async fn a_marker_removed_by_a_new_burn_in_closes_the_disk_again() {
    let dir = tempfile::tempdir().unwrap();
    mark(
        dir.path(),
        1,
        NODE,
        "aaaabbbbccccdddd",
        azlin_proto::inventory::BurnInResult::Passed,
        &key(),
    );
    let store = gated(dir.path(), 1, "aaaabbbbccccdddd");
    try_put(&store, 1, 3).await.unwrap();
    std::fs::remove_file(
        dir.path()
            .join("azlin-data1")
            .join(azlin_proto::disklife::burnin::MARKER_FILE),
    )
    .unwrap();
    assert!(store.recheck_burnin(1).is_some());
    assert!(matches!(
        try_put(&store, 1, 4).await,
        Err(PutError::NotBurnedIn(_))
    ));
}

/// A disk taken out of service (a compaction) and attached again is judged by its marker as when
/// the store opened: a burned-in disk takes shards again at once, and one whose marker went away
/// meanwhile takes none.
#[tokio::test]
async fn a_disk_attached_again_after_a_detach_is_judged_by_its_marker_again() {
    use azlin_proto::disklife::burnin::MARKER_FILE;
    let dir = tempfile::tempdir().unwrap();
    let tag = "aaaabbbbccccdddd";
    mark(
        dir.path(),
        1,
        NODE,
        tag,
        azlin_proto::inventory::BurnInResult::Passed,
        &key(),
    );
    let store = gated(dir.path(), 1, tag);
    try_put(&store, 1, 1).await.unwrap();
    let spec = store.spec(1).unwrap();
    drop(store.detach(1).unwrap());
    store.attach(&spec).unwrap();
    assert_eq!(store.burnin_refusal(1), None);
    try_put(&store, 1, 2).await.unwrap();
    drop(store.detach(1).unwrap());
    std::fs::remove_file(dir.path().join("azlin-data1").join(MARKER_FILE)).unwrap();
    store.attach(&spec).unwrap();
    let r = try_put(&store, 1, 3).await;
    assert!(matches!(r, Err(PutError::NotBurnedIn(_))), "{r:?}");
}

#[tokio::test]
async fn a_store_that_does_not_know_its_nodes_id_takes_no_shards() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = ShardConfig {
        burnin: BurnInGate::default(),
        ..cfg()
    };
    let store = open(dir.path(), &[1], cfg);
    assert!(matches!(
        try_put(&store, 1, 5).await,
        Err(PutError::NotBurnedIn(_))
    ));
}

#[tokio::test]
async fn the_live_bytes_count_what_a_drain_must_still_move() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path(), &[1], cfg());
    assert_eq!(store.live_bytes(1).await.unwrap(), 0);
    let a = put(&store, 1, chunk(6), 0, 8192).await;
    put(&store, 1, chunk(7), 0, 8192).await;
    let live = store.live_bytes(1).await.unwrap();
    assert!(live >= 2 * 8192, "{live}");
    let key = ShardKey {
        pg: pg_of(&a.chunk),
        chunk: a.chunk,
        pos: 0,
    };
    assert!(store.delete(1, &key).await.unwrap());
    assert!(store.live_bytes(1).await.unwrap() < live);
    assert!(store.live_bytes(9).await.is_err(), "no such disk");
}

#[tokio::test]
async fn a_closed_disk_is_no_longer_served() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path(), &[1, 2], cfg());
    put(&store, 1, chunk(8), 0, 4096).await;
    assert!(store.close(1));
    assert!(!store.close(1), "closed already");
    assert!(!store.has_disk(1));
    assert!(matches!(
        try_put(&store, 1, 9).await,
        Err(PutError::UnknownDisk)
    ));
    try_put(&store, 2, 9).await.unwrap();
}

/// Opening a disk after a crash finds needles past the index's end or torn ones: that recovery
/// is a `store_recovered` event, so a crash never passes silently. A clean open says nothing.
#[test]
fn an_open_that_recovered_after_a_crash_says_so_and_a_clean_one_does_not() {
    let clean = recover::Recovered::default();
    assert_eq!(recovery_note(false, &clean), None);
    let after_crash = recover::Recovered {
        needles: 3,
        voided: 1,
        ..Default::default()
    };
    let note = recovery_note(false, &after_crash).expect("a note");
    assert!(note.contains('3') && note.contains('1'), "{note}");
    let dirty = recover::Recovered {
        dirty: vec![7],
        ..Default::default()
    };
    assert!(recovery_note(false, &dirty).is_some());
    assert_eq!(recovery_note(true, &clean), None, "an empty new disk");
}

/// A disk that fills up takes no more shards, and says so once in node_events (`disk_full`), so
/// the operator sees why new shards go elsewhere.
#[tokio::test]
async fn a_disk_that_fills_up_leaves_one_disk_full_event() {
    crate::util::logging::init("", log::LevelFilter::Info, false);
    let dir = tempfile::tempdir().unwrap();
    // a disk id no other test opens: the event buffer is the whole process's
    let store = open(dir.path(), &[93], cfg());
    put(&store, 93, chunk(60), 0, 4_000).await;
    store.faults().set(
        "azlin-data93",
        DiskFault {
            enospc: true,
            ..Default::default()
        },
    );
    for n in 61..64 {
        let bytes = payload(&chunk(n), 0, 4_000);
        let req = put_req(93, chunk(n), 0, &bytes);
        assert!(store.put(&req, Bytes::from(bytes)).await.is_err(), "full");
    }
    let full: Vec<_> = crate::util::logging::take_events()
        .into_iter()
        .filter(|e| e.kind == "disk_full" && e.message.starts_with("azlin-data93:"))
        .collect();
    assert_eq!(full.len(), 1, "{full:?}");
}

/// A disk whose fdatasync lied lost a whole volume at a power cut: the open forgets the shards
/// the index named there, and that is a recovery to report, although no needle was found to
/// index again (the volume came back empty). It went unreported (chaos lying-fsync-power-cut).
#[test]
fn shards_forgotten_at_open_are_reported() {
    let lost = recover::Recovered {
        forgotten: 7,
        ..Default::default()
    };
    let note = recovery_note(false, &lost).expect("a note");
    assert!(note.contains("7 shards"), "{note}");
}

/// A power cut that tore the tail of a volume left bytes past its last whole needle; the open
/// clears them, and that is a recovery to report like the others.
#[test]
fn a_torn_tail_cleared_at_open_is_reported() {
    let torn = recover::Recovered {
        torn_tail: true,
        ..Default::default()
    };
    let note = recovery_note(false, &torn).expect("a note");
    assert!(note.contains("torn tail"), "{note}");
}

/// A disk that dies while nothing writes to it is found by the liveness probe instead of at its
/// next write: the probe fails it (it takes no more shards, the PG engine takes it out at once)
/// and reports it once. Disks that answer stay in.
#[tokio::test]
async fn an_idle_disk_that_dies_is_failed_by_the_liveness_probe_and_reported_once() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path(), &[1, 2], cfg());
    put(&store, 1, chunk(40), 0, 1000).await;
    let wait = Duration::from_secs(5);
    assert!(store.probe(wait).await.is_empty(), "healthy disks pass");
    let pulled = DiskFault {
        removed: true,
        ..Default::default()
    };
    store.faults().set("azlin-data2", pulled);
    let failed: Vec<u32> = store.probe(wait).await.iter().map(|(d, _)| *d).collect();
    assert_eq!(failed, vec![2]);
    let stats = store.stats();
    assert!(stats.iter().any(|s| s.disk == 2 && s.failed));
    assert!(stats.iter().any(|s| s.disk == 1 && !s.failed));
    assert!(
        store.probe(wait).await.is_empty(),
        "a failed disk is reported once"
    );
    let (_, got) = store.get(Some(1), &skey(chunk(40), 0), None).await.unwrap();
    assert_eq!(
        &got[..],
        &payload(&chunk(40), 0, 1000)[..],
        "the other disk still serves"
    );
}

/// A disk that answers some reads with EIO is a disk with read errors, which the disk monitor
/// drains while it serves: the probe fails it only when its id file stayed unreadable over
/// [`PROBE_STREAK`] probes in a row. One probe's two failed reads are 1 in 400 for a disk that
/// fails 5 % of its reads, which made such a disk fail in the middle of its drain.
#[tokio::test]
async fn a_disk_with_read_errors_is_failed_only_when_probes_in_a_row_cannot_read_it() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path(), &[1, 2], cfg());
    let wait = Duration::from_secs(5);
    let unreadable = DiskFault {
        read_eio: Some(EioRule {
            ranges: vec![(0, 1 << 20)],
            volume: Some(DISK_ID_FILE.to_string()),
            per_million: 0,
        }),
        ..Default::default()
    };
    store.faults().set("azlin-data2", unreadable.clone());
    for _ in 1..PROBE_STREAK {
        assert!(store.probe(wait).await.is_empty(), "read errors, still in");
    }
    store.faults().set("azlin-data2", DiskFault::default());
    assert!(store.probe(wait).await.is_empty());
    store.faults().set("azlin-data2", unreadable);
    for _ in 1..PROBE_STREAK {
        assert!(
            store.probe(wait).await.is_empty(),
            "a probe that read the disk starts the count again"
        );
    }
    let failed: Vec<u32> = store.probe(wait).await.iter().map(|(d, _)| *d).collect();
    assert_eq!(
        failed,
        vec![2],
        "unreadable for {PROBE_STREAK} probes in a row"
    );
    assert!(store.is_failed(2));
}

/// R05 (TESTREVIEW27, K6): the server out of file descriptors (EMFILE) is never the disk's fault.
/// The liveness probe fails no disk however often it meets it, a put is answered busy and fails
/// no disk, and once descriptors are back the next put lands. The chaos scenario cannot reach this
/// any more (the node raises its own limit), so it is pinned here.
#[tokio::test]
async fn r05_emfile_on_probe_and_write_fails_no_disk() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path(), &[1, 2], cfg());
    let wait = Duration::from_secs(5);
    let short = DiskFault {
        fd_shortage: true,
        ..Default::default()
    };
    store.faults().set("azlin-data2", short);
    for _ in 0..=PROBE_STREAK {
        assert!(
            store.probe(wait).await.is_empty(),
            "R05: EMFILE in a probe failed the disk"
        );
    }
    let bytes = payload(&chunk(50), 0, 1000);
    let r = store
        .put(
            &put_req(2, chunk(50), 0, &bytes),
            Bytes::from(bytes.clone()),
        )
        .await;
    assert!(
        matches!(r, Err(PutError::Busy(_))),
        "R05: a put under EMFILE: {r:?}"
    );
    assert!(!store.is_failed(2), "R05: EMFILE failed the disk");
    store.faults().set("azlin-data2", DiskFault::default());
    let receipt = put(&store, 2, chunk(50), 0, 1000).await;
    assert_eq!(receipt.disk, 2, "the next put lands on the disk");
}

/// A disk that does not answer the probe's one-page read within its time is as good as dead to
/// its users: it is failed too, and the probe itself returns on time.
#[tokio::test]
async fn a_disk_that_hangs_past_the_probe_time_is_failed() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path(), &[1, 2], cfg());
    let hung = DiskFault {
        slow_io_ms: Some(Millis::new(2_000)),
        ..Default::default()
    };
    store.faults().set("azlin-data1", hung);
    let started = std::time::Instant::now();
    let failed: Vec<u32> = store
        .probe(Duration::from_millis(300))
        .await
        .iter()
        .map(|(d, _)| *d)
        .collect();
    assert_eq!(failed, vec![1]);
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "{:?}",
        started.elapsed()
    );
}

/// Marking a disk failed, by a write that failed, a probe or a chaos test's hook, reports it
/// exactly once, so `disk_failed` reaches node_events whichever way the disk went.
#[tokio::test]
async fn a_disk_marked_failed_reports_it_once() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path(), &[1, 2], cfg());
    assert!(store.fail_disk(1, "a test"), "the first mark reports");
    assert!(!store.fail_disk(1, "a test"), "the second does not");
    assert!(!store.fail_disk(9, "a test"), "no such disk");
    assert!(store.stats().iter().any(|s| s.disk == 1 && s.failed));
}

/// A shard whose bytes fail their check on a read, and again when read once more, is bad on the
/// disk: the store takes it out (its needle void, its row gone) so it reads as missing, its
/// group's digest drops it, and the PG engine is told to come and rebuild it, from the other
/// shards or, below 4, from the off-site copy. Before, a rotten shard kept its row and every
/// read met it again until a scrub reached it.
#[tokio::test]
async fn a_shard_that_reads_corrupt_twice_is_taken_out_and_the_repair_told() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path(), &[1], cfg());
    let a = chunk(50);
    put(&store, 1, a, 0, 1000).await;
    let pg = skey(a, 0).pg;
    assert_eq!(store.digest(1, pg).await.unwrap().shards, 1);
    let (path, offset, _) = store.locate(1, &skey(a, 0)).await.unwrap();
    {
        use std::io::{Seek, SeekFrom, Write};
        let mut f = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        f.seek(SeekFrom::Start(offset)).unwrap();
        f.write_all(&[0u8; 64]).unwrap();
    }
    let bad = store.get(Some(1), &skey(a, 0), None).await;
    assert!(matches!(bad, Err(GetError::Corrupt)), "{bad:?}");
    let told = tokio::time::timeout(Duration::from_secs(1), store.damaged.notified()).await;
    assert!(told.is_ok(), "the repair is told");
    let gone = store.get(Some(1), &skey(a, 0), None).await;
    assert!(matches!(gone, Err(GetError::Missing)), "{gone:?}");
    assert_eq!(store.digest(1, pg).await.unwrap().shards, 0);
}

/// A read that fails with an I/O error counts against its disk, the way the kernel's error
/// counter does on a server: process mode's disk monitor judges a disk's read errors by it.
#[tokio::test]
async fn a_failed_read_counts_as_an_io_error_of_its_disk() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path(), &[1], cfg());
    let c = chunk(60);
    put(&store, 1, c, 0, 1000).await;
    let bad = DiskFault {
        fail_reads: true,
        ..Default::default()
    };
    store.faults().set("azlin-data1", bad);
    assert!(store.get(Some(1), &skey(c, 0), None).await.is_err());
    assert_eq!(store.stats()[0].read.io_errors, 1);
}

/// A disk's reads count the time they took, as the kernel's statistics do on a server: process
/// mode's disk monitor judges a disk's read times by it (the rule that drains a disk whose
/// reads stay much slower than its siblings').
#[tokio::test]
async fn a_disk_s_reads_count_the_milliseconds_they_took() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path(), &[1], cfg());
    let c = chunk(61);
    put(&store, 1, c, 0, 1000).await;
    let before = store.stats()[0].read;
    let slow = DiskFault {
        slow_io_ms: Some(Millis::new(40)),
        ..Default::default()
    };
    store.faults().set("azlin-data1", slow);
    for _ in 0..3 {
        store.get(Some(1), &skey(c, 0), None).await.unwrap();
    }
    let after = store.stats()[0].read;
    let preads = after.preads - before.preads;
    assert!(preads >= 3, "{after:?}");
    assert!(
        after.read_ms.get() - before.read_ms.get() >= preads * 40,
        "{after:?}"
    );
}

/// A failed disk's index is not read any more. On a pulled disk the file system is gone and
/// every read of the index fails ("database disk image is malformed"), so its listings,
/// digests, peeks, volumes and live bytes refuse it with the reason instead. The other disks
/// answer as before.
#[tokio::test]
async fn a_failed_disk_s_index_is_not_read_any_more() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path(), &[1, 2], cfg());
    let c = chunk(70);
    put(&store, 1, c, 0, 1000).await;
    put(&store, 2, c, 1, 1000).await;
    let pg = pg_of(&c);
    assert!(store.fail_disk(2, "a test"));
    let said = |e: io::Error| {
        assert!(e.to_string().contains("failed"), "{e}");
    };
    said(store.list_pg(2, pg, None, 16).await.unwrap_err());
    said(store.digest(2, pg).await.unwrap_err());
    said(store.digests(2, vec![pg]).await.unwrap_err());
    said(store.peek(2, vec![skey(c, 1)]).await.unwrap_err());
    said(store.volumes(2).await.unwrap_err());
    said(store.live_bytes(2).await.unwrap_err());
    let listed = store.list_pg(1, pg, None, 16).await.unwrap();
    assert_eq!(listed.entries.len(), 1, "the other disk still lists");
}

/// A disk pulled and plugged back is the same disk: once it answers again it is taken back under
/// its map id, with the shards it holds, and takes shards again. While it does not answer it
/// stays failed.
#[tokio::test]
async fn a_failed_disk_that_answers_again_is_taken_back_with_its_shards() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(open(dir.path(), &[1, 2], cfg()));
    let c = chunk(80);
    put(&store, 2, c, 0, 1000).await;
    let pulled = DiskFault {
        removed: true,
        ..Default::default()
    };
    store.faults().set("azlin-data2", pulled);
    let wait = Duration::from_secs(5);
    assert_eq!(store.probe(wait).await.len(), 1);
    assert!(store.is_failed(2));
    assert!(
        store.rejoin(2, wait).await.is_err(),
        "a disk still away is not taken back"
    );
    assert!(store.is_failed(2));
    store.faults().clear();
    store.rejoin(2, wait).await.unwrap();
    assert!(!store.is_failed(2));
    assert_eq!(store.serving_ids(), vec![1, 2]);
    let (_, got) = store.get(Some(2), &skey(c, 0), None).await.unwrap();
    assert_eq!(got, payload(&c, 0, 1000));
    let listed = store.list_pg(2, pg_of(&c), None, 16).await.unwrap();
    assert_eq!(listed.entries.len(), 1);
    put(&store, 2, chunk(81), 0, 1000).await;
}

/// Only the disk itself is taken back: a mount point left empty (the disk did not come back)
/// is never adopted as that disk (no id is written into it), and a disk that holds another map
/// disk's shards is refused. Both stay failed.
#[tokio::test]
async fn an_empty_mount_point_or_another_disk_is_never_taken_back_for_a_failed_disk() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(open(dir.path(), &[1, 2], cfg()));
    put(&store, 2, chunk(82), 0, 1000).await;
    assert!(store.fail_disk(2, "a test"));
    let id_file = dir.path().join("azlin-data2/shards").join(DISK_ID_FILE);
    std::fs::remove_file(&id_file).unwrap();
    let wait = Duration::from_secs(5);
    assert!(store.rejoin(2, wait).await.is_err());
    assert!(!id_file.exists(), "no id was written into what is there");
    assert!(store.is_failed(2));
    std::fs::write(&id_file, "7").unwrap();
    let refused = store.rejoin(2, wait).await.unwrap_err();
    assert!(refused.contains('7'), "{refused}");
    assert!(store.is_failed(2));
}

/// REVIEW28 B6-6: "bytes that fail their check twice are bad on the disk, not in passing" - but the
/// second read was another buffered `pread` of the same cached pages, so it separated an error after
/// the cache from an error IN the cache, which a RAM error or a corrupted transfer puts there. The
/// retry reads from the device now: it drops its range from the page cache first. One flipped bit in
/// the first read (a transfer error) and the second read, from the device, is whole: the shard is
/// served, nothing is taken out, and the reader counts one read that dropped the cache. RED by
/// reasoning: on the old code the counter does not exist and the retry was a plain read.
#[tokio::test]
async fn b6_6_the_second_read_of_a_shard_that_failed_its_check_comes_from_the_device() {
    let dir = tempfile::tempdir().unwrap();
    let faults = Arc::new(Faults::default());
    let store = ShardStore::open(specs(dir.path(), &[1]), key(), faults.clone(), cfg()).unwrap();
    let c = chunk(131);
    put(&store, 1, c, 0, 5_000).await;
    let disk = store.disk(1).unwrap();
    assert_eq!(disk.reader.fresh_reads(), 0);
    faults.set(
        "azlin-data1",
        DiskFault {
            bitflip_reads: 1,
            ..Default::default()
        },
    );
    let (_, got) = store.get(Some(1), &skey(c, 0), None).await.unwrap();
    assert_eq!(
        &got[..],
        &payload(&c, 0, 5_000)[..],
        "the retry from the device is whole"
    );
    assert_eq!(
        disk.reader.fresh_reads(),
        1,
        "the retry did not drop the cached pages first"
    );
    // nothing was taken out: the shard is still live
    assert!(store.has(Some(1), &skey(c, 0)).await.unwrap().is_some());
    // an ordinary read does not drop the cache
    let before = disk.reader.fresh_reads();
    store.get(Some(1), &skey(c, 0), None).await.unwrap();
    assert_eq!(disk.reader.fresh_reads(), before);
}

/// REVIEW28 B6-5: `forget` was keyed by (shard key, hash), not by the place its caller found the
/// shard bad at. The deep scrub scans a volume for minutes and acts on its findings afterwards; a
/// client read of the same rotted shard took it out meanwhile and the engine rebuilt it on the same
/// home (the same bytes, the same hash, a new needle), and the scrub's forget found the new live row
/// with the same hash and voided the good copy. `forget_at` carries the place: the needle the
/// caller found bad is voided, a row that has moved is left alone. RED by reasoning: `forget_at`
/// does not exist on the old code, whose forget voided whatever was live under the key and hash.
#[tokio::test]
async fn b6_5_a_late_forget_does_not_void_the_good_copy_that_replaced_the_bad_one() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path(), &[1], cfg());
    let c = chunk(130);
    let key = skey(c, 0);
    put(&store, 1, c, 0, 5_000).await;
    let bad = store.disk(1).unwrap().lookup(&key).await.unwrap().unwrap();
    // a read found it bad and took it out; the engine rebuilt the same bytes at a new place
    assert!(store.forget(1, &key, Some(bad.blake3)).await.unwrap());
    put(&store, 1, c, 0, 5_000).await;
    let good = store.disk(1).unwrap().lookup(&key).await.unwrap().unwrap();
    assert_eq!(good.blake3, bad.blake3, "setup: the same bytes");
    assert_ne!(
        (good.volume, good.offset),
        (bad.volume, bad.offset),
        "setup: a new place"
    );
    // the scrub's late forget names the place it found the bad one at
    let late = store
        .forget_at(1, &key, Some(bad.blake3), (bad.volume, bad.offset))
        .await
        .unwrap();
    assert!(
        !late,
        "a forget aimed at a needle that is gone voided the copy that replaced it"
    );
    let (_, got) = store
        .get(Some(1), &key, None)
        .await
        .expect("the good copy is still live");
    assert_eq!(&got[..], &payload(&c, 0, 5_000)[..]);
    // aimed at the live needle it voids it - when that needle really is bad on the disk: the
    // writer reads it again from the device first, and a whole one is not voided
    // (X-DELTA-NODE2-1, the test below)
    let (path, offset, len) = store.locate(1, &key).await.unwrap();
    flip_byte(
        &path,
        offset + azlin_proto::needle::shard_payload_at(len) + 3,
    );
    assert!(store
        .forget_at(1, &key, Some(good.blake3), (good.volume, good.offset))
        .await
        .unwrap());
    assert!(matches!(
        store.get(Some(1), &key, None).await,
        Err(GetError::Missing)
    ));
}

/// Flips one byte of the file at `path`: the disk holds bad bytes there from now on.
fn flip_byte(path: &Path, at: u64) {
    use std::io::{Read, Seek, SeekFrom, Write};
    let mut f = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .unwrap();
    let mut b = [0u8; 1];
    f.seek(SeekFrom::Start(at)).unwrap();
    f.read_exact(&mut b).unwrap();
    b[0] ^= 0x40;
    f.seek(SeekFrom::Start(at)).unwrap();
    f.write_all(&b).unwrap();
    f.sync_all().unwrap();
}

/// The bytes of a shard's payload in its volume file, from the needle's offset and the payload's
/// length: what a planted fault covers ([`flaky`]).
fn payload_span(offset: u64, len: u32) -> (u64, u64) {
    let from = offset + azlin_proto::needle::shard_payload_at(len);
    (from, from + u64::from(len))
}

/// Whether the needle at `offset` of the volume file `path` is void.
fn void_at(path: &Path, offset: u64) -> bool {
    volume::header_at(path, offset)
        .unwrap()
        .is_some_and(|h| h.is_void())
}

/// X-DELTA-NODE2-1: a bad shard is voided - for good: a rebuild skips void needles - on the word of
/// its caller, and the caller's word was ONE read of the needle through the page cache: the deep
/// scrub's pass over a volume, the compaction's read, the recovery scan. A flaky cable, controller
/// or RAM fails reads and flips bits for a while with the bytes on the disk whole, and every shard
/// read in those minutes was voided, on every disk behind it. A forget that names the place (a
/// caller's finding of bad bytes there) reads the needle again from the device, in the writer, the
/// one place that voids: a whole needle is not voided (the answer is false, the shard stays live
/// and readable), and one that cannot be read the second time is kept as well (an error that says
/// so). RED by the fix reverted: `forget` voided whatever its caller named, and answered true.
#[tokio::test]
async fn x_delta_node2_1_a_forget_aimed_at_a_needle_that_reads_whole_from_the_device_voids_nothing()
{
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path(), &[1], cfg());
    let c = chunk(140);
    let key = skey(c, 0);
    put(&store, 1, c, 0, 5_000).await;
    let row = store.disk(1).unwrap().lookup(&key).await.unwrap().unwrap();
    let (path, offset, _) = store.locate(1, &key).await.unwrap();
    // the caller's read of the needle failed its check; the bytes on the disk are whole
    let forgot = store
        .forget_at(1, &key, Some(row.blake3), (row.volume, row.offset))
        .await
        .unwrap();
    assert!(
        !forgot,
        "a needle that reads whole from the device was voided on one failed read"
    );
    assert!(!void_at(&path, offset), "its header carries the void flag");
    let (_, got) = store.get(Some(1), &key, None).await.unwrap();
    assert_eq!(
        &got[..],
        &payload(&c, 0, 5_000)[..],
        "the shard still reads"
    );
}

/// X-DELTA-NODE2-1, the second look cannot be made: the device fails the writer's own read of the
/// needle. That is no word about the shard: it is kept, the answer is an error that says so, and
/// the take-out cap is not spent. RED by the fix reverted: the shard was voided and the answer true.
#[tokio::test]
async fn x_delta_node2_1_a_forget_whose_second_look_cannot_read_the_needle_keeps_the_shard() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path(), &[1], cfg());
    let c = chunk(141);
    let key = skey(c, 0);
    put(&store, 1, c, 0, 5_000).await;
    let row = store.disk(1).unwrap().lookup(&key).await.unwrap().unwrap();
    let (path, offset, len) = store.locate(1, &key).await.unwrap();
    let (from, to) = payload_span(offset, len);
    let planted = flaky::plant(&path, from, to, flaky::Hit::Eio, None);
    let forgot = store
        .forget_at(1, &key, Some(row.blake3), (row.volume, row.offset))
        .await;
    let why = forgot.expect_err("a shard the disk would not read twice was voided");
    assert!(why.to_string().contains("the shard is kept"), "{why}");
    assert_eq!(
        planted.fired(),
        1,
        "the writer's second look did not read it"
    );
    drop(planted);
    assert!(!void_at(&path, offset));
    let (_, got) = store.get(Some(1), &key, None).await.unwrap();
    assert_eq!(&got[..], &payload(&c, 0, 5_000)[..]);
}

/// X-DELTA-NODE2-1, the control at the same size: a needle that reads bad from the device too IS
/// voided, as before - the second look does not make the take-out toothless.
#[tokio::test]
async fn x_delta_node2_1_a_forget_aimed_at_a_needle_that_is_bad_on_the_disk_voids_it() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path(), &[1], cfg());
    let c = chunk(142);
    let key = skey(c, 0);
    put(&store, 1, c, 0, 5_000).await;
    let row = store.disk(1).unwrap().lookup(&key).await.unwrap().unwrap();
    let (path, offset, len) = store.locate(1, &key).await.unwrap();
    flip_byte(&path, payload_span(offset, len).0 + 11);
    assert!(store
        .forget_at(1, &key, Some(row.blake3), (row.volume, row.offset))
        .await
        .unwrap());
    assert!(void_at(&path, offset));
    assert!(matches!(
        store.get(Some(1), &key, None).await,
        Err(GetError::Missing)
    ));
}

/// X-DELTA-NODE2-1, the recovery scan: when the index is lost (the SSD died) it is rebuilt from the
/// volumes, and the two newest are verified; a needle that fails its check was voided there and
/// then, on the first read. The first read of a whole needle fails with EIO, or comes back with one
/// bit flipped: the shard is indexed live and not void. A needle that is bad on the second read too is
/// voided (the control). A needle the device will not hand over in ANY look - an EIO that stays - is
/// never voided either (nothing is done on a read that never came), but it is no longer indexed live
/// as the first answer of this decision had it (X-DELTA-NODE3-1: the shard was kept and nothing
/// rebuilt it): it is left out of the index, header and bytes as they are, and its group rebuilds the
/// position. RED by the fix reverted: every one of the voiding cases voided a shard that was whole,
/// and the stuck EIO was indexed live.
#[tokio::test]
async fn x_delta_node2_1_a_rebuild_that_reads_a_needle_wrong_once_indexes_it_and_voids_nothing() {
    // (what the first read does, for how many reads, whether the shard is indexed live, whether the
    // needle is void)
    let cases: [(flaky::Hit, Option<u32>, bool, bool); 4] = [
        (flaky::Hit::Eio, Some(1), true, false),
        (flaky::Hit::Flip, Some(1), true, false),
        (flaky::Hit::Eio, None, false, false),
        (flaky::Hit::Flip, None, false, true),
    ];
    for (hit, times, live_after, void_after) in cases {
        let dir = tempfile::tempdir().unwrap();
        let ssd = tempfile::tempdir().unwrap();
        let open_ssd = || {
            ShardStore::open(
                on_ssd(dir.path(), ssd.path()),
                key(),
                Arc::new(Faults::default()),
                cfg(),
            )
            .unwrap()
        };
        let (c, near) = (chunk(143), chunk(144));
        let (path, offset, from, to) = {
            let store = open_ssd();
            put(&store, 1, near, 0, 9_000).await;
            put(&store, 1, c, 0, 9_000).await;
            let (path, offset, len) = store.locate(1, &skey(c, 0)).await.unwrap();
            let (from, to) = payload_span(offset, len);
            (path, offset, from, to)
        };
        lose_ssd(ssd.path());
        let planted = flaky::plant(&path, from, to, hit, times);
        let store = open_ssd();
        assert_eq!(
            store.stats()[0].opened,
            Opened::Rebuilt,
            "{hit:?}, {times:?}"
        );
        assert!(
            planted.fired() >= 1,
            "{hit:?}, {times:?}: the fault did not fire"
        );
        drop(planted);
        let neighbour = store.get(Some(1), &skey(near, 0), None).await.unwrap();
        assert_eq!(&neighbour.1[..], &payload(&near, 0, 9_000)[..]);
        let live = store.has(Some(1), &skey(c, 0)).await.unwrap().is_some();
        assert_eq!(
            live, live_after,
            "{hit:?}, {times:?}: the rebuild's first read decided the shard"
        );
        assert_eq!(
            void_at(&path, offset),
            void_after,
            "{hit:?}, {times:?}: a needle is voided only when it is bad on the device"
        );
    }
}

/// X-DELTA-NODE3-1, the tail of the last volume: a batch that was synced and never receipted (the
/// power went between the fsync and the answers) leaves a needle past the index's end, and the
/// recovery scan indexed it LIVE even when the disk would not read it (the sector the cut tore reads
/// EIO): the client's retry of that put then hit `held` and was answered with a receipt for bytes
/// that cannot be read - a receipt that counts toward the five that acknowledge the chunk. Now the
/// scan does not index a needle the disk will not hand over in any look (header and bytes stay: nothing
/// is voided), and the retried put finds nothing, writes a FRESH needle and is receipted for bytes
/// that read. The scan's looks are the policy's, with the production's 30 s between them (it is the
/// disk's open: it may wait). RED by the fix reverted: the shard is indexed live, the retry answered
/// from the index at the old place.
#[tokio::test]
async fn x_delta_node3_1_a_tail_needle_the_disk_will_not_read_is_not_indexed_and_its_retried_put_writes_a_fresh_one(
) {
    let dir = tempfile::tempdir().unwrap();
    let id = chunk(45);
    {
        let store = open(dir.path(), &[1], cfg());
        store
            .faults()
            .arm_crash(CrashArm {
                point: "after_fsync".into(),
                after: 0,
            })
            .unwrap();
        let bytes = payload(&id, 0, 5_000);
        let r = store
            .put(&put_req(1, id, 0, &bytes), Bytes::from(bytes))
            .await;
        assert!(r.is_err(), "no receipt for a batch that crashed: {r:?}");
    }
    let shard_dir = dir.path().join("azlin-data1").join(volume::SHARD_DIR);
    let path = volume::volume_path(&shard_dir, 1);
    let (from, to) = payload_span(0, 5_000);
    let planted = flaky::plant(&path, from, to, flaky::Hit::Eio, None);
    let store = open(dir.path(), &[1], cfg());
    assert_eq!(
        planted.fired(),
        4,
        "the scan's read, its second look and the policy's two more"
    );
    assert_eq!(
        flaky::pauses(&shard_dir),
        vec![volume::UNREAD_GAP, volume::UNREAD_GAP],
        "the open waited between its looks"
    );
    assert!(
        store.has(Some(1), &skey(id, 0)).await.unwrap().is_none(),
        "a needle the disk will not read was indexed live"
    );
    assert!(
        !void_at(&path, 0),
        "the needle was voided on reads that never came"
    );
    // the client's retry: nothing is held, so the shard is written again - at a new place, and it reads
    let again = put(&store, 1, id, 0, 5_000).await;
    assert_eq!(
        again.blake3,
        *blake3::hash(&payload(&id, 0, 5_000)).as_bytes()
    );
    let (path2, offset2, _) = store.locate(1, &skey(id, 0)).await.unwrap();
    assert_ne!(
        (path2, offset2),
        (path.clone(), 0),
        "the receipt is for the old needle, which cannot be read"
    );
    drop(planted);
    let (_, got) = store.get(Some(1), &skey(id, 0), None).await.unwrap();
    assert_eq!(&got[..], &payload(&id, 0, 5_000)[..]);
}

/// X-DELTA-INTEGRITY3-9, the recovery scan's other two verdicts of the policy. The scan's own read of a
/// needle and its second look both fail with EIO - the policy is asked, at the open, where it may wait -
/// and its first look from the device decides: (a) the needle reads WHOLE ([`volume::Repeated::Whole`]):
/// it is indexed as it is, one pause kept for the one look, nothing voided; (b) the bytes come back WRONG
/// ([`volume::Repeated::Bad`]): one read of a disk that was not itself, and a void is for good, so the
/// needle is left out of the index (the shard reads as missing and its group rebuilds it) and its header
/// and bytes stay, not void - where the old scan, that treated any bad needle the same, voided it. Both
/// through `ShardStore::open` after the SSD with the index was lost, the open that rebuilds. RED by the
/// `Whole` arm removed: (a) is not indexed; by the `Bad` arm voiding: (b) is void.
#[tokio::test]
async fn x_delta_integrity3_9_a_rebuild_whose_scan_and_second_look_fail_and_whose_policy_look_is_whole_or_wrong(
) {
    // (what the policy's first look finds, whether the shard is indexed afterwards)
    for (later, indexed) in [(None, true), (Some(flaky::Hit::Flip), false)] {
        let dir = tempfile::tempdir().unwrap();
        let ssd = tempfile::tempdir().unwrap();
        let open_ssd = || {
            ShardStore::open(
                on_ssd(dir.path(), ssd.path()),
                key(),
                Arc::new(Faults::default()),
                cfg(),
            )
            .unwrap()
        };
        let (c, near) = (chunk(173), chunk(174));
        let (path, offset, from, to) = {
            let store = open_ssd();
            put(&store, 1, near, 0, 9_000).await;
            put(&store, 1, c, 0, 9_000).await;
            let (path, offset, len) = store.locate(1, &skey(c, 0)).await.unwrap();
            let (from, to) = payload_span(offset, len);
            (path, offset, from, to)
        };
        lose_ssd(ssd.path());
        let shard_dir = path.parent().unwrap().to_path_buf();
        // the scan's read of the payload and the second look both fail
        let failed = flaky::plant(&path, from, to, flaky::Hit::Eio, Some(2));
        // the next look comes back with one bit flipped, or whole
        let wrong = later.map(|hit| flaky::plant(&path, from, to, hit, Some(1)));
        let store = open_ssd();
        assert_eq!(store.stats()[0].opened, Opened::Rebuilt, "{later:?}");
        assert_eq!(
            failed.fired(),
            2,
            "{later:?}: the scan's read and its second look"
        );
        if let Some(wrong) = &wrong {
            assert_eq!(wrong.fired(), 1, "{later:?}: the policy's look");
        }
        assert_eq!(
            flaky::pauses(&shard_dir),
            vec![volume::UNREAD_GAP],
            "{later:?}: the verdict came at the first look: one pause, kept by the open"
        );
        drop((failed, wrong));
        let neighbour = store.get(Some(1), &skey(near, 0), None).await.unwrap();
        assert_eq!(&neighbour.1[..], &payload(&near, 0, 9_000)[..]);
        assert_eq!(
            store.has(Some(1), &skey(c, 0)).await.unwrap().is_some(),
            indexed,
            "{later:?}: the policy's look decided the shard"
        );
        assert!(
            !void_at(&path, offset),
            "{later:?}: a needle was voided on reads that failed or came back wrong once"
        );
        if !indexed {
            // header and bytes as they were: the disk that answers again loses nothing by it
            let head = volume::header_at(&path, offset).unwrap().unwrap();
            assert_eq!(
                head.blake3,
                *blake3::hash(&payload(&c, 0, 9_000)).as_bytes()
            );
        }
    }
}

/// X-DELTA-NODE3-1, the writer's half: `unlist_at` drops the row of a shard that no look could read and
/// touches nothing else. It answers false for a row that is not at the place named (a rebuild wrote
/// the shard again meanwhile: that is the good copy) or has other bytes; it wakes the engine only when
/// it dropped a row; the needle's header stays intact and not void (nothing is irreversible); the
/// volume counts the needle's bytes dead once; and the retried put (the rebuild's) writes a fresh
/// needle at a new place and is receipted.
#[tokio::test]
async fn x_delta_node3_1_an_unlisted_shard_has_no_row_keeps_its_needle_and_is_written_fresh_by_the_next_put(
) {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path(), &[1], cfg());
    let c = chunk(170);
    let key = skey(c, 0);
    put(&store, 1, c, 0, 5_000).await;
    let row = store.disk(1).unwrap().lookup(&key).await.unwrap().unwrap();
    let (path, offset, _) = store.locate(1, &key).await.unwrap();
    let place = (row.volume, row.offset);
    // another place, other bytes: no row to drop, nothing woken
    assert!(!store
        .unlist_at(1, &key, row.blake3, (row.volume, row.offset + 4096))
        .await
        .unwrap());
    assert!(!store.unlist_at(1, &key, [9; 32], place).await.unwrap());
    assert!(store.has(Some(1), &key).await.unwrap().is_some());
    assert!(
        tokio::time::timeout(Duration::from_millis(50), store.damaged.notified())
            .await
            .is_err(),
        "the engine was woken for a row that stayed"
    );
    let size = azlin_proto::needle::shard_needle_size(5_000);
    assert!(store.unlist_at(1, &key, row.blake3, place).await.unwrap());
    assert!(store.has(Some(1), &key).await.unwrap().is_none());
    assert!(matches!(
        store.get(Some(1), &key, None).await,
        Err(GetError::Missing)
    ));
    assert!(
        tokio::time::timeout(Duration::from_secs(1), store.damaged.notified())
            .await
            .is_ok(),
        "the engine was not woken for the shard it must rebuild"
    );
    let head = volume::header_at(&path, offset).unwrap().unwrap();
    assert!(!head.is_void(), "an unlisting voided the needle");
    assert_eq!(head.blake3, row.blake3, "the header is as it was");
    let v = store.volumes(1).await.unwrap();
    let v1 = v.iter().find(|v| v.id == row.volume).unwrap();
    assert_eq!((v1.live, v1.dead), (0, size), "its bytes count dead once");
    assert!(
        !store.unlist_at(1, &key, row.blake3, place).await.unwrap(),
        "a second unlisting found a row"
    );
    // the rebuild's put: a fresh needle at a new place, and the volume counts it live once
    put(&store, 1, c, 0, 5_000).await;
    let (path2, offset2, _) = store.locate(1, &key).await.unwrap();
    assert_ne!((path2, offset2), (path, offset));
    let (_, got) = store.get(Some(1), &key, None).await.unwrap();
    assert_eq!(&got[..], &payload(&c, 0, 5_000)[..]);
    let v = store.volumes(1).await.unwrap();
    let v1 = v.iter().find(|v| v.id == row.volume).unwrap();
    assert_eq!(
        (v1.live, v1.dead),
        (size, size),
        "the old needle counts dead, the fresh one live: never counted twice"
    );
    // aimed at the old place now, nothing: the row lives at the new one (REVIEW28 B6-5)
    assert!(!store.unlist_at(1, &key, row.blake3, place).await.unwrap());
    assert!(store.has(Some(1), &key).await.unwrap().is_some());
}

/// X-DELTA-NODE3-1, the crash table of an unlisting. The needle N of the shard lies in the volume that
/// takes appends; its row was dropped (N's header and bytes stay).
/// (A) A restart between the unlisting and the rebuild: the open's catch-up scans from where the
/// index ends and never over N, so the shard stays unlisted - not re-listed, not counted twice - and
/// the rebuild's put writes a fresh needle M.
/// (B) A crash after M is synced and before its row is indexed (the batch's sync worked, the answers
/// failed): the open's scan finds M past the index's end and indexes it - one live row for the shard,
/// at M, and N counts dead. (The reverse order, M indexed before N's row is dropped, cannot happen: a
/// put finds the live row of N and is answered from it, and the survey does not list the position
/// missing.)
#[tokio::test]
async fn x_delta_node3_1_an_unlisting_survives_a_restart_and_a_crash_after_the_rebuilds_sync() {
    let dir = tempfile::tempdir().unwrap();
    let c = chunk(171);
    let key = skey(c, 0);
    let size = azlin_proto::needle::shard_needle_size(5_000);
    let (path, offset) = {
        let store = open(dir.path(), &[1], cfg());
        put(&store, 1, c, 0, 5_000).await;
        let row = store.disk(1).unwrap().lookup(&key).await.unwrap().unwrap();
        let (path, offset, _) = store.locate(1, &key).await.unwrap();
        assert!(store
            .unlist_at(1, &key, row.blake3, (row.volume, row.offset))
            .await
            .unwrap());
        (path, offset)
    };
    // (A) the restart
    {
        let store = open(dir.path(), &[1], cfg());
        assert!(
            store.has(Some(1), &key).await.unwrap().is_none(),
            "A: the open re-listed an unlisted needle"
        );
        let v = store.volumes(1).await.unwrap();
        assert_eq!(
            v.iter().map(|v| (v.live, v.dead)).collect::<Vec<_>>(),
            vec![(0, size)],
            "A: the needle is counted once, dead"
        );
        assert!(!void_at(&path, offset), "A: the needle is as it was");
        // (B) the rebuild's put is synced, then the answers fail: M is on the disk, not in the index
        store
            .faults()
            .arm_crash(CrashArm {
                point: "after_fsync".into(),
                after: 0,
            })
            .unwrap();
        let bytes = payload(&c, 0, 5_000);
        let r = store
            .put(&put_req(1, c, 0, &bytes), Bytes::from(bytes))
            .await;
        assert!(r.is_err(), "no receipt for a batch that crashed: {r:?}");
    }
    let store = open(dir.path(), &[1], cfg());
    assert!(
        store.has(Some(1), &key).await.unwrap().is_some(),
        "B: the synced needle was not indexed by the open's scan"
    );
    let (path2, offset2, _) = store.locate(1, &key).await.unwrap();
    assert_ne!(
        (path2, offset2),
        (path, offset),
        "B: the row points at the unlisted needle"
    );
    let v = store.volumes(1).await.unwrap();
    assert_eq!(
        v.iter().map(|v| (v.live, v.dead)).collect::<Vec<_>>(),
        vec![(size, size)],
        "B: one live needle, the old one dead: never counted twice"
    );
    let (_, got) = store.get(Some(1), &key, None).await.unwrap();
    assert_eq!(&got[..], &payload(&c, 0, 5_000)[..]);
}

/// X-DELTA-NODE3-1, the rule for an index rebuilt from the volumes after a shard was unlisted and
/// written again: a rebuild decides each needle by the index alone and verifies the payloads of the two
/// newest volumes, so (1) a needle N that reads again (the cable came back) is listed first, and the
/// fresh needle M, the same shard with the same bytes, is a duplicate that reads whole: the later needle
/// takes the row (X-DELTA-NODE5-4; it was the first one, which a rebuild that does not read the old volume
/// cannot know to be the one the disk will not hand over), N counts dead: one live row, never two;
/// (2) a needle N the disk still will not read (every look fails) is not indexed, M is. Either way the
/// shard has exactly one row, it is M's, and it reads.
#[tokio::test]
async fn x_delta_node3_1_an_index_rebuilt_after_an_unlisting_lists_each_shard_once() {
    for stuck in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let ssd = tempfile::tempdir().unwrap();
        let open_ssd = || {
            ShardStore::open(
                on_ssd(dir.path(), ssd.path()),
                key(),
                Arc::new(Faults::default()),
                cfg(),
            )
            .unwrap()
        };
        let c = chunk(172);
        let k = skey(c, 0);
        let size = azlin_proto::needle::shard_needle_size(5_000);
        let (path, offset, from, to) = {
            let store = open_ssd();
            put(&store, 1, c, 0, 5_000).await;
            let row = store.disk(1).unwrap().lookup(&k).await.unwrap().unwrap();
            let (path, offset, len) = store.locate(1, &k).await.unwrap();
            assert!(store
                .unlist_at(1, &k, row.blake3, (row.volume, row.offset))
                .await
                .unwrap());
            // the rebuild's put: a fresh needle after N
            put(&store, 1, c, 0, 5_000).await;
            let (from, to) = payload_span(offset, len);
            (path, offset, from, to)
        };
        lose_ssd(ssd.path());
        let planted = stuck.then(|| flaky::plant(&path, from, to, flaky::Hit::Eio, None));
        let store = open_ssd();
        assert_eq!(store.stats()[0].opened, Opened::Rebuilt, "stuck {stuck}");
        drop(planted);
        assert!(
            store.has(Some(1), &k).await.unwrap().is_some(),
            "stuck {stuck}: the shard has no row"
        );
        let (path2, offset2, _) = store.locate(1, &k).await.unwrap();
        // M, the fresh needle, either way: N is not indexed (the disk will not read it) or it was listed
        // first and M, which reads whole, took the row over
        assert_ne!(
            (path2, offset2),
            (path, offset),
            "stuck {stuck}: the row points at N, the needle that was unlisted (at {offset})"
        );
        let v = store.volumes(1).await.unwrap();
        assert_eq!(
            v.iter().map(|v| (v.live, v.dead)).collect::<Vec<_>>(),
            vec![(size, size)],
            "stuck {stuck}: one live needle and one dead, never two live"
        );
        let (_, got) = store.get(Some(1), &k, None).await.unwrap();
        assert_eq!(&got[..], &payload(&c, 0, 5_000)[..], "stuck {stuck}");
    }
}

/// The two needles of one shard on disk 1 after it was UNLISTED (its row dropped, its needle N left where it
/// is) and written again (M, a fresh needle in the volume that takes appends): `rolled_before` other
/// shards are written between N and the unlisting and `rolled_after` after M, so that N's volume - and M's -
/// is older than the two newest, which a rebuild verifies; `copy` takes the disk's index copy before the
/// unlisting. Volumes are 256 KiB: 70 shards of 9,000 bytes roll three of them. The places of N and M.
async fn a_shard_unlisted_and_written_again(
    store: &ShardStore,
    c: [u8; 16],
    rolled_before: u32,
    rolled_after: u32,
    copy: bool,
) -> ((PathBuf, u64, u32), (PathBuf, u64)) {
    let k = skey(c, 0);
    put(store, 1, c, 0, 5_000).await;
    for i in 0..rolled_before {
        put(store, 1, chunk(900 + i), 0, 9_000).await;
    }
    if copy {
        store.copy_index(1).await.unwrap();
    }
    let row = store.disk(1).unwrap().lookup(&k).await.unwrap().unwrap();
    let (path, offset, len) = store.locate(1, &k).await.unwrap();
    assert!(store
        .unlist_at(1, &k, row.blake3, (row.volume, row.offset))
        .await
        .unwrap());
    put(store, 1, c, 0, 5_000).await;
    let (path_m, offset_m, _) = store.locate(1, &k).await.unwrap();
    assert_ne!(
        (path_m.clone(), offset_m),
        (path.clone(), offset),
        "the rebuild's needle"
    );
    for i in 0..rolled_after {
        put(store, 1, chunk(1_000 + i), 0, 9_000).await;
    }
    ((path, offset, len), (path_m, offset_m))
}

/// X-DELTA-NODE5-4: an index rebuilt from the volumes, or restored from a copy that predates the
/// unlisting, listed the OLD needle of an unlisted shard and counted the fresh one dead, whenever the old
/// one is not in the two newest volumes (a rebuild reads only those): the acknowledged, readable copy was
/// no row and the next compaction deleted it with its volume, while the row pointed at the needle the disk
/// would not hand over. The needle that comes second and reads whole from the device now takes the row
/// (the later needle wins on equal hash), and the index comes out as the one it replaces: its dump is the
/// live index's, byte for byte - the old needle counts dead once, the fresh one live once. (a) the whole
/// index lost, both needles in old volumes; (b) the same with the fresh one in the newest volumes; (c) the
/// index restored from a copy taken before the unlisting, the disk's catch-up finds the fresh needle past
/// the copy's end. RED by the fix reverted: the row is at N, which a planted EIO makes unreadable, and the
/// dump differs.
#[tokio::test]
async fn x_delta_node5_4_an_index_rebuilt_or_restored_after_an_unlisting_points_the_row_at_the_readable_needle(
) {
    // (rolled before the unlisting, rolled after the rebuild's put, index copy taken, opened from)
    for (before, after, copy, from) in [
        (70u32, 70u32, false, Opened::Rebuilt),
        (70, 0, false, Opened::Rebuilt),
        (70, 70, true, Opened::FromCopy),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let ssd = tempfile::tempdir().unwrap();
        let open_ssd = || {
            ShardStore::open(
                on_ssd(dir.path(), ssd.path()),
                key(),
                Arc::new(Faults::default()),
                cfg(),
            )
            .unwrap()
        };
        let c = chunk(190);
        let k = skey(c, 0);
        let ((path_n, offset_n, len), (path_m, offset_m), live_dump) = {
            let store = open_ssd();
            let (n, m) = a_shard_unlisted_and_written_again(&store, c, before, after, copy).await;
            let dump = store.index_dump(1).await.unwrap();
            (n, m, dump)
        };
        let what = format!("rolled {before}+{after}, copy {copy}");
        // the old needle's payload does not read: its volume is not among the two newest, so a rebuild
        // does not look at it, and nothing else does until a window of a compaction reads it
        let (from_n, to_n) = payload_span(offset_n, len);
        let planted = flaky::plant(&path_n, from_n, to_n, flaky::Hit::Eio, None);
        lose_ssd(ssd.path());
        let store = open_ssd();
        assert_eq!(store.stats()[0].opened, from, "{what}");
        let (path2, offset2, _) = store.locate(1, &k).await.unwrap();
        assert_eq!(
            (path2.clone(), offset2),
            (path_m.clone(), offset_m),
            "{what}: the row points at N (at {offset_n}), which the disk will not read, not at the fresh needle"
        );
        assert_eq!(
            String::from_utf8(store.index_dump(1).await.unwrap()).unwrap(),
            String::from_utf8(live_dump).unwrap(),
            "{what}: the index is not the one it replaces"
        );
        drop(planted);
        let (_, got) = store.get(Some(1), &k, None).await.unwrap();
        assert_eq!(&got[..], &payload(&c, 0, 5_000)[..], "{what}");
    }
}

/// X-DELTA-NODE5-4, the other side: the needle that comes second takes the row only when it READS. Here
/// the fresh needle is the one the disk will not hand over (a planted EIO under its payload) and the old
/// one is whole: a rebuild lists the old one first - its volume is not among the two newest - and the
/// fresh one meets the row as a duplicate, does not read, and leaves the row at the old needle: nothing is
/// lost, nothing is moved onto a needle that does not read, and the fresh one counts dead.
#[tokio::test]
async fn x_delta_node5_4_a_duplicate_that_does_not_read_leaves_the_row_at_the_first_needle() {
    let dir = tempfile::tempdir().unwrap();
    let ssd = tempfile::tempdir().unwrap();
    let open_ssd = || {
        ShardStore::open(
            on_ssd(dir.path(), ssd.path()),
            key(),
            Arc::new(Faults::default()),
            cfg(),
        )
        .unwrap()
    };
    let c = chunk(191);
    let k = skey(c, 0);
    let ((path_n, offset_n, _), (path_m, offset_m)) = {
        let store = open_ssd();
        a_shard_unlisted_and_written_again(&store, c, 70, 70, false).await
    };
    let (from_m, to_m) = payload_span(offset_m, 5_000);
    let planted = flaky::plant(&path_m, from_m, to_m, flaky::Hit::Eio, None);
    lose_ssd(ssd.path());
    let store = open_ssd();
    assert_eq!(store.stats()[0].opened, Opened::Rebuilt);
    assert!(
        planted.fired() >= 1,
        "the fault did not fire: the duplicate was not looked at"
    );
    drop(planted);
    let (path2, offset2, _) = store.locate(1, &k).await.unwrap();
    assert_eq!(
        (path2, offset2),
        (path_n, offset_n),
        "the row moved onto a needle the disk will not hand over (M is at {offset_m})"
    );
    let (_, got) = store.get(Some(1), &k, None).await.unwrap();
    assert_eq!(&got[..], &payload(&c, 0, 5_000)[..]);
}

/// X-DELTA-NODE2-1, the recovery scan's walk: it stops at the first place without an intact header,
/// and an intact header found past that place means a needle in the middle is broken: the volume
/// takes no more appends and the needles after the break are not indexed (their shards read as
/// missing until the groups rebuild them). One header read that came back wrong - here the first
/// read of the middle needle's header, as a flaky cable does - cut the volume short like that. The
/// walk reads a place without an intact header once more from the device before it stops. The
/// control: a header that is bad on the device too still ends the walk there, as it always did.
/// RED by the fix reverted: the needles of the middle and after it are not indexed.
#[tokio::test]
async fn x_delta_node2_1_a_header_read_wrong_once_in_a_rebuild_does_not_cut_the_volume_short() {
    for (times, whole) in [(Some(1), true), (None, false)] {
        let dir = tempfile::tempdir().unwrap();
        let ssd = tempfile::tempdir().unwrap();
        let open_ssd = || {
            ShardStore::open(
                on_ssd(dir.path(), ssd.path()),
                key(),
                Arc::new(Faults::default()),
                cfg(),
            )
            .unwrap()
        };
        let (first, middle, last) = (chunk(150), chunk(151), chunk(152));
        let (path, offset) = {
            let store = open_ssd();
            for c in [first, middle, last] {
                put(&store, 1, c, 0, 9_000).await;
            }
            let (path, offset, _) = store.locate(1, &skey(middle, 0)).await.unwrap();
            (path, offset)
        };
        lose_ssd(ssd.path());
        let planted = flaky::plant(
            &path,
            offset,
            offset + azlin_proto::needle::SHARD_HEADER_LEN as u64,
            flaky::Hit::Flip,
            times,
        );
        let store = open_ssd();
        assert_eq!(store.stats()[0].opened, Opened::Rebuilt, "{times:?}");
        assert!(planted.fired() >= 1, "{times:?}: the fault did not fire");
        drop(planted);
        for (c, indexed) in [(first, true), (middle, whole), (last, whole)] {
            let has = store.has(Some(1), &skey(c, 0)).await.unwrap().is_some();
            assert_eq!(
                has, indexed,
                "{times:?}: a shard of the volume after the header read"
            );
        }
    }
}

/// X-DELTA-NODE5-2, the recovery scan. An I/O error on a needle's HEADER page was an `Err` of the scan, so
/// an index lost with the metadata SSD could not be rebuilt: `ShardDisk::open` failed and the WHOLE DISK
/// was left out ("map disk 1 ...; left out"), for one page. The scan ends at the page like at a header
/// that does not decode, and the disk opens. (a) the page is the header of the volume's LAST needle: the
/// two needles before it are indexed, it is not (its header and bytes stay, nothing is voided), the
/// volume is CLOSED - what lies at its end is not known, so a later put goes to a new volume and the
/// needle that cannot be read is never written over (its tail is not cleared either). (b) the page is the
/// header of the MIDDLE needle: the scan stops there as it does at a header that does not decode, so the
/// needle and the one after it are not indexed (their groups rebuild them) and the first is. RED by the
/// fix reverted: the open fails and the store has no disk.
#[tokio::test]
async fn x_delta_node5_2_an_index_rebuilt_over_a_header_the_disk_will_not_read_opens_the_disk_and_leaves_that_shard_out(
) {
    for last in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let ssd = tempfile::tempdir().unwrap();
        let open_ssd = || {
            ShardStore::open(
                on_ssd(dir.path(), ssd.path()),
                key(),
                Arc::new(Faults::default()),
                cfg(),
            )
        };
        let (first, middle, tail) = (chunk(160), chunk(161), chunk(162));
        let (path, at, header_before) = {
            let store = open_ssd().unwrap();
            for c in [first, middle, tail] {
                put(&store, 1, c, 0, 9_000).await;
            }
            let target = if last { tail } else { middle };
            let (path, at, _) = store.locate(1, &skey(target, 0)).await.unwrap();
            let before = volume::header_at(&path, at).unwrap().unwrap();
            (path, at, before)
        };
        lose_ssd(ssd.path());
        let planted = flaky::plant(&path, at, at + 1, flaky::Hit::Eio, None);
        let store = open_ssd().unwrap_or_else(|e| {
            panic!("last {last}: a header page the disk will not read left the whole disk out: {e}")
        });
        assert!(planted.fired() >= 2, "last {last}: the fault did not fire");
        drop(planted);
        assert_eq!(store.stats()[0].opened, Opened::Rebuilt, "last {last}");
        for (c, indexed) in [(first, true), (middle, last), (tail, false)] {
            let has = store.has(Some(1), &skey(c, 0)).await.unwrap().is_some();
            assert_eq!(
                has,
                indexed,
                "last {last}: the shard of chunk {:02x?}",
                &c[..2]
            );
        }
        // nothing is voided, and nothing is written over what could not be read
        assert_eq!(
            volume::header_at(&path, at).unwrap().as_ref(),
            Some(&header_before),
            "last {last}: the needle of the page was touched (its tail cleared, or written over)"
        );
        // closed to appends but not sealed: the next open reads it from the break again (X-DELTA-NODE6-2)
        let v = store.volumes(1).await.unwrap();
        assert!(
            v.iter().all(|v| !v.sealed),
            "last {last}: the volume with a page the disk would not read was sealed, and no later open reads its tail: {v:?}"
        );
        let c = chunk(163);
        put(&store, 1, c, 0, 1_000).await;
        let (path2, _, _) = store.locate(1, &skey(c, 0)).await.unwrap();
        assert_ne!(
            path2, path,
            "last {last}: a shard was appended to the volume that has a page the disk will not read"
        );
        let (_, got) = store.get(Some(1), &skey(c, 0), None).await.unwrap();
        assert_eq!(&got[..], &payload(&c, 0, 1_000)[..], "last {last}");
        let (_, got) = store.get(Some(1), &skey(first, 0), None).await.unwrap();
        assert_eq!(&got[..], &payload(&first, 0, 9_000)[..], "last {last}");
    }
}

/// REVIEW28 B6-10: `lookup` got a 5 s deadline (R32), the other readers of a disk's index - the
/// digests, a listing, a peek, the volumes, the live bytes - took the same one connection with no
/// deadline: a disk that hangs on a page-in left the engine's loop and the scrub's passes standing
/// for as long as the kernel retried. Each answers a TimedOut within INDEX_WAIT now, and a disk that
/// failed while a call waited for the connection is not read once the connection is won. RED by
/// reasoning: on the old code the calls below never return, and the outer timeout panics.
#[tokio::test(start_paused = true)]
async fn b6_10_a_hung_index_answers_every_scan_with_a_timeout_and_a_failed_disk_is_not_read_late() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(open(dir.path(), &[1], cfg()));
    let c = chunk(120);
    put(&store, 1, c, 0, 1000).await;
    let pg = pg_of(&c);
    // the connection a read that hangs on its disk holds
    let held = store.disk(1).unwrap().lookup.clone().lock_owned().await;
    async fn timed_out<T>(what: &str, call: impl std::future::Future<Output = io::Result<T>>) {
        match tokio::time::timeout(INDEX_WAIT * 2, call).await {
            Err(_) => panic!("{what} waited for a hung index for ever"),
            Ok(Ok(_)) => panic!("{what} read an index that is held"),
            Ok(Err(e)) => assert_eq!(e.kind(), io::ErrorKind::TimedOut, "{what}: {e}"),
        }
    }
    timed_out("volumes", store.volumes(1)).await;
    timed_out("live_bytes", store.live_bytes(1)).await;
    timed_out("list_pg", store.list_pg(1, pg, None, 16)).await;
    timed_out("digest", store.digest(1, pg)).await;
    timed_out("digests", store.digests(1, vec![pg])).await;
    timed_out("peek", store.peek(1, vec![skey(c, 0)])).await;

    // a call that waits for the connection while the disk fails: it reads nothing once it has it
    let waiting = store.clone();
    let late = tokio::spawn(async move { waiting.volumes(1).await });
    tokio::task::yield_now().await;
    assert!(store.fail_disk(1, "a test"));
    drop(held);
    let late = late.await.unwrap();
    assert!(
        late.as_ref()
            .err()
            .is_some_and(|e| e.to_string().contains("failed")),
        "the index of a disk that failed meanwhile was read: {late:?}"
    );
}

/// X-DELTA-NODE-DATA-7: a rescan released a failed disk (`lost`), the operator replaced it (a
/// replaced disk gets a new id, the map has the old one out), and `lost` kept the old id for the
/// life of the process: `not_serving` named it for ever, so every sweep of the delete queues was a
/// dirty one and its rows were held the full 30 days. A disk is away only while the map still has
/// it on this server. RED by reasoning: on the old code `not_serving` takes no map and answers
/// [2] for the second call; the call does not compile with an argument.
#[tokio::test]
async fn x_delta_node_data_7_a_released_disk_the_map_no_longer_places_is_not_away() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path(), &[1, 2, 3], cfg());
    put(&store, 2, chunk(5), 0, 1000).await;
    assert!(store.fail_disk(2, "a test"));
    assert!(
        store.not_serving(Some(&[1, 2, 3])).is_empty(),
        "a failed open disk is not among the disks away"
    );
    // the rescan lets go of the failed disk: out of service, kept in `lost` and `detached`
    store.release(2, Duration::from_secs(5)).await.unwrap();
    assert_eq!(store.lost_ids(), vec![2]);
    assert_eq!(
        store.not_serving(Some(&[1, 2, 3])),
        vec![2],
        "the map still has it here: the sweep is a partial one"
    );
    assert_eq!(
        store.not_serving(None),
        vec![2],
        "no map: every disk away counts"
    );
    // the operator replaced the disk: the map has 2 out and a new disk 4 in
    assert_eq!(
        store.not_serving(Some(&[1, 3, 4])),
        Vec::<u32>::new(),
        "a disk the map took out is not away, whatever `lost` still holds"
    );
    // a disk of the map that was never opened here is not this store's to count
    assert_eq!(store.not_serving(Some(&[1, 3, 4, 9])), Vec::<u32>::new());
}

/// X-DELTA-NODE-DATA-8 (the failed open): a placed disk whose open FAILED at the start - another disk's
/// id file in its directory, a broken file system - is in none of the sets `not_serving` reads
/// (`detached`, `lost`, `opening`), so a sweep of the delete queues that ran while it was not there was
/// counted whole, its queue rows ended 24 hours later, and the shards of everything deleted meanwhile
/// stayed on the disk for good when it came back. It is away now, as long as the map places it here and
/// the store has not opened it; the node's look for map disks is not stopped by it (`known` is
/// unchanged), and an attach that opens it ends the absence. RED by the fix reverted: the first
/// assertion on the failed open answers none.
#[tokio::test]
async fn x_delta_node_data_8_a_placed_disk_whose_open_failed_is_away_until_it_opens() {
    let dir = tempfile::tempdir().unwrap();
    let all = specs(dir.path(), &[1, 2]);
    // disk 2's directory holds the shards of another map disk: its open fails
    let shards = volume::shard_dir(&all[1].dir);
    std::fs::create_dir_all(&shards).unwrap();
    std::fs::write(shards.join(DISK_ID_FILE), "7").unwrap();
    let store = ShardStore::open(all.clone(), key(), Arc::new(Faults::default()), cfg()).unwrap();
    assert!(
        store.has_disk(1) && !store.has_disk(2),
        "setup: disk 2 did not open"
    );
    assert_eq!(
        store.not_serving(Some(&[1, 2])),
        vec![2],
        "a sweep that ran while a placed disk was not there at all was called whole"
    );
    assert_eq!(store.not_serving(None), vec![2]);
    assert_eq!(
        store.not_serving(Some(&[1])),
        Vec::<u32>::new(),
        "a disk the map does not place here is not away"
    );
    assert!(
        !store.known(2),
        "the look for map disks must go on opening it"
    );
    // the retry fails the same way: still away
    assert!(store.attach(&all[1]).is_err());
    assert_eq!(store.not_serving(Some(&[1, 2])), vec![2]);
    // the disk is put right and opens: the absence ends
    std::fs::write(shards.join(DISK_ID_FILE), "2").unwrap();
    store.attach(&all[1]).unwrap();
    assert!(store.not_serving(Some(&[1, 2])).is_empty());
}

/// Each disk's live shards are in the status (`disks[].shards`): the drain and growth drills
/// and the Health page follow a drain or a backfill by them. A count is exact (deleted and
/// taken-out shards do not count) and a failed disk keeps its last one.
#[tokio::test]
async fn the_live_shards_of_each_disk_are_counted_for_the_status() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path(), &[1, 2], cfg());
    for n in 0..3 {
        put(&store, 1, chunk(90 + n), 0, 1000).await;
    }
    put(&store, 2, chunk(95), 1, 1000).await;
    assert!(store.delete(1, &skey(chunk(91), 0)).await.unwrap());
    store.count_shards().await;
    let shards = |store: &ShardStore, id: u32| {
        store
            .stats()
            .into_iter()
            .find(|s| s.disk == id)
            .and_then(|s| s.shards)
    };
    assert_eq!(shards(&store, 1), Some(2));
    assert_eq!(shards(&store, 2), Some(1));
    assert!(store.fail_disk(2, "a test"));
    store.count_shards().await;
    assert_eq!(shards(&store, 2), Some(1), "the last count stays");
    let json = serde_json::to_value(store.stats()).unwrap();
    assert_eq!(json[0]["shards"], 2);
}

/// An index in short, its rows and the BLAKE3 of its dump (`POST /admin/pg/index`): what
/// disk-index-corrupt compares before the damage and after the rebuild. Equal for an index
/// rebuilt from the needles, different once a shard comes or goes.
#[tokio::test]
async fn an_index_in_short_is_its_rows_and_the_hash_of_its_dump() {
    let dir = tempfile::tempdir().unwrap();
    let before = {
        let store = open(dir.path(), &[1], cfg());
        for i in 0..5u32 {
            put(&store, 1, chunk(300 + i), 0, 2000).await;
        }
        let dump = store.index_dump(1).await.unwrap();
        let (rows, hash) = store.index_digest(1).await.unwrap();
        assert!(rows >= 5, "{rows}");
        assert_eq!(hash, azlin_proto::hex(blake3::hash(&dump).as_bytes()));
        hash
    };
    let shards = dir.path().join("azlin-data1").join(volume::SHARD_DIR);
    for name in ["index.db", "index.db-wal", "index.db-shm"] {
        let _ = std::fs::remove_file(shards.join(name));
    }
    let store = open(dir.path(), &[1], cfg());
    assert_eq!(store.index_digest(1).await.unwrap().1, before, "rebuilt");
    put(&store, 1, chunk(310), 0, 2000).await;
    assert_ne!(store.index_digest(1).await.unwrap().1, before);
}

/// TESTREVIEW27 (shard/tests.rs:168): the size limit at the store. A shard of exactly
/// MAX_SHARD_LEN is stored and reads back byte for byte; one byte more is refused before
/// anything is written.
#[tokio::test]
async fn a_shard_of_exactly_max_len_is_stored_and_read_back_and_one_byte_more_is_refused() {
    use azlin_proto::needle::MAX_SHARD_LEN;
    let dir = tempfile::tempdir().unwrap();
    let big = ShardConfig {
        volume_bytes: 16 << 20,
        queue_bytes: 32 << 20,
        ..cfg()
    };
    let store = open(dir.path(), &[1], big);
    let c = chunk(7);
    let max = MAX_SHARD_LEN as usize;
    let bytes = payload(&c, 0, max);
    let mut req = put_req(1, c, 0, &bytes);
    req.chunk_len = azlin_proto::raft::CHUNK_SIZE.to_usize() as u32;
    let r = store.put(&req, Bytes::from(bytes.clone())).await;
    assert!(r.is_ok(), "{r:?}");
    let (_, got) = store.get(Some(1), &skey(c, 0), None).await.unwrap();
    assert_eq!(got.len(), max);
    assert_eq!(&got[..], &bytes[..]);
    let over_chunk = chunk(8);
    let over = payload(&over_chunk, 0, max + 1);
    let mut req = put_req(1, over_chunk, 0, &over);
    req.chunk_len = azlin_proto::raft::CHUNK_SIZE.to_usize() as u32;
    let r = store.put(&req, Bytes::from(over)).await;
    assert!(matches!(r, Err(PutError::Bad(_))), "{r:?}");
    let gone = store.get(Some(1), &skey(over_chunk, 0), None).await;
    assert!(
        matches!(gone, Err(GetError::Missing)),
        "nothing of it written: {gone:?}"
    );
}

/// K7-7: `POST /admin/pg/index` built the whole dump in one Vec (4-6 GB for 10M shards) under
/// the disk's lookup mutex, so every read of the disk waited for it. The digest streams through
/// a reader of its own: it answers while a lookup holds the mutex, and it is the dump's.
#[tokio::test]
async fn k7_7_the_index_digest_streams_and_never_takes_the_lookup_lock() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path(), &[1], cfg());
    for i in 0..3 {
        put(&store, 1, chunk(i + 1), 0, 1000).await;
    }
    let dump = store.index_dump(1).await.unwrap();
    let lines = dump.iter().filter(|b| **b == b'\n').count() as u64;
    assert!(lines >= 3, "{lines}");
    let held = store.disk(1).unwrap().lookup.clone().lock_owned().await;
    let (rows, hash) = tokio::time::timeout(Duration::from_secs(10), store.index_digest(1))
        .await
        .expect("the digest waited for the lookup mutex")
        .unwrap();
    drop(held);
    assert_eq!(rows, lines);
    assert_eq!(hash, azlin_proto::hex(blake3::hash(&dump).as_bytes()));
}

/// X-DELTA-NODE5-9, the recovery scan: a needle the scan's read failed on and that the second look - and every
/// look the policy would make - could not read because the SERVER was short of file descriptors was counted as
/// the disk's failing look: it went through the policy's pauses and its group rebuilt a copy that was whole on
/// the disk. A shortage says nothing about the disk: no look is made of it and no pause is waited for (the
/// control: the same needle with EIO on every look waits for the policy). It is no verdict either, and its
/// first read FAILED its check: it is left out of the index with nothing marked (X-DELTA-NODE6-5; it was
/// indexed as one that read whole). RED by the shortage read as the disk's failing look: the pauses are made.
#[tokio::test]
async fn x_delta_node5_9_a_rebuild_that_meets_a_shortage_of_the_server_makes_no_look_and_waits_for_nothing(
) {
    for (hit, no_pause) in [(flaky::Hit::Emfile, true), (flaky::Hit::Eio, false)] {
        let dir = tempfile::tempdir().unwrap();
        let ssd = tempfile::tempdir().unwrap();
        let open_ssd = || {
            ShardStore::open(
                on_ssd(dir.path(), ssd.path()),
                key(),
                Arc::new(Faults::default()),
                cfg(),
            )
            .unwrap()
        };
        let (first, middle, last) = (chunk(165), chunk(166), chunk(167));
        let (path, offset, len) = {
            let store = open_ssd();
            for c in [first, middle, last] {
                put(&store, 1, c, 0, 9_000).await;
            }
            store.locate(1, &skey(middle, 0)).await.unwrap()
        };
        lose_ssd(ssd.path());
        let (from, to) = payload_span(offset, len);
        let planted = flaky::plant(&path, from, to, hit, None);
        let store = open_ssd();
        assert_eq!(store.stats()[0].opened, Opened::Rebuilt, "{hit:?}");
        assert!(planted.fired() >= 1, "{hit:?}: the fault did not fire");
        drop(planted);
        let shard_dir = volume::shard_dir(&dir.path().join("azlin-data1"));
        for (c, listed) in [(first, true), (middle, false), (last, true)] {
            let has = store.has(Some(1), &skey(c, 0)).await.unwrap().is_some();
            assert_eq!(has, listed, "{hit:?}: the shard of chunk {:02x?}", &c[..2]);
        }
        assert_eq!(
            flaky::pauses(&shard_dir).is_empty(),
            no_pause,
            "{hit:?}: the policy made looks (and waited) for a needle the server could not look at: {:?}",
            flaky::pauses(&shard_dir)
        );
    }
}

/// X-DELTA-NODE5-9, the writer's own second look: a forget that names the place a read failed a check at reads
/// the needle once more from the device before it voids it, and keeps the shard when that look cannot be made.
/// A look the SERVER could not make (no file descriptor) says so in its answer - this server is short, not the
/// disk - instead of passing for the disk's failing look; the shard is kept, nothing is voided and the take-out
/// cap is not spent. RED by the shortage read as the disk's error: the answer names no shortage.
#[tokio::test]
async fn x_delta_node5_9_a_forget_whose_second_look_meets_a_shortage_of_the_server_keeps_the_shard_and_says_so(
) {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path(), &[1], cfg());
    let c = chunk(168);
    let key = skey(c, 0);
    put(&store, 1, c, 0, 5_000).await;
    let row = store.disk(1).unwrap().lookup(&key).await.unwrap().unwrap();
    let (path, offset, len) = store.locate(1, &key).await.unwrap();
    let (from, to) = payload_span(offset, len);
    let planted = flaky::plant(&path, from, to, flaky::Hit::Emfile, None);
    let forgot = store
        .forget_at(1, &key, Some(row.blake3), (row.volume, row.offset))
        .await;
    let why = forgot.expect_err("a shard the server could not look at was voided");
    assert!(why.to_string().contains("the shard is kept"), "{why}");
    assert!(
        why.to_string().contains("short of file descriptors"),
        "the answer does not say the server was short: {why}"
    );
    assert_eq!(
        planted.fired(),
        1,
        "the writer's second look did not meet the shortage"
    );
    drop(planted);
    assert!(!void_at(&path, offset));
    let (_, got) = store.get(Some(1), &key, None).await.unwrap();
    assert_eq!(&got[..], &payload(&c, 0, 5_000)[..]);
}

/// X-DELTA-NODE6-5: a crash tears the last batch (needles that were written, never indexed, never receipted), and at the
/// open the server is short of descriptors for the one look that would tell a torn needle from a whole one. The scan's
/// read of the payload failed its check and the second look could not be made: the needle was indexed "with no verdict",
/// the client's retry of its put found the row and was answered with a receipt, and the shard stayed torn on this disk
/// until a read or the deep scrub met it - the chunk at 5 of 6 with the cluster's digest saying 6. It is left out of the
/// index now, nothing marked on the disk, and the retry writes a fresh needle. Both arms of the old code are entered: the
/// shortage at the second look (a), and, after an I/O error at the second look, at the policy's looks (b). RED by the old
/// arms (`intact = true`): the torn shard has a row after the rebuild and the retry writes nothing.
#[tokio::test]
async fn x_delta_node6_5_a_torn_tail_needle_that_meets_a_shortage_at_the_second_look_is_not_indexed_and_its_retry_writes_a_fresh_needle(
) {
    for at_policy in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let ssd = tempfile::tempdir().unwrap();
        let open_ssd = || {
            ShardStore::open(
                on_ssd(dir.path(), ssd.path()),
                key(),
                Arc::new(Faults::default()),
                cfg(),
            )
            .unwrap()
        };
        let (whole, torn) = (chunk(170), chunk(171));
        let (path, offset, len) = {
            let store = open_ssd();
            put(&store, 1, whole, 0, 9_000).await;
            put(&store, 1, torn, 0, 9_000).await;
            store.locate(1, &skey(torn, 0)).await.unwrap()
        };
        let (from, to) = payload_span(offset, len);
        // the batch was torn: one byte of the payload is wrong ON THE DISK
        flip_byte(&path, from + 100);
        let header_before = volume::header_at(&path, offset).unwrap().unwrap();
        lose_ssd(ssd.path());
        // the scan's read passes through the plans (and finds the wrong byte); the second look meets the shortage
        // (a), or an I/O error, and then the policy's looks meet the shortage (b)
        let shortage = flaky::plant_after(&path, from, to, flaky::Hit::Emfile, 1, None);
        let eio =
            at_policy.then(|| flaky::plant_after(&path, from, to, flaky::Hit::Eio, 1, Some(1)));
        let store = open_ssd();
        assert_eq!(
            store.stats()[0].opened,
            Opened::Rebuilt,
            "policy {at_policy}"
        );
        assert!(
            shortage.fired() >= 1 + u32::from(at_policy),
            "policy {at_policy}: the shortage did not fire where the second look is made"
        );
        drop((shortage, eio));
        assert!(
            store.has(Some(1), &skey(whole, 0)).await.unwrap().is_some(),
            "policy {at_policy}: the whole needle"
        );
        assert!(
            store
                .has(Some(1), &skey(torn, 0))
                .await
                .unwrap()
                .is_none(),
            "policy {at_policy}: a needle whose first read failed its check was indexed on no verdict"
        );
        // nothing is marked on the disk: its header and bytes stay
        assert_eq!(
            volume::header_at(&path, offset).unwrap().as_ref(),
            Some(&header_before),
            "policy {at_policy}: the needle was touched"
        );
        assert!(!void_at(&path, offset), "policy {at_policy}: voided");
        // the client's retry of its put: a fresh needle, which reads
        put(&store, 1, torn, 0, 9_000).await;
        let (path2, offset2, _) = store.locate(1, &skey(torn, 0)).await.unwrap();
        assert_ne!(
            (path2, offset2),
            (path.clone(), offset),
            "policy {at_policy}: the retry was answered from the index, nothing was written"
        );
        let (_, got) = store.get(Some(1), &skey(torn, 0), None).await.unwrap();
        assert_eq!(
            &got[..],
            &payload(&torn, 0, 9_000)[..],
            "policy {at_policy}"
        );
    }
}

/// X-DELTA-NODE6-2: the rebuild closed a volume at a header page the disk would not hand over after two looks made at
/// once, and the needles after it were left out of the index for good (the sealed volume is skipped by every later open),
/// counted as ONE - for a flaky cable's page that reads a minute later. The opening waits like the policy of the scrubs
/// and the window (a pause, a walk again; the policy's looks, 30 s apart): a page that reads again is walked on, the tail
/// is indexed, and the volume stays the one that takes appends. RED by the old end of the walk: the middle and the tail
/// shard have no row, no pause was made, and a put goes to a new volume.
#[tokio::test]
async fn x_delta_node6_2_a_header_page_that_reads_again_after_the_opening_waits_is_walked_on_and_the_tail_is_indexed(
) {
    let dir = tempfile::tempdir().unwrap();
    let ssd = tempfile::tempdir().unwrap();
    let open_ssd = || {
        ShardStore::open(
            on_ssd(dir.path(), ssd.path()),
            key(),
            Arc::new(Faults::default()),
            cfg(),
        )
        .unwrap()
    };
    let (first, middle, tail) = (chunk(175), chunk(176), chunk(177));
    let (path, at, _) = {
        let store = open_ssd();
        for c in [first, middle, tail] {
            put(&store, 1, c, 0, 9_000).await;
        }
        store.locate(1, &skey(middle, 0)).await.unwrap()
    };
    lose_ssd(ssd.path());
    // the page fails both looks of the first walk and then reads
    let planted = flaky::plant(&path, at, at + 1, flaky::Hit::Eio, Some(2));
    let store = open_ssd();
    assert_eq!(store.stats()[0].opened, Opened::Rebuilt);
    assert_eq!(planted.fired(), 2, "the page did not fail its two looks");
    drop(planted);
    let shard_dir = volume::shard_dir(&dir.path().join("azlin-data1"));
    assert_eq!(
        flaky::pauses(&shard_dir),
        vec![volume::UNREAD_GAP],
        "one pause, one more walk"
    );
    for (c, what) in [(first, "first"), (middle, "middle"), (tail, "tail")] {
        assert!(
            store.has(Some(1), &skey(c, 0)).await.unwrap().is_some(),
            "the {what} shard has no row: the walk ended at the page for good"
        );
    }
    // the volume was not closed: a put goes to it
    let c = chunk(178);
    put(&store, 1, c, 0, 1_000).await;
    let (path2, _, _) = store.locate(1, &skey(c, 0)).await.unwrap();
    assert_eq!(
        path2, path,
        "the volume that read again takes the next shard"
    );
}

/// X-DELTA-NODE6-2, the page that stays unread: the opening waits for it twice and ends the walk there, as before, but the
/// volume is left UNSEALED, so the open after this one reads it from the break again - the sealed volume was skipped for
/// good and the roughly 30,000 needles behind a 4 KiB page stayed out of the index. The first shard is indexed, the
/// others are not, no put goes to the volume, and when the page reads again at the next open the tail is indexed.
#[tokio::test]
async fn x_delta_node6_2_a_header_page_that_stays_unread_leaves_the_volume_unsealed_and_the_next_open_indexes_the_tail(
) {
    let dir = tempfile::tempdir().unwrap();
    let ssd = tempfile::tempdir().unwrap();
    let open_ssd = || {
        ShardStore::open(
            on_ssd(dir.path(), ssd.path()),
            key(),
            Arc::new(Faults::default()),
            cfg(),
        )
        .unwrap()
    };
    let (first, middle, tail) = (chunk(180), chunk(181), chunk(182));
    let (path, at, _) = {
        let store = open_ssd();
        for c in [first, middle, tail] {
            put(&store, 1, c, 0, 9_000).await;
        }
        store.locate(1, &skey(middle, 0)).await.unwrap()
    };
    lose_ssd(ssd.path());
    let shard_dir = volume::shard_dir(&dir.path().join("azlin-data1"));
    {
        let planted = flaky::plant(&path, at, at + 1, flaky::Hit::Eio, None);
        let store = open_ssd();
        assert_eq!(store.stats()[0].opened, Opened::Rebuilt);
        assert!(planted.fired() >= 6, "three walks of two looks each");
        drop(planted);
        assert_eq!(
            flaky::pauses(&shard_dir),
            vec![volume::UNREAD_GAP, volume::UNREAD_GAP],
            "the policy's looks: two pauses"
        );
        for (c, indexed) in [(first, true), (middle, false), (tail, false)] {
            assert_eq!(
                store.has(Some(1), &skey(c, 0)).await.unwrap().is_some(),
                indexed
            );
        }
        let v = store.volumes(1).await.unwrap();
        assert!(
            v.iter().all(|v| !v.sealed),
            "the volume with the break was sealed: {v:?}"
        );
        // closed to appends all the same
        let c = chunk(183);
        put(&store, 1, c, 0, 1_000).await;
        let (path2, _, _) = store.locate(1, &skey(c, 0)).await.unwrap();
        assert_ne!(
            path2, path,
            "a shard was appended to a volume with a page the disk will not read"
        );
    }
    // the page reads again: the next open - the index is the one the first open made - walks the volume from the break
    let store = open_ssd();
    assert_eq!(store.stats()[0].opened, Opened::Kept);
    for c in [first, middle, tail] {
        assert!(
            store.has(Some(1), &skey(c, 0)).await.unwrap().is_some(),
            "a shard behind the break is still out of the index after the page reads again"
        );
    }
    let (_, got) = store.get(Some(1), &skey(tail, 0), None).await.unwrap();
    assert_eq!(&got[..], &payload(&tail, 0, 9_000)[..]);
}

/// X-DELTA-NODE6-2, through the function the open calls: the rebuild waits for the page, the writer's catch-up
/// (`Patience::Never`) never does - its disk's puts wait behind it - and both count the bytes past the break (the file's
/// length less the break's offset, an upper bound) and leave the volume unsealed.
#[tokio::test]
async fn x_delta_node6_2_a_rebuild_waits_for_a_header_page_and_the_catch_up_does_not_and_both_count_the_bytes_past_it(
) {
    use super::recover::recover;
    let dir = tempfile::tempdir().unwrap();
    let (first, middle, tail) = (chunk(185), chunk(186), chunk(187));
    let (path, at) = {
        let store = open(dir.path(), &[1], cfg());
        for c in [first, middle, tail] {
            put(&store, 1, c, 0, 9_000).await;
        }
        let (path, at, _) = store.locate(1, &skey(middle, 0)).await.unwrap();
        (path, at)
    };
    let shard_dir = volume::shard_dir(&dir.path().join("azlin-data1"));
    for (patience, pauses) in [
        (volume::Patience::Waits, 2usize),
        (volume::Patience::Never, 0),
    ] {
        let planted = flaky::plant(&path, at, at + 1, flaky::Hit::Eio, None);
        let fresh = tempfile::tempdir().unwrap();
        let (mut ix, _) = super::index::Index::open(
            &fresh.path().join("ix.db"),
            super::index::IndexConfig { cache_kib: 1024 },
        )
        .unwrap();
        let before = flaky::pauses(&shard_dir).len();
        let found = recover(
            &mut ix,
            &shard_dir,
            true,
            false,
            cfg().volume_bytes,
            "disk1",
            &Faults::default(),
            patience,
        )
        .unwrap();
        drop(planted);
        assert_eq!(
            flaky::pauses(&shard_dir).len() - before,
            pauses,
            "{patience:?}"
        );
        let length = std::fs::metadata(&path).unwrap().len();
        assert_eq!(found.unreadable, 1, "{patience:?}");
        assert_eq!(
            found.left_out.get(),
            length - at,
            "{patience:?}: the bytes past the break are counted"
        );
        assert_eq!(found.dirty.len(), 1, "{patience:?}");
        assert!(ix.live(&skey(first, 0)).unwrap().is_some(), "{patience:?}");
        assert!(ix.live(&skey(middle, 0)).unwrap().is_none(), "{patience:?}");
        assert!(ix.live(&skey(tail, 0)).unwrap().is_none(), "{patience:?}");
        assert!(
            ix.volumes().unwrap().iter().all(|v| !v.sealed),
            "{patience:?}: the volume with the break was sealed"
        );
        // the note the open writes says it
        let note = super::recovery_note(true, &found).expect("a note");
        assert!(
            note.contains(&format!("up to {} bytes", length - at)) && note.contains("not sealed"),
            "{note}"
        );
    }
}
