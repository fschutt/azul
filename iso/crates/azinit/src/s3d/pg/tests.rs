//! The engine on one server with 12 disks (stage 0): what it repairs, in which order, what it
//! leaves alone, and what it reports.

use std::path::Path;
use std::time::Duration;

use super::*;
use crate::s3d::ec::{self, Layout};
use crate::s3d::store::faults::{DiskFault, Faults};
use crate::s3d::store::shard::index::IndexConfig;
use crate::s3d::store::shard::reader::ReadConfig;
use crate::s3d::store::shard::{BurnInGate, DiskSpec, PutError, ShardConfig, ShardStore};
use azlin_proto::pghealth::DiskSpeed;
use azlin_proto::placement::map::{Dc, Disk, DiskState, Rule, Server};
use azlin_proto::placement::{pg_of, Placement, Placer, PG_COUNT};
use azlin_proto::shard::{Held, PutShard, ShardKey};
use azlin_proto::units::Millis;
use bytes::Bytes;

/// Later than any shard the tests write, so none counts as young.
const NOW: i64 = 4_000_000_000;
/// Small chunks keep the tests fast: shards of 2,560 bytes.
const CHUNK: usize = 10_240;

pub(crate) fn map12() -> ClusterMap {
    let mut m = azlin_proto::placement::fixture::first("t", Rule::ONE_SERVER, 0);
    m.dcs.push(Dc {
        id: 1,
        name: "dc1".into(),
        metro: String::new(),
    });
    m.servers.push(Server {
        id: 1,
        dc: 1,
        name: "s1".into(),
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
    m
}

/// Twelve disks of `volume_bytes` volumes, `threads` reader threads per disk (a node's default
/// is 4).
pub(crate) fn store12_readers(dir: &Path, volume_bytes: u64, threads: usize) -> Arc<ShardStore> {
    let cfg = ShardConfig {
        volume_bytes,
        preallocate: false,
        queue_bytes: 16 << 20,
        queue_wait: Duration::from_secs(2),
        read: ReadConfig {
            threads,
            queue: 64,
            direct: false,
            ..ReadConfig::default()
        },
        index: IndexConfig { cache_kib: 512 },
        // the gate has tests of its own
        burnin: BurnInGate::Off,
    };
    let specs = (1..=12)
        .map(|id| DiskSpec {
            id,
            dir: dir.join(format!("azlin-data{id}")),
            index: None,
            tag: String::new(),
        })
        .collect();
    let key = ed25519_dalek::SigningKey::from_bytes(&[5; 32]);
    Arc::new(ShardStore::open(specs, key, Arc::new(Faults::default()), cfg).unwrap())
}

pub(crate) struct Stage0 {
    pub _dir: tempfile::TempDir,
    pub store: Arc<ShardStore>,
    pub map: Arc<ClusterMap>,
    pub engine: Arc<PgEngine>,
}

impl Stage0 {
    pub fn new() -> Stage0 {
        Stage0::with_volume(4 << 20)
    }

    /// Volumes of `bytes` each: small ones seal after a few shards, for the scrubs.
    pub fn with_volume(bytes: u64) -> Stage0 {
        Stage0::with(bytes, 1)
    }

    /// `threads` reader threads per disk, as a node has.
    pub fn with_readers(threads: usize) -> Stage0 {
        Stage0::with(4 << 20, threads)
    }

    fn with(bytes: u64, threads: usize) -> Stage0 {
        let dir = tempfile::tempdir().unwrap();
        let store = store12_readers(dir.path(), bytes, threads);
        Stage0 {
            _dir: dir,
            store,
            map: Arc::new(map12()),
            engine: Arc::new(PgEngine::for_tests()),
        }
    }

    pub fn members(&self) -> Members {
        Members::new(self.store.clone(), None, &self.map, 1)
    }

    pub async fn pass(&self, now: i64) -> PassReport {
        self.engine
            .pass(&self.members(), self.map.clone(), now)
            .await
    }

    pub fn placement(&self, pg: u32) -> Placement {
        Placer::new(&self.map).place(pg).unwrap()
    }

    /// This stage as a node the pg loops run on ([`PgHost`]), its clock at `at` and moving `step`
    /// seconds each time a loop is let through its wait ([`StageHost::pass`]).
    pub fn host(&self, at: i64, step: i64) -> Arc<StageHost> {
        Arc::new(StageHost {
            store: self.store.clone(),
            map: self.map.clone(),
            engine: self.engine.clone(),
            life: crate::s3d::disklife::DiskLife::default(),
            clock: std::sync::atomic::AtomicI64::new(at),
            step,
            go: tokio::sync::Semaphore::new(0),
            waits: AtomicU64::new(0),
            asked: AtomicU64::new(0),
            audits: AtomicU64::new(0),
            // the steps of a stage end in a moment: a pass waits for them as the loop did before the bound was
            // there, however long a loaded machine takes (a test that holds a step sets a short one)
            bound: Mutex::new(Duration::from_secs(600)),
        })
    }
}

/// A node as the pg loops see it ([`PgHost`]): a stage's store, map and engine, a clock of its own, and a
/// wait that lets the loop through ONE pass each time the test says so ([`StageHost::pass`]; the
/// loops' own waits are 10 seconds and 10 minutes), so a test drives the loops a node runs, pass by
/// pass, at the times of its choice (X-DELTA-INTEGRITY3-10, -11).
pub(crate) struct StageHost {
    pub store: Arc<ShardStore>,
    pub map: Arc<ClusterMap>,
    pub engine: Arc<PgEngine>,
    /// The node's record of its disks: the scrub's loop tells it the bad needles it finds.
    pub life: crate::s3d::disklife::DiskLife,
    clock: std::sync::atomic::AtomicI64,
    /// Seconds the clock moves each time the loop is let through.
    step: i64,
    go: tokio::sync::Semaphore,
    /// How many times the loop reached its wait.
    waits: AtomicU64,
    /// How many passes the test asked for.
    asked: AtomicU64,
    /// The hour's codeword audits the loop asked for.
    pub audits: AtomicU64,
    /// How long one pass of the scrub's loop waits for the steps it started ([`PgHost::scrub_bound`]).
    bound: Mutex<Duration>,
}

impl StageHost {
    /// The scrub loop's wait for the steps of a pass, `to` instead of the long one of a stage: a test
    /// that holds a step in its pause does not wait for it, as a node does not (it waits the pace).
    pub fn set_scrub_bound(&self, to: Duration) {
        *self.bound.lock().unwrap_or_else(|p| p.into_inner()) = to;
    }

    /// The clock now.
    pub fn at(&self) -> i64 {
        self.clock.load(Ordering::SeqCst)
    }

    /// The clock moved on by `secs`: time that passed between two passes of the loop.
    pub fn advance(&self, secs: i64) {
        self.clock.fetch_add(secs, Ordering::SeqCst);
    }

    /// Lets the loop make ONE pass - its clock moves `step` seconds first - and returns when it waits
    /// again, so what the pass did is done (a compaction it started is a task of its own that runs on).
    pub async fn pass(&self) {
        let k = self.asked.fetch_add(1, Ordering::SeqCst) + 1;
        self.go.add_permits(1);
        let back = async {
            while self.waits.load(Ordering::SeqCst) < k + 1 {
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(300), back)
            .await
            .expect("the loop did not come back to its wait");
    }
}

impl PgHost for StageHost {
    fn pg(&self) -> &Arc<PgEngine> {
        &self.engine
    }

    fn draining(&self) -> bool {
        false
    }

    fn store(&self) -> Option<Arc<ShardStore>> {
        Some(self.store.clone())
    }

    fn view(&self) -> Option<(Arc<ClusterMap>, ServerId)> {
        Some((self.map.clone(), 1))
    }

    /// The whole day: the night is not what these tests are about.
    fn night(&self) -> Option<(u8, u8)> {
        Some((0, 0))
    }

    fn now(&self) -> UnixSecs<NodeClock> {
        UnixSecs::new(self.at())
    }

    async fn wait(&self, _base: Duration) {
        self.waits.fetch_add(1, Ordering::SeqCst);
        if let Ok(permit) = self.go.acquire().await {
            permit.forget();
        }
        self.advance(self.step);
    }

    async fn audit(&self) {
        self.audits.fetch_add(1, Ordering::SeqCst);
    }

    fn note_scrub_bad(&self, label: &str, n: u64) {
        self.life.note_scrub_bad(label, n);
    }

    fn scrub_bound(&self) -> Duration {
        *self.bound.lock().unwrap_or_else(|p| p.into_inner())
    }
}

/// A chunk: its id, its group, its bytes and its 6 shards.
pub(crate) struct Chunk {
    pub id: [u8; 16],
    pub pg: u32,
    pub data: Vec<u8>,
    pub shards: Vec<Vec<u8>>,
}

pub(crate) fn chunk(n: u32) -> Chunk {
    let h = blake3::hash(&n.to_le_bytes());
    let mut id = [0u8; 16];
    id.copy_from_slice(&h.as_bytes()[..16]);
    let mut data = vec![0u8; CHUNK];
    let mut x = blake3::Hasher::new();
    x.update(b"data");
    x.update(&id);
    x.finalize_xof().fill(&mut data);
    let shards = ec::encode(Layout::new(4, 2), &data).unwrap();
    Chunk {
        id,
        pg: pg_of(&id),
        data,
        shards,
    }
}

/// Chunks of different groups.
pub(crate) fn chunks(n: usize) -> Vec<Chunk> {
    let mut out: Vec<Chunk> = Vec::new();
    let mut i = 0u32;
    while out.len() < n {
        let c = chunk(i);
        if out.iter().all(|o| o.pg != c.pg) {
            out.push(c);
        }
        i += 1;
    }
    out
}

pub(crate) fn skey(c: &Chunk, pos: u8) -> ShardKey {
    ShardKey {
        pg: c.pg,
        chunk: c.id,
        pos,
    }
}

/// Writes shard `pos` of `c` (or `bytes` instead of it) to `disk`.
pub(crate) async fn put_on(s: &Stage0, c: &Chunk, pos: u8, disk: u32, bytes: &[u8]) {
    try_put_on(s, c, pos, disk, bytes).await.unwrap();
}

/// [`put_on`], answering what the disk answered: a full disk's `Full`.
pub(crate) async fn try_put_on(
    s: &Stage0,
    c: &Chunk,
    pos: u8,
    disk: u32,
    bytes: &[u8],
) -> Result<azlin_proto::receipt::Receipt, PutError> {
    let req = PutShard {
        from: 1,
        disk,
        key: skey(c, pos),
        bucket: 7,
        epoch: 1,
        k: 4,
        m: 2,
        blake3: *blake3::hash(bytes).as_bytes(),
        chunk_len: CHUNK as u32,
        chunk_blake3: *blake3::hash(&c.data).as_bytes(),
    };
    s.store.put(&req, Bytes::copy_from_slice(bytes)).await
}

/// Writes `c` to its homes, leaving out the positions in `skip`.
pub(crate) async fn write(s: &Stage0, c: &Chunk, skip: &[u8]) {
    let p = s.placement(c.pg);
    for pos in 0..6u8 {
        if !skip.contains(&pos) {
            put_on(s, c, pos, p.disks[pos as usize], &c.shards[pos as usize]).await;
        }
    }
}

pub(crate) async fn read(s: &Stage0, disk: u32, c: &Chunk, pos: u8) -> Option<Vec<u8>> {
    s.store
        .get(Some(disk), &skey(c, pos), None)
        .await
        .ok()
        .map(|(_, b)| b.to_vec())
}

fn healed(r: &PassReport, pg: u32) -> Healed {
    r.healed
        .iter()
        .find(|(p, _)| *p == pg)
        .map(|(_, h)| h.clone())
        .unwrap_or_else(|| panic!("group {pg} was not healed: {:?}", r.tasks))
}

#[tokio::test]
async fn a_whole_server_surveys_every_group_at_six_of_six_and_does_nothing() {
    let s = Stage0::new();
    for c in chunks(3) {
        write(&s, &c, &[]).await;
    }
    let r = s.pass(NOW).await;
    assert_eq!(
        r.histogram.total(),
        u64::from(PG_COUNT),
        "one server acts for every group"
    );
    assert!(r.histogram.complete());
    assert!(r.tasks.is_empty(), "{:?}", r.tasks);
    assert!(r.healed.is_empty());
    let h = s.engine.health();
    assert!(h.settled);
    assert_eq!(h.acting_pgs, PG_COUNT);
    assert_eq!(h.disks.len(), 12);
    assert_eq!(h.bytes_left, 0);
}

#[tokio::test]
async fn a_missing_shard_is_rebuilt_on_its_home_with_the_bytes_it_had() {
    let s = Stage0::new();
    let c = chunk(1);
    write(&s, &c, &[2]).await;
    let r = s.pass(NOW).await;
    assert_eq!(r.tasks.len(), 1);
    assert_eq!(r.tasks[0].priority, Priority::Degraded);
    assert_eq!(r.histogram.pgs[5], 1);
    let h = healed(&r, c.pg);
    assert_eq!((h.rebuilt, h.lost, h.worst), (1, 0, 5));
    let home = s.placement(c.pg).disks[2];
    assert_eq!(
        read(&s, home, &c, 2).await.as_deref(),
        Some(&c.shards[2][..])
    );
    let again = s.pass(NOW).await;
    assert!(again.tasks.is_empty(), "whole again: {:?}", again.tasks);
}

/// X-DELTA-NODE3-3: the rebuild put a shard that read corrupt into its `bad` list and voided it with
/// no place named - so no look from the device - while `get()` had just read it twice and asked the
/// writer, whose own read from the device is the decision: a flaky cable fails two reads and the
/// needle on the disk is whole, the writer declines, `get` answers Corrupt, and the rebuild voided the
/// needle and rebuilt it from four others, two deciders for one fact, the second one overruling the
/// first. Only the shards that do not fit their chunk's codeword are replaced there now. Here the first
/// shard the rebuild reads fails both reads of `get` (the chaos fault flips a bit in the next two reads
/// of its disk) and reads whole from the device: nothing is voided, nothing but the missing position is
/// rebuilt, the shard still reads. RED by the fix reverted: the shard is voided and rebuilt (2 shards
/// rebuilt, its needle void).
#[tokio::test]
async fn x_delta_node3_3_a_shard_whose_reads_fail_and_whose_needle_is_whole_is_not_voided_by_the_rebuild(
) {
    let s = Stage0::new();
    let c = chunk(1);
    write(&s, &c, &[3]).await;
    let p = s.placement(c.pg);
    let first = p.disks[0];
    let (path, offset, _) = s.store.locate(first, &skey(&c, 0)).await.unwrap();
    s.store.faults().set(
        &format!("azlin-data{first}"),
        crate::s3d::store::DiskFault {
            bitflip_reads: 2,
            ..Default::default()
        },
    );
    let r = s.pass(NOW).await;
    let h = healed(&r, c.pg);
    assert_eq!(
        (h.rebuilt, h.wrong),
        (1, 0),
        "only the missing position is rebuilt: {h:?}"
    );
    assert!(
        !crate::s3d::store::shard::volume::header_at(&path, offset)
            .unwrap()
            .is_none_or(|h| h.is_void()),
        "the needle was voided on two reads of a flaky cable"
    );
    assert_eq!(
        s.store
            .faults()
            .status()
            .disks
            .get(&format!("azlin-data{first}"))
            .map(|d| d.flips),
        Some(2),
        "the fault fired on both reads"
    );
    assert_eq!(
        read(&s, first, &c, 0).await.as_deref(),
        Some(&c.shards[0][..])
    );
    let again = s.pass(NOW).await;
    assert!(
        again.healed.iter().all(|(_, h)| h.rebuilt == 0),
        "nothing is left to rebuild: {:?}",
        again.healed
    );
}

/// X-DELTA-NODE3-3, the twin in the stray push: the push read a stray copy (the shard of a position
/// whose home lacks it, on a substitute disk) with `get()`, which answered Corrupt after its two reads
/// and the writer's own look from the device - a flaky cable: the needle on the disk is whole and the
/// writer declined - and the push voided the copy anyway (`forget_local` with no place, so no look), the
/// copy that was the only one of that position. Now the copy is left alone: nothing is voided, it is
/// still live, and the next pass, whose reads work, pushes it home. RED by the fix reverted: the stray is
/// voided by the first pass (`Held::Absent`) and rebuilt at home by the second.
#[tokio::test]
async fn x_delta_node3_3_a_stray_whose_reads_fail_and_whose_needle_is_whole_is_not_voided_by_the_push(
) {
    let s = Stage0::new();
    let c = chunk(14);
    write(&s, &c, &[5]).await;
    let p = s.placement(c.pg);
    let sub = Placer::new(&s.map).candidates(c.pg, &p, 5, 2)[1];
    put_on(&s, &c, 5, sub, &c.shards[5]).await;
    let (path, offset, _) = s.store.locate(sub, &skey(&c, 5)).await.unwrap();
    s.store.faults().set(
        &format!("azlin-data{sub}"),
        DiskFault {
            bitflip_reads: 2,
            ..Default::default()
        },
    );
    let r = s.pass(NOW).await;
    let (_, pushed) = r.pushed.iter().find(|(d, _)| *d == sub).unwrap();
    assert_eq!(
        (pushed.copied, pushed.left),
        (0, 1),
        "read corrupt twice: not pushed this pass"
    );
    assert_eq!(
        s.store
            .faults()
            .status()
            .disks
            .get(&format!("azlin-data{sub}"))
            .map(|d| d.flips),
        Some(2),
        "the fault fired on both reads"
    );
    let held = s.store.peek(sub, vec![skey(&c, 5)]).await.unwrap();
    assert!(
        matches!(held[0], Held::Live { .. }),
        "the stray was voided on two reads of a flaky cable: {:?}",
        held[0]
    );
    assert!(crate::s3d::store::shard::volume::header_at(&path, offset)
        .unwrap()
        .is_some_and(|h| !h.is_void()));
    // the next pass reads it fine and pushes it home
    let r = s.pass(NOW + 30).await;
    let (_, pushed) = r.pushed.iter().find(|(d, _)| *d == sub).unwrap();
    assert_eq!((pushed.copied, pushed.deleted), (1, 1), "{pushed:?}");
    assert_eq!(
        read(&s, p.disks[5], &c, 5).await.as_deref(),
        Some(&c.shards[5][..])
    );
}

/// X-DELTA-NODE3-3, the control at the same size: a shard whose bytes are bad ON THE DISK is taken out by
/// `get()` itself (its two reads fail, the writer's look from the device fails too: voided, the engine
/// told), and the rebuild no longer takes it out a second time or rebuilds it in the same pass: the
/// missing position is rebuilt now and the shard `get()` took out by the next pass, which the take-out
/// woke at once.
#[tokio::test]
async fn x_delta_node3_3_a_shard_bad_on_the_disk_is_taken_out_by_the_read_and_rebuilt_by_the_next_pass(
) {
    let s = Stage0::new();
    let c = chunk(2);
    write(&s, &c, &[3]).await;
    let p = s.placement(c.pg);
    let first = p.disks[0];
    let (path, offset, len) = s.store.locate(first, &skey(&c, 0)).await.unwrap();
    {
        use std::io::{Seek, SeekFrom, Write};
        let mut f = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        f.seek(SeekFrom::Start(
            offset + azlin_proto::needle::shard_payload_at(len) + 9,
        ))
        .unwrap();
        f.write_all(&[0xA5; 16]).unwrap();
    }
    let r = s.pass(NOW).await;
    let h = healed(&r, c.pg);
    assert_eq!((h.rebuilt, h.wrong), (1, 0), "{h:?}");
    assert!(
        crate::s3d::store::shard::volume::header_at(&path, offset)
            .unwrap()
            .is_some_and(|h| h.is_void()),
        "the read took out a shard that is bad on the disk"
    );
    assert!(
        tokio::time::timeout(Duration::from_secs(1), s.store.damaged.notified())
            .await
            .is_ok(),
        "the take-out woke the engine"
    );
    let next = s.pass(NOW).await;
    assert_eq!(healed(&next, c.pg).rebuilt, 1);
    assert_eq!(
        read(&s, first, &c, 0).await.as_deref(),
        Some(&c.shards[0][..])
    );
}

/// Every repair is visible in Turso: a pass that rebuilt or moved shards queues a `pg_repair`
/// status event (`node_events`, level info), not only a log line.
#[tokio::test]
async fn a_pass_that_rebuilt_shards_leaves_a_repair_event() {
    let s = Stage0::new();
    let c = chunk(7);
    write(&s, &c, &[3]).await;
    let r = s.pass(NOW).await;
    assert_eq!(healed(&r, c.pg).rebuilt, 1);
    let events = crate::s3d::status::take_status_events();
    assert!(
        events
            .iter()
            .any(|e| e.kind == "pg_repair" && e.message.contains("rebuilt")),
        "{events:?}"
    );
}

/// ARCH27 K9-9: the go-live trial ("repair after a real disk pull, time measured") and the daily
/// report read `repair_started` / `repair_finished`, which only the old store wrote: under placed
/// storage they counted no repair. A pass that rebuilds starts a repair, the pass that finds every
/// group in place finishes it, each said once.
#[tokio::test]
async fn k9_9_a_repair_is_started_and_finished_under_placed_storage() {
    let s = Stage0::new();
    let c = chunk(9);
    write(&s, &c, &[4]).await;
    let first = s.pass(NOW).await;
    assert_eq!(healed(&first, c.pg).rebuilt, 1);
    let mut events = crate::s3d::status::take_status_events();
    let settled = s.pass(NOW).await;
    assert!(settled.tasks.is_empty(), "whole again: {:?}", settled.tasks);
    events.extend(crate::s3d::status::take_status_events());
    let _ = s.pass(NOW).await;
    events.extend(crate::s3d::status::take_status_events());
    // the queue is the process's: other tests' events may sit beside these, never fewer
    // (another test's finish may come before this start: a finish after the start counts)
    let started = events.iter().position(|e| e.kind == "repair_started");
    let finished =
        started.and_then(|i| events[i..].iter().position(|e| e.kind == "repair_finished"));
    assert!(
        finished.is_some(),
        "a repair_finished after a repair_started: {events:?}"
    );
}

#[tokio::test]
async fn the_group_at_four_of_six_goes_before_the_one_at_five_and_any_four_rebuild_it() {
    let s = Stage0::new();
    let cs = chunks(2);
    write(&s, &cs[1], &[0]).await;
    write(&s, &cs[0], &[1, 4]).await;
    let r = s.pass(NOW).await;
    let order: Vec<(u32, Priority)> = r.tasks.iter().map(|t| (t.pg, t.priority)).collect();
    assert_eq!(
        order,
        vec![
            (cs[0].pg, Priority::Critical),
            (cs[1].pg, Priority::Degraded)
        ]
    );
    assert_eq!(healed(&r, cs[0].pg).rebuilt, 2);
    assert_eq!(healed(&r, cs[1].pg).rebuilt, 1);
    let p = s.placement(cs[0].pg);
    for pos in [1u8, 4] {
        let got = read(&s, p.disks[pos as usize], &cs[0], pos).await;
        assert_eq!(got.as_deref(), Some(&cs[0].shards[pos as usize][..]));
    }
}

/// Two groups with a shard missing: the one at 5 of 6 first, then the one at 4 of 6, which gets
/// the HIGHER group number, so a pass that healed in group order (its sort gone) heals the wrong
/// one first.
fn degraded_and_critical() -> (Chunk, Chunk) {
    let mut cs = chunks(2);
    cs.sort_by_key(|c| c.pg);
    let critical = cs.pop().expect("two chunks");
    let degraded = cs.pop().expect("two chunks");
    (degraded, critical)
}

/// REVIEW28 C4-3, work order W1. A pass HEALS the group at 4 of 6 before the one at 5 of 6: the
/// order the heals finished in (`r.healed`), which no test asserted: the test above asserts the
/// PLAN (`r.tasks`), and the loop over `by_priority(&tasks)` could be reversed with every unit
/// test and the scenario green. Dies when that loop runs the classes in the other order, or in
/// group order.
#[tokio::test]
async fn c4_3_a_pass_heals_in_the_order_of_its_tasks() {
    let s = Stage0::new();
    let (degraded, critical) = degraded_and_critical();
    write(&s, &degraded, &[0]).await;
    write(&s, &critical, &[1, 4]).await;
    let r = s.pass(NOW).await;
    let ran: Vec<u32> = r.healed.iter().map(|(pg, _)| *pg).collect();
    assert_eq!(
        ran,
        vec![critical.pg, degraded.pg],
        "the group at 4 of 6 is healed first: {ran:?}"
    );
}

/// REVIEW28 C4-3, work order W2: the engine REPORTS the order its heals finished in
/// (`PgHealth.repair_order`), as runs of one priority with the groups and shards of each, so a
/// scenario can read the order a pass took instead of the histogram it found (built before any
/// repair of the pass, so an inverted order inside one pass changed nothing a check could see).
#[tokio::test]
async fn c4_3_a_pass_reports_the_order_it_healed_its_groups_in() {
    let s = Stage0::new();
    assert!(
        s.engine.health().repair_order.is_empty(),
        "no repair yet: no order, which no check may read as a good one"
    );
    let (degraded, critical) = degraded_and_critical();
    write(&s, &degraded, &[0]).await;
    write(&s, &critical, &[1, 4]).await;
    s.pass(NOW).await;
    assert_eq!(
        s.engine.health().repair_order,
        vec![
            RepairRun {
                priority: Priority::Critical,
                groups: 1,
                shards: 2
            },
            RepairRun {
                priority: Priority::Degraded,
                groups: 1,
                shards: 1
            },
        ]
    );
}

/// The log is the NEWEST repair's: a pass that settles (or finds nothing to do) republishes it, so
/// a reader after `settled` still sees what happened; the next repair starts a log of its own.
#[tokio::test]
async fn c4_3_the_order_log_outlives_the_settling_pass_and_the_next_repair_starts_a_new_one() {
    let s = Stage0::new();
    let mut three = chunks(3);
    let third = three.pop().expect("three chunks");
    three.sort_by_key(|c| c.pg);
    let critical = three.pop().expect("two chunks");
    let degraded = three.pop().expect("two chunks");
    write(&s, &degraded, &[0]).await;
    write(&s, &critical, &[1, 4]).await;
    s.pass(NOW).await;
    let first = s.engine.health().repair_order;
    assert_eq!(first.len(), 2, "{first:?}");
    // everything is whole: this pass settles, and the log stays
    s.pass(NOW + 10).await;
    let settled = s.engine.health();
    assert!(settled.settled, "the second pass found nothing to repair");
    assert_eq!(settled.repair_order, first);
    // new damage is a new repair: its log alone
    write(&s, &third, &[2]).await;
    s.pass(NOW + 20).await;
    assert_eq!(
        s.engine.health().repair_order,
        vec![RepairRun {
            priority: Priority::Degraded,
            groups: 1,
            shards: 1
        }]
    );
}

#[tokio::test]
async fn a_dead_disk_waits_ten_minutes_then_its_shards_are_rebuilt_on_the_next_candidates() {
    let s = Stage0::new();
    let c = chunk(7);
    write(&s, &c, &[]).await;
    let p = s.placement(c.pg);
    let dead = p.disks[3];
    drop(s.store.detach(dead));
    let r = s.pass(NOW).await;
    assert!(
        r.healed.iter().all(|(_, h)| h.rebuilt == 0),
        "a disk gone a moment ago may come back"
    );
    let h = s.engine.health();
    let line = h.disks.iter().find(|d| d.disk == dead).unwrap();
    assert_eq!(line.condition, DiskCondition::Missing);
    let later = s.pass(NOW + 601).await;
    assert_eq!(healed(&later, c.pg).rebuilt, 1);
    let mut out = azlin_proto::placement::liveness::OutSet::default();
    out.disks.insert(dead);
    let moved = Placer::with_out(&s.map, &out).place(c.pg).unwrap();
    assert_ne!(moved.disks[3], dead);
    assert_eq!(
        &moved.disks[..3],
        &p.disks[..3],
        "only the dead disk's position moves"
    );
    let got = read(&s, moved.disks[3], &c, 3).await;
    assert_eq!(got.as_deref(), Some(&c.shards[3][..]));
}

#[tokio::test]
async fn a_chunk_short_of_four_shards_is_counted_lost_and_nothing_is_guessed() {
    let s = Stage0::new();
    let c = chunk(3);
    write(&s, &c, &[0, 1, 2]).await;
    let r = s.pass(NOW).await;
    let h = healed(&r, c.pg);
    assert_eq!((h.lost, h.rebuilt, h.worst), (1, 0, 3));
    assert_eq!(r.tasks[0].priority, Priority::Lost);
    assert_eq!(s.engine.health().lost_chunks, 1);
    assert_eq!(s.engine.health().histogram.worst(), Some(3));
}

#[tokio::test]
async fn a_deleted_shard_does_not_come_back() {
    let s = Stage0::new();
    let c = chunk(4);
    write(&s, &c, &[]).await;
    let home = s.placement(c.pg).disks[1];
    assert!(s.store.delete(home, &skey(&c, 1)).await.unwrap());
    let r = s.pass(NOW).await;
    let h = healed(&r, c.pg);
    assert_eq!((h.deleted, h.rebuilt), (1, 0));
    let held = s.store.peek(home, vec![skey(&c, 1)]).await.unwrap();
    assert!(matches!(held[0], Held::Dead { .. }));
}

#[tokio::test]
async fn a_chunk_written_a_moment_ago_is_left_to_its_writer() {
    let s = Stage0::new();
    let c = chunk(5);
    write(&s, &c, &[5]).await;
    let t = crate::util::now();
    let r = s.pass(t).await;
    let h = healed(&r, c.pg);
    assert_eq!(h.rebuilt, 0);
    assert!(h.waiting >= 1);
    let later = s.pass(t + heal::YOUNG_SECS.to_i64() + 10).await;
    assert_eq!(healed(&later, c.pg).rebuilt, 1);
}

/// The disk monitor's drain advice drains the disk without the operator: the engine acts on an
/// advised disk as on one the map says is draining. Its shards are copied to their new homes
/// while it still serves reads, and the disk holds none of them once the groups are whole.
#[tokio::test]
async fn a_disk_the_monitor_advises_draining_is_emptied_by_the_engine() {
    let s = Stage0::new();
    let cs = chunks(40);
    for c in &cs {
        write(&s, c, &[]).await;
    }
    let disk = 3u32;
    let held: usize = cs
        .iter()
        .map(|c| {
            s.placement(c.pg)
                .disks
                .iter()
                .filter(|d| **d == disk)
                .count()
        })
        .sum();
    assert!(held > 0, "the disk holds shards to drain");
    s.engine.set_drain_advised([disk].into_iter().collect());
    let mut drained = map12();
    if let Some(d) = drained.disk_mut(disk) {
        d.state = DiskState::Draining;
    }
    for i in 0..4 {
        s.pass(NOW + i * 60).await;
    }
    for c in &cs {
        let p = Placer::new(&drained).place(c.pg).unwrap();
        for pos in 0..6u8 {
            let home = p.disks[pos as usize];
            assert_ne!(home, disk, "group {}: the advised disk is no home", c.pg);
            assert_eq!(
                read(&s, home, c, pos).await.as_deref(),
                Some(&c.shards[pos as usize][..]),
                "group {} position {pos} on its new home",
                c.pg
            );
            assert!(
                read(&s, disk, c, pos).await.is_none(),
                "group {} position {pos} is gone from the drained disk",
                c.pg
            );
        }
    }
}

/// A slow draining disk moves the strays of many groups at once. A draining disk holds one
/// position per group, so a pass met about one stray per page, and pushed them one after another,
/// each costing a slow read and a slow write of its own (the forget of the copy): chaos
/// drain-on-latency (every I/O 300-800 ms) moved 0.87 shards a second, 757 of about 2,065 in
/// 900 s, while three of the disk's four reader threads stayed idle.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_slow_draining_disk_moves_strays_of_many_groups_at_once() {
    use crate::s3d::store::faults::DiskFault;
    let s = Stage0::with_readers(4);
    let cs = chunks(40);
    for c in &cs {
        write(&s, c, &[]).await;
    }
    let disk = 3u32;
    let held: u64 = cs
        .iter()
        .map(|c| {
            s.placement(c.pg)
                .disks
                .iter()
                .filter(|d| **d == disk)
                .count() as u64
        })
        .sum();
    assert!(
        held >= 10,
        "{held}: enough strays to tell serial from parallel"
    );
    let slow = 100u64;
    s.store.faults().set(
        "azlin-data3",
        DiskFault {
            slow_io_ms: Some(Millis::new(slow)),
            ..Default::default()
        },
    );
    s.engine.set_drain_advised([disk].into_iter().collect());
    let report = s.pass(NOW).await;
    let pushed = report
        .pushed
        .iter()
        .find(|(d, _)| *d == disk)
        .map(|(_, p)| p.clone())
        .unwrap_or_default();
    assert_eq!(
        (pushed.deleted, pushed.left),
        (held, 0),
        "every stray moved in one pass: {pushed:?}"
    );
    let ios = s
        .store
        .faults()
        .status()
        .disks
        .get("azlin-data3")
        .map_or(0, |d| d.ios);
    // one read per stray, and the dropped copies in shared writer batches (serial, each stray
    // cost a read and a write: 2 x held); the pass's own time says little on a busy machine
    assert!(
        ios <= held + held / 2,
        "{ios} slow I/Os for {held} strays: the dropped copies go in shared batches"
    );
}

/// A disk whose writes failed is failed, and the disk monitor advises draining it as well (its
/// writes failed, its I/O errors grew). Failed comes first: its shards cannot be read, so its
/// groups are short and are rebuilt from the other members on the next candidates. Taken for
/// a drain, the groups looked whole (a move from the disk, which nothing can read) and stayed
/// so until a restart, while `azctl check` found the disk's position missing.
#[tokio::test]
async fn a_failed_disk_the_monitor_advises_draining_is_rebuilt_from_the_others() {
    let s = Stage0::new();
    let cs = chunks(40);
    for c in &cs {
        write(&s, c, &[]).await;
    }
    let disk = 3u32;
    assert!(s.store.fail_disk(disk, "write: disk removed"));
    s.engine.set_drain_advised([disk].into_iter().collect());
    let first = s.pass(NOW).await;
    let short: u64 = first.histogram.pgs.iter().take(6).sum();
    assert!(short > 0, "its groups are short: {:?}", first.histogram);
    for i in 1..4 {
        s.pass(NOW + i * 60).await;
    }
    let mut drained = map12();
    if let Some(d) = drained.disk_mut(disk) {
        d.state = DiskState::Draining;
    }
    for c in &cs {
        let p = Placer::new(&drained).place(c.pg).unwrap();
        for pos in 0..6u8 {
            let home = p.disks[pos as usize];
            assert_ne!(home, disk, "group {}: the failed disk is no home", c.pg);
            assert_eq!(
                read(&s, home, c, pos).await.as_deref(),
                Some(&c.shards[pos as usize][..]),
                "group {} position {pos} rebuilt on its home",
                c.pg
            );
        }
    }
    let last = s.pass(NOW + 600).await;
    assert!(
        last.tasks.is_empty(),
        "nothing left to do: {:?}",
        last.tasks
    );
}

/// The same as a disk pulled under an upload: every read and write of it fails (the fault
/// layer's `removed`), the write that met it failed it, the chunks written after went to the
/// other disks, and the disk monitor advises draining it. Every chunk, of before and after,
/// ends whole on the homes the other eleven disks give it, and the engine settles.
#[tokio::test]
async fn a_disk_pulled_under_writes_and_advised_to_drain_is_rebuilt_from_the_others() {
    use crate::s3d::store::faults::DiskFault;
    use azlin_proto::placement::liveness::OutSet;
    let s = Stage0::new();
    let before = chunks(40);
    for c in &before {
        write(&s, c, &[]).await;
    }
    let disk = 3u32;
    let pulled = DiskFault {
        removed: true,
        ..Default::default()
    };
    s.store.faults().set("azlin-data3", pulled);
    let meets = &before[0];
    let req = PutShard {
        from: 1,
        disk,
        key: skey(meets, 0),
        bucket: 7,
        epoch: 1,
        k: 4,
        m: 2,
        blake3: *blake3::hash(&meets.shards[0]).as_bytes(),
        chunk_len: CHUNK as u32,
        chunk_blake3: *blake3::hash(&meets.data).as_bytes(),
    };
    let put = s
        .store
        .put(&req, Bytes::copy_from_slice(&meets.shards[0]))
        .await;
    assert!(put.is_err(), "the write meets the pulled disk");
    assert!(
        s.store.stats().iter().any(|d| d.disk == disk && d.failed),
        "the failed write failed the disk"
    );
    let out = OutSet {
        disks: [disk].into_iter().collect(),
        ..Default::default()
    };
    let placer = Placer::with_out(&s.map, &out);
    let after: Vec<Chunk> = (5000..5040u32).map(chunk).collect();
    for c in &after {
        let p = placer.place(c.pg).unwrap();
        for pos in 0..6u8 {
            put_on(&s, c, pos, p.disks[pos as usize], &c.shards[pos as usize]).await;
        }
    }
    s.engine.set_drain_advised([disk].into_iter().collect());
    for i in 0..6 {
        s.pass(NOW + i * 60).await;
    }
    let mut drained = map12();
    if let Some(d) = drained.disk_mut(disk) {
        d.state = DiskState::Draining;
    }
    for c in before.iter().chain(&after) {
        let p = Placer::new(&drained).place(c.pg).unwrap();
        for pos in 0..6u8 {
            let home = p.disks[pos as usize];
            assert_eq!(
                read(&s, home, c, pos).await.as_deref(),
                Some(&c.shards[pos as usize][..]),
                "group {} position {pos} on its home {home}",
                c.pg
            );
        }
    }
    let last = s.pass(NOW + 900).await;
    assert!(
        last.tasks.is_empty(),
        "nothing left to do: {:?}",
        last.tasks
    );
}

#[tokio::test]
async fn a_substitute_s_shard_goes_home_and_its_copy_is_deleted_after() {
    let s = Stage0::new();
    let c = chunk(6);
    write(&s, &c, &[5]).await;
    let p = s.placement(c.pg);
    let sub = Placer::new(&s.map).candidates(c.pg, &p, 5, 2)[1];
    put_on(&s, &c, 5, sub, &c.shards[5]).await;
    let r = s.pass(NOW).await;
    let h = healed(&r, c.pg);
    assert_eq!(h.rebuilt, 0, "one read home beats four: no rebuild");
    let (_, pushed) = r.pushed.iter().find(|(d, _)| *d == sub).unwrap();
    assert_eq!((pushed.copied, pushed.deleted), (1, 1));
    let home = p.disks[5];
    assert_eq!(
        read(&s, home, &c, 5).await.as_deref(),
        Some(&c.shards[5][..])
    );
    let held = s.store.peek(sub, vec![skey(&c, 5)]).await.unwrap();
    assert_eq!(
        held[0],
        Held::Absent,
        "the copy is gone, and no tombstone says the chunk was deleted"
    );
}

#[tokio::test]
async fn a_stray_whose_home_holds_it_already_is_only_deleted() {
    let s = Stage0::new();
    let c = chunk(8);
    write(&s, &c, &[]).await;
    let p = s.placement(c.pg);
    let sub = Placer::new(&s.map).candidates(c.pg, &p, 2, 2)[1];
    put_on(&s, &c, 2, sub, &c.shards[2]).await;
    let r = s.pass(NOW).await;
    let (_, pushed) = r.pushed.iter().find(|(d, _)| *d == sub).unwrap();
    assert_eq!((pushed.copied, pushed.deleted), (0, 1));
}

/// REVIEW28 B6-TS7, the branch that keeps the last good copy: a stray whose home holds OTHER bytes
/// for the shard is left where it is and told (`settle`'s `Held::Live` with another BLAKE3), never
/// dropped as if the home had it and never written over the home's. With the arm reduced to
/// `Held::Live { .. } => true` every other stray test stayed green: this one fails, for the copy
/// is dropped (`deleted` 1, `left` 0) and nothing is told.
#[tokio::test]
async fn b6_ts7_a_stray_whose_home_holds_other_bytes_stays_and_is_told() {
    let s = Stage0::new();
    let c = chunk(14);
    write(&s, &c, &[]).await;
    let p = s.placement(c.pg);
    let sub = Placer::new(&s.map).candidates(c.pg, &p, 2, 2)[1];
    let mut other = c.shards[2].clone();
    other[3] ^= 0x5a;
    put_on(&s, &c, 2, sub, &other).await;
    let r = s.pass(NOW).await;
    let (_, pushed) = r.pushed.iter().find(|(d, _)| *d == sub).unwrap();
    assert_eq!(
        (pushed.copied, pushed.deleted, pushed.left),
        (0, 0, 1),
        "the home holds other bytes: the copy stays and is counted: {pushed:?}"
    );
    assert!(
        pushed
            .errors
            .iter()
            .any(|e| e.contains("holds other bytes")),
        "and it is told: {:?}",
        pushed.errors
    );
    assert_eq!(
        read(&s, sub, &c, 2).await.as_deref(),
        Some(&other[..]),
        "the stray is still there"
    );
    assert_eq!(
        read(&s, p.disks[2], &c, 2).await.as_deref(),
        Some(&c.shards[2][..]),
        "and the home keeps its own bytes"
    );
}

/// REVIEW28 B6-TS7, the other branch: a stray of a shard its home DELETED (a tombstone, `Held::Dead`)
/// is dropped, not copied back - the copy of a deleted shard must not bring it to life. The group's
/// heal leaves the deleted shard alone in the same pass (`a_deleted_shard_does_not_come_back`); this
/// is the stray push's half. With `Held::Dead { .. } => true` turned into a copy, the shard is live
/// at home again.
#[tokio::test]
async fn b6_ts7_a_stray_of_a_shard_its_home_deleted_is_dropped_not_copied_back() {
    let s = Stage0::new();
    let c = chunk(15);
    write(&s, &c, &[]).await;
    let p = s.placement(c.pg);
    let home = p.disks[1];
    let sub = Placer::new(&s.map).candidates(c.pg, &p, 1, 2)[1];
    // a copy of the shard on a substitute, from before the delete
    put_on(&s, &c, 1, sub, &c.shards[1]).await;
    assert!(s.store.delete(home, &skey(&c, 1)).await.unwrap());
    let r = s.pass(NOW).await;
    let (_, pushed) = r.pushed.iter().find(|(d, _)| *d == sub).unwrap();
    assert_eq!(
        (pushed.copied, pushed.deleted, pushed.left),
        (0, 1, 0),
        "the home deleted the shard: its stray is only dropped: {pushed:?}"
    );
    assert!(
        read(&s, home, &c, 1).await.is_none(),
        "the deleted shard came back through its stray"
    );
    let held = s.store.peek(home, vec![skey(&c, 1)]).await.unwrap();
    assert!(
        matches!(held[0], Held::Dead { .. }),
        "the tombstone stays: {:?}",
        held[0]
    );
    assert!(
        read(&s, sub, &c, 1).await.is_none(),
        "and the stray is gone"
    );
}

#[tokio::test]
async fn a_wrong_parity_shard_from_a_buggy_writer_is_found_and_replaced() {
    let s = Stage0::new();
    let c = chunk(9);
    let p = s.placement(c.pg);
    for pos in [1u8, 2, 3, 5] {
        put_on(&s, &c, pos, p.disks[pos as usize], &c.shards[pos as usize]).await;
    }
    let mut wrong = c.shards[4].clone();
    wrong[17] ^= 0x5a;
    put_on(&s, &c, 4, p.disks[4], &wrong).await;
    let r = s.pass(NOW).await;
    let h = healed(&r, c.pg);
    assert_eq!(h.wrong, 1);
    assert_eq!(
        h.rebuilt, 2,
        "the missing data shard and the wrong parity shard"
    );
    for pos in [0u8, 4] {
        let got = read(&s, p.disks[pos as usize], &c, pos).await;
        assert_eq!(got.as_deref(), Some(&c.shards[pos as usize][..]));
    }
}

#[tokio::test]
async fn a_paused_engine_still_surveys_but_repairs_nothing_until_resumed() {
    let s = Stage0::new();
    let c = chunk(10);
    write(&s, &c, &[2]).await;
    s.engine.pause(NOW + 3600);
    let r = s.pass(NOW).await;
    assert!(r.healed.is_empty());
    assert_eq!(r.histogram.pgs[5], 1);
    assert!(s.engine.health().paused);
    assert!(!s.engine.paused(NOW + 3601), "a pause ends by itself");
    s.engine.resume();
    let r = s.pass(NOW).await;
    assert_eq!(healed(&r, c.pg).rebuilt, 1);
}

#[tokio::test]
async fn a_group_at_four_of_six_is_at_risk_from_when_it_dropped() {
    let s = Stage0::new();
    let c = chunk(11);
    write(&s, &c, &[1, 4]).await;
    s.engine.pause(NOW + 7200);
    s.pass(NOW).await;
    assert_eq!(s.engine.health().at_risk_since, Some(NOW));
    s.pass(NOW + 3700).await;
    assert_eq!(
        s.engine.health().at_risk_since,
        Some(NOW),
        "still the time it dropped"
    );
    s.engine.resume();
    s.pass(NOW + 3800).await;
    s.pass(NOW + 3900).await;
    assert_eq!(s.engine.health().at_risk_since, None, "repaired");
}

#[test]
fn background_work_waits_for_its_share_of_the_disk() {
    let b = Budgets::new(DiskSpeed::HDD, budget::LINK_BYTES_PER_SEC);
    b.set_active(true);
    let second = azlin_proto::units::ByteSize::new(DiskSpeed::HDD.seq_bytes_per_sec);
    assert_eq!(
        b.disk_wait(1, second, 0),
        Duration::ZERO,
        "a full bucket starts the first second at once"
    );
    let wait = b.disk_wait(1, second, 0);
    assert!(
        wait >= Duration::from_millis(1900),
        "the next second of disk time waits two: {wait:?}"
    );
    assert_eq!(
        b.disk_wait(2, second, 0),
        Duration::ZERO,
        "another disk has its own bucket"
    );
    assert_eq!(
        Budgets::unlimited().disk_wait(1, azlin_proto::units::ByteSize::new(u64::MAX), 9),
        Duration::ZERO
    );
}

#[tokio::test]
async fn the_pause_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let e = PgEngine::new(Some(dir.path()));
    e.pause(NOW + 60);
    let again = PgEngine::new(Some(dir.path()));
    assert!(again.paused(NOW));
    again.resume();
    assert!(!PgEngine::new(Some(dir.path())).paused(NOW));
}

/// REVIEW28 B6-11: the codeword audit's clock was `now()` at every start of the scrub loop, so a node
/// restarted more often than hourly (an upgrade, a crash loop) never audited a codeword: each
/// start put the first audit an hour away. The last audit is kept in the engine's state file; a
/// restart does not move it, a file written before the field existed audits at once, and a stamp
/// ahead of the clock (a clock that was ahead and was corrected) is no audit. RED by reasoning:
/// the engine had no `audit_due`; the clock lived in a local of `scrub_loop`.
#[tokio::test]
async fn b6_11_the_audit_clock_survives_a_restart() {
    use azlin_proto::units::{NodeClock, UnixSecs};
    let at = |t: i64| UnixSecs::<NodeClock>::new(t);
    let dir = tempfile::tempdir().unwrap();
    let e = PgEngine::new(Some(dir.path()));
    assert!(e.audit_due(at(NOW)), "none ran: due");
    e.audited(at(NOW));
    assert!(!e.audit_due(at(NOW + 3599)));
    // a restart, ten minutes on: the clock is the last audit's, not the start's
    let again = PgEngine::new(Some(dir.path()));
    assert!(!again.audit_due(at(NOW + 600)), "a restart reset the clock");
    assert!(
        again.audit_due(at(NOW + 3600)),
        "an hour after the last audit, not after the start"
    );
    // restarts every few minutes still reach the hour
    let mut t = NOW;
    for _ in 0..12 {
        t += 300;
        let restarted = PgEngine::new(Some(dir.path()));
        assert_eq!(
            restarted.audit_due(at(t)),
            t - NOW >= 3600,
            "at +{} s",
            t - NOW
        );
    }
    // a stamp from the future is stale: the audit runs, and its run replaces the stamp
    e.audited(at(NOW + 10 * 86_400));
    assert!(
        e.audit_due(at(NOW)),
        "a stamp ten days ahead held the audit back"
    );
    // a state file written before the field existed
    let old = r#"{"v":1,"paused_until":0}"#;
    std::fs::write(dir.path().join(STATE_FILE), old).unwrap();
    assert!(
        PgEngine::new(Some(dir.path())).audit_due(at(NOW)),
        "an old file audits at once"
    );
}

/// REVIEW28 B6-11, the stray pass: a disk with millions of unreadable strays before the probe fails
/// it kept one key for each, and the engine kept the set for the next pass's repair. The first
/// UNREADABLE_MAX are kept by key and the rest counted; merging two disks' lists keeps the cap.
/// RED by reasoning: the field was an uncapped Vec and `unreadable_more` did not exist.
#[test]
fn b6_11_the_unreadable_strays_of_a_pass_are_kept_to_a_cap_and_counted_beyond_it() {
    let key = |n: u32| ShardKey {
        pg: 7,
        chunk: {
            let mut c = [0u8; 16];
            c[..4].copy_from_slice(&n.to_le_bytes());
            c
        },
        pos: 0,
    };
    let mut pushed = Pushed::default();
    let many = u32::try_from(stray::UNREADABLE_MAX).unwrap() + 100;
    for n in 0..many {
        pushed.note_unreadable(key(n));
    }
    assert_eq!(pushed.unreadable.len(), stray::UNREADABLE_MAX);
    assert_eq!(pushed.unreadable_more, 100);
    assert_eq!(pushed.unreadable[0], key(0), "the first are the ones kept");
    // a second report merges under the same cap
    let mut other = Pushed::default();
    for n in 0..10 {
        other.note_unreadable(key(100_000 + n));
    }
    other.unreadable_more = 5;
    pushed.add(other);
    assert_eq!(pushed.unreadable.len(), stray::UNREADABLE_MAX);
    assert_eq!(pushed.unreadable_more, 100 + 10 + 5);
}

/// A chunk of the same group as `of`: the store and the engine take the group they are given.
fn sibling(of: &Chunk, n: u32) -> Chunk {
    Chunk {
        pg: of.pg,
        ..chunk(n)
    }
}

/// A chunk its writer is still sending (written a moment ago, some shards not there yet) is in
/// flight, not missing: its group counts by its settled chunks, so a cluster under load shows no
/// false 4 of 6 or "lost". Once it stops being young it counts for what it has.
#[tokio::test]
async fn a_chunk_still_being_written_does_not_count_its_group_down() {
    let s = Stage0::new();
    let a = chunk(30);
    write(&s, &a, &[]).await;
    let b = sibling(&a, 31);
    write(&s, &b, &[0, 2, 3]).await;
    let t = crate::util::now();
    let r = s.pass(t).await;
    assert_eq!(r.histogram.below(6), 0, "{:?}", r.histogram);
    let h = s.engine.health();
    assert_eq!((h.lost_chunks, h.at_risk_since, h.in_flight), (0, None, 1));
    let later = s.pass(t + heal::YOUNG_SECS.to_i64() + 10).await;
    assert_eq!(later.histogram.pgs[3], 1, "{:?}", later.histogram);
    assert_eq!(s.engine.health().in_flight, 0);
}

/// TESTREVIEW27 (pg/tests.rs:765, heal.rs:363): the in-flight decision compares a stamp of the
/// holding server's clock with this server's. A holder whose clock runs an hour ahead stamps its
/// shards an hour in the future; that must not keep a chunk of 3 of 6 "in flight" (not rebuilt,
/// not counted) for the hour. Here this server's clock is the one an hour behind: the store
/// stamps the shards at `t`, the passes run at `t - 3600 + ...`.
#[tokio::test]
async fn a_shard_stamped_in_the_future_does_not_keep_its_chunk_in_flight() {
    let s = Stage0::new();
    let a = chunk(32);
    write(&s, &a, &[]).await;
    let b = sibling(&a, 33);
    write(&s, &b, &[0, 2, 3]).await;
    let t = crate::util::now();
    let behind = t - 3600;
    // past the young window as this server counts it, though the stamps are still ahead of it
    let r = s.pass(behind + heal::YOUNG_SECS.to_i64() + 10).await;
    assert_eq!(
        r.histogram.pgs[3], 1,
        "counted for what it has: {:?}",
        r.histogram
    );
    assert_eq!(s.engine.health().in_flight, 0, "not in flight for the skew");
    // the rule itself: young within the window, a stamp a little ahead still young, an hour ahead not
    assert!(heal::young(t, t));
    assert!(heal::young(t - heal::YOUNG_SECS.to_i64() + 1, t));
    assert!(!heal::young(t - heal::YOUNG_SECS.to_i64(), t));
    assert!(
        heal::young(t + heal::FUTURE_SECS.to_i64(), t),
        "a clock a little ahead"
    );
    assert!(!heal::young(t + heal::FUTURE_SECS.to_i64() + 1, t));
    assert!(!heal::young(t + 3600, t));
    // a chunk of 5 of 6 stamped an hour ahead is rebuilt, not left to a writer for the hour
    let s = Stage0::new();
    let c = chunk(5);
    write(&s, &c, &[5]).await;
    let t = crate::util::now();
    let r = s.pass(t - 3600 + heal::YOUNG_SECS.to_i64() + 10).await;
    assert_eq!(
        healed(&r, c.pg).rebuilt,
        1,
        "rebuilt despite the stamp ahead"
    );
}

/// Every holder of a shard counts, not only the homes: while a disk drains, its group's old
/// chunks are still on it and the new ones already on its new home, so every chunk has its 6
/// shards and the group is at 6 of 6, though no single disk holds the group's whole set.
#[tokio::test]
async fn a_group_split_between_a_draining_disk_and_its_new_home_is_whole() {
    let s = Stage0::new();
    let a = chunk(40);
    write(&s, &a, &[]).await;
    let disk = s.placement(a.pg).disks[2];
    s.engine.set_drain_advised([disk].into_iter().collect());
    let mut drained = map12();
    if let Some(d) = drained.disk_mut(disk) {
        d.state = DiskState::Draining;
    }
    let moved = Placer::new(&drained).place(a.pg).unwrap();
    let b = sibling(&a, 41);
    for pos in 0..6u8 {
        put_on(
            &s,
            &b,
            pos,
            moved.disks[pos as usize],
            &b.shards[pos as usize],
        )
        .await;
    }
    // the count alone: nothing moves while repair is paused
    s.engine.pause(NOW + 3600);
    let r = s.pass(NOW).await;
    assert_eq!(r.histogram.below(6), 0, "{:?}", r.histogram);
    assert_eq!(s.engine.health().histogram.worst(), Some(6));
}

/// The survey's digests only bound a group's state from below; the order of work follows the
/// count of every chunk's shards. A group that only looks short (two of its disks drain, its
/// chunks are split between them and their new homes) does not go before a group that really
/// lacks a shard.
#[tokio::test]
async fn a_group_that_only_looks_short_does_not_go_before_a_real_five_of_six() {
    let s = Stage0::new();
    let looks = chunk(60);
    write(&s, &looks, &[]).await;
    let old = s.placement(looks.pg);
    let draining = [old.disks[1], old.disks[4]];
    s.engine.set_drain_advised(draining.into_iter().collect());
    let mut drained = map12();
    for d in draining {
        if let Some(d) = drained.disk_mut(d) {
            d.state = DiskState::Draining;
        }
    }
    let moved = Placer::new(&drained).place(looks.pg).unwrap();
    let b = sibling(&looks, 61);
    for pos in 0..6u8 {
        put_on(
            &s,
            &b,
            pos,
            moved.disks[pos as usize],
            &b.shards[pos as usize],
        )
        .await;
    }
    let real = (100..)
        .map(chunk)
        .find(|c| c.pg != looks.pg && !s.placement(c.pg).disks.iter().any(|d| draining.contains(d)))
        .unwrap();
    write(&s, &real, &[0]).await;
    s.engine.pause(NOW + 3600);
    let r = s.pass(NOW).await;
    let first = r.tasks.first().map(|t| (t.pg, t.priority));
    assert_eq!(first, Some((real.pg, Priority::Degraded)), "{:?}", r.tasks);
}

/// A pass heals one priority at a time: no group at 5 of 6 starts while a group at 4 of 6 is
/// still being healed, so the critical rebuilds never share the disks' background time with
/// lesser ones. Within a priority the groups keep their order (most bytes at risk first).
#[test]
fn a_pass_heals_one_priority_at_a_time() {
    let t = |pg: u32, priority: Priority| Task {
        pg,
        priority,
        bytes_at_risk: 1,
    };
    let tasks = vec![
        t(1, Priority::Lost),
        t(2, Priority::Critical),
        t(3, Priority::Critical),
        t(4, Priority::Degraded),
        t(5, Priority::Backfill),
        t(6, Priority::Backfill),
    ];
    assert_eq!(
        by_priority(&tasks),
        vec![vec![1], vec![2, 3], vec![4], vec![5, 6]]
    );
    assert!(by_priority(&[]).is_empty());
}

/// A writer is done with a chunk once its straggler bound has passed: a shard missing then was
/// lost with its disk, so the chunk counts as short and is rebuilt at once, without waiting.
#[tokio::test]
async fn a_shard_lost_with_a_disk_that_failed_after_its_write_is_rebuilt_at_once() {
    let s = Stage0::new();
    let c = chunk(70);
    write(&s, &c, &[]).await;
    let t = crate::util::now();
    let dead = s.placement(c.pg).disks[2];
    assert!(s.store.fail_disk(dead, "a test"));
    let late = t + crate::s3d::ingest::STRAGGLER.as_secs() as i64 + 30;
    let r = s.pass(late).await;
    assert_eq!(r.histogram.pgs[5], 1, "{:?}", r.histogram);
    assert_eq!(s.engine.health().in_flight, 0);
    assert_eq!(healed(&r, c.pg).rebuilt, 1);
}

/// While a chunk is younger than its writer's straggler bound, a shard missing on a disk that has
/// just failed may still come from the writer, on the next candidate: the chunk stays in flight
/// and its group whole until then.
#[tokio::test]
async fn a_shard_whose_seat_failed_right_after_the_write_is_still_in_flight() {
    let s = Stage0::new();
    let c = chunk(71);
    write(&s, &c, &[]).await;
    let t = crate::util::now();
    let dead = s.placement(c.pg).disks[2];
    assert!(s.store.fail_disk(dead, "a test"));
    let r = s.pass(t + 5).await;
    assert_eq!(r.histogram.below(6), 0, "{:?}", r.histogram);
    assert_eq!(s.engine.health().in_flight, 1);
    assert_eq!(healed(&r, c.pg).rebuilt, 0);
}

/// A chunk below 4 of 6 that is neither in flight nor being deleted is named in the pass's
/// report, so the engine's run can bring it back from the off-site copy; it is named while
/// repair is paused too.
#[tokio::test]
async fn a_chunk_below_four_of_six_is_named_for_the_off_site_repair() {
    let s = Stage0::new();
    let c = chunk(80);
    write(&s, &c, &[0, 1, 2]).await;
    let whole = chunk(81);
    write(&s, &whole, &[]).await;
    let r = s.pass(NOW).await;
    assert_eq!(r.lost, vec![(c.pg, c.id)]);
    s.engine.pause(NOW + 3600);
    assert_eq!(s.pass(NOW).await.lost, vec![(c.pg, c.id)]);
}

/// Three shards of a chunk can be read, and two of the other three lie on disks that are only away, as those of a
/// server that restarts. The event must not send the operator to the off-site copy: the chunk is whole again when the
/// disks are back. RED when the pass does not tell the two apart.
#[tokio::test]
async fn a_chunk_whose_shards_are_only_away_does_not_need_the_off_site_copy() {
    let s = Stage0::new();
    let c = chunk(82);
    write(&s, &c, &[2]).await;
    let homes = s.placement(c.pg).disks;
    for home in &homes[..2] {
        s.engine.overlay.set_maintenance(*home, NOW + 600);
    }
    let r = s.pass(NOW).await;
    let only_away = Short {
        all: 1,
        may_come_back: 1,
    };
    assert_eq!(r.short, only_away);
    assert!(r.short.only_away(), "the watcher rings: data was lost");
    assert!(!r.short.words().contains("off-site"), "{}", r.short.words());

    for home in &homes[..2] {
        s.engine.overlay.clear_maintenance(*home);
    }
    let r = s.pass(NOW).await;
    assert_eq!(r.short, Short::default());
    assert_eq!(healed(&r, c.pg).rebuilt, 1);

    // three shards that nobody has: only the copy has them
    let gone = chunk(83);
    write(&s, &gone, &[0, 1, 2]).await;
    let r = s.pass(NOW).await;
    let lost = Short {
        all: 1,
        may_come_back: 0,
    };
    assert_eq!(r.short, lost);
    assert!(!r.short.only_away());
    assert!(r.short.words().ends_with("they need the off-site copy"));

    let both = Short {
        all: 5,
        may_come_back: 2,
    };
    let words = both.words();
    assert!(words.contains("of 2 the others may lie"), "{words}");
    assert!(words.ends_with("3 need the off-site copy"), "{words}");
}

/// The only server of a datacenter is dark. For the first 5 minutes the writers do not go around it, so its disks are
/// not `away`; what lies on them comes back all the same. RED when only the disks in `away` count as coming back.
#[test]
fn the_disks_of_a_datacenter_that_is_dark_for_a_moment_come_back() {
    let mut map = map12();
    map.set_rule(Rule::THREE_DCS_ONE_SERVER);
    let first = map.servers[0].clone();
    for id in 2..=3u32 {
        map.dcs.push(Dc {
            id,
            name: format!("dc{id}"),
            metro: String::new(),
        });
        map.servers.push(Server {
            id,
            dc: id,
            name: format!("s{id}"),
            ..first.clone()
        });
    }
    for d in map.disks.iter_mut() {
        d.server = (d.id - 1) / 4 + 1;
    }
    let map = Arc::new(map);
    let dark = |since: i64| {
        let down = Liveness::Down {
            since,
            io_errors: false,
        };
        [(Subject::Server(3), down), (Subject::Dc(3), down)]
    };
    let view = |since: i64| {
        View::build(
            map.clone(),
            1,
            &dark(since),
            UnixSecs::new(NOW),
            &[],
            &BTreeSet::new(),
        )
    };
    let at_first = view(NOW - 60);
    assert!(at_first.away.is_empty(), "{:?}", at_first.away);
    assert!(at_first.may_come_back(7));
    let later = view(NOW - 600);
    assert_eq!(later.away, BTreeSet::from([9, 10, 11, 12]));
    // the loop that wakes the engine and the view of a pass agree on who is away
    for since in [NOW - 60, NOW - 600] {
        let dark = dark(since);
        assert_eq!(plan::away_disks(&map, &dark, NOW), view(since).away);
    }
    assert!(later.may_come_back(7));
    let nobody = View::build(
        map.clone(),
        1,
        &[],
        UnixSecs::new(NOW),
        &[],
        &BTreeSet::new(),
    );
    assert!(!nobody.may_come_back(7));
}

/// A chunk that was written while the home of its shard 5 was away, so that shard lies on a substitute. Its home and
/// the substitute.
async fn written_around(s: &Stage0, c: &Chunk) -> (DiskId, DiskId) {
    write(s, c, &[5]).await;
    let p = s.placement(c.pg);
    let sub = Placer::new(&s.map).candidates(c.pg, &p, 5, 2)[1];
    put_on(s, c, 5, sub, &c.shards[5]).await;
    (p.disks[5], sub)
}

/// Whether somebody woke the loop. The wake-up is taken by this look.
async fn woken(s: &Stage0) -> bool {
    let kick = s.engine.kick.notified();
    tokio::time::timeout(Duration::from_millis(50), kick)
        .await
        .is_ok()
}

fn moved(r: &PassReport) -> (u64, u64) {
    let first = r.came_home.iter().map(|(_, home)| home.pushed.copied);
    let later = r.pushed.iter().map(|(_, p)| p.copied);
    (first.sum(), later.sum())
}

/// A server is back. The pass begins at once, and what was written meanwhile goes home before anything else is
/// repaired. In the red gate it waited 32 seconds, a second server was stopped, and the head could not be read. RED
/// when nothing wakes the loop, or when these shards wait behind the rebuilds.
#[tokio::test]
async fn when_a_disk_serves_again_what_was_written_around_it_goes_home_first() {
    let s = Stage0::new();
    let c = chunk(6);
    let (home, sub) = written_around(&s, &c).await;
    s.engine.saw_away(BTreeSet::from([home]));
    assert!(!woken(&s).await, "the first look is no change");
    s.engine.saw_away(BTreeSet::from([home]));
    assert!(!woken(&s).await, "nothing changed");
    s.engine.saw_away(BTreeSet::new());
    assert!(woken(&s).await, "the loop sleeps up to 30 seconds");

    let r = s.pass(NOW).await;
    assert_eq!(moved(&r), (1, 0));
    assert_eq!(
        read(&s, home, &c, 5).await.as_deref(),
        Some(&c.shards[5][..])
    );
    let held = s.store.peek(sub, vec![skey(&c, 5)]).await.unwrap();
    assert_eq!(held[0], Held::Absent);

    // a disk that goes wakes nobody, and without a return a pass has its usual order
    written_around(&s, &chunk(7)).await;
    s.engine.saw_away(BTreeSet::from([home]));
    assert!(!woken(&s).await);
    let r = s.pass(NOW).await;
    assert!(r.came_home.is_empty());
    assert_eq!(moved(&r), (0, 1));
}

/// What a change of the map left on its old disk can be a whole disk full. It does not go before the rebuilds. RED
/// when every shard in the wrong place counts as written around a disk.
#[tokio::test]
async fn what_an_older_map_left_behind_does_not_go_home_first() {
    let mut s = Stage0::new();
    let c = chunk(6);
    written_around(&s, &c).await;
    let mut newer = (*s.map).clone();
    newer.epoch += 1;
    s.map = Arc::new(newer);
    s.engine.saw_away(BTreeSet::from([1]));
    s.engine.saw_away(BTreeSet::new());
    let r = s.pass(NOW).await;
    assert_eq!(moved(&r), (0, 1));
}

/// The operator holds the repair back. A server that comes back must not start it, and `resume` begins with what was
/// written meanwhile. RED when the shards that go home first do not ask for the pause.
#[tokio::test]
async fn a_return_moves_nothing_while_the_repair_is_paused() {
    let s = Stage0::new();
    let c = chunk(6);
    let (home, sub) = written_around(&s, &c).await;
    s.engine.pause(NOW + 3600);
    s.engine.saw_away(BTreeSet::from([home]));
    s.engine.saw_away(BTreeSet::new());
    for at in [NOW, NOW + 30] {
        let r = s.pass(at).await;
        assert!(r.came_home.is_empty() && r.pushed.is_empty() && r.healed.is_empty());
    }
    assert_eq!(read(&s, home, &c, 5).await, None);
    assert!(read(&s, sub, &c, 5).await.is_some());

    s.engine.resume();
    let r = s.pass(NOW + 60).await;
    assert_eq!(moved(&r), (1, 0));
}

/// A home that is back and takes nothing yet, as a server that starts: the next passes come soon and try again, and
/// not for ever. RED when one look has to be enough, or when a home that stays full keeps the engine busy.
#[tokio::test]
async fn a_home_that_takes_nothing_yet_is_asked_again_for_a_while() {
    let s = Stage0::new();
    let c = chunk(6);
    let (home, _) = written_around(&s, &c).await;
    s.engine.saw_away(BTreeSet::from([home]));
    s.engine.saw_away(BTreeSet::new());
    // it answers, and other bytes lie in the place of the shard: the copy stays where it is
    put_on(&s, &c, 5, home, &c.shards[4]).await;
    for look in 1..=HOMECOMING_LOOKS {
        let r = s.pass(NOW).await;
        assert!(!r.came_home.is_empty(), "look {look}");
        assert_eq!(r.busy, look < HOMECOMING_LOOKS, "look {look}");
    }
    assert!(s.pass(NOW).await.came_home.is_empty());
}

/// A server went and came back between two passes. What the last pass said of the groups is from before that, and an
/// operator who believes it stops the next server too early. RED when `settled` outlives a change of who is away.
#[tokio::test]
async fn nothing_is_settled_until_a_pass_has_looked_after_a_return() {
    let s = Stage0::new();
    write(&s, &chunk(6), &[]).await;
    s.engine.saw_away(BTreeSet::new());
    s.pass(NOW).await;
    assert!(s.engine.health().settled);
    for away in [BTreeSet::from([3]), BTreeSet::new()] {
        s.engine.saw_away(away);
        assert!(!s.engine.health().settled);
    }
    // a pass that took its view before the last change does not count
    let before = s.engine.away_changes();
    s.engine.saw_away(BTreeSet::from([4]));
    s.pass(NOW).await;
    s.engine.looked(before);
    assert!(!s.engine.health().settled);

    let change = s.engine.away_changes();
    s.pass(NOW).await;
    s.engine.looked(change);
    assert!(s.engine.health().settled);
}

/// A failed disk is out: the passes do not look for strays on it and the scrub does not step
/// on it, since every read of its index fails on a pulled disk. The engine says so once, when
/// it starts to leave the disk out, and once more when the disk serves again.
#[tokio::test]
async fn a_failed_disk_is_left_out_of_the_passes_and_the_scrub_and_said_once() {
    let s = Stage0::new();
    let c = chunk(90);
    write(&s, &c, &[]).await;
    let dead = s.placement(c.pg).disks[0];
    assert!(s.store.fail_disk(dead, "a test"));
    let r = s.pass(NOW).await;
    let pushed: Vec<DiskId> = r.pushed.iter().map(|(d, _)| *d).collect();
    assert!(
        !pushed.contains(&dead),
        "strays looked for on it: {pushed:?}"
    );
    assert_eq!(pushed.len(), 11, "{pushed:?}");
    let serving = s.engine.serving_disks(&s.store);
    assert_eq!(serving.disks.len(), 11);
    assert!(!serving.disks.contains(&dead));
    assert!(serving.left_out.is_empty(), "the pass said it already");
    assert!(serving.back.is_empty());
}

/// A disk that failed and came back (re-seated) counts again: its groups are whole with its own
/// shards, and what was rebuilt on another disk while it was out is a stray then and goes.
#[tokio::test]
async fn a_disk_that_failed_and_came_back_counts_again_and_the_copies_made_meanwhile_go() {
    let s = Stage0::new();
    let c = chunk(95);
    write(&s, &c, &[]).await;
    let p = s.placement(c.pg);
    let home = p.disks[3];
    assert!(s.store.fail_disk(home, "a test"));
    let r = s.pass(NOW).await;
    assert_eq!(
        healed(&r, c.pg).rebuilt,
        1,
        "out at once: rebuilt elsewhere"
    );
    let mut out = azlin_proto::placement::liveness::OutSet::default();
    out.disks.insert(home);
    let sub = Placer::with_out(&s.map, &out).place(c.pg).unwrap().disks[3];
    assert_eq!(
        read(&s, sub, &c, 3).await.as_deref(),
        Some(&c.shards[3][..])
    );
    s.store.rejoin(home, Duration::from_secs(10)).await.unwrap();
    let back = s.pass(NOW + 60).await;
    let (_, pushed) = back.pushed.iter().find(|(d, _)| *d == sub).unwrap();
    assert_eq!(
        (pushed.copied, pushed.deleted),
        (0, 1),
        "the copy made meanwhile goes"
    );
    assert_eq!(
        read(&s, home, &c, 3).await.as_deref(),
        Some(&c.shards[3][..])
    );
    assert!(s.pass(NOW + 120).await.histogram.complete());
    let serving = s.engine.serving_disks(&s.store);
    assert_eq!(serving.disks.len(), 12);
}

/// A disk that failed, came back and failed again. The copy made on its substitute the first
/// time went once the disk was back; the second failure needs the shard rebuilt there again.
/// Removing that copy must not read as the chunk's deletion: with a tombstone left on the
/// substitute, the engine took the shard for deleted and never rebuilt it (the group "6 of 6,
/// backfill" for ever, while `azctl check` found the position missing).
#[tokio::test]
async fn a_disk_that_fails_again_after_coming_back_is_rebuilt_again() {
    let s = Stage0::new();
    let c = chunk(96);
    write(&s, &c, &[]).await;
    let home = s.placement(c.pg).disks[3];
    assert!(s.store.fail_disk(home, "a test"));
    s.pass(NOW).await;
    let mut out = azlin_proto::placement::liveness::OutSet::default();
    out.disks.insert(home);
    let sub = Placer::with_out(&s.map, &out).place(c.pg).unwrap().disks[3];
    assert_eq!(
        read(&s, sub, &c, 3).await.as_deref(),
        Some(&c.shards[3][..]),
        "rebuilt on the substitute"
    );
    s.store.rejoin(home, Duration::from_secs(10)).await.unwrap();
    s.pass(NOW + 60).await;
    assert!(read(&s, sub, &c, 3).await.is_none(), "the copy went");
    assert!(s.store.fail_disk(home, "a test, again"));
    let r = s.pass(NOW + 120).await;
    assert_eq!(
        healed(&r, c.pg).rebuilt,
        1,
        "rebuilt on the substitute again: {:?}",
        r.tasks
    );
    assert_eq!(
        read(&s, sub, &c, 3).await.as_deref(),
        Some(&c.shards[3][..])
    );
    assert!(s.pass(NOW + 180).await.tasks.is_empty());
}

/// The engine reports the bytes it moved since start (`bytes_moved`): the growth drill compares
/// them with `map plan`'s estimate, the Health page shows a backfill's progress by them.
#[tokio::test]
async fn the_engine_reports_the_bytes_it_moved() {
    let s = Stage0::new();
    let c = chunk(96);
    write(&s, &c, &[1]).await;
    assert_eq!(s.engine.health().bytes_moved, 0);
    let r = s.pass(NOW).await;
    assert_eq!(healed(&r, c.pg).rebuilt, 1);
    assert_eq!(s.engine.health().bytes_moved, c.shards[1].len() as u64);
}

/// The engine reports the newest epoch under which it settled, which `azctl map apply` counts
/// unsettled epochs from: none before, the map's epoch once a pass found every group in place.
#[tokio::test]
async fn a_pass_that_settles_reports_the_epoch_it_settled_under() {
    let s = Stage0::new();
    let c = chunk(97);
    write(&s, &c, &[4]).await;
    let r = s.pass(NOW).await;
    assert_eq!(healed(&r, c.pg).rebuilt, 1);
    assert_eq!(s.engine.health().settled_epoch, None, "work was left");
    s.pass(NOW + 30).await;
    assert!(s.engine.health().settled);
    assert_eq!(s.engine.health().settled_epoch, Some(s.map.epoch));
}

/// Building the view places every group of the map, CPU work of up to seconds: done on a
/// runtime worker it held up every request that worker serves (the node's `/health` answered
/// 3 s late each pass, and the load balancer took the only node out).
#[tokio::test(flavor = "current_thread")]
async fn building_the_view_leaves_the_runtime_free_for_other_requests() {
    let s = Stage0::new();
    let ticks = Arc::new(AtomicU64::new(0));
    let counter = ticks.clone();
    let ticker = tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_millis(1)).await;
            counter.fetch_add(1, Ordering::SeqCst);
        }
    });
    tokio::task::yield_now().await;
    let before = ticks.load(Ordering::SeqCst);
    let view = super::view_of(s.map.clone(), 1, Vec::new(), 0, Vec::new(), BTreeSet::new()).await;
    let during = ticks.load(Ordering::SeqCst) - before;
    ticker.abort();
    assert!(!view.homes.is_empty());
    assert!(
        during > 0,
        "the runtime ran nothing else while the view was built"
    );
}

