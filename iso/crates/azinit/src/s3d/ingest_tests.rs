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
    let claimed = Mutex::new(BTreeSet::new());
    let first = choose_substitute(placer, pg, &placement, &dead, &claimed, later);
    *dead.lock().unwrap() = dead_for(&[later, earlier]);
    let second = choose_substitute(placer, pg, &placement, &dead, &claimed, earlier);
    assert!(first.is_some(), "the first to fail found a disk");
    assert_ne!(first, second, "two positions chose disk {first:?}");
    assert!(
        claimed
            .lock()
            .unwrap()
            .iter()
            .all(|d| Some(*d) == first || Some(*d) == second),
        "only the disks chosen are claimed"
    );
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
