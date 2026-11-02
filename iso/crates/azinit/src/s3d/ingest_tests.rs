//! The mode (b) write and the placed read on one server with twelve disks (stage 0): every chunk
//! becomes six shards on the disks its placement names, a chunk is saved with five receipts the
//! metadata group would accept, and reads take any four shards, even with disks gone.

use std::sync::Arc;
use std::time::Duration;

use azlin_proto::ingest::{bucket_id, chunk_id};
use azlin_proto::placement::liveness::OutSet;
use azlin_proto::placement::map::{ClusterMap, Dc, Disk, DiskState, Rule, Server};
use azlin_proto::placement::pg_of;
use bytes::Bytes;
use ed25519_dalek::SigningKey;

use super::*;
use crate::s3d::store::faults::{DiskFault, Faults};
use crate::s3d::store::shard::index::IndexConfig;
use crate::s3d::store::shard::reader::ReadConfig;
use crate::s3d::store::shard::{BurnInGate, DiskSpec, ShardConfig, ShardStore};

const BUCKET: &str = "drive-a";
const NONCE: [u8; 32] = [9; 32];

fn key() -> SigningKey {
    SigningKey::from_bytes(&[1; 32])
}

/// One server (id 1) with disks 1..=12 in one datacenter, signing with [`key`].
fn map() -> ClusterMap {
    let mut m = ClusterMap::first("test", Rule::ONE_SERVER, 0);
    m.epoch = 1;
    m.dcs.push(Dc {
        id: 1,
        name: "dc1".into(),
        metro: String::new(),
    });
    m.servers.push(Server {
        id: 1,
        dc: 1,
        name: "s1".into(),
        sign_pubkey: azlin_proto::b64(key().verifying_key().as_bytes()),
        cluster_addr: "127.0.0.1:1".into(),
        public_url: String::new(),
    });
    for id in 1..=12 {
        m.disks.push(Disk {
            id,
            server: 1,
            tag: format!("t{id}"),
            capacity_gb: 16_000,
            state: DiskState::In,
            weight_milli: 1000,
        });
    }
    m.meta_voters = vec![1];
    m
}

struct Stage0 {
    _dir: tempfile::TempDir,
    faults: Arc<Faults>,
    shards: Arc<StoreShards>,
    view: Arc<Placed>,
}

fn label(disk: u32) -> String {
    format!("azlin-data{disk}")
}

fn stage0() -> Stage0 {
    let dir = tempfile::tempdir().unwrap();
    let specs = (1..=12)
        .map(|id| DiskSpec {
            id,
            dir: dir.path().join(label(id)),
            index: None,
            tag: format!("t{id}"),
        })
        .collect();
    let cfg = ShardConfig {
        volume_bytes: 64 << 20,
        preallocate: false,
        queue_bytes: 64 << 20,
        queue_wait: Duration::from_secs(2),
        read: ReadConfig {
            threads: 2,
            queue: 64,
            direct: false,
            ..ReadConfig::default()
        },
        index: IndexConfig { cache_kib: 1024 },
        // the burn-in gate has its own tests in the store
        burnin: BurnInGate::Off,
    };
    let faults = Arc::new(Faults::default());
    let store = Arc::new(ShardStore::open(specs, key(), faults.clone(), cfg).unwrap());
    let shards = Arc::new(StoreShards {
        me: 1,
        store,
        cluster: None,
    });
    let view = Arc::new(Placed::new(map(), &OutSet::default()));
    Stage0 {
        _dir: dir,
        faults,
        shards,
        view,
    }
}

fn body(len: usize) -> Vec<u8> {
    let mut out = vec![0u8; len];
    blake3::Hasher::new()
        .update(b"ingest test body")
        .finalize_xof()
        .fill(&mut out);
    out
}

fn stream(b: &[u8]) -> impl futures::Stream<Item = Result<Bytes, NodeError>> + Unpin {
    // a body in uneven pieces, as a network delivers it
    let pieces: Vec<Result<Bytes, NodeError>> = b
        .chunks(700_001)
        .map(|c| Ok(Bytes::copy_from_slice(c)))
        .collect();
    futures::stream::iter(pieces)
}

async fn write(s: &Stage0, b: &[u8], limit: u32) -> Result<Written, NodeError> {
    write_body(
        s.shards.clone(),
        s.view.clone(),
        BUCKET,
        NONCE,
        limit,
        stream(b),
        azlin_proto::units::ByteSize::tib(1),
    )
    .await
}