/// A shard that lands on the home of another position of its group after the disk's full stray
/// scan (a writer still on the earlier map: a server's own disks take its shards without asking).
/// The group's repair waits for that copy to go home, so the next pass looks inside the groups
/// the survey found unsettled too, not only the ones the disk has no position in; else the
/// group stays "to work on, 0 bytes left" until the weekly full scan.
#[tokio::test]
async fn a_stray_on_another_positions_home_after_the_full_scan_goes_home_on_the_next_pass() {
    let s = Stage0::new();
    let first = chunk(10);
    write(&s, &first, &[]).await;
    let r = s.pass(NOW).await;
    assert!(r.histogram.complete());
    let c = chunks(40).into_iter().find(|c| c.pg != first.pg).unwrap();
    write(&s, &c, &[2]).await;
    let p = s.placement(c.pg);
    let member = p.disks[0];
    put_on(&s, &c, 2, member, &c.shards[2]).await;
    let r = s.pass(NOW + 30).await;
    let (_, pushed) = r.pushed.iter().find(|(d, _)| *d == member).unwrap();
    assert_eq!(
        (pushed.copied, pushed.deleted),
        (1, 1),
        "the stray on a home of the group goes home without a full scan"
    );
    assert_eq!(
        read(&s, p.disks[2], &c, 2).await.as_deref(),
        Some(&c.shards[2][..])
    );
    assert!(s.pass(NOW + 60).await.tasks.is_empty(), "settled");
}

