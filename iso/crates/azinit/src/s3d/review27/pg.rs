//! REVIEW27 regression tests (REGRESS27): one per finding, each reproducing the failure on the code REVIEW27
//! read. A known open bug is `#[ignore = "RNN open: ..."]`; its fix lane removes the marker in the commit of the
//! fix. Index: iso/docs/REVIEW27-TESTS.md.
//!
//! The placement-group engine on one server (pg/tests.rs's stage-0 harness), and a server of a
//! stage-1' map whose other servers' disks it cannot reach. The metadata's chunk lists (R08) and
//! the committed liveness table (R25) go in as the node's loops hand them in:
//! [`PgEngine::set_catalog`], [`PgEngine::set_cluster_view`].

use std::path::Path;
use std::time::Duration;

use super::compact::{compact, Job, JobFile, Status, Work};
use super::tests::{chunk, put_on, skey, write, Chunk, Stage0};
use super::*;
use crate::s3d::store::faults::{DiskFault, Faults};
use crate::s3d::store::shard::index::IndexConfig;
use crate::s3d::store::shard::reader::ReadConfig;
use crate::s3d::store::shard::{AskDelete, BurnInGate, DiskSpec, ShardConfig};
use azlin_proto::pghealth::AwayMark;
use azlin_proto::placement::map::{Dc, Disk, DiskState, Rule, Server};
use azlin_proto::placement::Placer;
use azlin_proto::receipt::Receipt;

/// Later than any shard the tests write, so none counts as young.
const NOW: i64 = 4_000_000_000;

/// The metadata group's chunk lists as the R08 fix would ask them: the chunks named here were
/// committed (an object or a part holds them); any other chunk was never committed.
struct Committed {
    chunks: Vec<([u8; 16], u32, [u8; 32])>,
    /// The chunks the engine asked about, in order (REVIEW28 B6-TS4: the orphan's group not being
    /// marked Lost proves nothing unless the engine looked at the orphan).
    asked: Arc<std::sync::Mutex<Vec<[u8; 16]>>>,
}

impl check::Catalog for Committed {
    fn chunk(
        &self,
        chunk: &[u8; 16],
    ) -> futures::future::BoxFuture<'_, azlin_proto::outcome::Read<(u32, [u8; 32])>> {
        self.asked.lock().unwrap().push(*chunk);
        let r: azlin_proto::outcome::Read<(u32, [u8; 32])> = {
            match self.chunks.iter().find(|(id, _, _)| id == chunk) {
                Some((_, len, hash)) => azlin_proto::outcome::Read::Found((*len, *hash)),
                None => azlin_proto::outcome::Read::Absent,
            }
        };
        Box::pin(std::future::ready(r))
    }

    fn receipts(
        &self,
        _chunk: &[u8; 16],
    ) -> futures::future::BoxFuture<'_, azlin_proto::outcome::Read<Vec<Receipt>>> {
        let r: azlin_proto::outcome::Read<Vec<Receipt>> = { azlin_proto::outcome::Read::Absent };
        Box::pin(std::future::ready(r))
    }
}

fn committed(c: &Chunk) -> ([u8; 16], u32, [u8; 32]) {
    (c.id, c.data.len() as u32, *blake3::hash(&c.data).as_bytes())
}