async fn read_all(s: &Stage0, w: &Written) -> Result<Vec<u8>, NodeError> {
    let mut out = Vec::new();
    for c in &w.chunks {
        out.extend_from_slice(&read_chunk(&s.shards, &s.view, c).await?);
    }
    Ok(out)
}

fn fail(s: &Stage0, disk: u32, writes: bool, reads: bool) {
    s.faults.set(
        &label(disk),
        DiskFault {
            fail_writes: writes,
            fail_reads: reads,
            ..Default::default()
        },
    );
}

#[tokio::test]
async fn a_10_mib_object_becomes_three_chunks_of_six_shards_and_reads_back() {
    let s = stage0();
    let b = body(10 << 20);
    let w = write(&s, &b, 3).await.unwrap();
    assert_eq!(w.size, azlin_proto::units::ByteSize::of_len(b.len()));
    assert_eq!(w.md5, azlin_proto::hex(&azlin_proto::s3req::md5_digest(&b)));
    assert_eq!(w.chunks.len(), 3);
    for (i, c) in w.chunks.iter().enumerate() {
        assert!(c.is_placed());
        assert_eq!(c.id, chunk_id(&NONCE, 0, i as u32), "ids from the nonce");
        assert_eq!(c.epoch, 1);
    }
    let missing = s
        .view
        .check
        .commit(bucket_id(BUCKET), &w.chunks, &w.receipts)
        .expect("the metadata group accepts the receipts");
    assert!(missing.is_empty(), "every shard landed: {missing:?}");
    assert_eq!(read_all(&s, &w).await.unwrap(), b);
}

#[tokio::test]
async fn every_shard_lands_on_the_disk_its_placement_names() {
    let s = stage0();
    let w = write(&s, &body(5 << 20), 2).await.unwrap();
    for r in &w.receipts {
        let p = s.view.check.placer().place(pg_of(&r.chunk)).unwrap();
        assert_eq!(r.disk, p.disks[r.pos as usize], "position {}", r.pos);
    }
}

#[tokio::test]
async fn a_small_range_is_read_from_its_data_shard_alone() {
    let s = stage0();
    let b = body(3 << 20);
    let w = write(&s, &b, 1).await.unwrap();
    let c = &w.chunks[0];
    let p = s.view.check.placer().place(pg_of(&c.id)).unwrap();
    // only the disk of data shard 0 still reads
    for d in p.disks.iter().skip(1) {
        fail(&s, *d, false, true);
    }
    let got = read_part(&s.shards, &s.view, c, 1000, 5000).await.unwrap();
    assert_eq!(&got[..], &b[1000..6000]);
}

#[tokio::test]
async fn with_two_disks_failing_writes_every_chunk_is_saved_on_substitutes() {
    let s = stage0();
    fail(&s, 3, true, false);
    fail(&s, 7, true, false);
    let b = body(9 << 20);
    let w = write(&s, &b, 3).await.unwrap();
    assert!(w.receipts.iter().all(|r| r.disk != 3 && r.disk != 7));
    s.view
        .check
        .commit(bucket_id(BUCKET), &w.chunks, &w.receipts)
        .expect("saved");
    assert_eq!(read_all(&s, &w).await.unwrap(), b);
}

#[tokio::test]
async fn with_two_disks_unreadable_every_object_still_reads() {
    let s = stage0();
    let b = body(9 << 20);
    let w = write(&s, &b, 3).await.unwrap();
    fail(&s, 2, false, true);
    fail(&s, 11, false, true);
    assert_eq!(read_all(&s, &w).await.unwrap(), b);
}

#[tokio::test]
async fn a_chunk_with_three_shards_unreadable_fails_rather_than_returning_wrong_bytes() {
    let s = stage0();
    let w = write(&s, &body(4 << 20), 1).await.unwrap();
    let c = &w.chunks[0];
    let p = s.view.check.placer().place(pg_of(&c.id)).unwrap();
    for d in &p.disks[..3] {
        fail(&s, *d, false, true);
    }
    assert!(read_chunk(&s.shards, &s.view, c).await.is_err());
}

#[tokio::test]
async fn a_flipped_bit_on_a_disk_never_reaches_the_object_bytes() {
    let s = stage0();
    let b = body(4 << 20);
    let w = write(&s, &b, 1).await.unwrap();
    let c = &w.chunks[0];
    let p = s.view.check.placer().place(pg_of(&c.id)).unwrap();
    s.faults.set(
        &label(p.disks[1]),
        DiskFault {
            bitflip_reads: 10,
            ..Default::default()
        },
    );
    assert_eq!(read_chunk(&s.shards, &s.view, c).await.unwrap(), b);
    // TESTREVIEW27 ingest_tests.rs:246: the fault fired - the disk flipped bits of a read, and
    // the bytes still came back right
    let left = s
        .faults
        .snapshot()
        .get(&label(p.disks[1]))
        .map(|f| f.bitflip_reads);
    assert!(
        left.is_some_and(|n| n < 10),
        "no read of the flipping disk: {left:?}"
    );
}