/// A group the survey finds uneven only because a chunk's writer is still sending its shards
/// (or one landed between two disks' digests) has nothing to move: the pass counts it settled.
/// Under a steady load some group was always mid-write, the engine never said settled, and
/// fill-then-add-bays waited 900 s on "16 groups to work on, 0 bytes left".
#[tokio::test]
async fn a_group_only_mid_write_does_not_keep_the_engine_from_settling() {
    let s = Stage0::new();
    let c = chunk(12);
    write(&s, &c, &[5]).await;
    let t = crate::util::now();
    let r = s.pass(t).await;
    let h = healed(&r, c.pg);
    assert_eq!((h.rebuilt, h.in_flight), (0, 1), "left to its writer");
    assert!(s.engine.health().settled, "nothing to move: settled");
    assert_eq!(s.engine.health().settled_epoch, Some(s.map.epoch));
}

/// A stray whose copy cannot be read (a bad sector under it on a disk being drained) never goes
/// home by a push, and the group's repair waited for that push: the drain never ended. The pass
/// that could not read it hands the position to the next pass's repair, which rebuilds it at
/// home from the other shards; that pass's push then drops the unreadable copy unread.
#[tokio::test]
async fn a_stray_that_cannot_be_read_is_rebuilt_at_home_and_then_dropped() {
    let s = Stage0::new();
    let c = chunk(14);
    write(&s, &c, &[5]).await;
    let p = s.placement(c.pg);
    let sub = Placer::new(&s.map).candidates(c.pg, &p, 5, 2)[1];
    put_on(&s, &c, 5, sub, &c.shards[5]).await;
    let bad = crate::s3d::store::faults::DiskFault {
        read_eio: Some(crate::s3d::store::faults::EioRule {
            ranges: vec![(0, 1 << 40)],
            ..Default::default()
        }),
        ..Default::default()
    };
    s.store.faults().set(&format!("azlin-data{sub}"), bad);
    let r = s.pass(NOW).await;
    let (_, pushed) = r.pushed.iter().find(|(d, _)| *d == sub).unwrap();
    assert_eq!(
        (pushed.copied, pushed.left),
        (0, 1),
        "unreadable: not pushed"
    );
    let r = s.pass(NOW + 30).await;
    assert_eq!(
        healed(&r, c.pg).rebuilt,
        1,
        "rebuilt at home from the others"
    );
    assert_eq!(
        read(&s, p.disks[5], &c, 5).await.as_deref(),
        Some(&c.shards[5][..])
    );
    let (_, pushed) = r.pushed.iter().find(|(d, _)| *d == sub).unwrap();
    assert_eq!(
        (pushed.copied, pushed.deleted),
        (0, 1),
        "the unreadable copy goes once its home holds the shard"
    );
    assert!(s.pass(NOW + 60).await.tasks.is_empty());
}