/// R08: an ingest that gave up a chunk with fewer than 5 receipts (or crashed mid-chunk) leaves
/// the shards that landed. No object ever referenced the chunk: it is garbage, not lost data. The
/// engine counts every short, settled chunk as lost without asking the metadata, raises
/// `piece_lost` (the `chunks-lost` Critical page) every pass, names it for the off-site repair and
/// marks its group Lost, for good. A committed chunk that is really short still counts.
/// Fixed by 680aeddb (the engine asks the catalog; an unreferenced short chunk is an orphan).
#[tokio::test]
async fn r08_orphan_shards_of_a_failed_write_are_not_counted_lost() {
    let s = Stage0::new();
    let cs = super::tests::chunks(2);
    let (real, orphan) = (&cs[0], &cs[1]);
    // a committed chunk that lost 3 of its 6 shards: really lost
    write(&s, real, &[0, 1, 2]).await;
    // a chunk whose write was given up after 2 shards landed: never committed
    write(&s, orphan, &[2, 3, 4, 5]).await;
    let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
    s.engine.set_catalog(Arc::new(Committed {
        chunks: vec![committed(real)],
        asked: asked.clone(),
    }));
    let r = s.pass(NOW).await;
    assert_eq!(
        r.lost,
        vec![(real.pg, real.id)],
        "R08: only the committed chunk is lost; the orphan of a failed write was named for the \
         off-site repair as lost data"
    );
    assert_eq!(
        s.engine.health().lost_chunks,
        1,
        "R08: the orphan of a failed write counts toward piece_lost / chunks-lost"
    );
    // REVIEW28 B6-TS4: this assertion alone also passed when the orphan's group was no task at
    // all, because the engine never looked at the orphan. The engine asked the metadata about the
    // orphan, and was told it is referenced nowhere; that is what the group not being Lost rests on.
    let asked = asked.lock().unwrap().clone();
    assert!(
        asked.contains(&orphan.id),
        "B6-TS4: the engine never asked the metadata about the orphan chunk: {asked:?}"
    );
    assert!(
        asked.contains(&real.id),
        "B6-TS4: nor about the committed one: {asked:?}"
    );
    let orphan_group = r.tasks.iter().find(|t| t.pg == orphan.pg);
    assert!(
        orphan_group.is_none_or(|t| t.priority != Priority::Lost),
        "R08: the orphan's group is marked Lost: {orphan_group:?}"
    );
}

/// The size process mode gives a disk (`store::disk_total`), for this test's own disk only: it
/// makes the disk full and gives it its filesystem back when it ends. Other tests running at the
/// same time keep theirs (it once set a variable of the whole process).
struct DiskTotal(std::path::PathBuf);

impl DiskTotal {
    fn set(dir: &std::path::Path, bytes: u64) -> DiskTotal {
        crate::s3d::store::set_disk_total(dir, Some(bytes));
        DiskTotal(dir.to_path_buf())
    }
}

impl Drop for DiskTotal {
    fn drop(&mut self) {
        crate::s3d::store::set_disk_total(&self.0, None);
    }
}

/// R11: a disk that once filled up never gets its space back. The compaction needs free space
/// of 2 volumes plus the oldest volume's live bytes and stops at the oldest volume ("no room")
/// without looking further, although later sealed volumes hold no live shard at all and deleting
/// them frees the room by itself. Fixed by 706747fe.
#[tokio::test]
async fn r11_a_full_disk_gets_its_space_back_from_volumes_without_live_shards() {
    let s = Stage0::with_volume(64 * 1024);
    let disk: DiskId = 4;
    // the oldest volume: shards that stay live
    let keep: Vec<Chunk> = (0..10).map(|n| chunk(10_000 + n)).collect();
    for c in &keep {
        put_on(&s, c, 0, disk, &c.shards[0]).await;
    }
    // then several volumes of shards deleted since (their chunks' objects were purged)
    let gone: Vec<Chunk> = (0..60).map(|n| chunk(20_000 + n)).collect();
    for c in &gone {
        put_on(&s, c, 0, disk, &c.shards[0]).await;
    }
    for c in &gone {
        assert!(s.store.delete(disk, &skey(c, 0)).await.unwrap());
    }
    let before = s.store.volumes(disk).await.unwrap();
    let sealed: Vec<&crate::s3d::store::shard::index::VolumeRow> =
        before.iter().filter(|v| v.sealed).collect();
    assert!(
        sealed.first().is_some_and(|v| v.live > 0),
        "setup: the oldest volume holds live shards: {before:?}"
    );
    assert!(
        sealed.iter().any(|v| v.live == 0),
        "setup: a sealed volume holds no live shard: {before:?}"
    );
    let spec = s.store.spec(disk).unwrap();
    let (dir, index_path) = s.store.paths(disk).unwrap();
    let cfg = s.store.config();
    drop(s.store.detach(disk));
    let stop_at = before.iter().map(|v| v.id).max().unwrap();
    let used = crate::s3d::store::dir_size(&dir);
    let w = Work {
        disk,
        shard_dir: dir.clone(),
        index_path,
        cfg,
        job: Arc::new(Job {
            started_at: NOW,
            bytes_total: AtomicU64::new(0),
            bytes_done: AtomicU64::new(0),
            abort: AtomicBool::new(false),
            status: Mutex::new((Status::Running, None)),
            taken_out: AtomicU64::new(0),
            failed_checks: AtomicU64::new(0),
            over_cap: AtomicBool::new(false),
        }),
        faults: Arc::new(Faults::default()),
        label: "d".into(),
        ask: AskDelete::always(),
    };
    let mut f = JobFile {
        v: 1,
        started_at: NOW,
        status: Status::Running,
        stop_at,
        bytes_total: 0,
        bytes_done: 0,
        verified: 0,
        bad: 0,
        window: None,
        ended_at: None,
        why: None,
        abandoned: 0,
    };
    let res = {
        // the disk is full: half a volume free, less than the 2-volume reserve
        let _full = DiskTotal::set(&dir, used + 32 * 1024);
        compact(&w, &mut f)
    };
    assert_eq!(
        res,
        Ok(Status::Done),
        "R11: the compaction of a full disk freed nothing (volumes without a live shard were \
         there to delete)"
    );
    assert!(
        crate::s3d::store::dir_size(&dir) < used,
        "R11: the full disk got no space back"
    );
    s.store.attach(&spec).unwrap();
    for c in &keep {
        let got = s.store.get(Some(disk), &skey(c, 0), None).await;
        assert_eq!(
            got.ok().map(|(_, b)| b.to_vec()).as_deref(),
            Some(&c.shards[0][..]),
            "R11: a live shard of the compacted disk does not read back"
        );
    }
    for c in &gone {
        assert!(
            s.store.get(Some(disk), &skey(c, 0), None).await.is_err(),
            "R11: a deleted shard came back after the compaction"
        );
    }
}