#[tokio::test]
async fn a_body_longer_than_its_session_allows_is_refused() {
    let s = stage0();
    assert!(write(&s, &body(5 << 20), 1).await.is_err());
}

#[tokio::test]
async fn an_empty_body_has_no_chunks() {
    let s = stage0();
    let w = write(&s, &[], 1).await.unwrap();
    assert!(w.chunks.is_empty() && w.receipts.is_empty());
    assert_eq!(w.size, azlin_proto::units::ByteSize::ZERO);
}

#[test]
fn a_session_allows_the_chunks_its_declared_size_needs() {
    assert_eq!(chunk_limit(0), 1);
    assert_eq!(chunk_limit(1), 1);
    assert_eq!(chunk_limit(4 << 20), 1);
    assert_eq!(chunk_limit((4 << 20) + 1), 2);
}

/// The fault layer's buggy writer: one parity shard of the chunk is wrong but its own hash fits
/// it. The chunk is saved and its data shards read back right; a decode that has to use the bad
/// parity shard fails the chunk's hash rather than returning other bytes, which is how the
/// check and the scrub find such a chunk.
#[tokio::test]
async fn a_chunk_coded_with_a_wrong_parity_shard_is_caught_by_its_hash_and_never_served() {
    use std::sync::atomic::Ordering;
    let s = stage0();
    s.faults.corrupt_parity.store(1, Ordering::Relaxed);
    let b = body(4 << 20);
    let w = write(&s, &b, 1).await.unwrap();
    assert_eq!(
        s.faults.corrupt_parity.load(Ordering::Relaxed),
        0,
        "the writer took the fault"
    );
    let c = &w.chunks[0];
    assert_eq!(read_chunk(&s.shards, &s.view, c).await.unwrap(), b);
    // with data shard 0 and the good parity shard gone, only the bad parity shard can stand in
    let p = s.view.check.placer().place(pg_of(&c.id)).unwrap();
    fail(&s, p.disks[0], false, true);
    fail(&s, p.disks[5], false, true);
    assert!(read_chunk(&s.shards, &s.view, c).await.is_err());
}

#[tokio::test]
async fn a_write_puts_nothing_on_a_disk_the_overlay_skips() {
    let s = stage0();
    let mut skip = OutSet::default();
    skip.disks.insert(5);
    let view = Arc::new(Placed::with_skip(map(), &OutSet::default(), skip));
    let b = body(9 << 20);
    let w = write_body(
        s.shards.clone(),
        view.clone(),
        BUCKET,
        NONCE,
        3,
        stream(&b),
        azlin_proto::units::ByteSize::tib(1),
    )
    .await
    .unwrap();
    assert!(w.receipts.iter().all(|r| r.disk != 5), "disk 5 is skipped");
    view.check
        .commit(bucket_id(BUCKET), &w.chunks, &w.receipts)
        .expect("saved on substitutes");
}

/// A disk that drains (the disk monitor advised it, or the map says so) still holds its shards
/// until the PG engine moved them, and readers find them there. A whole-chunk read asks the
/// positions on other disks first: its fifth, spare read went to the draining disk too and kept
/// a slow disk busy with reads nobody waited for, while its drain waited for the disk.
#[tokio::test]
async fn a_chunk_read_leaves_the_shard_on_a_draining_disk_for_last() {
    let s = stage0();
    let b = body(4 << 20);
    let w = write(&s, &b, 1).await.unwrap();
    let c = &w.chunks[0];
    let p = s.view.check.placer().place(pg_of(&c.id)).unwrap();
    let slow = p.disks[0];
    let draining = Placed::new(
        map().with_draining(&[slow].into_iter().collect()),
        &OutSet::default(),
    );
    let reads = |d: u32| {
        s.shards
            .store
            .stats()
            .into_iter()
            .find(|x| x.disk == d)
            .map(|x| x.read.reads)
            .unwrap()
    };
    let before = reads(slow);
    for _ in 0..5 {
        assert_eq!(read_chunk(&s.shards, &draining, c).await.unwrap(), b);
    }
    assert_eq!(reads(slow), before, "the draining disk was not read");
}