/// TESTREVIEW27 (pg/mod.rs:1241, R09): `scrub_waits` had no test of its own, and the r09 chaos
/// restarts the node first (no progress since start), so neither half was ever run: Lost groups
/// never hold the scrub, and a repair that got nowhere for 15 minutes stops holding it.
#[test]
fn scrub_waits_table() {
    use std::collections::BTreeMap;
    let t = NOW;
    let of = |p: &[(Priority, u64)]| -> BTreeMap<Priority, u64> { p.iter().copied().collect() };
    let lost = of(&[(Priority::Lost, 3)]);
    let degraded = of(&[(Priority::Degraded, 2)]);
    let critical = of(&[(Priority::Critical, 1), (Priority::Lost, 1)]);
    let empty_degraded = of(&[(Priority::Degraded, 0), (Priority::Backfill, 9)]);
    let none = of(&[]);
    let rows: [(&str, &BTreeMap<Priority, u64>, Option<i64>, bool); 9] = [
        ("lost only, fresh progress", &lost, Some(t - 60), false),
        (
            "degraded, progress 1 min ago",
            &degraded,
            Some(t - 60),
            true,
        ),
        (
            "degraded, progress 16 min ago",
            &degraded,
            Some(t - 16 * 60),
            false,
        ),
        (
            "degraded, progress just inside 15 min",
            &degraded,
            Some(t - 15 * 60 + 1),
            true,
        ),
        (
            "degraded, progress exactly 15 min ago",
            &degraded,
            Some(t - 15 * 60),
            false,
        ),
        ("degraded, no progress since start", &degraded, None, false),
        (
            "critical beside lost, fresh progress",
            &critical,
            Some(t),
            true,
        ),
        (
            "a zero count and backfill only",
            &empty_degraded,
            Some(t),
            false,
        ),
        ("nothing to repair", &none, Some(t), false),
    ];
    for (what, backlog, progress, want) in rows {
        assert_eq!(scrub_waits(backlog, progress, t), want, "{what}");
    }
}