/// Three datacenters with one server each, 4 disks per server: disks 1-4 on server 1 (this one),
/// 5-8 on server 2, 9-12 on server 3. Every group has 2 shards on each server.
fn map3() -> ClusterMap {
    let mut m = azlin_proto::placement::fixture::first("t", Rule::THREE_DCS_ONE_SERVER, 0);
    for id in 1..=3u32 {
        m.dcs.push(Dc {
            id,
            name: format!("dc{id}"),
            metro: String::new(),
        });
        m.servers.push(Server {
            id,
            dc: id,
            name: format!("s{id}"),
            ..azlin_proto::placement::fixture::server(id, id)
        });
    }
    for id in 1..=12u32 {
        m.disks.push(Disk {
            id,
            server: (id - 1) / 4 + 1,
            tag: format!("t{id}"),
            capacity_gb: 16_000,
            state: DiskState::In,
            weight_milli: 1000,
        });
    }
    m
}

/// A shard store with the disks `ids` open, as pg/tests.rs's `store12_readers` makes it.
fn store_of(dir: &Path, ids: &[u32]) -> Arc<ShardStore> {
    let cfg = ShardConfig {
        volume_bytes: 4 << 20,
        preallocate: false,
        queue_bytes: 16 << 20,
        queue_wait: Duration::from_secs(2),
        read: ReadConfig {
            threads: 1,
            queue: 64,
            direct: false,
            ..ReadConfig::default()
        },
        index: IndexConfig { cache_kib: 512 },
        burnin: BurnInGate::Off,
    };
    let specs = ids
        .iter()
        .map(|&id| DiskSpec {
            id,
            dir: dir.join(format!("azlin-data{id}")),
            index: None,
            tag: String::new(),
        })
        .collect();
    let key = ed25519_dalek::SigningKey::from_bytes(&[5; 32]);
    Arc::new(ShardStore::open(specs, key, Arc::new(Faults::default()), cfg).unwrap())
}

