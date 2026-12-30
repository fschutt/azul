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
use crate::s3d::cluster::NotKnown;
use crate::s3d::store::faults::{DiskFault, Faults};
use crate::s3d::store::shard::index::IndexConfig;
use crate::s3d::store::shard::reader::ReadConfig;
use crate::s3d::store::shard::{BurnInGate, DiskSpec, ShardConfig, ShardStore};

pub(crate) const BUCKET: &str = "drive-a";
const NONCE: [u8; 32] = [9; 32];

fn key() -> SigningKey {
    SigningKey::from_bytes(&[1; 32])
}

/// One server (id 1) with disks 1..=12 in one datacenter, signing with [`key`].
fn map() -> ClusterMap {
    let mut m = azlin_proto::placement::fixture::first("test", Rule::ONE_SERVER, 0);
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
        ..azlin_proto::placement::fixture::server(1, 1)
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
    m.meta_eligible = vec![1];
    m
}

pub(crate) struct Stage0 {
    pub(crate) _dir: tempfile::TempDir,
    pub(crate) faults: Arc<Faults>,
    pub(crate) shards: Arc<StoreShards>,
    pub(crate) view: Arc<Placed>,
}

fn label(disk: u32) -> String {
    format!("azlin-data{disk}")
}

pub(crate) fn stage0() -> Stage0 {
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

pub(crate) fn body(len: usize) -> Vec<u8> {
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

/// The disks the placement names for the object's chunk `i` (the object is written under [`NONCE`]).
fn homes_of(s: &Stage0, i: u32) -> Vec<u32> {
    s.view
        .check
        .placer()
        .place(pg_of(&chunk_id(&NONCE, 0, i)))
        .unwrap()
        .disks
        .to_vec()
}

/// The reads and writes a disk's faults answered with an error, as `/admin/status` shows them.
fn errors_of(s: &Stage0, disk: u32) -> u64 {
    s.faults
        .status()
        .disks
        .get(&label(disk))
        .map_or(0, |f| f.errors)
}

/// The two disks that fail their writes are two of the first chunk's own homes (REVIEW28 B3-TS8:
/// the test named disks 3 and 7, and nothing said the placement of its chunks used them, so it
/// could pass without testing anything), the fault must have refused a write on each of them, and
/// the substitutes must hold the shards instead.
#[tokio::test]
async fn with_two_disks_failing_writes_every_chunk_is_saved_on_substitutes() {
    let s = stage0();
    let homes = homes_of(&s, 0);
    let (a, b2) = (homes[1], homes[4]);
    assert_ne!(a, b2);
    fail(&s, a, true, false);
    fail(&s, b2, true, false);
    let b = body(9 << 20);
    let w = write(&s, &b, 3).await.unwrap();
    assert!(w.receipts.iter().all(|r| r.disk != a && r.disk != b2));
    for d in [a, b2] {
        assert!(
            errors_of(&s, d) > 0,
            "disk {d}, a home of the first chunk, was never asked to write: the fault did not fire"
        );
    }
    // every chunk still has its shards: a receipt for each position, none on the failing disks
    for c in &w.chunks {
        let positions = w.receipts.iter().filter(|r| r.chunk == c.id).count();
        assert!(
            positions >= 5,
            "chunk {:?} was saved with {positions} receipts",
            c.id
        );
    }
    s.view
        .check
        .commit(bucket_id(BUCKET), &w.chunks, &w.receipts)
        .expect("saved");
    assert_eq!(read_all(&s, &w).await.unwrap(), b);
}

/// How many I/Os of `disk`'s fault changed (its `hits`).
fn hits_of(s: &Stage0, disk: u32) -> u64 {
    s.faults
        .status()
        .disks
        .get(&label(disk))
        .map_or(0, |f| f.hits)
}

/// Waits (3 s at most) until the fault on `disk` changed an I/O: the proof that the fault fired.
async fn fault_fired(s: &Stage0, disk: u32) -> bool {
    for _ in 0..60 {
        if hits_of(s, disk) > 0 {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    false
}

/// A disk that waits `ms` before each I/O.
fn slow(s: &Stage0, disk: u32, ms: u64) {
    s.faults.set(
        &label(disk),
        DiskFault {
            slow_io_ms: Some(azlin_proto::units::Millis::new(ms)),
            ..Default::default()
        },
    );
}

/// REVIEW28 C4-2 (work order T3): a write is ACKNOWLEDGED at five receipts - it does not wait for
/// the slow disk of the sixth shard. The scenario disk-latency-tail was this property's only guard,
/// and it passed a store that waited on every spike. Red when the acknowledgement waits for all
/// six receipts (`ACK_RECEIPTS` raised to `SHARDS`), or the writer lingers seconds for its sixth
/// shard after the chunk is saved (`SIXTH_GRACE`).
#[tokio::test]
async fn c4_2_a_write_is_acknowledged_without_its_slow_sixth_disk() {
    let s = stage0();
    let sixth = homes_of(&s, 0)[5];
    slow(&s, sixth, 2000);
    let b = body(3 << 20);
    let began = std::time::Instant::now();
    let w = write(&s, &b, 1).await.unwrap();
    let took = began.elapsed();
    assert!(
        took < Duration::from_millis(1000),
        "the write waited {took:?} for the sixth shard's disk, which waits 2 s an I/O"
    );
    assert!(
        fault_fired(&s, sixth).await,
        "the sixth shard's disk was never asked to write: the fault did not fire"
    );
    let saved = w
        .receipts
        .iter()
        .filter(|r| r.chunk == chunk_id(&NONCE, 0, 0))
        .count();
    assert!(saved >= 5, "the chunk was saved with {saved} receipts");
    assert_eq!(read_all(&s, &w).await.unwrap(), b);
}

/// REVIEW28 C4-2 (work order T3): a whole-chunk read asks five of the six shards and takes the
/// FIRST FOUR that arrive: it does not wait for the fifth, whose disk is slow. Red when the read
/// waits for every shard it asked (the stop of `ReadPlan` at `enough` shards deleted).
#[tokio::test]
async fn c4_2_a_whole_chunk_read_does_not_wait_for_the_fifth_shard() {
    let s = stage0();
    let b = body(3 << 20);
    let w = write(&s, &b, 1).await.unwrap();
    // the fifth position of five asked: positions 0-3 answer, the fifth is not needed
    let fifth = homes_of(&s, 0)[4];
    slow(&s, fifth, 2000);
    let began = std::time::Instant::now();
    let got = read_all(&s, &w).await.unwrap();
    let took = began.elapsed();
    assert_eq!(got, b);
    assert!(
        took < Duration::from_millis(1000),
        "the read waited {took:?} for the fifth shard's disk, which waits 2 s an I/O"
    );
    assert!(
        fault_fired(&s, fifth).await,
        "the fifth shard's disk was never asked to read: the premise (five asked) does not hold"
    );
}

/// Two of the first chunk's data shards sit on the disks that go unreadable: the receipts name
/// them before the faults are set (a shard lay there), and the faults answered a read on at least
/// one of them while the object was read back (REVIEW28 B3-TS8).
#[tokio::test]
async fn with_two_disks_unreadable_every_object_still_reads() {
    let s = stage0();
    let b = body(9 << 20);
    let w = write(&s, &b, 3).await.unwrap();
    let homes = homes_of(&s, 0);
    let (a, b2) = (homes[0], homes[1]);
    for d in [a, b2] {
        assert!(
            w.receipts
                .iter()
                .any(|r| r.disk == d && r.chunk == chunk_id(&NONCE, 0, 0)),
            "no shard of the first chunk lay on disk {d}"
        );
    }
    fail(&s, a, false, true);
    fail(&s, b2, false, true);
    assert_eq!(read_all(&s, &w).await.unwrap(), b);
    assert!(
        errors_of(&s, a) + errors_of(&s, b2) > 0,
        "no read of the unreadable disks: the fault did not fire"
    );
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

/// The skipped disk is a home of the first chunk (REVIEW28 B3-TS8: the test named disk 5 and nothing
/// said the placement of its chunks used it): without the skip the first chunk puts a shard there,
/// with it no receipt names the disk and the chunk is saved on a substitute.
#[tokio::test]
async fn a_write_puts_nothing_on_a_disk_the_overlay_skips() {
    let s = stage0();
    let skipped = homes_of(&s, 0)[2];
    let mut skip = OutSet::default();
    skip.disks.insert(skipped);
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
    assert!(
        w.receipts
            .iter()
            .filter(|r| r.chunk == chunk_id(&NONCE, 0, 0))
            .count()
            >= 5,
        "the first chunk was saved with fewer than 5 receipts"
    );
    assert!(
        w.receipts.iter().all(|r| r.disk != skipped),
        "disk {skipped} is skipped"
    );
    view.check
        .commit(bucket_id(BUCKET), &w.chunks, &w.receipts)
        .expect("saved on substitutes");
}

/// REVIEW28 B3-TS9: the failure path from the disks to the garbage collection, in one test. Eight of
/// the twelve disks refuse their writes, so a chunk can get four receipts and no more; the body is
/// refused with the shards the four healthy disks took. The session's abort (what
/// `placed::abort_session` proposes, applied by the state machine as the Raft log would) puts its
/// nonce into `orphans`, the GC's queue names the chunk's ids, and `drop_chunks` takes the four
/// shards off the disks. Before, the write path was tested without a session and the GC without a
/// write: a refusal that left shards on disks the queue never named would have passed both.
/// `abort_session` itself is a proposal and a log line; it needs a node, and the apply it proposes
/// is what the test runs.
#[tokio::test]
async fn b3_ts9_a_refused_chunk_s_shards_are_named_by_the_queue_and_dropped_by_the_gc() {
    use azlin_proto::raft::{QuotaCheck, RaftRequest, RaftResponse, StoredBytes};
    use azlin_proto::shard::{Held, ShardKey};
    let s = stage0();
    for d in 1..=8 {
        fail(&s, d, true, false);
    }
    // the session the write runs under, as the leader opened it
    let mut db = crate::s3d::meta::db::MetaDb::open_memory().unwrap();
    let apply = |db: &mut crate::s3d::meta::db::MetaDb, index: u64, req: RaftRequest| {
        let tx = db.conn.transaction().unwrap();
        let r = crate::s3d::meta::db::MetaDb::apply(&tx, index, &req).unwrap();
        tx.commit().unwrap();
        r
    };
    let session = [3u8; 16];
    let opened = RaftRequest::SessionOpen {
        bucket: BUCKET.into(),
        session,
        nonce: NONCE,
        reserved: 100,
        chunk_limit: 1,
        ttl_secs: 3600,
        at: 10,
        quota: QuotaCheck::Enforce(StoredBytes(u64::MAX)),
        replaces: None,
    };
    assert_eq!(apply(&mut db, 1, opened), RaftResponse::Ok);

    // the write is refused: four disks took a shard, the other eight refused
    let refused = write(&s, &body(4 << 20), 1).await;
    assert!(refused.is_err(), "a chunk with four receipts was saved");
    let id = chunk_id(&NONCE, 0, 0);
    let keys: Vec<ShardKey> = (0..6u8)
        .map(|pos| ShardKey {
            pg: azlin_proto::placement::pg_of(&id),
            chunk: id,
            pos,
        })
        .collect();
    let mut on_disks = 0;
    for d in 9..=12 {
        for held in s.shards.store.peek(d, keys.clone()).await.unwrap() {
            on_disks += usize::from(matches!(held, Held::Live { .. }));
        }
    }
    // the writer goes around the refusing disks as far as it can; the four healthy ones cannot
    // hold five shards of a chunk, and what they took stays on them
    assert!(
        (1..5).contains(&on_disks),
        "{on_disks} shards of the refused chunk are on the healthy disks"
    );

    // the abort the write path proposes, then the GC's queue and its pass
    assert_eq!(
        apply(&mut db, 2, RaftRequest::SessionAbort { session, at: 12 }),
        RaftResponse::Ok
    );
    let queued = crate::s3d::gc::queued(&db).unwrap();
    assert!(
        queued.chunks.contains(&id),
        "the queue does not name the refused chunk: {queued:?}"
    );
    let (dropped, errors) = crate::s3d::gc::drop_chunks(&s.shards.store, &queued.chunks).await;
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(
        dropped, on_disks as u64,
        "the shards the refusal left on the disks"
    );
    for d in 9..=12 {
        let held = s.shards.store.peek(d, keys.clone()).await.unwrap();
        assert!(
            held.iter().all(|h| !matches!(h, Held::Live { .. })),
            "disk {d} still holds a shard of the refused chunk: {held:?}"
        );
    }
}

/// REVIEW28 B3-TS9, the placement under the failure it tests: the positions of a chunk run at once,
/// and each that finds its home dead computes its substitute from the disks dead when IT failed. Two
/// that fail in the other order than their numbers each take the first free disk of their own order,
/// and that can be one disk: b3_ts9_a_refused_chunk_s_shards_... saw two shards of a chunk on one
/// healthy disk in half of its runs (the commit counts one per disk, so a write that had room lost a
/// receipt and a refused one left a shard for the collection to find). The scenario here is the
/// test's, made deterministic: every refusing disk is dead, and the later position of a pair of
/// positions whose homes refuse fails FIRST. Without the claim the two choose the same disk (the
/// computation the writer made then, asserted so that the case cannot go vacuous); with it they do not.
#[tokio::test]
async fn b3_ts9_two_positions_that_go_around_their_dead_homes_never_choose_one_disk() {
    let s = stage0();
    let id = chunk_id(&NONCE, 0, 0);
    let (pg, placement) = s.view.placement(&id).unwrap();
    let placer = s.view.check.placer();
    let refusing: BTreeSet<u32> = (1..=8).collect();
    let going: Vec<u8> = homes_of(&s, 0)
        .iter()
        .enumerate()
        .filter(|(_, home)| refusing.contains(home))
        .filter_map(|(pos, _)| u8::try_from(pos).ok())
        .collect();
    let home = |pos: u8| placement.disks[usize::from(pos)];
    // the disks dead when `pos` fails: every refusing disk but the homes of the positions that fail
    // after it
    let dead_for = |failed_before: &[u8]| {
        let mut out = OutSet::default();
        for d in &refusing {
            let a_home_still_live = going
                .iter()
                .any(|p| home(*p) == *d && !failed_before.contains(p));
            if !a_home_still_live {
                out.disks.insert(*d);
            }
        }
        out
    };
    let old = |pos: u8, failed_before: &[u8]| -> Option<u32> {
        placer
            .substitutes(pg, &placement, &dead_for(failed_before))
            .get(usize::from(pos))
            .copied()
            .flatten()
    };
    // a pair that collides without the claim: `later` (the higher position) fails first
    let mut pair = None;
    for (i, &first) in going.iter().enumerate() {
        for &second in &going[i + 1..] {
            let (earlier, later) = (first.min(second), first.max(second));
            let chose_later = old(later, &[later]);
            let chose_earlier = old(earlier, &[later, earlier]);
            if chose_later.is_some() && chose_later == chose_earlier {
                pair = Some((earlier, later));
            }
        }
    }
    let (earlier, later) = pair.expect(
        "two positions with refusing homes chose one disk in the old computation: the case this test is about",
    );
    // the same two failures with the claim: the first to fail takes the disk, the other finds it gone
    let dead = Mutex::new(dead_for(&[later]));
    let claimed = Mutex::new(BTreeMap::new());
    let first = choose_substitute(placer, pg, &placement, &dead, &claimed, later)
        .expect("the first to fail found a disk");
    *dead.lock().unwrap() = dead_for(&[later, earlier]);
    // `assert_ne!(Some(d), None)` passed when the second found NO disk (X-DELTA-TESTFIX-6)
    let second = choose_substitute(placer, pg, &placement, &dead, &claimed, earlier)
        .expect("the second to fail found a disk too: no disk left is no answer here");
    assert_ne!(first, second, "two positions chose disk {first}");
    assert_eq!(
        *claimed.lock().unwrap(),
        BTreeMap::from([(later, first), (earlier, second)]),
        "each position holds the disk it chose, and nothing else is claimed"
    );
    // stage 0 is one server with a limit of six: no limit binds here, so this test cannot see a
    // choice that breaks one - the tests below run the same choices under a rule with limits
}

// ---- X-DELTA-TESTFIX-2, -6: positions that go around a skipped datacenter or dead disks, under limits ----

/// The signing key of server `server` of [`three_dcs`].
pub(super) fn server_key(server: u32) -> SigningKey {
    SigningKey::from_bytes(&[server as u8; 32])
}

/// Three datacenters of three servers of three disks under `Rule::THREE_DCS` (two shards of a chunk
/// per datacenter, one per server, servers not used whole), ids from 1 in that order, each server
/// signing with [`server_key`]. The stage-0 map above is one server with a limit of six: no limit
/// binds there, so two positions that go around their homes cannot break one.
pub(super) fn three_dcs() -> ClusterMap {
    let mut m = azlin_proto::placement::fixture::first("test", Rule::THREE_DCS, 0);
    m.epoch = 1;
    let (mut server, mut disk) = (0u32, 0u32);
    for dc in 1..=3u32 {
        m.dcs.push(Dc {
            id: dc,
            name: format!("dc{dc}"),
            metro: String::new(),
        });
        for _ in 0..3 {
            server += 1;
            m.servers.push(Server {
                id: server,
                dc,
                name: format!("s{server}"),
                sign_pubkey: azlin_proto::b64(server_key(server).verifying_key().as_bytes()),
                cluster_addr: format!("127.0.0.{server}:1"),
                ..azlin_proto::placement::fixture::server(server, dc)
            });
            for _ in 0..3 {
                disk += 1;
                m.disks.push(Disk {
                    id: disk,
                    server,
                    tag: format!("t{disk}"),
                    capacity_gb: 16_000,
                    state: DiskState::In,
                    weight_milli: 1000,
                });
            }
        }
    }
    m.meta_eligible = vec![1];
    m
}

/// The shard RPCs of [`three_dcs`]: every server answers a put with the receipt it signs, except
/// the disks of `fail`, which answer with an error after the time they name - so the order in which
/// the positions of a chunk find their homes dead is the test's, on paused time. `failed` lists the
/// positions whose put failed, in order.
struct Cluster {
    fail: BTreeMap<u32, Duration>,
    failed: Mutex<Vec<u8>>,
}

impl Shards for Cluster {
    async fn put(&self, server: ServerId, req: PutShard, payload: Bytes) -> Wrote<Receipt> {
        if let Some(after) = self.fail.get(&req.disk) {
            tokio::time::sleep(*after).await;
            self.failed.lock().unwrap().push(req.key.pos);
            let why = format!("disk {} does not answer", req.disk);
            return Wrote::NotKnown(NotKnown::NoAnswer(why));
        }
        let len = u32::try_from(payload.len()).unwrap();
        Wrote::Stored(
            Receipt {
                epoch: req.epoch,
                bucket: req.bucket,
                chunk: req.key.chunk,
                pos: req.key.pos,
                disk: req.disk,
                len,
                blake3: req.blake3,
                sig: [0; 64],
            }
            .signed(&server_key(server)),
        )
    }

    async fn get(&self, _: ServerId, _: GetShard) -> Result<(GetReply, Bytes), String> {
        Err("this cluster is only written".into())
    }
}

/// The length of the chunks these tests write, and how many of them they sweep.
const CHUNK_LEN: usize = 4000;
const CHUNKS: u32 = 64;

/// The promise the disks a chunk's six positions ended on break, if one: every position has a
/// disk, no disk is used twice or is dead (`gone` is what is dead at the end), no server and no
/// datacenter holds more shards than the loosening the joint placement of `gone` needs allows
/// (`Placer::substituted` and the rule's limits for it), and the metadata group accepts the receipts
/// the disks' servers sign (`AckCheck::commit`: one per position, none missing).
fn broken_promise(
    view: &Placed,
    id: [u8; 16],
    gone: &OutSet,
    finals: &[Option<u32>],
) -> Option<String> {
    let placer = view.check.placer();
    let Some(disks) = finals.iter().copied().collect::<Option<Vec<u32>>>() else {
        return Some(format!("a position found no disk: {finals:?}"));
    };
    let distinct: BTreeSet<u32> = disks.iter().copied().collect();
    if distinct.len() != disks.len() {
        return Some(format!("two positions on one disk: {disks:?}"));
    }
    let (mut per_server, mut per_dc) = (BTreeMap::<u32, u8>::new(), BTreeMap::<u32, u8>::new());
    for d in &disks {
        let (server, dc) = placer.location(*d).unwrap();
        *per_server.entry(server).or_default() += 1;
        *per_dc.entry(dc).or_default() += 1;
        if gone.disks.contains(d) || gone.servers.contains(&server) || gone.dcs.contains(&dc) {
            return Some(format!("disk {d} is dead: {disks:?}"));
        }
    }
    let (pg, placement) = view.placement(&id).unwrap();
    let (dc_limit, server_limit) =
        Rule::THREE_DCS.limits(placer.substituted(pg, &placement, gone).1);
    if let Some((server, n)) = per_server.iter().find(|(_, n)| **n > server_limit) {
        return Some(format!(
            "{n} shards on server {server}, at most {server_limit}: {disks:?}"
        ));
    }
    if let Some((dc, n)) = per_dc.iter().find(|(_, n)| **n > dc_limit) {
        return Some(format!(
            "{n} shards in datacenter {dc}, at most {dc_limit}: {disks:?}"
        ));
    }
    let chunk = ChunkRef::placed(id, CHUNK_LEN as u32, [7; 32], view.epoch());
    let receipts: Vec<Receipt> = disks
        .iter()
        .enumerate()
        .map(|(pos, d)| {
            Receipt {
                epoch: view.epoch(),
                bucket: bucket_id(BUCKET),
                chunk: id,
                pos: pos as u8,
                disk: *d,
                len: azlin_proto::shard::shard_len(CHUNK_LEN, DATA_SHARDS) as u32,
                blake3: [pos as u8; 32],
                sig: [0; 64],
            }
            .signed(&server_key(view.server_of(*d).unwrap()))
        })
        .collect();
    match view.check.commit(bucket_id(BUCKET), &[chunk], &receipts) {
        Ok(missing) if missing.is_empty() => None,
        Ok(missing) => Some(format!("positions without a valid receipt: {missing:?}")),
        Err(e) => Some(format!("the metadata group refuses the commit: {e}")),
    }
}

/// The writer's accounting before X-DELTA-TESTFIX-2, kept as the control of the sweep below: the
/// disks the other positions took joined the dead set, where no limit counts them.
fn choose_substitute_by_the_dead_set(
    placer: &Placer,
    pg: u32,
    placement: &Placement,
    dead: &Mutex<OutSet>,
    claimed: &Mutex<BTreeMap<u8, DiskId>>,
    pos: u8,
) -> Option<u32> {
    let mut taken = claimed.lock().unwrap();
    let mut out = dead.lock().unwrap().clone();
    out.disks
        .extend(taken.iter().filter(|(at, _)| **at != pos).map(|(_, d)| *d));
    let chosen = placer
        .substitutes(pg, placement, &out)
        .get(usize::from(pos))
        .copied()
        .flatten();
    match chosen {
        Some(disk) => {
            taken.insert(pos, disk);
        }
        None => {
            taken.remove(&pos);
        }
    }
    chosen
}

/// X-DELTA-TESTFIX-2, -6: `choose_substitute` hands what the other positions took to the placer as
/// occupants. The positions with a home in the datacenter of position 0's home go around it - (a) the
/// datacenter is skipped from the start, (b) their disks die one after the other - in both orders of
/// failure, over a sweep of chunks, under limits that bind (the stage-0 map has none). After the
/// last choice every position has a disk, none is dead or twice used, no server or datacenter holds
/// more than the joint placement allows, and the metadata group accepts the receipts. The control is
/// the old accounting (the claimed disks as dead disks): it breaks that somewhere in the same sweep,
/// or the sweep is about nothing.
#[test]
fn x_delta_testfix_2_positions_that_go_around_a_skipped_datacenter_or_dead_disks_break_no_limit() {
    let map = three_dcs();
    let plain = Placed::new(map.clone(), &OutSet::default());
    let placer = plain.check.placer();
    type Choose = fn(
        &Placer,
        u32,
        &Placement,
        &Mutex<OutSet>,
        &Mutex<BTreeMap<u8, DiskId>>,
        u8,
    ) -> Option<u32>;
    let chooses: [Choose; 2] = [choose_substitute_by_the_dead_set, choose_substitute];
    let mut broken: [Vec<String>; 2] = [Vec::new(), Vec::new()];
    for (which, choose) in chooses.into_iter().enumerate() {
        for i in 0..CHUNKS {
            let id = chunk_id(&NONCE, 0, i);
            let (pg, placement) = plain.placement(&id).unwrap();
            let home = |pos: u8| placement.disks[usize::from(pos)];
            let dc_of = |d: u32| placer.location(d).unwrap().1;
            let going: Vec<u8> = (0..SHARDS as u8)
                .filter(|pos| dc_of(home(*pos)) == dc_of(home(0)))
                .collect();
            assert_eq!(going.len(), 2, "two homes in a datacenter");
            for skipped in [true, false] {
                let mut gone = OutSet::default();
                if skipped {
                    gone.dcs.insert(dc_of(home(0)));
                } else {
                    gone.disks.extend(going.iter().map(|pos| home(*pos)));
                }
                // the metadata group's check of the writer: a writer that goes around a skipped
                // datacenter is judged by a check that knows the skip (its datacenter limit is the
                // loosening the substitutes needed); disks that died while it wrote are no skip
                let view = if skipped {
                    Placed::with_skip(map.clone(), &OutSet::default(), gone.clone())
                } else {
                    Placed::new(map.clone(), &OutSet::default())
                };
                for order in [
                    going.clone(),
                    going.iter().rev().copied().collect::<Vec<u8>>(),
                ] {
                    let dead = Mutex::new(if skipped {
                        gone.clone()
                    } else {
                        OutSet::default()
                    });
                    let claimed = Mutex::new(BTreeMap::new());
                    for &pos in &order {
                        if !skipped {
                            dead.lock().unwrap().disks.insert(home(pos));
                        }
                        choose(placer, pg, &placement, &dead, &claimed, pos);
                    }
                    let taken = claimed.lock().unwrap().clone();
                    let finals: Vec<Option<u32>> = (0..SHARDS as u8)
                        .map(|pos| {
                            if going.contains(&pos) {
                                taken.get(&pos).copied()
                            } else {
                                Some(home(pos))
                            }
                        })
                        .collect();
                    if let Some(why) = broken_promise(&view, id, &gone, &finals) {
                        let kind = if skipped {
                            "skipped datacenter"
                        } else {
                            "dead disks"
                        };
                        broken[which].push(format!(
                            "chunk {i}, {kind}, position {} fails first: {why}",
                            order[0]
                        ));
                    }
                }
            }
        }
    }
    let [old, new] = &broken;
    eprintln!(
        "the old accounting broke {} of {} cases, choose_substitute {}",
        old.len(),
        CHUNKS * 4,
        new.len()
    );
    assert!(
        new.is_empty(),
        "choose_substitute broke a limit in {} cases, the first: {:?}",
        new.len(),
        new.first()
    );
    assert!(
        !old.is_empty(),
        "the old accounting broke nothing in this sweep: it is about nothing"
    );
}

/// X-DELTA-TESTFIX-2, through `write_chunk` (the writer's own entry): two homes of one datacenter
/// die while the chunk is written, one after the other, in both orders (their failure times are
/// the test's, on paused time). The chunk is saved with a receipt for each position on distinct
/// disks, no limit is broken and the metadata group accepts the commit.
#[tokio::test(start_paused = true)]
async fn x_delta_testfix_2_a_chunk_that_loses_two_homes_of_a_datacenter_breaks_no_limit_in_either_order(
) {
    let view = Arc::new(Placed::new(three_dcs(), &OutSet::default()));
    let placer = view.check.placer();
    for i in 0..CHUNKS {
        let id = chunk_id(&NONCE, 0, i);
        let (_, placement) = view.placement(&id).unwrap();
        let home = |pos: u8| placement.disks[usize::from(pos)];
        let dc_of = |d: u32| placer.location(d).unwrap().1;
        let going: Vec<u8> = (0..SHARDS as u8)
            .filter(|pos| dc_of(home(*pos)) == dc_of(home(0)))
            .collect();
        assert_eq!(going.len(), 2, "two homes in a datacenter");
        let mut gone = OutSet::default();
        gone.disks.extend(going.iter().map(|pos| home(*pos)));
        for (first, second) in [(going[0], going[1]), (going[1], going[0])] {
            let t = Arc::new(Cluster {
                fail: BTreeMap::from([
                    (home(first), Duration::from_millis(1)),
                    (home(second), Duration::from_millis(5)),
                ]),
                failed: Mutex::new(Vec::new()),
            });
            let (chunk, receipts) = write_chunk(
                &t,
                &view,
                bucket_id(BUCKET),
                id,
                Bytes::from(body(CHUNK_LEN)),
            )
            .await
            .expect("a chunk that can be saved was saved");
            assert_eq!(
                t.failed.lock().unwrap().first(),
                Some(&first),
                "chunk {i}: the position that was to fail first did"
            );
            let missing = view
                .check
                .commit(bucket_id(BUCKET), &[chunk], &receipts)
                .unwrap_or_else(|e| panic!("chunk {i}, position {first} fails first: {e}"));
            assert!(missing.is_empty(), "chunk {i}: {missing:?}");
            let mut finals = vec![None; SHARDS];
            for r in &receipts {
                finals[usize::from(r.pos)] = Some(r.disk);
            }
            assert_eq!(
                broken_promise(&view, id, &gone, &finals),
                None,
                "chunk {i}, position {first} fails first"
            );
        }
    }
}

/// Every disk says the same to a put.
struct Same(Wrote<Receipt>);

impl Shards for Same {
    async fn put(&self, _: ServerId, _: PutShard, _: Bytes) -> Wrote<Receipt> {
        self.0.clone()
    }

    async fn get(&self, _: ServerId, _: GetShard) -> Result<(GetReply, Bytes), String> {
        Err("these disks are only written".into())
    }
}

/// A chunk without its receipts is not saved, whether the disks refused it or did not say. The refusal tells the two apart: of the second
/// kind something may lie on the disks.
#[tokio::test(start_paused = true)]
async fn a_chunk_that_no_disk_confirms_is_not_saved_and_says_how_much_is_not_known() {
    let view = Arc::new(Placed::new(three_dcs(), &OutSet::default()));
    let silent = Wrote::NotKnown(NotKnown::NoAnswer("nothing came".into()));
    for (say, count) in [
        (silent, "only 0 of 6 shards saved, 0 refused, 6 not known"),
        (
            Wrote::NotStored(NotStored::Full),
            "only 0 of 6 shards saved, 6 refused, 0 not known",
        ),
    ] {
        let disks = Arc::new(Same(say));
        let data = Bytes::from(body(CHUNK_LEN));
        let id = chunk_id(&NONCE, 0, 0);
        match write_chunk(&disks, &view, bucket_id(BUCKET), id, data).await {
            Err(NodeError::Unavailable(why)) => assert!(why.starts_with(count), "{why}"),
            other => panic!("{other:?}"),
        }
    }
}

/// X-DELTA-TESTFIX-2, through `write_chunk`: the datacenter of position 0's home is skipped (the
/// overlay's skip set, as a datacenter that is down past its five minutes), so the positions with a
/// home in it choose their substitutes at once. Every chunk is saved with a receipt for each
/// position, no limit is broken and the commit of the writer that goes around it is accepted.
#[tokio::test(start_paused = true)]
async fn x_delta_testfix_2_a_chunk_written_around_a_skipped_datacenter_breaks_no_limit() {
    let map = three_dcs();
    let plain = Placed::new(map.clone(), &OutSet::default());
    for i in 0..CHUNKS {
        let id = chunk_id(&NONCE, 0, i);
        let (_, placement) = plain.placement(&id).unwrap();
        let (_, dc) = plain.check.placer().location(placement.disks[0]).unwrap();
        let mut skip = OutSet::default();
        skip.dcs.insert(dc);
        let view = Arc::new(Placed::with_skip(
            map.clone(),
            &OutSet::default(),
            skip.clone(),
        ));
        let t = Arc::new(Cluster {
            fail: BTreeMap::new(),
            failed: Mutex::new(Vec::new()),
        });
        let (chunk, receipts) = write_chunk(
            &t,
            &view,
            bucket_id(BUCKET),
            id,
            Bytes::from(body(CHUNK_LEN)),
        )
        .await
        .expect("a chunk that can be saved was saved");
        let missing = view
            .check
            .commit(bucket_id(BUCKET), &[chunk], &receipts)
            .unwrap_or_else(|e| panic!("chunk {i}: {e}"));
        assert!(missing.is_empty(), "chunk {i}: {missing:?}");
        let mut finals = vec![None; SHARDS];
        for r in &receipts {
            finals[usize::from(r.pos)] = Some(r.disk);
        }
        assert_eq!(broken_promise(&view, id, &skip, &finals), None, "chunk {i}");
    }
}

/// Three datacenters with one server each, and one of them is dark. In the first 5 minutes the rule stays at two
/// shards per datacenter, so a chunk finds only 4 places and is not saved: "unavailable", which a client hears as
/// "too few servers are there, nothing was done". After that the writers go around it, and 3 + 3 count. RED when the
/// first of the two ends as an error that says something else, for example that the data is broken.
#[tokio::test(start_paused = true)]
async fn with_one_datacenter_of_three_dark_a_write_waits_and_then_goes_around_it() {
    let mut map = three_dcs();
    // the first server of each datacenter stays
    map.servers.retain(|s| s.id % 3 == 1);
    map.disks.retain(|d| d.server % 3 == 1);
    map.set_rule(Rule::THREE_DCS_ONE_SERVER);
    let dark = map.servers[0].id;
    let fail: BTreeMap<u32, Duration> = map
        .disks
        .iter()
        .filter(|d| d.server == dark)
        .map(|d| (d.id, Duration::from_millis(5)))
        .collect();
    let mut skip = OutSet::default();
    skip.servers.insert(dark);
    let waits = Arc::new(Placed::new(map.clone(), &OutSet::default()));
    let around = Arc::new(Placed::with_skip(map, &OutSet::default(), skip));
    for i in 0..CHUNKS {
        let id = chunk_id(&NONCE, 0, i);
        let write = |view: &Arc<Placed>| {
            let disks = Arc::new(Cluster {
                fail: fail.clone(),
                failed: Mutex::new(Vec::new()),
            });
            let (view, data) = (view.clone(), Bytes::from(body(CHUNK_LEN)));
            async move { write_chunk(&disks, &view, bucket_id(BUCKET), id, data).await }
        };
        match write(&waits).await {
            Err(why @ NodeError::Unavailable(_)) => {
                let told = crate::s3d::native::answer::Refused::by_store(&why, "writing a pack");
                assert_eq!(told, crate::s3d::native::answer::Refused::TooFew);
            }
            other => panic!("chunk {i}: {other:?}"),
        }
        let (_, receipts) = write(&around).await.expect("3 + 3 count now");
        assert!(receipts.len() >= ACK_RECEIPTS, "chunk {i}");
    }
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

/// A map view with a dispute that begins after `chunks` chunks.
#[derive(Clone)]
struct DisputeAfter {
    view: Arc<Placed>,
    asked: Arc<std::sync::atomic::AtomicU32>,
    chunks: u32,
}

impl Views for DisputeAfter {
    fn view(&self) -> Option<Arc<Placed>> {
        Some(self.view.clone())
    }

    fn saw_newer(&self, _epoch: u64) -> bool {
        false
    }

    fn dispute(&self) -> Option<Dispute> {
        let asked = self
            .asked
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        (asked >= self.chunks).then(crate::s3d::store::shard::a_dispute)
    }
}

/// RED when an upload goes on during a dispute, also one that began before it, or when the client hears anything but "try
/// again". What was saved before reads all the while.
#[tokio::test]
async fn an_upload_stops_during_a_dispute_and_reads_go_on() {
    let s = stage0();
    let before = body(1 << 20);
    let saved = write(&s, &before, 1).await.unwrap();
    for chunks in [0, 1u8] {
        let nonce = [100 + chunks; 32];
        let views = DisputeAfter {
            view: s.view.clone(),
            asked: Arc::default(),
            chunks: u32::from(chunks),
        };
        let b = body(9 << 20);
        let said = write_body(
            s.shards.clone(),
            views,
            BUCKET,
            nonce,
            3,
            stream(&b),
            azlin_proto::units::ByteSize::tib(1),
        )
        .await;
        match said {
            Err(NodeError::Unavailable(why)) => assert!(why.contains("try again later"), "{why}"),
            other => panic!("{chunks}: {:?}", other.map(|w| w.chunks.len())),
        }
        // the chunk that the dispute came before has no shard on any disk
        let chunk = chunk_id(&nonce, 0, u32::from(chunks));
        let pg = pg_of(&chunk);
        for disk in 1..=12 {
            let keys = (0..6).map(|pos| ShardKey { pg, chunk, pos }).collect();
            let held = s.shards.store.peek(disk, keys).await.unwrap();
            let live =
                |h: &azlin_proto::shard::Held| matches!(h, azlin_proto::shard::Held::Live { .. });
            assert!(!held.iter().any(live), "disk {disk}: {held:?}");
        }
        assert_eq!(read_all(&s, &saved).await.unwrap(), before);
    }
}