/// TESTREVIEW27 (pg/tests.rs:353): a chunk the garbage collection is half-way through (3 shards
/// deleted, 3 still live, so short of 4) counts as deleted: not lost, not rebuilt, not named for
/// the off-site repair, and its deleted shards stay deleted.
#[tokio::test]
async fn a_chunk_the_gc_is_half_way_through_is_neither_lost_nor_asked_of_the_copy() {
    let s = Stage0::new();
    let c = chunk(6);
    write(&s, &c, &[]).await;
    let p = s.placement(c.pg);
    for pos in 0..3u8 {
        assert!(s
            .store
            .delete(p.disks[pos as usize], &skey(&c, pos))
            .await
            .unwrap());
    }
    let r = s.pass(NOW).await;
    let h = healed(&r, c.pg);
    assert_eq!((h.deleted, h.rebuilt, h.lost), (1, 0, 0), "{h:?}");
    assert!(h.lost_chunks.is_empty(), "{h:?}");
    assert!(
        !r.lost.iter().any(|(_, id)| *id == c.id),
        "not named for the off-site repair: {:?}",
        r.lost
    );
    for pos in 0..3u8 {
        let d = p.disks[pos as usize];
        let held = s.store.peek(d, vec![skey(&c, pos)]).await.unwrap();
        assert!(
            matches!(held[0], Held::Dead { .. }),
            "position {pos} on disk {d}"
        );
    }
}