/// R25: the compaction's safety gate knows only this server: its own disks' liveness and the
/// groups it acts for. At stage 1' a disk of another server that does not answer (the committed
/// overlay has it down) shares groups with the disk to compact; taking that disk out too drops
/// those groups to 4 of 6 with no margin, and the gate lets it start. Fixed by 706747fe (the gate
/// takes the other servers' disks as the metadata group committed them).
#[tokio::test]
async fn r25_no_compaction_while_another_servers_disk_of_its_groups_is_down() {
    let dir = tempfile::tempdir().unwrap();
    let store = store_of(dir.path(), &[1, 2, 3, 4]);
    let map = map3();
    let engine = PgEngine::for_tests();
    // a fresh survey that found every group this server acts for whole
    engine.health.lock().unwrap().survey_at = Some(NOW);
    let other: DiskId = 6;
    let placements = Placer::new(&map).all().unwrap();
    let disk = (1..=4u32)
        .find(|d| {
            placements
                .iter()
                .any(|p| p.disks.contains(d) && p.disks.contains(&other))
        })
        .expect("setup: a disk of server 1 shares a group with disk 6");
    assert_eq!(
        engine.may_compact(&store, &map, 1, disk, NOW),
        Ok(()),
        "setup: with every disk up the compaction may start"
    );
    // server 2's disk 6 stopped answering 30 s ago, as the metadata group committed it (the
    // passes' views take it since R07's fix; the compaction gate does not)
    engine.set_cluster_view(crate::s3d::pg::ClusterView::committed(
        vec![(
            Subject::Disk(other),
            Liveness::Down {
                since: NOW - 30,
                io_errors: false,
            },
        )],
        AwayMark::NEVER,
    ));
    let res = engine.may_compact(&store, &map, 1, disk, NOW);
    assert!(
        res.is_err(),
        "R25: disk {disk} may leave for a compaction while disk {other} of another server, \
         which shares its groups, is down: those groups drop to 4 of 6"
    );
}

/// TESTREVIEW27 (review27/pg.rs:268): the start gate took only `Disk` subjects as away. A server
/// of the disk's groups that the metadata group committed down (powered off: `Server`, not out
/// before an hour) or a datacenter cut off (`Dc`) let the compaction start, and its groups would
/// drop to 3 of 6. The gate's partners name the servers and datacenters the job's watch aborts on.
#[tokio::test]
async fn r25_no_compaction_while_a_partner_server_or_datacenter_is_down() {
    let dir = tempfile::tempdir().unwrap();
    let store = store_of(dir.path(), &[1, 2, 3, 4]);
    let map = map3();
    let engine = PgEngine::for_tests();
    engine.health.lock().unwrap().survey_at = Some(NOW);
    let disk: DiskId = 1;
    let partners = engine
        .compaction_gate(&store, &map, 1, disk, NOW)
        .expect("setup: with every server up the compaction may start");
    assert_eq!(
        partners.servers,
        [2u32, 3].into_iter().collect(),
        "every group has shards on servers 2 and 3"
    );
    assert_eq!(partners.dcs, [2u32, 3].into_iter().collect());
    assert!(partners.disks.iter().all(|d| *d != disk));
    assert!(!partners.disks.is_empty());
    let down = Liveness::Down {
        since: NOW - 30,
        io_errors: false,
    };
    for subject in [Subject::Server(2), Subject::Dc(3)] {
        engine.set_cluster_view(crate::s3d::pg::ClusterView::committed(
            vec![(subject, down)],
            AwayMark::NEVER,
        ));
        let res = engine.may_compact(&store, &map, 1, disk, NOW);
        assert!(
            res.is_err(),
            "{subject:?} down: disk {disk} may not leave while its groups are at 4 of 6"
        );
    }
    // a server back up: the gate opens again
    engine.set_cluster_view(crate::s3d::pg::ClusterView::committed(
        vec![(Subject::Server(2), Liveness::Up)],
        AwayMark::NEVER,
    ));
    assert_eq!(engine.may_compact(&store, &map, 1, disk, NOW), Ok(()));
}