/// An engine that keeps its state in `dir` (the node's state home), without budgets.
fn engine_in(dir: &Path) -> Arc<PgEngine> {
    Arc::new(PgEngine {
        budgets: Arc::new(Budgets::unlimited()),
        ..PgEngine::new(Some(dir))
    })
}

/// K4-4: the settled epoch lived in memory. After any restart the node reported none, every
/// recent epoch counted as unsettled, and `map apply` refused the change that would heal the
/// cluster until a pass settled, which it may not do without that change. The restarted engine
/// reports what it settled under before its first pass.
#[tokio::test]
async fn k4_4_the_settled_epoch_survives_a_restart() {
    let home = tempfile::tempdir().unwrap();
    let mut s = Stage0::new();
    s.engine = engine_in(home.path());
    let c = chunk(98);
    write(&s, &c, &[4]).await;
    s.pass(NOW).await;
    s.pass(NOW + 30).await;
    assert_eq!(s.engine.health().settled_epoch, Some(s.map.epoch));
    // the restart: a new engine over the same state home, before any pass
    let again = engine_in(home.path());
    assert_eq!(
        again.health().settled_epoch,
        Some(s.map.epoch),
        "the restart forgot the settled epoch"
    );
}

/// ARCH27 RF3 (`Volatile<T>`): the engine's throwaway facts say so in their type (the last pass's
/// health, the repair rate's window, the stop flag, the last pass's unreadable copies); a restart
/// starts them over while the kept file's facts stay.
#[test]
fn rf3_a_restarted_engine_starts_only_its_volatile_facts_over() {
    let home = tempfile::tempdir().unwrap();
    let e = engine_in(home.path());
    let _: &Volatile<Mutex<PgHealth>> = &e.health;
    let _: &Volatile<AtomicBool> = &e.stop;
    let _: &Volatile<Mutex<HashSet<(DiskId, ShardKey)>>> = &e.unreadable;
    let rate: &Volatile<Mutex<(i64, u64, u64)>> = &e.rate;
    e.count_bytes(NOW, 6_000);
    e.count_bytes(NOW + 60, 0);
    assert_eq!(e.rate(), 100);
    assert_eq!(rate.lock().unwrap().0, NOW + 60);
    drop(e);
    let again = engine_in(home.path());
    assert_eq!(again.rate(), 0, "the window starts over");
}

fn low(pg: u32, estimate: u8) -> GroupState {
    GroupState {
        pg,
        clean: false,
        estimate,
        priority: Priority::of_shards(estimate),
        shards: 1,
    }
}

/// K4-11: the hour a group stays at 4 of 6 before it pages started over with each restart, so
/// a node in a crash loop shorter than an hour never paged. The time it went low is kept, and so
/// is the page (a restart does not page again within the day).
#[test]
fn k4_11_a_group_at_risk_keeps_its_time_and_its_page_across_a_restart() {
    let home = tempfile::tempdir().unwrap();
    let e = engine_in(home.path());
    assert_eq!(e.track_risk(&[low(7, 4)], NOW), Some(NOW));
    drop(e);
    let again = engine_in(home.path());
    assert_eq!(
        again.track_risk(&[low(7, 4)], NOW + 1800),
        Some(NOW),
        "the hour started over at the restart"
    );
    // past the hour, counted from before the restart: paged, and the page is kept
    again.track_risk(&[low(7, 4)], NOW + AT_RISK_PAGE_SECS.to_i64() + 1);
    assert_eq!(
        again.kept.with(|k| k.paged.get(&7).copied()),
        Some(NOW + AT_RISK_PAGE_SECS.to_i64() + 1)
    );
    let third = engine_in(home.path());
    assert_eq!(
        third.kept.with(|k| k.paged.get(&7).copied()),
        Some(NOW + AT_RISK_PAGE_SECS.to_i64() + 1),
        "a restart would page again"
    );
    // a group back to 6 of 6 is forgotten, in the file too
    third.track_risk(&[], NOW + AT_RISK_PAGE_SECS.to_i64() + 60);
    assert!(engine_in(home.path()).kept.with(|k| k.at_risk.is_empty()));
}

/// The operator's focus and the full stray scans are kept too: a restart neither drops `repair
/// now --disk` nor scans every disk whole again.
#[test]
fn rf3_the_focus_and_the_full_scans_survive_a_restart() {
    let home = tempfile::tempdir().unwrap();
    let e = engine_in(home.path());
    e.repair_now(Some(Focus::Disk(5)));
    e.keep(|k| k.full_scans.insert(3, ([7; 32], NOW)));
    drop(e);
    let again = engine_in(home.path());
    assert_eq!(again.kept.with(|k| k.focus.clone()), vec![Focus::Disk(5)]);
    assert_eq!(
        again.kept.with(|k| k.full_scans.get(&3).copied()),
        Some(([7; 32], NOW))
    );
}

/// K4-9: the failed disks lived in memory. A restart opened a disk that had failed as up, with no
/// event, no deep scrub and no repair of its groups. The engine keeps them; one that opens again
/// after the restart gets a deep scrub and its groups first.
#[tokio::test]
async fn k4_9_a_disk_failed_before_a_restart_is_scrubbed_and_repaired_when_it_opens_again() {
    let home = tempfile::tempdir().unwrap();
    let mut s = Stage0::new();
    s.engine = engine_in(home.path());
    let c = chunk(91);
    write(&s, &c, &[]).await;
    let dead = s.placement(c.pg).disks[0];
    assert!(s.store.fail_disk(dead, "a test"));
    let serving = s.engine.serving_disks(&s.store);
    assert!(!serving.disks.contains(&dead));
    assert_eq!(
        s.engine.kept.with(|k| k.failed_disks.clone()),
        BTreeSet::from([dead])
    );
    // the restart: a new engine, and the store opens the disk again as if nothing happened
    s.store.rejoin(dead, Duration::from_secs(10)).await.unwrap();
    let again = engine_in(home.path());
    let serving = again.serving_disks(&s.store);
    assert!(serving.back.contains(&dead), "{:?}", serving.back);
    assert_eq!(
        again.kept.with(|k| k.focus.clone()),
        vec![Focus::Disk(dead)],
        "its groups are not repaired first"
    );
    assert!(again.kept.with(|k| k.failed_disks.is_empty()));
    // said once: the next look welcomes nothing again
    let quiet = again.serving_disks(&s.store);
    assert!(quiet.back.is_empty());
}

/// Test review 3 (P1): the PG engine is handed the state home's directory and names its files
/// itself. Its writers (the pause and the focus, the maps a pass keeps, the settled epoch) leave
/// only registry files there, so a move of the home carries all of them.
#[tokio::test]
async fn k1_2_the_pg_engine_writes_only_registry_files_in_the_state_home() {
    let home = tempfile::tempdir().unwrap();
    let mut s = Stage0::new();
    s.engine = engine_in(home.path());
    s.engine.pause(NOW + 60);
    s.engine.resume();
    s.engine.repair_now(Some(Focus::Pg(3)));
    let c = chunk(99);
    write(&s, &c, &[4]).await;
    s.pass(NOW).await;
    s.pass(NOW + 30).await;
    let left = crate::s3d::state::unregistered_files(home.path());
    assert!(
        left.is_empty(),
        "files the registry does not carry: {left:?}"
    );
    for name in [STATE_FILE, MAPS_FILE] {
        assert!(home.path().join(name).exists(), "{name} was not written");
    }
}

/// Steps `disk`'s scrub with `state` until its round ends; whether the round was deep.
async fn scrub_round(s: &Stage0, state: &scrub::ScrubState, disk: DiskId, now: i64) -> bool {
    let mut deep = false;
    for _ in 0..256 {
        let st = scrub::step(&s.store, state, s.engine.budgets.clone(), disk, now)
            .await
            .unwrap();
        deep |= st.deep;
        if st.volume.is_none() {
            return deep;
        }
    }
    panic!("the round did not end");
}