/// R26: the earlier map epochs whose holders the engine still lists live only in memory. A
/// restart in the middle of a placement change (an upgrade, a crash loop) forgets them: the
/// shards still on their old disks are no longer looked for, chunks with 3 or more moved
/// positions count as lost (`piece_lost`, `chunks-lost` Critical, the scrub stops, needless
/// off-site downloads).
/// Fixed by 56e32614 (the maps whose holders are still listed are kept in `pg-maps.json` beside
/// `pg-engine.json` and taken back at start).
#[tokio::test]
async fn r26_a_restart_mid_rebalance_does_not_count_moved_chunks_as_lost() {
    let s = Stage0::new();
    // epoch 1: disks 1-6 hold everything, 7-12 are new
    let mut m1 = super::tests::map12();
    for d in m1.disks.iter_mut().filter(|d| d.id > 6) {
        d.state = DiskState::New;
    }
    // epoch 2: disks 7-12 are in and disks 1-3 draining (weight 0, still read), so positions
    // moved; the shards are still where epoch 1 put them until the engine pushes them. (Not
    // `Out`: an out disk is gone, and 3 of a chunk's 6 shards on gone disks are lost indeed.)
    let mut m2 = super::tests::map12();
    m2.epoch = m1.epoch + 1;
    for d in m2.disks.iter_mut().filter(|d| d.id <= 3) {
        d.state = DiskState::Draining;
    }
    let cs = super::tests::chunks(20);
    let p1 = Placer::new(&m1);
    for c in &cs {
        let p = p1.place(c.pg).unwrap();
        for pos in 0..6u8 {
            put_on(&s, c, pos, p.disks[pos as usize], &c.shards[pos as usize]).await;
        }
    }
    let state = tempfile::tempdir().unwrap();
    let engine = |dir: &Path| PgEngine {
        budgets: Arc::new(super::budget::Budgets::unlimited()),
        ..PgEngine::new(Some(dir))
    };
    let members = |m: &ClusterMap| Members::new(s.store.clone(), None, m, 1);
    let before = engine(state.path());
    let seen = before.seen();
    before
        .pass(&members(&m1), Arc::new(m1.clone()), NOW, seen)
        .await;
    // the operator pauses repair (or it is busy elsewhere): the new epoch is not settled yet
    before.pause(NOW + 86_400);
    before
        .pass(&members(&m2), Arc::new(m2.clone()), NOW + 60, before.seen())
        .await;
    assert_eq!(
        before.health().lost_chunks,
        0,
        "setup: with epoch 1's holders known nothing is lost"
    );
    drop(before);
    // the node restarts
    let after = engine(state.path());
    after
        .pass(&members(&m2), Arc::new(m2.clone()), NOW + 120, after.seen())
        .await;
    assert_eq!(
        after.health().lost_chunks,
        0,
        "R26: after a restart mid-rebalance the chunks on epoch 1's disks count as lost"
    );
}

/// R40: a pass pushes every stray to its home one by one, each after a full read of the stray,
/// even when the home answered "full" for the one before; and every failure is one more string
/// in the pass's report, for the whole pass (days against a big disk).
/// Fixed by 9c1e680c (the first ERRORS_SHOWN problems are kept, the rest counted; a home that
/// refused for good is not pushed to again in the pass, its strays left unread).
#[tokio::test]
async fn r40_a_full_home_is_not_pushed_to_once_per_stray_and_errors_stay_bounded() {
    let s = Stage0::new();
    let home: DiskId = 3;
    let source: DiskId = 9;
    let mut strays = 0usize;
    let mut n = 30_000u32;
    while strays < 40 {
        let c = chunk(n);
        n += 1;
        let p = s.placement(c.pg);
        let Some(pos) = p.disks.iter().position(|d| *d == home) else {
            continue;
        };
        if p.disks.contains(&source) {
            continue;
        }
        let pos = pos as u8;
        // the chunk is whole but for its shard on `home`, which lies on `source` instead
        write(&s, &c, &[pos]).await;
        put_on(&s, &c, pos, source, &c.shards[pos as usize]).await;
        strays += 1;
    }
    s.store.faults().set(
        &format!("azlin-data{home}"),
        DiskFault {
            enospc: true,
            ..Default::default()
        },
    );
    // the source disk's own counters and its own push report: a missing one is a failure, never
    // a 0 that passes both bounds (TESTREVIEW27 review27/pg.rs:409, 419)
    let reads = || {
        s.store
            .stats()
            .into_iter()
            .find(|d| d.disk == source)
            .map(|d| d.read.reads)
            .expect("the source disk's stats")
    };
    let read_before = reads();
    let r = s.pass(NOW).await;
    let read_in_pass = reads() - read_before;
    let pushed = r
        .pushed
        .iter()
        .find(|(d, _)| *d == source)
        .map(|(_, p)| p.clone())
        .expect("the source disk pushed (or tried to)");
    assert_eq!(
        pushed.left, strays as u64,
        "every stray is left for a home that cannot be written: {pushed:?}"
    );
    assert!(
        !pushed.errors.is_empty() || pushed.errors_more > 0,
        "the full home was tried and said so: {pushed:?}"
    );
    assert!(
        pushed.errors.len() <= ERRORS_SHOWN + 1,
        "R40: the pass kept {} error strings for one full home ({} strays)",
        pushed.errors.len(),
        strays
    );
    assert!(
        read_in_pass <= 5,
        "R40: {read_in_pass} strays were read for a home that answered full ({strays} strays)"
    );
}