/// K4-9's second half (test review 3): the deep scrub owed to a disk that failed before a restart
/// and opened again was a request in memory, while the failed disk left the engine's file at the
/// same look. A second restart before the scrub ran lost it for good. It is kept in the disk's
/// scrub file until the run starts.
#[tokio::test]
async fn k4_9_a_restart_before_the_returned_disk_s_deep_scrub_still_runs_it() {
    let home = tempfile::tempdir().unwrap();
    let mut s = Stage0::with_volume(64 * 1024);
    s.engine = engine_in(home.path());
    let c = chunk(93);
    write(&s, &c, &[]).await;
    let disk = s.placement(c.pg).disks[0];
    // a deep round just ran: no deep run is due for four weeks
    assert!(
        scrub_round(&s, &s.engine.scrub, disk, NOW).await,
        "the first round is deep"
    );
    assert!(
        !scrub_round(&s, &scrub::ScrubState::default(), disk, NOW + 60).await,
        "setup: a deep run is due anyway, the test would prove nothing"
    );
    assert!(s.store.fail_disk(disk, "a test"));
    s.engine.serving_disks(&s.store);
    // the restart: the disk opens again and is welcomed back
    s.store.rejoin(disk, Duration::from_secs(10)).await.unwrap();
    let again = engine_in(home.path());
    assert!(again.serving_disks(&s.store).back.contains(&disk));
    // a second restart before the scrub ran: a fresh engine and a fresh scrub state
    let third = engine_in(home.path());
    assert!(third.kept.with(|k| k.failed_disks.is_empty()));
    assert!(
        scrub_round(&s, &third.scrub, disk, NOW + 120).await,
        "the owed deep scrub was lost at the second restart"
    );
    // taken once: the next round is light again
    assert!(!scrub_round(&s, &scrub::ScrubState::default(), disk, NOW + 180).await);
}

/// Test review 3: a pg-engine.json from before RF3 (the pause alone) keeps its pause; a damaged one
/// starts the engine's state over (the start raises a pg_engine event) and the next change writes a
/// good file again.
#[test]
fn a_damaged_pg_engine_file_starts_over_and_an_old_one_keeps_its_pause() {
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join(STATE_FILE);
    std::fs::write(&file, format!(r#"{{"v":1,"paused_until":{}}}"#, NOW + 60)).unwrap();
    let old = engine_in(home.path());
    assert!(old.paused(NOW), "an old file's pause was lost");
    assert_eq!(old.health().settled_epoch, None);
    drop(old);
    std::fs::write(&file, b"{torn").unwrap();
    let torn = engine_in(home.path());
    assert!(!torn.paused(NOW), "a damaged file decoded as something");
    torn.pause(NOW + 5);
    drop(torn);
    assert!(
        engine_in(home.path()).paused(NOW),
        "the next change did not write a good file"
    );
}

/// K4-8, driven through the pg loop's own decision (test review 4): before the disk monitor's first
/// good look nothing is proposed, not even an empty advice (it would replace this server's advice
/// in the group); after it the first advice goes, then only a change or the daily repeat.
#[test]
fn k4_8_no_drain_advice_goes_before_the_disks_first_look() {
    let start = crate::s3d::startup::Startup::default();
    start.placed_decided();
    start.overlay_seen();
    let none = BTreeSet::new();
    let some: BTreeSet<DiskId> = [4].into_iter().collect();
    assert!(
        !drain_advice_due(&start, &none, None, NOW),
        "an empty advice before the look"
    );
    assert!(!drain_advice_due(&start, &some, None, NOW));
    start.disks_seen();
    assert!(
        drain_advice_due(&start, &none, None, NOW),
        "the first advice after the look"
    );
    let sent = (some.clone(), NOW);
    assert!(!drain_advice_due(&start, &some, Some(&sent), NOW + 60));
    assert!(
        drain_advice_due(&start, &none, Some(&sent), NOW + 60),
        "a change"
    );
    assert!(drain_advice_due(
        &start,
        &some,
        Some(&sent),
        NOW + DRAIN_ADVICE_AGAIN_SECS
    ));
}

/// ARCH27 K1 (RF6): the writers' overlay kept the group's word on this server (`Server(me)` down
/// or in maintenance) and the engine's views dropped it, so this server healed onto its own disks
/// for groups every other server placed elsewhere. Both are [`ClusterView::with_own`] now, and
/// the upgrade gate's flag is one of this server's own facts, in its report and its views alike.
#[test]
fn k1_rf6_the_engine_and_the_writers_merge_the_groups_liveness_by_one_rule() {
    let s = Stage0::new();
    let me = 1;
    let committed = vec![
        (
            Subject::Server(me),
            Liveness::Maintenance { until: NOW + 600 },
        ),
        (
            Subject::Disk(s.map.disks[0].id),
            Liveness::Down {
                since: NOW - 30,
                io_errors: true,
            },
        ),
    ];
    let view = ClusterView::committed(committed.clone());
    s.engine.set_cluster_view(view.clone());
    let own = s
        .engine
        .own_liveness(&s.map, me, &s.store, azlin_proto::units::UnixSecs::new(NOW));
    assert!(
        !own.iter()
            .any(|(subject, _)| *subject == Subject::Server(me)),
        "no flag set: this server says nothing of itself"
    );
    let engine = s.engine.liveness_with(&own);
    assert!(
        engine.contains(&committed[0]),
        "the group's word on this server stays in the engine's view: {engine:?}"
    );
    assert!(
        !engine.contains(&committed[1]),
        "this server's open disk is as it sees it, not as the table says"
    );
    // REVIEW28 B6-TS6: this compared the engine's `liveness_with` (which calls `with_own`) with
    // `with_own` itself, so "the writers' overlay is the same" could not fail. The writers' side is
    // `MapCache::set_overlay`, the function the liveness loop installs the overlay with: its
    // result is what the placement of every write reads.
    let writers = crate::s3d::placed::MapCache::new(
        Arc::new(crate::s3d::map::MapState::load(
            "eu1",
            None,
            crate::s3d::BuildKind::Release,
            None,
        )),
        None,
    );
    writers.set_overlay(ClusterView::committed(committed.clone()), &own);
    assert_eq!(
        engine,
        writers.overlay(),
        "the writers' overlay is the same"
    );
    assert!(
        !writers.overlay().contains(&committed[1]),
        "and the writers too take this server's open disk as it sees it"
    );

    s.engine.set_server_maintenance(NOW + 1800);
    let own = s
        .engine
        .own_liveness(&s.map, me, &s.store, azlin_proto::units::UnixSecs::new(NOW));
    let flag = (
        Subject::Server(me),
        Liveness::Maintenance { until: NOW + 1800 },
    );
    assert!(
        own.contains(&flag),
        "the upgrade gate's flag is an own fact: {own:?}"
    );
    assert!(
        s.engine.liveness_with(&own).contains(&flag)
            && !s.engine.liveness_with(&own).contains(&committed[0]),
        "this server's own flag goes over the table's"
    );
    s.engine.set_server_maintenance(0);
    assert!(!s
        .engine
        .own_liveness(&s.map, me, &s.store, azlin_proto::units::UnixSecs::new(NOW))
        .contains(&flag));
}

/// X-DELTA-EDGE T32 (E14), the decision pinned: a disk with no room for a new volume is UP in the
/// overlay. It answers every read and holds its shards, which are copies of their groups; Down
/// would put its positions into `away`, count the disk out after ten minutes and rebuild all it
/// holds on other disks, which fill in turn, for a disk that reads perfectly. That it takes no new
/// shard is the writers' walk to the next candidate and the repair's wait (the tests below). The
/// control: a disk that failed is down at once with I/O errors, through the same entries.
#[tokio::test]
async fn a_full_disk_is_up_in_the_overlay_and_a_failed_one_is_down_at_once() {
    let s = Stage0::new();
    let c = chunk(1);
    s.store.faults().set(
        "azlin-data3",
        DiskFault {
            enospc: true,
            ..Default::default()
        },
    );
    let met = try_put_on(&s, &c, 0, 3, &c.shards[0]).await;
    assert!(matches!(met, Err(PutError::Full)), "{met:?}");
    let disk3 = s.store.stats().into_iter().find(|d| d.disk == 3).unwrap();
    assert!(
        disk3.full && !disk3.failed,
        "the disk met the full file system (full {}, failed {})",
        disk3.full,
        disk3.failed
    );
    let state = |s: &Stage0| {
        let own = s
            .engine
            .own_liveness(&s.map, 1, &s.store, UnixSecs::new(NOW));
        own.into_iter()
            .find(|(sub, _)| *sub == Subject::Disk(3))
            .map(|(_, l)| l)
    };
    assert_eq!(
        state(&s),
        Some(Liveness::Up),
        "a full disk is up: it still serves what it holds"
    );
    assert!(s.store.fail_disk(3, "a test"));
    assert!(
        matches!(
            state(&s),
            Some(Liveness::Down {
                io_errors: true,
                ..
            })
        ),
        "a failed disk is down at once: {:?}",
        state(&s)
    );
}

/// X-DELTA-EDGE T32 (E14, NODE2 1.4): a position whose home is full (up, writable, no room) was
/// rebuilt chunk after chunk: each chunk's rebuild read four shards, decoded, and met Full at the
/// put - for as long as the home stayed full, 50 % of the disks' time for the same error seven
/// times. Now the first refusal marks the home for the pass: the chunks after it are not read,
/// they wait (`waiting`, `refused`, one line naming the disk), the group is not settled, and once
/// there is room the next pass rebuilds all of them. RED on the old code: the full home meets
/// seven puts, not one.
#[tokio::test]
async fn a_repair_into_a_full_home_reads_four_shards_once_then_waits_visibly_and_finishes_when_there_is_room(
) {
    let s = Stage0::new();
    let first = chunk(1);
    // seven chunks of one group, each lacking position 2, whose home is about to be full
    let mut chunks = vec![chunk(1)];
    chunks.extend((2..8).map(|n| sibling(&first, n)));
    for c in &chunks {
        write(&s, c, &[2]).await;
    }
    let home = s.placement(first.pg).disks[2];
    let label = format!("azlin-data{home}");
    s.store.faults().set(
        &label,
        DiskFault {
            enospc: true,
            ..Default::default()
        },
    );
    let r = s.pass(NOW).await;
    let h = healed(&r, first.pg);
    assert_eq!(h.rebuilt, 0, "a full home takes nothing: {h:?}");
    assert_eq!(
        s.store.faults().failed_ios(&label).1,
        1,
        "one put met the full home; the six chunks after it waited, unread: {h:?}"
    );
    assert_eq!(
        (h.waiting, h.refused),
        (6, 6),
        "six chunks wait for room: {h:?}"
    );
    assert!(
        h.errors
            .iter()
            .any(|e| e.contains(&format!("disk {home}")) && e.contains("full")),
        "the first refusal is said as it was: {:?}",
        h.errors
    );
    assert!(
        h.errors
            .iter()
            .any(|e| e.contains("wait for room") && e.contains(&home.to_string())),
        "and the wait is said once for the group, naming the disk: {:?}",
        h.errors
    );
    assert!(!h.in_place(), "the group is not settled while they wait");
    // the room is back: the next pass rebuilds all seven
    s.store.faults().set(&label, DiskFault::default());
    let r = s.pass(NOW).await;
    let h = healed(&r, first.pg);
    assert_eq!((h.rebuilt, h.refused), (7, 0), "{h:?}");
    for c in &chunks {
        assert_eq!(
            read(&s, home, c, 2).await.as_deref(),
            Some(c.shards[2].as_slice()),
            "the shard waited for room and was rebuilt with its bytes"
        );
    }
}

/// X-DELTA-EDGE T32: a refusing home holds back only its own positions. A chunk that lacks one
/// on the full home and one on a healthy home gets the healthy one rebuilt - the first chunk
/// meets the refusal at its put, the others skip that position without reading for it.
#[tokio::test]
async fn a_chunk_missing_a_position_on_a_full_home_and_one_on_a_healthy_home_rebuilds_the_healthy_one(
) {
    let s = Stage0::new();
    let first = chunk(1);
    let chunks = [chunk(1), sibling(&first, 2), sibling(&first, 3)];
    for c in &chunks {
        // four shards stay: enough to decode both
        write(&s, c, &[2, 4]).await;
    }
    let p = s.placement(first.pg);
    let (full_home, healthy_home) = (p.disks[2], p.disks[4]);
    let label = format!("azlin-data{full_home}");
    s.store.faults().set(
        &label,
        DiskFault {
            enospc: true,
            ..Default::default()
        },
    );
    let r = s.pass(NOW).await;
    let h = healed(&r, first.pg);
    assert_eq!(
        (h.rebuilt, h.refused),
        (3, 2),
        "position 4 of every chunk is rebuilt; position 2 waits in the two chunks after the first: {h:?}"
    );
    assert_eq!(
        s.store.faults().failed_ios(&label).1,
        1,
        "the full home met one put: {h:?}"
    );
    for c in &chunks {
        assert_eq!(
            read(&s, healthy_home, c, 4).await.as_deref(),
            Some(c.shards[4].as_slice()),
            "position 4 is back on its healthy home"
        );
        assert_eq!(read(&s, full_home, c, 2).await, None, "position 2 waits");
    }
}
