//! `azctl test sim --store --seeds N`: the deterministic simulation of the v1 store. One seed is
//! one schedule of faults over simulated hours: disks dying, going away and coming back (some
//! with stale contents), filling up; servers down; one-way network cuts; duplicated and
//! reordered messages; clock jumps; new map epochs racing the writes; two maps signed for one
//! epoch, and the owner who says some time later which one counts; an old signed map replayed; a forged one; a reader with a stale
//! map.
//!
//! What runs is the production logic where it exists: the placement ([`Placer`]: effective
//! placement, candidates, substitutes), the liveness overlay's rules, the signed map chain and
//! what a node accepts ([`sign::accept`]), whom a read asks ([`ReadPlan`]), the receipts ([`Receipt`]) and the 4+2 code
//! ([`ec`]). Around it the simulation models the servers, the disks, the network, the ingest
//! path (mode b), the metadata group, repair and the watcher. The commit's receipt check is the
//! metadata group's own (STOREP3's `AckCheck`); repair is a model until the PG engine exists, then
//! the simulation calls it.
//!
//! The invariants are checked after every event: no acknowledged object loses its data, every
//! "saved" rests on 5 receipts that satisfy the rule and name shards that are on disk, no server
//! takes a map off the operator's chain or goes back an epoch, none takes a later map or deletes a piece while two maps have one
//! number, memory stays bounded. At the end:
//! repair converges once the faults stop, a stale reader finds every object, and every placement
//! group that sat at 4 of 6 for more than an hour had an alert. Everything draws from one seeded
//! generator and iterates in order, so a failing seed replays exactly: the run's trace hash is
//! the same every time.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use azinit::s3d::ec::{self, Layout};
use azinit::s3d::ingest::plan::{Heard, Patience, Question, ReadPlan, Step};
use azinit::s3d::ingest::Placed;
use azlin_proto::ingest::AckCheck;
use azlin_proto::placement::liveness::{self, Liveness, OutSet, Subject};
use azlin_proto::placement::map::{
    ClusterMap, Dc, DcId, Disk, DiskId, DiskState, Founding, MapError, Rule, Server, ServerId,
    ServerState, VoterCount,
};
use azlin_proto::placement::names::{BoxId, ClusterName, LinkId, MapHash, RootId};
use azlin_proto::placement::rows::POLL_ROWS;
use azlin_proto::placement::sign::{
    self, Issuer, MapKey, MapMemory, MapRow, MapTrust, RootKey, Uses,
};
use azlin_proto::placement::{pg_of, Placer, DATA_SHARDS, SHARDS};
use azlin_proto::raft::ChunkRef;
use azlin_proto::receipt::Receipt;
use ed25519_dalek::SigningKey;
use serde::Serialize;

use super::Suite;

/// Milliseconds of simulated time.
type Ms = u64;

const SEC: Ms = 1000;
const MIN: Ms = 60 * SEC;
const HOUR: Ms = 60 * MIN;

/// The simulated wall clock starts here (unix seconds), so map keys and liveness see real-looking
/// times.
const T0: i64 = 1_760_000_000;
/// The cluster's name in the maps.
const CLUSTER: &str = "sim";
/// Bytes of one simulated chunk: small, so a seed codes thousands of them in seconds; the code
/// and the placement do not depend on the size.
const CHUNK: usize = 2048;
/// How long a writer waits for a shard's answer before it counts the attempt failed.
const SHARD_TIMEOUT: Ms = 2 * SEC;
/// A position gets this many attempts per disk before the writer moves to the next candidate.
const TRIES_PER_DISK: u8 = 2;
/// A write gives up after this many disks for one position.
const DISKS_PER_POSITION: usize = 6;
/// Candidates a disk server accepts a shard for: the home and the next ones in the order.
const CANDIDATE_DEPTH: usize = 12;
/// Repair work one server does per tick.
const REPAIR_BUDGET: usize = 64;
/// The bounds the invariants check: events queued, writes open at one ingest, map rows.
const MAX_EVENTS: usize = 200_000;
const MAX_OPEN_WRITES: usize = 64;
const MAX_MAP_ROWS: usize = 256;
/// Commits a write sends without an answer before it gives up.
const MAX_COMMITS: u8 = 30;
/// A PG at 4 of 6 for longer than this must have an alert.
const PAGE_AFTER: Ms = HOUR;
/// Reports older than this make the watcher alert that it is blind (node down, stale reports).
const REPORT_STALE: Ms = 10 * MIN;
/// So long after two maps have got one number the owner says which one counts. Reads, repair and further changes of the map go on in
/// between. A server that knows of it begins no write and commits none.
const SETTLE_AFTER: Ms = 45 * MIN;

#[derive(Debug, Clone)]
pub struct StoreSimOpts {
    pub seeds: u64,
    pub start_seed: u64,
    /// Simulated hours of faults per seed; healing time is added after them.
    pub hours: u64,
    /// Objects the client tries to write over the run.
    pub writes: usize,
    /// 0: one server with 12 disks; 1: three datacenters of one server; 2: three of two; 3: three
    /// of three.
    pub stage: u8,
    /// Faults per simulated hour.
    pub faults_per_hour: u32,
    pub verbose: bool,
}

impl Default for StoreSimOpts {
    fn default() -> Self {
        StoreSimOpts {
            seeds: 20,
            start_seed: 1,
            hours: 12,
            writes: 400,
            stage: 0,
            faults_per_hour: 6,
            verbose: false,
        }
    }
}

/// splitmix64: every draw of a seed comes from here, in event order.
#[derive(Debug, Clone)]
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
    fn chance(&mut self, per_mille: u64) -> bool {
        self.below(1000) < per_mille
    }
}

type ChunkId = [u8; 16];

/// Who sends and receives messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Node {
    Client,
    Server(ServerId),
}

/// One fault of the schedule.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Fault {
    /// The disk dies: its shards are gone for good.
    DiskDies(DiskId),
    /// The disk keeps a copy of its contents now; a later `DiskReturnsStale` brings it back.
    DiskSnapshot(DiskId),
    /// A dead disk comes back with the copy: stale shards, missing everything written since.
    DiskReturnsStale(DiskId),
    /// The disk does not answer for a while, then answers with what it had.
    DiskAway(DiskId, Ms),
    /// The disk refuses new shards for a while.
    DiskFull(DiskId, Ms),
    /// The server's process is down for a while; its disks keep their contents.
    ServerDown(ServerId, Ms),
    /// Messages from one node to another are lost for a while (one direction only).
    Cut(Node, Node, Ms),
    /// For a while, messages are duplicated and delayed (so they arrive out of order).
    Jitter(Ms),
    /// The server's clock jumps by this many seconds.
    ClockJump(ServerId, i64),
    /// The operator signs and publishes an epoch with a disk's weight changed.
    Reweight(DiskId, u32),
    /// The operator adds a disk to a server (burn-in passed) in a new epoch.
    AddDisk(ServerId),
    /// The operator drains a disk; it goes out once it is empty.
    Drain(DiskId),
    /// Two different maps are signed for the same next epoch and both published. The owner settles it after [`SETTLE_AFTER`].
    Fork,
    /// An old signed map row is put back into Turso.
    ReplayOld,
    /// A map signed by a key nobody vouched for is published.
    Forged,
    /// A client with the map of the first epoch reads every acknowledged object.
    StaleRead,
}

/// What came of a fault when its time came.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Effect {
    Changed,
    /// The operator had changed the map less than half an hour before and signs no other one, or the disk was not as the
    /// fault needs it. Example: a disk returns with an old copy, and no copy of it was made. A map that the operator
    /// signs without a change counts here too: a disk that is being emptied cannot get another weight.
    Nothing,
}

/// What travels between nodes.
#[derive(Debug, Clone)]
enum Msg {
    /// The client's object to the ingest server.
    Put { obj: u64, data: Vec<u8> },
    /// One shard to the server of its disk.
    Shard {
        write: u64,
        ci: usize,
        pos: u8,
        disk: DiskId,
        epoch: u64,
        chunk: ChunkId,
        bytes: Vec<u8>,
    },
    /// The shard is durable: its receipt.
    Receipt {
        write: u64,
        ci: usize,
        receipt: Receipt,
    },
    /// The disk did not take the shard.
    Refused {
        write: u64,
        ci: usize,
        pos: u8,
        disk: DiskId,
    },
    /// The writer's map is older than the disk server's.
    StaleMap {
        write: u64,
        ci: usize,
        pos: u8,
        epoch: u64,
    },
    /// The ingest's commit to the metadata group's leader.
    Commit {
        write: u64,
        obj: u64,
        chunks: Vec<CommittedChunk>,
    },
    /// The metadata group's answer.
    Committed { write: u64, ok: bool, why: String },
    /// The ingest's answer to the client.
    Saved { obj: u64, ok: bool },
}

/// A chunk as the metadata group records it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct CommittedChunk {
    id: ChunkId,
    len: usize,
    blake3: [u8; 32],
    receipts: Vec<Receipt>,
}

#[derive(Debug, Clone)]
enum Event {
    Deliver {
        from: Node,
        to: Node,
        msg: Msg,
    },
    /// A shard attempt's timer at the ingest.
    ShardTimeout {
        server: ServerId,
        write: u64,
        ci: usize,
        pos: u8,
        attempt: u32,
    },
    /// The ingest gives up on a commit it heard nothing about.
    CommitTimeout {
        server: ServerId,
        write: u64,
    },
    Fault(Fault),
    /// The end of a timed fault.
    Heal(Fault),
    /// The owner says with the root key which of two maps with one number counts.
    Settle,
    ClientWrite,
    RepairTick(ServerId),
    MonitorTick,
    PollTick(ServerId),
    WatchTick,
}

#[derive(Debug, Clone, Default)]
struct SimDisk {
    server: ServerId,
    /// What is on the disk: (chunk, position) -> bytes.
    shards: BTreeMap<(ChunkId, u8), Vec<u8>>,
    dead: bool,
    away_until: Ms,
    full_until: Ms,
    snapshot: Option<BTreeMap<(ChunkId, u8), Vec<u8>>>,
}

/// A chunk an ingest is writing.
#[derive(Debug, Clone)]
struct ChunkWrite {
    id: ChunkId,
    pg: u32,
    len: usize,
    blake3: [u8; 32],
    shards: Vec<Vec<u8>>,
    receipts: BTreeMap<u8, Receipt>,
    /// The disk each position is being sent to now.
    target: [Option<DiskId>; SHARDS],
    /// Attempts on the current disk of each position.
    tries: [u8; SHARDS],
    /// The attempt counter per position, so a late timeout of an old attempt is ignored.
    attempt: [u32; SHARDS],
    /// Disks that failed for this chunk: substitutes leave them out.
    failed: BTreeSet<DiskId>,
}

#[derive(Debug, Clone)]
struct Write {
    obj: u64,
    chunks: Vec<ChunkWrite>,
    committing: bool,
    done: bool,
    /// Commits sent without an answer; the write gives up after [`MAX_COMMITS`].
    commits: u8,
}

#[derive(Debug, Clone)]
struct SimServer {
    key: SigningKey,
    down_until: Ms,
    clock_offset: i64,
    /// What `sign::accept` remembers, and the map it installed.
    held: Option<MapMemory>,
    map: ClusterMap,
    /// The overlay as this server last heard it from the leader.
    out_view: OutSet,
    skip_view: OutSet,
    writes: BTreeMap<u64, Write>,
}

/// The metadata group, one logical service on its leader.
#[derive(Debug, Default)]
struct Meta {
    objects: BTreeMap<u64, Vec<CommittedChunk>>,
    /// The liveness overlay.
    overlay: BTreeMap<Subject, Liveness>,
    /// The PG health the leader last reported to Turso, and when.
    report: BTreeMap<u32, u8>,
    report_at: Option<Ms>,
}

/// A map and what its reader believes about the other servers and the disks, and the plans of the reads by it, one for
/// each group. Most servers believe the same, so they share one.
struct Belief {
    map: ClusterMap,
    out: OutSet,
    skip: OutSet,
    placed: Placed,
    /// None for a group that the map cannot place.
    plans: BTreeMap<u32, Option<ReadPlan>>,
}

impl Belief {
    fn new(map: &ClusterMap, out: &OutSet, skip: &OutSet) -> Belief {
        Belief {
            map: map.clone(),
            out: out.clone(),
            skip: skip.clone(),
            placed: Placed::with_skip(map.clone(), out, skip.clone()),
            plans: BTreeMap::new(),
        }
    }

    /// How the server reads a chunk of group `pg`: the read of azinit's s3d/ingest.rs (`gather`) begins with the same plan.
    fn plan(&mut self, pg: u32) -> Option<ReadPlan> {
        let placed = &self.placed;
        let plan = self.plans.entry(pg).or_insert_with(|| {
            let placement = placed.check.placer().place(pg).ok()?;
            Some(ReadPlan::new(placed, pg, &placement, DATA_SHARDS))
        });
        plan.clone()
    }
}

/// How a read ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReadEnd {
    Found,
    /// Found, but only after a question to a server that does not answer had run out of time, which takes half a minute.
    Late,
    NotFound,
}

/// What a seed's run found.
#[derive(Debug, Default, Serialize)]
pub struct StoreSeedReport {
    pub seed: u64,
    pub writes: u64,
    pub acked: u64,
    /// Writes whose client heard "not saved" and never "saved". Each counts once, however often the answer came. The
    /// rest of [`StoreSeedReport::writes`] got no answer at all.
    pub failed: u64,
    /// Of [`StoreSeedReport::acked`], the writes whose client heard both. A slow network can deliver a request twice, and
    /// each copy is answered: one is saved, and the other one is refused, for example since the server had too much to
    /// do.
    pub acked_and_refused: u64,
    /// The faults scheduled inside the fault period: each must come, and is then counted in one of the next two.
    pub faults: usize,
    /// Of [`StoreSeedReport::faults`], the ones that had an effect: so many the store withstood (REVIEW28 C4-TS4: the
    /// report only said how many were scheduled, and the ones past the end of the fault period were dropped
    /// without a word, the stale disk's return most often of all).
    pub faults_fired: usize,
    /// Of [`StoreSeedReport::faults`], the ones that came and changed nothing ([`Effect::Nothing`]).
    pub faults_idle: usize,
    /// Faults the schedule drew past the end of the fault period: they could change nothing, so
    /// they are not scheduled, and counted here instead of passing for faults the run survived.
    pub faults_late: usize,
    pub repaired: u64,
    pub refused_maps: u64,
    /// So often the owner has said which of two maps with one number counts.
    pub settled: u64,
    /// Commits the metadata group refused: the writer's view of the overlay differed from the
    /// leader's. Not a loss (nothing was acknowledged), an availability cost.
    pub refused_commits: u64,
    pub alerts: u64,
    pub max_events: usize,
    pub trace: String,
    pub ok: bool,
    pub problems: Vec<String>,
}

struct Sim {
    now: Ms,
    seq: u64,
    queue: BTreeMap<(Ms, u64), Event>,
    rng: Rng,
    trace: blake3::Hasher,
    servers: BTreeMap<ServerId, SimServer>,
    disks: BTreeMap<DiskId, SimDisk>,
    meta: Meta,
    /// Turso's `cluster_maps` rows.
    rows: Vec<MapRow>,
    trust: MapTrust,
    /// The owner's key: it vouches for the operator's, and settles what the operator's cannot.
    root: RootKey,
    operator_key: MapKey,
    /// The operator's chain: epoch -> (hash, map).
    chain: BTreeMap<u64, (MapHash, ClusterMap)>,
    /// The first number that two maps have. None when there is no such number, or when the owner has
    /// settled it.
    disputed: Option<u64>,
    /// One-way cuts until a time.
    cuts: BTreeMap<(Node, Node), Ms>,
    jitter_until: Ms,
    /// The client's acknowledged objects: obj -> BLAKE3 of the data.
    acked: BTreeMap<u64, [u8; 32]>,
    /// The objects the client heard "not saved" about.
    refused: BTreeSet<u64>,
    /// Objects the client sent: obj -> data (to check what was saved).
    sent: BTreeMap<u64, Vec<u8>>,
    next_obj: u64,
    next_write: u64,
    writes_left: usize,
    /// The truth: when each PG first fell to 4 of 6 or below, while it stays there.
    degraded_since: BTreeMap<u32, Ms>,
    /// The watcher's view: when each PG was first reported at 4 of 6 or below.
    reported_since: BTreeMap<u32, Ms>,
    /// PGs the watcher has an alert open for.
    alerted: BTreeSet<u32>,
    /// Since when the leader's reports are stale, and whether the watcher alerted for that.
    blind_since: Option<Ms>,
    blind_alert: bool,
    /// When the operator last signed a placement-changing epoch: it signs at most one per half
    /// hour, the stand-in for `azctl`'s rule of at most two unsettled epochs.
    last_change: Option<Ms>,
    /// The first epoch's map, for the stale reader.
    first_map: ClusterMap,
    report: StoreSeedReport,
    /// When the faults stop; healing runs after.
    faults_end: Ms,
    layout: Layout,
    /// The end of the run.
    end: Ms,
}

/// The simulated map of a stage, with each server's key.
fn stage_map(stage: u8, root: RootId, keys: &BTreeMap<ServerId, SigningKey>) -> ClusterMap {
    let (n_dc, n_srv, rule) = match stage {
        0 => (1, 1, Rule::ONE_SERVER),
        1 => (3, 1, Rule::THREE_DCS_ONE_SERVER),
        2 => (3, 2, Rule::THREE_DCS_TWO_SERVERS),
        _ => (3, 3, Rule::THREE_DCS),
    };
    let mut m = ClusterMap::first(Founding {
        cluster: CLUSTER,
        operator: "the simulator",
        root,
        rule,
        created_at: T0,
    });
    let mut sid = 0;
    let mut kid = 0;
    for d in 1..=n_dc {
        m.dcs.push(Dc {
            id: d,
            name: format!("dc{d}"),
            metro: "sim".into(),
        });
        for _ in 0..n_srv {
            sid += 1;
            let pubkey = keys
                .get(&sid)
                .map(|k| azlin_proto::b64(k.verifying_key().as_bytes()))
                .unwrap_or_default();
            m.servers.push(Server {
                id: sid,
                dc: d,
                name: format!("s{sid}"),
                link: LinkId::from_bytes(azul_crypto::hash::sha384(pubkey.as_bytes())),
                seal: BoxId::from_bytes(azul_crypto::hash::sha384(format!("box {sid}").as_bytes())),
                sign_pubkey: pubkey,
                state: ServerState::Member,
                cluster_addr: format!("10.0.{d}.{sid}:7000"),
                udp: vec![format!("10.0.{d}.{sid}:12611").parse().expect("an address")],
            });
            for _ in 0..12 {
                kid += 1;
                m.disks.push(Disk {
                    id: kid,
                    server: sid,
                    tag: format!("d{kid}"),
                    capacity_gb: 16_000,
                    state: DiskState::In,
                    weight_milli: 1000,
                });
            }
        }
    }
    // one in each datacenter ([`ClusterMap::voting`])
    m.voters = match stage {
        0 => VoterCount::One,
        _ => VoterCount::Three,
    };
    m.receipts_needed = m.receipts_by_rule();
    m
}

/// Servers in a stage.
fn stage_servers(stage: u8) -> u32 {
    match stage {
        0 => 1,
        1 => 3,
        2 => 6,
        _ => 9,
    }
}

/// The faults of `drawn` that fall inside the fault period (before `faults_end`), and how many fall
/// past it: those can change nothing - the run heals everything at `faults_end` - so they are not
/// scheduled, and are counted instead of passing for faults the run survived (REVIEW28 C4-TS4).
fn split_late(drawn: Vec<(Ms, Fault)>, faults_end: Ms) -> (Vec<(Ms, Fault)>, usize) {
    let all = drawn.len();
    let inside: Vec<(Ms, Fault)> = drawn.into_iter().filter(|(t, _)| *t < faults_end).collect();
    let late = all - inside.len();
    (inside, late)
}

/// The fault schedule of a seed. Disks die at least two hours apart and at most two within six
/// hours: an acknowledged chunk (5 of 6 at least) survives one death at once, and a second
/// once repair had the time to rebuild what the first took. The store must keep every
/// acknowledged object through that, so a loss is a bug, never bad luck.
fn schedule(
    rng: &mut Rng,
    o: &StoreSimOpts,
    disks: &[DiskId],
    servers: &[ServerId],
) -> Vec<(Ms, Fault)> {
    let total = o.hours.saturating_mul(HOUR).max(HOUR);
    let n = o.hours.saturating_mul(u64::from(o.faults_per_hour));
    let mut out: Vec<(Ms, Fault)> = Vec::new();
    let mut deaths: Vec<Ms> = Vec::new();
    let pick_disk = |rng: &mut Rng| {
        disks
            .get(rng.below(disks.len() as u64) as usize)
            .copied()
            .unwrap_or(1)
    };
    let pick_server = |rng: &mut Rng| {
        servers
            .get(rng.below(servers.len() as u64) as usize)
            .copied()
            .unwrap_or(1)
    };
    let node = |rng: &mut Rng| {
        if rng.below(4) == 0 {
            Node::Client
        } else {
            Node::Server(pick_server(rng))
        }
    };
    for _ in 0..n {
        let t = HOUR / 4 + rng.below(total);
        let disk = pick_disk(rng);
        let f = match rng.below(16) {
            0 | 1 => {
                let near = deaths.iter().filter(|d| t.abs_diff(**d) < 6 * HOUR).count();
                let close = deaths.iter().any(|d| t.abs_diff(*d) < 2 * HOUR);
                if near < 2 && !close {
                    deaths.push(t);
                    if rng.chance(500) {
                        // a copy now, the death later, the copy back after that
                        out.push((t.saturating_sub(rng.below(HOUR)), Fault::DiskSnapshot(disk)));
                        out.push((
                            t + 30 * MIN + rng.below(3 * HOUR),
                            Fault::DiskReturnsStale(disk),
                        ));
                    }
                    Fault::DiskDies(disk)
                } else {
                    Fault::DiskAway(disk, MIN + rng.below(30 * MIN))
                }
            }
            2 | 3 => Fault::DiskAway(disk, MIN + rng.below(30 * MIN)),
            4 => Fault::DiskFull(disk, MIN + rng.below(HOUR)),
            5 => Fault::ServerDown(pick_server(rng), MIN + rng.below(20 * MIN)),
            6 => {
                let (a, b) = (node(rng), node(rng));
                if a == b {
                    Fault::Jitter(MIN + rng.below(10 * MIN))
                } else {
                    Fault::Cut(a, b, MIN + rng.below(20 * MIN))
                }
            }
            7 => Fault::Jitter(MIN + rng.below(10 * MIN)),
            8 => {
                let secs = 60 + rng.below(7200) as i64;
                Fault::ClockJump(pick_server(rng), if rng.chance(500) { secs } else { -secs })
            }
            9 => Fault::Reweight(disk, 500 + rng.below(1000) as u32),
            10 => Fault::AddDisk(pick_server(rng)),
            11 => Fault::Drain(disk),
            12 => Fault::Fork,
            13 => Fault::ReplayOld,
            14 => Fault::Forged,
            _ => Fault::StaleRead,
        };
        out.push((t, f));
    }
    out.sort_by_key(|(t, _)| *t);
    out
}

impl Sim {
    fn new(seed: u64, o: &StoreSimOpts) -> Sim {
        let mut rng = Rng(seed.wrapping_mul(0xA24B_AED4_963E_E407) ^ 0x5851_F42D_4C95_7F2D);
        let seed32 = |rng: &mut Rng| {
            let mut b = [0u8; 32];
            for c in b.chunks_mut(8) {
                c.copy_from_slice(&rng.next().to_le_bytes());
            }
            b
        };
        let mut keys = BTreeMap::new();
        for sid in 1..=stage_servers(o.stage) {
            keys.insert(sid, SigningKey::from_bytes(&seed32(&mut rng)));
        }
        let root = RootKey::from_seed(&[1; 32]).expect("the root key");
        let map = stage_map(o.stage, root.id(), &keys);
        let issuer = Issuer {
            root: root.id(),
            cluster: ClusterName::parse(CLUSTER).expect("the name of the cluster"),
        };
        let operator_key = MapKey::from_seed(0, issuer, &seed32(&mut rng)).expect("the map key");
        let vouched = root
            .vouch(&operator_key, Uses::ALL, 0, T0)
            .expect("the root's word for the map key");
        let trust = sign::key_trust(Some(&issuer), &[], &[vouched]);
        let mut servers = BTreeMap::new();
        for s in &map.servers {
            let Some(key) = keys.get(&s.id).cloned() else {
                continue;
            };
            servers.insert(
                s.id,
                SimServer {
                    key,
                    down_until: 0,
                    clock_offset: 0,
                    held: None,
                    map: map.clone(),
                    out_view: OutSet::default(),
                    skip_view: OutSet::default(),
                    writes: BTreeMap::new(),
                },
            );
        }
        let disks = map
            .disks
            .iter()
            .map(|d| {
                (
                    d.id,
                    SimDisk {
                        server: d.server,
                        ..Default::default()
                    },
                )
            })
            .collect();
        let faults_end = o.hours.saturating_mul(HOUR).max(HOUR);
        let mut sim = Sim {
            now: 0,
            seq: 0,
            queue: BTreeMap::new(),
            rng,
            trace: blake3::Hasher::new(),
            servers,
            disks,
            meta: Meta::default(),
            rows: Vec::new(),
            trust,
            root,
            operator_key,
            chain: BTreeMap::new(),
            disputed: None,
            cuts: BTreeMap::new(),
            jitter_until: 0,
            acked: BTreeMap::new(),
            refused: BTreeSet::new(),
            sent: BTreeMap::new(),
            next_obj: 1,
            next_write: 1,
            writes_left: o.writes,
            degraded_since: BTreeMap::new(),
            reported_since: BTreeMap::new(),
            alerted: BTreeSet::new(),
            blind_since: None,
            blind_alert: false,
            last_change: None,
            first_map: map.clone(),
            report: StoreSeedReport {
                seed,
                ..Default::default()
            },
            faults_end,
            layout: Layout::new(DATA_SHARDS as u32, (SHARDS - DATA_SHARDS) as u32),
            end: faults_end + 6 * HOUR,
        };
        sim.publish(map);
        let ids: Vec<ServerId> = sim.servers.keys().copied().collect();
        for sid in &ids {
            sim.poll(*sid);
            let d = sim.rng.below(30 * SEC);
            sim.at(d, Event::PollTick(*sid));
            let d = sim.rng.below(60 * SEC);
            sim.at(d, Event::RepairTick(*sid));
        }
        sim.at(30 * SEC, Event::MonitorTick);
        sim.at(60 * SEC, Event::WatchTick);
        // the writes come at random times over the fault period
        for _ in 0..o.writes {
            let t = sim.rng.below(faults_end);
            sim.at(t, Event::ClientWrite);
        }
        let disk_ids: Vec<DiskId> = sim.disks.keys().copied().collect();
        let drawn = schedule(&mut sim.rng, o, &disk_ids, &ids);
        let (faults, late) = split_late(drawn, faults_end);
        sim.report.faults = faults.len();
        sim.report.faults_late = late;
        for (t, f) in faults {
            sim.at(t, Event::Fault(f));
        }
        sim
    }

    fn at(&mut self, delay: Ms, ev: Event) {
        self.seq += 1;
        self.queue
            .insert((self.now.saturating_add(delay), self.seq), ev);
    }

    /// Mixes one step into the run's trace, so two runs of a seed can be compared.
    fn trace(&mut self, tag: &str, a: u64, b: u64) {
        self.trace.update(&self.now.to_le_bytes());
        self.trace.update(tag.as_bytes());
        self.trace.update(&a.to_le_bytes());
        self.trace.update(&b.to_le_bytes());
    }

    /// The time in unix seconds, as the operator's clock has it.
    fn time(&self) -> i64 {
        T0 + (self.now / SEC) as i64
    }

    /// A server's wall clock in unix seconds, its offset included.
    fn clock(&self, sid: ServerId) -> i64 {
        let off = self.servers.get(&sid).map(|s| s.clock_offset).unwrap_or(0);
        self.time() + off
    }

    /// Whether this server knows of two maps with one number, and of no word about which one counts.
    fn in_dispute(&self, sid: ServerId) -> bool {
        let held = self.servers.get(&sid).and_then(|s| s.held.as_ref());
        held.is_some_and(|held| held.dispute.is_some())
    }

    fn current(&self) -> &ClusterMap {
        self.chain
            .values()
            .next_back()
            .map(|(_, m)| m)
            .unwrap_or(&self.first_map)
    }

    fn leader(&self) -> Option<ServerId> {
        self.current()
            .voting()
            .into_iter()
            .find(|v| self.server_up(*v))
    }

    fn server_up(&self, sid: ServerId) -> bool {
        self.servers
            .get(&sid)
            .is_some_and(|s| s.down_until <= self.now)
    }

    fn link_up(&self, from: Node, to: Node) -> bool {
        let up = |n: Node| match n {
            Node::Client => true,
            Node::Server(s) => self.server_up(s),
        };
        up(from)
            && up(to)
            && self
                .cuts
                .get(&(from, to))
                .map(|t| *t <= self.now)
                .unwrap_or(true)
    }

    /// Both directions between two servers work (a server always reaches itself).
    fn reach(&self, a: ServerId, b: ServerId) -> bool {
        (a == b && self.server_up(a))
            || (self.link_up(Node::Server(a), Node::Server(b))
                && self.link_up(Node::Server(b), Node::Server(a)))
    }

    fn disk_answers(&self, id: DiskId) -> bool {
        self.disks
            .get(&id)
            .is_some_and(|d| !d.dead && d.away_until <= self.now && self.server_up(d.server))
    }

    /// The overlay's out set and skip set on the leader's clock.
    fn overlay_sets(&self) -> (OutSet, OutSet) {
        let lnow = self.leader().map(|l| self.clock(l)).unwrap_or(T0);
        let entries: Vec<(Subject, Liveness)> =
            self.meta.overlay.iter().map(|(s, l)| (*s, *l)).collect();
        (
            liveness::out_set(self.current(), entries.iter(), lnow),
            liveness::skip_set(self.current(), entries.iter(), lnow),
        )
    }

    /// Sends a message: lost on a cut link, 1-20 ms on the way; under jitter up to 2 s more and
    /// sometimes twice, so messages pass each other and arrive again.
    fn send(&mut self, from: Node, to: Node, msg: Msg) {
        if !self.link_up(from, to) {
            return;
        }
        let mut delay = 1 + self.rng.below(20);
        if self.jitter_until > self.now {
            delay += self.rng.below(2000);
            if self.rng.chance(100) {
                let again = delay + self.rng.below(2000);
                self.at(
                    again,
                    Event::Deliver {
                        from,
                        to,
                        msg: msg.clone(),
                    },
                );
            }
        }
        self.at(delay, Event::Deliver { from, to, msg });
    }

    /// The operator signs `map` and publishes it to Turso as the newest epoch of the chain.
    fn publish(&mut self, map: ClusterMap) {
        let signed = self.operator_key.sign(&map);
        self.publish_signed(map, signed);
    }

    /// The owner says that the maps of the operator's chain count, from the first number on that two maps have. The word of the root key
    /// comes with a new map, which changes nothing else.
    fn settle(&mut self) {
        let Some(first) = self.disputed.take() else {
            return;
        };
        let now = self.time();
        let counts = self.chain.range(first..).map(|(n, (hash, _))| (*n, *hash));
        let counts = counts.collect();
        let map = self.current().successor(now);
        let signed = self
            .operator_key
            .sign(&map)
            .and_then(|row| self.root.settle(&row, counts));
        self.last_change = Some(self.now);
        self.report.settled += 1;
        self.trace("settle", first, map.epoch);
        self.publish_signed(map, signed);
    }

    fn publish_signed(&mut self, map: ClusterMap, signed: Result<MapRow, MapError>) {
        match signed {
            Ok(row) => {
                self.chain.insert(map.epoch, (row.hash_of_body(), map));
                self.rows.push(row);
            }
            Err(e) => self
                .report
                .problems
                .push(format!("the operator could not sign: {e}")),
        }
    }

    /// Puts a signed map that is not of the operator's chain into Turso. One that could not be signed is a problem of
    /// the run: the fault would count as one that the servers withstood, and they never saw the map.
    fn post_beside(&mut self, what: &str, signed: Result<MapRow, MapError>) {
        match signed {
            Ok(row) => self.rows.push(row),
            Err(e) => self
                .report
                .problems
                .push(format!("{what} could not be signed: {e}")),
        }
    }

    /// The next epoch of the chain with `change` applied; none while the last change is younger
    /// than half an hour.
    fn next_epoch(&mut self, change: impl FnOnce(&mut ClusterMap)) -> Option<ClusterMap> {
        if self
            .last_change
            .is_some_and(|t| self.now.saturating_sub(t) < 30 * MIN)
        {
            return None;
        }
        self.last_change = Some(self.now);
        let mut next = self.current().successor(self.time());
        change(&mut next);
        next.receipts_needed = next.receipts_by_rule();
        Some(next)
    }

    /// A server's control poll: the map rows through `sign::accept`; the overlay from the
    /// leader when both can reach each other.
    fn poll(&mut self, sid: ServerId) {
        if !self.server_up(sid) {
            return;
        }
        let now = self.clock(sid);
        let held = self.servers.get(&sid).and_then(|s| s.held.clone());
        // a node reads only the newest rows of each poll, as production does
        let from = self.rows.len().saturating_sub(POLL_ROWS);
        let rows = self.rows.get(from..).unwrap_or_default();
        let out = sign::accept(&self.trust, held.as_ref(), CLUSTER, rows, now);
        self.report.refused_maps += out.refused.len() as u64;
        if let Some((row, map)) = out.take {
            let hash = row.hash_of_body();
            if self
                .chain
                .get(&row.epoch)
                .map(|(h, _)| h != &hash)
                .unwrap_or(true)
            {
                self.report.problems.push(format!(
                    "server {sid} took epoch {} with hash {}, not the operator's",
                    row.epoch, hash
                ));
            }
            if held.as_ref().is_some_and(|h| h.epoch >= row.epoch) {
                self.report.problems.push(format!(
                    "server {sid} went from epoch {:?} to {}",
                    held.map(|h| h.epoch),
                    row.epoch
                ));
            }
            if let Some(first) = self.disputed.filter(|first| row.epoch >= *first) {
                self.report.problems.push(format!(
                    "server {sid} took epoch {}, and two maps have the number {first}",
                    row.epoch
                ));
            }
            if let Some(s) = self.servers.get_mut(&sid) {
                s.held = Some(MapMemory::of(&row, &map));
                s.map = map;
            }
            self.trace("map", u64::from(sid), row.epoch);
        }
        if let Some(held) = self.servers.get_mut(&sid).and_then(|s| s.held.as_mut()) {
            held.dispute = out.dispute;
        }
        if let Some(l) = self.leader() {
            if self.reach(sid, l) {
                let (out_set, skip) = self.overlay_sets();
                if let Some(s) = self.servers.get_mut(&sid) {
                    s.out_view = out_set;
                    s.skip_view = skip;
                }
            }
        }
    }

    /// The leader's monitor: who answers, into the overlay; and its PG health report.
    fn monitor(&mut self) {
        let Some(l) = self.leader() else { return };
        let lnow = self.clock(l);
        let mut updates: Vec<(Subject, bool, bool)> = Vec::new();
        let sids: Vec<ServerId> = self.servers.keys().copied().collect();
        for sid in &sids {
            updates.push((Subject::Server(*sid), self.reach(l, *sid), false));
        }
        for (id, d) in &self.disks {
            // a server that cannot be reached says nothing about its disks
            if self.reach(l, d.server) {
                updates.push((
                    Subject::Disk(*id),
                    !d.dead && d.away_until <= self.now,
                    d.dead,
                ));
            }
        }
        for dc in &self.current().dcs {
            let any = self
                .current()
                .servers
                .iter()
                .filter(|s| s.dc == dc.id)
                .any(|s| self.reach(l, s.id));
            updates.push((Subject::Dc(dc.id), any, false));
        }
        for (subj, up, io_errors) in updates {
            let entry = self.meta.overlay.entry(subj).or_insert(Liveness::Up);
            *entry = match (*entry, up) {
                (_, true) => Liveness::Up,
                (Liveness::Down { since, .. }, false) => Liveness::Down { since, io_errors },
                (_, false) => Liveness::Down {
                    since: lnow,
                    io_errors,
                },
            };
        }
        let health = self.pg_health();
        // the truth, for the alert check at the end of each watcher round
        for (pg, n) in &health {
            if *n <= DATA_SHARDS as u8 {
                self.degraded_since.entry(*pg).or_insert(self.now);
            }
        }
        self.degraded_since
            .retain(|pg, _| health.get(pg).is_some_and(|n| *n <= DATA_SHARDS as u8));
        // the leader's report reaches Turso with its heartbeat
        self.meta.report = health;
        self.meta.report_at = Some(self.now);
    }

    /// Where the shards of committed chunks are: chunk -> positions on disks that exist.
    fn positions(&self) -> BTreeMap<ChunkId, BTreeSet<u8>> {
        let mut out: BTreeMap<ChunkId, BTreeSet<u8>> = BTreeMap::new();
        for d in self.disks.values().filter(|d| !d.dead) {
            for (c, p) in d.shards.keys() {
                out.entry(*c).or_default().insert(*p);
            }
        }
        out
    }

    /// The fewest shards any committed chunk of a PG has on disks that exist.
    fn pg_health(&self) -> BTreeMap<u32, u8> {
        let at = self.positions();
        let mut out: BTreeMap<u32, u8> = BTreeMap::new();
        for c in self.meta.objects.values().flatten() {
            let n = at.get(&c.id).map(|s| s.len()).unwrap_or(0) as u8;
            let e = out.entry(pg_of(&c.id)).or_insert(SHARDS as u8);
            *e = (*e).min(n);
        }
        out
    }

    /// No acknowledged object has lost its data: every chunk keeps 4 shards on disks that exist.
    fn check_durable(&mut self, after: &str) {
        let at = self.positions();
        let mut lost = Vec::new();
        for obj in self.acked.keys() {
            for c in self.meta.objects.get(obj).into_iter().flatten() {
                let n = at.get(&c.id).map(|s| s.len()).unwrap_or(0);
                if n < DATA_SHARDS {
                    lost.push(format!(
                        "object {obj} chunk {} at {n} of 6",
                        azlin_proto::hex(&c.id)
                    ));
                }
            }
        }
        if let Some(first) = lost.first() {
            if self.report.problems.len() < 40 {
                self.report.problems.push(format!(
                    "{} acknowledged chunks lost after {after} at {} s: {first}",
                    lost.len(),
                    self.now / SEC
                ));
            }
        }
    }

    /// The bounds: events queued, writes open, map rows, overlay entries.
    fn check_bounded(&mut self) {
        self.report.max_events = self.report.max_events.max(self.queue.len());
        let open = self
            .servers
            .values()
            .map(|s| s.writes.len())
            .max()
            .unwrap_or(0);
        let subjects = self.disks.len() + self.servers.len() + self.current().dcs.len();
        let over = [
            (self.queue.len() > MAX_EVENTS, "events queued"),
            (open > MAX_OPEN_WRITES, "writes open at one ingest"),
            (self.rows.len() > MAX_MAP_ROWS, "map rows"),
            (self.meta.overlay.len() > subjects, "overlay entries"),
        ];
        for (bad, what) in over {
            if bad && self.report.problems.len() < 40 {
                self.report
                    .problems
                    .push(format!("unbounded: {what} at {} s", self.now / SEC));
            }
        }
    }

    fn client_write(&mut self) {
        if self.writes_left == 0 {
            return;
        }
        self.writes_left -= 1;
        self.report.writes += 1;
        let obj = self.next_obj;
        self.next_obj += 1;
        let chunks = 1 + self.rng.below(3) as usize;
        let len = (chunks - 1) * CHUNK + 1 + self.rng.below(CHUNK as u64) as usize;
        let mut data = vec![0u8; len];
        let mut h = blake3::Hasher::new();
        h.update(&obj.to_le_bytes());
        h.update(&self.rng.next().to_le_bytes());
        h.finalize_xof().fill(&mut data);
        self.sent.insert(obj, data.clone());
        // the client picks an ingest the balancer believes up
        let up: Vec<ServerId> = self
            .servers
            .keys()
            .copied()
            .filter(|s| self.server_up(*s))
            .collect();
        if let Some(sid) = up.get(self.rng.below(up.len() as u64) as usize).copied() {
            self.send(Node::Client, Node::Server(sid), Msg::Put { obj, data });
        } else {
            self.on_saved(obj, false);
        }
    }

    /// The ingest's start of a write: chunk, code, place, send.
    fn ingest(&mut self, sid: ServerId, obj: u64, data: Vec<u8>) {
        let open = self.servers.get(&sid).map(|s| s.writes.len()).unwrap_or(0);
        if open >= MAX_OPEN_WRITES || self.in_dispute(sid) {
            // admission control: a busy ingest answers 503, and so does one that knows of two maps with one number
            self.send(
                Node::Server(sid),
                Node::Client,
                Msg::Saved { obj, ok: false },
            );
            return;
        }
        let write = self.next_write;
        self.next_write += 1;
        let mut chunks = Vec::new();
        for (i, piece) in data.chunks(CHUNK).enumerate() {
            // the session's nonce makes the id; the client cannot pick it
            let mut kh = blake3::Hasher::new_keyed(&[7u8; 32]);
            kh.update(&write.to_le_bytes());
            kh.update(&(i as u64).to_le_bytes());
            let mut id = [0u8; 16];
            id.copy_from_slice(&kh.finalize().as_bytes()[..16]);
            let shards = match ec::encode(self.layout, piece) {
                Ok(s) => s,
                Err(e) => {
                    self.report.problems.push(format!("encode: {e}"));
                    return;
                }
            };
            chunks.push(ChunkWrite {
                id,
                pg: pg_of(&id),
                len: piece.len(),
                blake3: *blake3::hash(piece).as_bytes(),
                shards,
                receipts: BTreeMap::new(),
                target: [None; SHARDS],
                tries: [0; SHARDS],
                attempt: [0; SHARDS],
                failed: BTreeSet::new(),
            });
        }
        let n = chunks.len();
        if let Some(s) = self.servers.get_mut(&sid) {
            s.writes.insert(
                write,
                Write {
                    obj,
                    chunks,
                    committing: false,
                    done: false,
                    commits: 0,
                },
            );
        }
        self.trace("ingest", obj, write);
        for ci in 0..n {
            self.retarget(sid, write, ci);
            for pos in 0..SHARDS as u8 {
                self.send_shard(sid, write, ci, pos);
            }
        }
    }

    /// The disks the open positions of one chunk go to now: the effective placement under the
    /// ingest's map and out view, with substitutes for what it skips and what failed.
    fn retarget(&mut self, sid: ServerId, write: u64, ci: usize) {
        let Some(s) = self.servers.get(&sid) else {
            return;
        };
        let Some(c) = s.writes.get(&write).and_then(|w| w.chunks.get(ci)) else {
            return;
        };
        let placer = Placer::with_out(&s.map, &s.out_view);
        let Ok(placement) = placer.place(c.pg) else {
            return;
        };
        let mut dead = s.skip_view.clone();
        dead.disks.extend(c.failed.iter().copied());
        let subs = placer.substitutes(c.pg, &placement, &dead);
        let Some(c) = self
            .servers
            .get_mut(&sid)
            .and_then(|s| s.writes.get_mut(&write))
            .and_then(|w| w.chunks.get_mut(ci))
        else {
            return;
        };
        for pos in 0..SHARDS {
            if c.receipts.contains_key(&(pos as u8)) {
                continue;
            }
            let new = subs.get(pos).copied().flatten();
            if c.target.get(pos).copied().flatten() != new {
                if let Some(t) = c.target.get_mut(pos) {
                    *t = new;
                }
                if let Some(t) = c.tries.get_mut(pos) {
                    *t = 0;
                }
            }
        }
    }

    /// The next attempt of one position: none when the position is done (or the write is
    /// gone), `Some(None)` when every candidate failed.
    fn prepare_shard(
        &mut self,
        sid: ServerId,
        write: u64,
        ci: usize,
        pos: u8,
    ) -> Option<Option<(Msg, DiskId, u32)>> {
        let p = usize::from(pos);
        let s = self.servers.get_mut(&sid)?;
        let epoch = s.map.epoch;
        let c = s.writes.get_mut(&write)?.chunks.get_mut(ci)?;
        if c.receipts.contains_key(&pos) {
            return None;
        }
        let bytes = c.shards.get(p).cloned()?;
        let Some(disk) = c.target.get(p).copied().flatten() else {
            return Some(None);
        };
        if let Some(a) = c.attempt.get_mut(p) {
            *a += 1;
        }
        if let Some(t) = c.tries.get_mut(p) {
            *t = t.saturating_add(1);
        }
        let attempt = c.attempt.get(p).copied().unwrap_or(0);
        let msg = Msg::Shard {
            write,
            ci,
            pos,
            disk,
            epoch,
            chunk: c.id,
            bytes,
        };
        Some(Some((msg, disk, attempt)))
    }

    fn send_shard(&mut self, sid: ServerId, write: u64, ci: usize, pos: u8) {
        let (msg, disk, attempt) = match self.prepare_shard(sid, write, ci, pos) {
            None => return,
            // no disk is left for the position: the write fails and the client hears it
            Some(None) => {
                self.abandon(sid, write);
                return;
            }
            Some(Some(x)) => x,
        };
        if let Some(to) = self.disks.get(&disk).map(|d| d.server) {
            self.send(Node::Server(sid), Node::Server(to), msg);
        }
        self.at(
            SHARD_TIMEOUT,
            Event::ShardTimeout {
                server: sid,
                write,
                ci,
                pos,
                attempt,
            },
        );
    }

    /// A disk's server takes a shard: the epoch, the candidate check, the disk; a receipt after
    /// the shard is on the disk.
    #[allow(clippy::too_many_arguments)]
    fn on_shard(
        &mut self,
        to: ServerId,
        from: ServerId,
        write: u64,
        ci: usize,
        pos: u8,
        disk: DiskId,
        epoch: u64,
        chunk: ChunkId,
        bytes: Vec<u8>,
    ) {
        let mine = self.servers.get(&to).map(|s| s.map.epoch).unwrap_or(0);
        if epoch < mine {
            self.send(
                Node::Server(to),
                Node::Server(from),
                Msg::StaleMap {
                    write,
                    ci,
                    pos,
                    epoch: mine,
                },
            );
            return;
        }
        if epoch > mine {
            // lazy propagation: a newer epoch on a message makes the server fetch it
            self.poll(to);
        }
        let Some(srv) = self.servers.get(&to) else {
            return;
        };
        let pg = pg_of(&chunk);
        let placer = Placer::with_out(&srv.map, &srv.out_view);
        let valid = placer
            .place(pg)
            .map(|pl| {
                placer
                    .candidates(pg, &pl, pos, CANDIDATE_DEPTH)
                    .contains(&disk)
            })
            .unwrap_or(false);
        let receipt_epoch = srv.map.epoch;
        let key = srv.key.clone();
        let full = self
            .disks
            .get(&disk)
            .is_some_and(|d| d.full_until > self.now);
        if !valid || full || !self.disk_answers(disk) {
            self.send(
                Node::Server(to),
                Node::Server(from),
                Msg::Refused {
                    write,
                    ci,
                    pos,
                    disk,
                },
            );
            return;
        }
        let receipt = Receipt {
            epoch: receipt_epoch,
            bucket: 1,
            chunk,
            pos,
            disk,
            len: bytes.len() as u32,
            blake3: *blake3::hash(&bytes).as_bytes(),
            sig: [0; 64],
        }
        .signed(&key);
        if let Some(d) = self.disks.get_mut(&disk) {
            // a repeat of the same shard is the same bytes: its receipt comes again
            d.shards.insert((chunk, pos), bytes);
        }
        self.trace("shard", u64::from(disk), u64::from(pos));
        self.send(
            Node::Server(to),
            Node::Server(from),
            Msg::Receipt { write, ci, receipt },
        );
    }

    fn on_receipt(&mut self, sid: ServerId, write: u64, ci: usize, receipt: Receipt) {
        let ready = {
            let Some(w) = self
                .servers
                .get_mut(&sid)
                .and_then(|s| s.writes.get_mut(&write))
            else {
                return;
            };
            if let Some(c) = w.chunks.get_mut(ci) {
                // one receipt per position, and never two positions on one disk (a late receipt
                // of an old target can name a disk another position moved to)
                let taken = c.receipts.values().any(|r| r.disk == receipt.disk);
                if !taken && !c.receipts.contains_key(&receipt.pos) {
                    c.receipts.insert(receipt.pos, receipt);
                }
            }
            !w.committing && !w.done && w.chunks.iter().all(|c| c.receipts.len() >= SHARDS - 1)
        };
        if ready {
            self.commit(sid, write);
        }
    }

    fn commit(&mut self, sid: ServerId, write: u64) {
        let msg = {
            let Some(w) = self
                .servers
                .get_mut(&sid)
                .and_then(|s| s.writes.get_mut(&write))
            else {
                return;
            };
            w.committing = true;
            w.commits = w.commits.saturating_add(1);
            if w.commits > MAX_COMMITS {
                // no leader answered for minutes: the client hears a failure, nothing is acked
                self.abandon(sid, write);
                return;
            }
            Msg::Commit {
                write,
                obj: w.obj,
                chunks: w
                    .chunks
                    .iter()
                    .map(|c| CommittedChunk {
                        id: c.id,
                        len: c.len,
                        blake3: c.blake3,
                        receipts: c.receipts.values().copied().collect(),
                    })
                    .collect(),
            }
        };
        if let Some(leader) = self.leader() {
            self.send(Node::Server(sid), Node::Server(leader), msg);
        }
        self.at(10 * SEC, Event::CommitTimeout { server: sid, write });
    }

    /// The metadata group's commit: the receipt check, then the object, once: a repeat of the
    /// same commit answers the first result.
    fn on_commit(
        &mut self,
        leader: ServerId,
        from: ServerId,
        write: u64,
        obj: u64,
        chunks: Vec<CommittedChunk>,
    ) {
        if Some(leader) != self.leader() {
            return;
        }
        if self.meta.objects.contains_key(&obj) {
            self.send(
                Node::Server(leader),
                Node::Server(from),
                Msg::Committed {
                    write,
                    ok: true,
                    why: String::new(),
                },
            );
            return;
        }
        if self.in_dispute(leader) {
            self.send(
                Node::Server(leader),
                Node::Server(from),
                Msg::Committed {
                    write,
                    ok: false,
                    why: "two maps have one number".to_string(),
                },
            );
            return;
        }
        let (_, skip) = self.overlay_sets();
        let current = self.current().clone();
        // the metadata group's own check (STOREP3), judged with the writers' skip set, so a
        // datacenter that has been down long enough loosens the limit as it does for the writers
        let check = AckCheck::new(&current, &skip);
        for c in &chunks {
            let placed = ChunkRef::placed(c.id, c.len as u32, c.blake3, current.epoch);
            if let Err(why) = check.chunk(1, &placed, &c.receipts) {
                self.send(
                    Node::Server(leader),
                    Node::Server(from),
                    Msg::Committed {
                        write,
                        ok: false,
                        why: why.to_string(),
                    },
                );
                return;
            }
        }
        self.check_dc_rule(obj, &current, &chunks);
        self.meta.objects.insert(obj, chunks);
        self.trace("commit", obj, write);
        self.send(
            Node::Server(leader),
            Node::Server(from),
            Msg::Committed {
                write,
                ok: true,
                why: String::new(),
            },
        );
    }

    /// The datacenter rule of the design: more shards in one datacenter than the rule allows
    /// only once some datacenter has been down for 5 minutes (before that, writes wait and retry).
    /// At stage 1' a datacenter is one server, so a server's outage follows this rule too.
    fn check_dc_rule(&mut self, obj: u64, current: &ClusterMap, chunks: &[CommittedChunk]) {
        let lnow = self.leader().map(|l| self.clock(l)).unwrap_or(T0);
        // a datacenter's only server down is the datacenter down
        let dc_down = self.meta.overlay.iter().any(|(s, l)| {
            matches!(liveness::rules_of(current, *s), Subject::Dc(_))
                && matches!(l, Liveness::Down { since, .. } if lnow - since >= liveness::DC_SUBSTITUTE_SECS.to_i64())
        });
        if dc_down {
            return;
        }
        for c in chunks {
            let mut per_dc: BTreeMap<DcId, u8> = BTreeMap::new();
            for r in &c.receipts {
                let dc = current
                    .disk(r.disk)
                    .and_then(|d| current.server(d.server))
                    .map(|s| s.dc);
                if let Some(dc) = dc {
                    *per_dc.entry(dc).or_default() += 1;
                }
            }
            if per_dc.values().any(|n| *n > current.rule().max_per_dc)
                && self.report.problems.len() < 40
            {
                self.report.problems.push(format!(
                    "object {obj} was committed with {per_dc:?} shards per datacenter before any datacenter was down for 5 minutes"
                ));
                return;
            }
        }
    }

    fn on_committed(&mut self, sid: ServerId, write: u64, ok: bool, why: String) {
        let Some(obj) = self
            .servers
            .get_mut(&sid)
            .and_then(|s| s.writes.remove(&write))
            .map(|w| w.obj)
        else {
            return;
        };
        if !ok {
            // the writer's view of the overlay differed from the leader's: an availability cost,
            // shown in the report with the last reason
            self.report.refused_commits += 1;
            self.trace("refused", obj, why.len() as u64);
        }
        self.send(Node::Server(sid), Node::Client, Msg::Saved { obj, ok });
    }

    fn on_saved(&mut self, obj: u64, ok: bool) {
        if !ok {
            if self.refused.insert(obj) {
                if self.acked.contains_key(&obj) {
                    self.report.acked_and_refused += 1;
                } else {
                    self.report.failed += 1;
                }
            }
            return;
        }
        if self.acked.contains_key(&obj) {
            return;
        }
        let Some(data) = self.sent.get(&obj) else {
            return;
        };
        let hash = *blake3::hash(data).as_bytes();
        if let Err(e) = self.saved_check(obj, data) {
            self.report
                .problems
                .push(format!("object {obj} was acknowledged but {e}"));
        }
        self.acked.insert(obj, hash);
        self.report.acked += 1;
        if self.refused.contains(&obj) {
            self.report.failed -= 1;
            self.report.acked_and_refused += 1;
        }
    }

    /// "Saved" means: committed, every chunk with at least 5 receipts that passed the check
    /// (the metadata group commits nothing else), and the chunks are the object's bytes.
    fn saved_check(&self, obj: u64, data: &[u8]) -> Result<(), String> {
        let chunks = self.meta.objects.get(&obj).ok_or("it is not committed")?;
        let pieces: Vec<&[u8]> = data.chunks(CHUNK).collect();
        if pieces.len() != chunks.len() {
            return Err(format!(
                "it has {} chunks, the commit {}",
                pieces.len(),
                chunks.len()
            ));
        }
        for (piece, c) in pieces.iter().zip(chunks) {
            if c.len != piece.len() || blake3::hash(piece).as_bytes() != &c.blake3 {
                return Err(format!(
                    "chunk {} is not its bytes",
                    azlin_proto::hex(&c.id)
                ));
            }
            if c.receipts.len() < SHARDS - 1 {
                return Err(format!(
                    "chunk {} has {} receipts",
                    azlin_proto::hex(&c.id),
                    c.receipts.len()
                ));
            }
        }
        Ok(())
    }

    /// The chunk's bytes from any 4 of its shards on disks that exist, checked against its
    /// BLAKE3; none when fewer are left.
    fn read_chunk(&self, c: &CommittedChunk) -> Option<Vec<u8>> {
        let mut have: BTreeMap<u8, Vec<u8>> = BTreeMap::new();
        for d in self.disks.values().filter(|d| !d.dead) {
            for ((id, pos), bytes) in d.shards.range((c.id, 0)..=(c.id, u8::MAX)) {
                if *id == c.id && shard_ok(c, *pos, bytes) {
                    have.entry(*pos).or_insert_with(|| bytes.clone());
                }
            }
        }
        let pieces: Vec<(usize, Vec<u8>)> =
            have.into_iter().map(|(p, b)| (usize::from(p), b)).collect();
        let out = ec::decode(self.layout, c.len, &pieces).ok()?;
        (blake3::hash(&out).as_bytes() == &c.blake3).then_some(out)
    }

    fn on_timeout(&mut self, sid: ServerId, write: u64, ci: usize, pos: u8, attempt: u32) {
        let Some(c) = self
            .servers
            .get(&sid)
            .and_then(|s| s.writes.get(&write))
            .and_then(|w| w.chunks.get(ci))
        else {
            return;
        };
        let p = usize::from(pos);
        if c.receipts.contains_key(&pos) || c.attempt.get(p).copied() != Some(attempt) {
            return;
        }
        let tries = c.tries.get(p).copied().unwrap_or(0);
        let disk = c.target.get(p).copied().flatten();
        if tries >= TRIES_PER_DISK {
            self.fail_disk(sid, write, ci, pos, disk);
        } else {
            self.send_shard(sid, write, ci, pos);
        }
    }

    /// A position's disk failed twice or refused: the next candidate gets the shard. After too
    /// many disks the write fails.
    fn fail_disk(&mut self, sid: ServerId, write: u64, ci: usize, pos: u8, disk: Option<DiskId>) {
        let give_up = {
            let Some(c) = self
                .servers
                .get_mut(&sid)
                .and_then(|s| s.writes.get_mut(&write))
                .and_then(|w| w.chunks.get_mut(ci))
            else {
                return;
            };
            if let Some(d) = disk {
                c.failed.insert(d);
            }
            c.failed.len() > DISKS_PER_POSITION * 2 || disk.is_none()
        };
        if give_up {
            self.abandon(sid, write);
            return;
        }
        self.retarget(sid, write, ci);
        self.send_shard(sid, write, ci, pos);
    }

    fn abandon(&mut self, sid: ServerId, write: u64) {
        let obj = self
            .servers
            .get_mut(&sid)
            .and_then(|s| s.writes.remove(&write))
            .map(|w| w.obj);
        if let Some(obj) = obj {
            self.send(
                Node::Server(sid),
                Node::Client,
                Msg::Saved { obj, ok: false },
            );
        }
    }

    /// One server's repair: chunks whose effective placement puts a position on this server's
    /// disks that lack it are rebuilt from any 4 shards it can reach, the chunks with the least
    /// redundancy first, within a budget; strays are deleted once every position of their chunk
    /// has its holder, and not while two maps have one number.
    fn repair(&mut self, sid: ServerId) {
        if !self.server_up(sid) {
            return;
        }
        let Some(l) = self.leader() else { return };
        if !self.reach(sid, l) {
            return;
        }
        let Some(srv) = self.servers.get(&sid) else {
            return;
        };
        let placer = Placer::with_out(&srv.map, &srv.out_view);
        let skip = srv.skip_view.clone();
        // the disks this server can read now, and where each chunk's shards are on them
        let usable: BTreeSet<DiskId> = self
            .disks
            .iter()
            .filter(|(_, d)| {
                !d.dead
                    && d.away_until <= self.now
                    && self.server_up(d.server)
                    && self.reach(sid, d.server)
            })
            .map(|(id, _)| *id)
            .collect();
        let mut held: BTreeMap<ChunkId, BTreeMap<u8, DiskId>> = BTreeMap::new();
        for id in &usable {
            if let Some(d) = self.disks.get(id) {
                for (c, p) in d.shards.keys() {
                    held.entry(*c).or_default().entry(*p).or_insert(*id);
                }
            }
        }
        let mut todo: Vec<(usize, CommittedChunk, u8, DiskId)> = Vec::new();
        let mut keep: BTreeMap<ChunkId, Vec<(DiskId, u8)>> = BTreeMap::new();
        for c in self.meta.objects.values().flatten() {
            let pg = pg_of(&c.id);
            let Ok(pl) = placer.place(pg) else { continue };
            let subs = placer.substitutes(pg, &pl, &skip);
            let present = held.get(&c.id).map(|h| h.len()).unwrap_or(0);
            for (pos, home) in subs.iter().enumerate() {
                let Some(home) = *home else { continue };
                keep.entry(c.id).or_default().push((home, pos as u8));
                let mine = self.disks.get(&home).is_some_and(|d| d.server == sid);
                let has = self
                    .disks
                    .get(&home)
                    .is_some_and(|d| d.shards.contains_key(&(c.id, pos as u8)));
                if mine && usable.contains(&home) && !has {
                    todo.push((present, c.clone(), pos as u8, home));
                }
            }
        }
        todo.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.id.cmp(&b.1.id)).then(a.2.cmp(&b.2)));
        for (_, c, pos, home) in todo.into_iter().take(REPAIR_BUDGET) {
            let mut pieces: Vec<(usize, Vec<u8>)> = Vec::new();
            for (p, disk) in held.get(&c.id).into_iter().flatten() {
                let bytes = self.disks.get(disk).and_then(|d| d.shards.get(&(c.id, *p)));
                if let Some(bytes) = bytes.filter(|b| shard_ok(&c, *p, b)) {
                    pieces.push((usize::from(*p), bytes.clone()));
                }
            }
            if pieces.len() < DATA_SHARDS {
                continue;
            }
            let Ok(chunk) = ec::decode(self.layout, c.len, &pieces) else {
                continue;
            };
            // a rebuild is checked against the chunk's BLAKE3 before it is written
            if blake3::hash(&chunk).as_bytes() != &c.blake3 {
                self.report.problems.push(format!(
                    "a rebuild of {} did not match its BLAKE3",
                    azlin_proto::hex(&c.id)
                ));
                continue;
            }
            let Ok(all) = ec::encode(self.layout, &chunk) else {
                continue;
            };
            if let (Some(bytes), Some(d)) = (
                all.into_iter().nth(usize::from(pos)),
                self.disks.get_mut(&home),
            ) {
                d.shards.insert((c.id, pos), bytes);
                self.report.repaired += 1;
                self.trace("repair", u64::from(home), u64::from(pos));
            }
        }
        if self.in_dispute(sid) {
            return;
        }
        // strays on this server's disks: shards of committed chunks no position wants there,
        // deleted only once every position of the chunk has its holder
        let mine: Vec<DiskId> = usable
            .iter()
            .copied()
            .filter(|id| self.disks.get(id).is_some_and(|d| d.server == sid))
            .collect();
        let mut deleted = false;
        for id in mine {
            let strays: Vec<(ChunkId, u8)> = self
                .disks
                .get(&id)
                .map(|d| {
                    d.shards
                        .keys()
                        .filter(|(c, p)| keep.get(c).is_some_and(|k| !k.contains(&(id, *p))))
                        .copied()
                        .collect()
                })
                .unwrap_or_default();
            for (c, p) in strays {
                let settled = keep.get(&c).is_some_and(|k| {
                    k.len() == SHARDS
                        && k.iter().all(|(d, kp)| {
                            usable.contains(d)
                                && self
                                    .disks
                                    .get(d)
                                    .is_some_and(|disk| disk.shards.contains_key(&(c, *kp)))
                        })
                });
                if settled {
                    if let Some(d) = self.disks.get_mut(&id) {
                        d.shards.remove(&(c, p));
                        deleted = true;
                    }
                }
            }
        }
        if deleted {
            self.check_durable("deleting strays");
        }
    }

    /// Every piece on every disk.
    fn pieces(&self) -> BTreeSet<(DiskId, ChunkId, u8)> {
        let of = |(id, disk): (&DiskId, &SimDisk)| {
            let id = *id;
            let all: Vec<_> = disk.shards.keys().map(|(c, p)| (id, *c, *p)).collect();
            all
        };
        self.disks.iter().flat_map(of).collect()
    }

    /// One round of a server's repair, and the check that it takes no piece away while two maps have one number.
    fn repair_round(&mut self, sid: ServerId) {
        let before = self.in_dispute(sid).then(|| self.pieces());
        self.repair(sid);
        let Some(before) = before else { return };
        let gone = before.difference(&self.pieces()).count();
        if gone > 0 && self.report.problems.len() < 40 {
            self.report.problems.push(format!(
                "server {sid} deleted {gone} pieces while two maps had one number, at {} s",
                self.now / SEC
            ));
        }
    }

    /// The watcher: an alert for every PG the leader reported at 4 of 6 or below for an hour,
    /// and a blind alert while the leader's reports are stale. Then the check: every PG that
    /// truly sat at 4 of 6 or below for an hour (and a little: the reports' period) has one.
    fn watch(&mut self) {
        let fresh = self
            .meta
            .report_at
            .is_some_and(|t| self.now.saturating_sub(t) <= REPORT_STALE);
        if fresh {
            self.blind_since = None;
            self.blind_alert = false;
        } else {
            let since = *self.blind_since.get_or_insert(self.now);
            if self.now.saturating_sub(since) >= REPORT_STALE && !self.blind_alert {
                self.blind_alert = true;
                self.report.alerts += 1;
            }
        }
        let report = self.meta.report.clone();
        let low = |n: &u8| *n <= DATA_SHARDS as u8;
        for (pg, n) in &report {
            if low(n) {
                let now = self.now;
                let since = *self.reported_since.entry(*pg).or_insert(now);
                if now.saturating_sub(since) >= PAGE_AFTER && self.alerted.insert(*pg) {
                    self.report.alerts += 1;
                }
            }
        }
        self.reported_since
            .retain(|pg, _| report.get(pg).is_some_and(low));
        self.alerted.retain(|pg| report.get(pg).is_some_and(low));
        let late: Vec<u32> = self
            .degraded_since
            .iter()
            .filter(|(_, t)| self.now.saturating_sub(**t) >= PAGE_AFTER + 2 * REPORT_STALE)
            .map(|(pg, _)| *pg)
            .filter(|pg| !self.alerted.contains(pg) && !self.blind_alert)
            .collect();
        if let Some(pg) = late.first() {
            if self.report.problems.len() < 40 {
                self.report.problems.push(format!(
                    "PG {pg} sat at 4 of 6 or below for over an hour without an alert ({} s)",
                    self.now / SEC
                ));
            }
        }
    }

    fn fault(&mut self, f: Fault) -> Effect {
        let mut effect = Effect::Changed;
        match &f {
            Fault::DiskDies(d) => {
                if let Some(disk) = self.disks.get_mut(d) {
                    if disk.dead {
                        effect = Effect::Nothing;
                    }
                    disk.dead = true;
                    disk.shards.clear();
                }
                self.trace("dies", u64::from(*d), 0);
                self.check_durable("a disk died");
            }
            Fault::DiskSnapshot(d) => {
                if let Some(disk) = self.disks.get_mut(d) {
                    if disk.dead {
                        effect = Effect::Nothing;
                    } else {
                        disk.snapshot = Some(disk.shards.clone());
                    }
                }
            }
            Fault::DiskReturnsStale(d) => {
                effect = Effect::Nothing;
                if let Some(disk) = self.disks.get_mut(d) {
                    if disk.dead {
                        if let Some(old) = disk.snapshot.take() {
                            disk.dead = false;
                            disk.shards = old;
                            effect = Effect::Changed;
                        }
                    }
                }
                self.trace("returns", u64::from(*d), 0);
            }
            Fault::DiskAway(d, ms) => {
                let until = self.now + ms;
                if let Some(disk) = self.disks.get_mut(d) {
                    disk.away_until = disk.away_until.max(until);
                }
            }
            Fault::DiskFull(d, ms) => {
                let until = self.now + ms;
                if let Some(disk) = self.disks.get_mut(d) {
                    disk.full_until = disk.full_until.max(until);
                }
            }
            Fault::ServerDown(s, ms) => {
                let until = self.now + ms;
                if let Some(srv) = self.servers.get_mut(s) {
                    srv.down_until = srv.down_until.max(until);
                    // a crash loses what the process held in memory: its open writes
                    srv.writes.clear();
                }
            }
            Fault::Cut(a, b, ms) => {
                let until = self.now + ms;
                let e = self.cuts.entry((*a, *b)).or_insert(0);
                *e = (*e).max(until);
            }
            Fault::Jitter(ms) => self.jitter_until = self.jitter_until.max(self.now + ms),
            Fault::ClockJump(s, by) => {
                if let Some(srv) = self.servers.get_mut(s) {
                    srv.clock_offset = srv.clock_offset.saturating_add(*by);
                }
            }
            Fault::Reweight(d, milli) => {
                let (d, milli) = (*d, *milli);
                effect = Effect::Nothing;
                if let Some(next) = self.next_epoch(|m| {
                    if let Some(k) = m.disk_mut(d) {
                        if k.state == DiskState::In && k.weight_milli != milli {
                            k.weight_milli = milli;
                            effect = Effect::Changed;
                        }
                    }
                }) {
                    self.publish(next);
                }
            }
            Fault::AddDisk(s) => {
                let s = *s;
                let mut added = None;
                if let Some(next) = self.next_epoch(|m| {
                    let id = m.next_disk_id();
                    m.disks.push(Disk {
                        id,
                        server: s,
                        tag: format!("d{id}"),
                        capacity_gb: 16_000,
                        state: DiskState::In,
                        weight_milli: 1000,
                    });
                    added = Some(id);
                }) {
                    if let Some(id) = added {
                        self.disks.insert(
                            id,
                            SimDisk {
                                server: s,
                                ..Default::default()
                            },
                        );
                    }
                    self.publish(next);
                } else {
                    effect = Effect::Nothing;
                }
            }
            Fault::Drain(d) => {
                let d = *d;
                effect = Effect::Nothing;
                if let Some(next) = self.next_epoch(|m| {
                    if let Some(k) = m.disk_mut(d) {
                        if k.state == DiskState::In {
                            k.state = DiskState::Draining;
                            effect = Effect::Changed;
                        }
                    }
                }) {
                    self.publish(next);
                }
            }
            Fault::Fork => {
                // two operators sign the same next epoch differently; the chain goes on from
                // the first, the second only lands in Turso. Until the owner has settled it, no server takes a map of the chain any
                // more: also none that the operator signs meanwhile on top of the first
                let ids: Vec<DiskId> = self.current().disks.iter().map(|k| k.id).collect();
                let (a, b) = (
                    ids.first().copied().unwrap_or(1),
                    ids.get(1).copied().unwrap_or(2),
                );
                if let Some(first) = self.next_epoch(|m| {
                    if let Some(k) = m.disk_mut(a) {
                        k.weight_milli = 900;
                    }
                }) {
                    let mut second = first.clone();
                    if let Some(k) = second.disk_mut(a) {
                        k.weight_milli = 1000;
                    }
                    if let Some(k) = second.disk_mut(b) {
                        k.weight_milli = 900;
                    }
                    self.publish(first);
                    let signed = self.operator_key.sign(&second);
                    self.post_beside("the second map of a fork", signed);
                    if self.disputed.is_none() {
                        self.disputed = Some(second.epoch);
                        self.at(SETTLE_AFTER, Event::Settle);
                    }
                } else {
                    effect = Effect::Nothing;
                }
            }
            Fault::ReplayOld => {
                if let Some(old) = self.rows.first().cloned() {
                    self.rows.push(old);
                }
            }
            Fault::Forged => {
                let mut rogue_seed = [0u8; 32];
                for c in rogue_seed.chunks_mut(8) {
                    c.copy_from_slice(&self.rng.next().to_le_bytes());
                }
                // it says that it is of the cluster's root key, which never vouched for it
                let rogue = MapKey::from_seed(0, self.operator_key.issuer(), &rogue_seed)
                    .expect("a map key");
                let mut forged = self.current().successor(self.time());
                if let Some(k) = forged.disks.first_mut() {
                    k.state = DiskState::Out;
                }
                self.post_beside("a forged map", rogue.sign(&forged));
            }
            Fault::StaleRead => self.stale_read(),
        }
        self.schedule_heal(&f);
        effect
    }

    /// Timed faults end on their own; the end is an event too, so a heal and a new fault of the
    /// same kind order the same way on every run.
    fn schedule_heal(&mut self, f: &Fault) {
        let ms = match f {
            Fault::DiskAway(_, ms)
            | Fault::DiskFull(_, ms)
            | Fault::ServerDown(_, ms)
            | Fault::Cut(_, _, ms)
            | Fault::Jitter(ms) => *ms,
            _ => return,
        };
        self.at(ms, Event::Heal(f.clone()));
    }

    /// Every server that is up reads every acknowledged chunk of which it can reach four pieces, and it has to find them
    /// without waiting for a server that does not answer. It reads by the map and by the list of the disks and servers that
    /// are out as it holds them now: both can be old, for example when it is cut off from the leader. And it reads by the
    /// first map with an empty list, as a server that comes back after a long time.
    ///
    /// Whom it asks is not modelled here. It is the [`ReadPlan`] of the server's own read.
    fn stale_read(&mut self) {
        let mut beliefs = vec![Belief::new(
            &self.first_map,
            &OutSet::default(),
            &OutSet::default(),
        )];
        let mut readers: Vec<(ServerId, usize)> = Vec::new();
        for (sid, s) in &self.servers {
            if !self.server_up(*sid) {
                continue;
            }
            let same = |b: &Belief| b.map == s.map && b.out == s.out_view && b.skip == s.skip_view;
            let known = beliefs.iter().position(same);
            let own = match known {
                Some(at) => at,
                None => {
                    beliefs.push(Belief::new(&s.map, &s.out_view, &s.skip_view));
                    beliefs.len() - 1
                }
            };
            readers.push((*sid, own));
            if own != 0 {
                readers.push((*sid, 0));
            }
        }
        let mut failed = 0usize;
        let mut first = None;
        for obj in self.acked.keys() {
            for c in self.meta.objects.get(obj).into_iter().flatten() {
                let on = self.servers_with(c);
                for (sid, at) in &readers {
                    let reachable = |servers: &BTreeSet<ServerId>| {
                        servers.iter().any(|other| self.reach(*sid, *other))
                    };
                    if on.values().filter(|servers| reachable(servers)).count() < DATA_SHARDS {
                        // too few pieces for anybody here: the durability check covers that
                        continue;
                    }
                    let Some(belief) = beliefs.get_mut(*at) else {
                        continue;
                    };
                    let end = match belief.plan(pg_of(&c.id)) {
                        Some(plan) => self.read_by(plan, *sid, &on),
                        None => ReadEnd::NotFound,
                    };
                    if end == ReadEnd::Found {
                        continue;
                    }
                    failed += 1;
                    if first.is_none() {
                        first = Some(format!(
                            "object {obj}: {end:?}; {}",
                            self.describe_pieces(c, *sid, belief)
                        ));
                    }
                }
            }
        }
        if let Some(first) = first {
            self.report.problems.push(format!(
                "{failed} reads did not give a chunk of which four pieces could be reached, or not in time, first {first}"
            ));
        }
    }

    /// For each position of a chunk the servers that have its piece on a disk that answers.
    fn servers_with(&self, c: &CommittedChunk) -> BTreeMap<u8, BTreeSet<ServerId>> {
        let mut on: BTreeMap<u8, BTreeSet<ServerId>> = BTreeMap::new();
        for (id, d) in &self.disks {
            if !self.disk_answers(*id) {
                continue;
            }
            for (_, pos) in d
                .shards
                .range((c.id, 0)..=(c.id, u8::MAX))
                .map(|(key, _)| key)
            {
                on.entry(*pos).or_default().insert(d.server);
            }
        }
        on
    }

    /// Carries out the questions of a read of server `sid`. A server that it can reach answers at once for all its disks,
    /// and one that it cannot reach says nothing until the time of the question has run out.
    fn read_by(
        &self,
        mut plan: ReadPlan,
        sid: ServerId,
        on: &BTreeMap<u8, BTreeSet<ServerId>>,
    ) -> ReadEnd {
        let mut answers: VecDeque<(Question, Heard)> = VecDeque::new();
        let mut hang: VecDeque<Question> = VecDeque::new();
        let mut in_time = ReadEnd::Found;
        loop {
            match plan.step() {
                Step::Ask(questions) => {
                    for q in questions {
                        if !self.reach(sid, q.server) {
                            hang.push_back(q);
                        } else if on.get(&q.pos).is_some_and(|has| has.contains(&q.server)) {
                            answers.push_back((q, Heard::Found));
                        } else {
                            answers.push_back((q, Heard::NotThere));
                        }
                    }
                }
                Step::Wait(patience) => match (answers.pop_front(), patience) {
                    (Some((q, heard)), _) => plan.answered(q, heard),
                    (None, Patience::Silence) => plan.silent(),
                    (None, Patience::Answer) => match hang.pop_front() {
                        Some(q) => {
                            in_time = ReadEnd::Late;
                            plan.answered(q, Heard::NotThere);
                        }
                        // it waits, and everybody has answered
                        None => return ReadEnd::NotFound,
                    },
                },
                Step::Enough => return in_time,
                Step::GivenUp => return ReadEnd::NotFound,
            }
        }
    }

    /// Where the pieces of a chunk lie at this moment, and where server `sid` believes that they are, for the text of a
    /// failed check. An example of one position: `position 2: home disk 14 (server 2), lies on disk 31 (server 3, in)`.
    fn describe_pieces(&self, c: &CommittedChunk, sid: ServerId, belief: &Belief) -> String {
        let newest = self.current();
        let mut servers = Vec::new();
        for (other, s) in &self.servers {
            let up = if self.server_up(*other) { "up" } else { "down" };
            let cut = if self.server_up(*other) && !self.reach(sid, *other) {
                " but cut off"
            } else {
                ""
            };
            servers.push(format!("{other} {up}{cut} with map {}", s.map.epoch));
        }
        let mut text = format!(
            "read by server {sid} with map {}, out: {:?}, at minute {} (faults end at minute {}), newest map {}, open dispute: {:?}, servers: {}",
            belief.map.epoch,
            belief.out,
            self.now / MIN,
            self.faults_end / MIN,
            newest.epoch,
            self.disputed,
            servers.join(", ")
        );
        let placement = belief.placed.check.placer().place(pg_of(&c.id));
        for pos in 0..SHARDS as u8 {
            let home = match &placement {
                Ok(pl) => {
                    let home = pl.disks.get(usize::from(pos)).copied().unwrap_or(0);
                    let on = self.disks.get(&home).map(|d| d.server).unwrap_or(0);
                    format!("home disk {home} (server {on})")
                }
                Err(e) => format!("no placement ({e})"),
            };
            let mut lies = Vec::new();
            for (id, d) in &self.disks {
                if !d.shards.contains_key(&(c.id, pos)) {
                    continue;
                }
                let state = match newest.disk(*id) {
                    Some(k) => k.state.as_str(),
                    None => "not in the map",
                };
                let answers = if self.disk_answers(*id) {
                    ""
                } else {
                    ", does not answer"
                };
                lies.push(format!("disk {id} (server {}, {state}{answers})", d.server));
            }
            let lies = if lies.is_empty() {
                "nowhere".to_string()
            } else {
                lies.join(" and ")
            };
            text.push_str(&format!("; position {pos}: {home}, lies on {lies}"));
        }
        text
    }

    fn heal(&mut self, f: Fault) {
        if let Fault::Cut(a, b, _) = f {
            if self.cuts.get(&(a, b)).is_some_and(|t| *t <= self.now) {
                self.cuts.remove(&(a, b));
            }
        }
    }

    fn step(&mut self, ev: Event) {
        match ev {
            Event::Deliver { from, to, msg } => {
                let Node::Server(sid) = to else {
                    if let Msg::Saved { obj, ok } = msg {
                        self.on_saved(obj, ok);
                    }
                    return;
                };
                if !self.server_up(sid) {
                    return;
                }
                let from_sid = match from {
                    Node::Server(s) => s,
                    Node::Client => 0,
                };
                match msg {
                    Msg::Put { obj, data } => self.ingest(sid, obj, data),
                    Msg::Shard {
                        write,
                        ci,
                        pos,
                        disk,
                        epoch,
                        chunk,
                        bytes,
                    } => self.on_shard(sid, from_sid, write, ci, pos, disk, epoch, chunk, bytes),
                    Msg::Receipt { write, ci, receipt } => self.on_receipt(sid, write, ci, receipt),
                    Msg::Refused {
                        write,
                        ci,
                        pos,
                        disk,
                    } => self.fail_disk(sid, write, ci, pos, Some(disk)),
                    Msg::StaleMap {
                        write,
                        ci,
                        pos,
                        epoch,
                    } => {
                        // the newer map, then the positions whose disk changed get their shard
                        self.trace("stale", write, epoch);
                        self.poll(sid);
                        self.retarget(sid, write, ci);
                        self.send_shard(sid, write, ci, pos);
                    }
                    Msg::Commit { write, obj, chunks } => {
                        self.on_commit(sid, from_sid, write, obj, chunks)
                    }
                    Msg::Committed { write, ok, why } => self.on_committed(sid, write, ok, why),
                    Msg::Saved { .. } => {}
                }
            }
            Event::ShardTimeout {
                server,
                write,
                ci,
                pos,
                attempt,
            } => self.on_timeout(server, write, ci, pos, attempt),
            Event::CommitTimeout { server, write } => {
                let pending = self
                    .servers
                    .get(&server)
                    .and_then(|s| s.writes.get(&write))
                    .is_some_and(|w| w.committing && !w.done);
                if pending && self.server_up(server) {
                    // a commit without an answer is sent again: the metadata group answers a
                    // repeat with the first result
                    self.commit(server, write);
                }
            }
            Event::Fault(f) => {
                if self.now < self.faults_end {
                    match self.fault(f) {
                        Effect::Changed => self.report.faults_fired += 1,
                        Effect::Nothing => self.report.faults_idle += 1,
                    }
                }
            }
            Event::Heal(f) => self.heal(f),
            Event::Settle => self.settle(),
            Event::ClientWrite => self.client_write(),
            Event::RepairTick(sid) => {
                self.repair_round(sid);
                self.at(60 * SEC, Event::RepairTick(sid));
            }
            Event::MonitorTick => {
                self.monitor();
                self.check_durable("a monitor round");
                self.at(30 * SEC, Event::MonitorTick);
            }
            Event::PollTick(sid) => {
                self.poll(sid);
                self.at(30 * SEC, Event::PollTick(sid));
            }
            Event::WatchTick => {
                self.watch();
                self.at(60 * SEC, Event::WatchTick);
            }
        }
    }

    /// After the faults: everything that can come back does (dead disks stay dead), and repair
    /// must bring every chunk to 6 of 6 on its placement with no strays left. The rows of the maps stay as they are: a dispute that is
    /// still open ends with the owner's word, which comes [`SETTLE_AFTER`] it began.
    fn heal_all(&mut self) {
        self.cuts.clear();
        self.jitter_until = 0;
        for d in self.disks.values_mut() {
            d.away_until = 0;
            d.full_until = 0;
        }
        for s in self.servers.values_mut() {
            s.down_until = 0;
            s.clock_offset = 0;
        }
    }

    /// The servers that do not hold the operator's newest map. A server that stopped taking maps would pass every other
    /// check at the end: its pieces lie well, by a map that is not the cluster's any more.
    fn behind(&self) -> Vec<String> {
        let newest = self.current().epoch;
        let hash = self.chain.get(&newest).map(|(hash, _)| *hash);
        let mut behind = Vec::new();
        for (sid, server) in &self.servers {
            let holds = match &server.held {
                Some(held) if Some(held.hash) == hash => continue,
                Some(held) => format!("holds map epoch {}", held.epoch),
                None => "holds no map".to_string(),
            };
            behind.push(format!(
                "server {sid} {holds} at the end, and the newest is {newest}"
            ));
        }
        behind
    }

    fn final_checks(&mut self) {
        let mut problems = self.behind();
        let placer = Placer::with_out(self.current(), &self.overlay_sets().0);
        let mut short = 0usize;
        let mut strays = 0usize;
        let mut wanted: BTreeSet<(DiskId, ChunkId, u8)> = BTreeSet::new();
        // a group the placer cannot place that holds committed chunks is no group to skip: its
        // chunks go unchecked (TESTREVIEW27 store_sim_seed_needs_acks_and_placement)
        let mut unplaced: BTreeSet<u32> = BTreeSet::new();
        for c in self.meta.objects.values().flatten() {
            let pg = pg_of(&c.id);
            let Ok(pl) = placer.place(pg) else {
                unplaced.insert(pg);
                continue;
            };
            for (pos, d) in pl.disks.iter().enumerate() {
                wanted.insert((*d, c.id, pos as u8));
                if !self
                    .disks
                    .get(d)
                    .is_some_and(|k| !k.dead && k.shards.contains_key(&(c.id, pos as u8)))
                {
                    short += 1;
                }
            }
        }
        if !unplaced.is_empty() {
            problems.push(format!(
                "{} groups that hold committed chunks have no placement: {:?}",
                unplaced.len(),
                unplaced.iter().take(5).collect::<Vec<_>>()
            ));
        }
        let committed: BTreeSet<ChunkId> =
            self.meta.objects.values().flatten().map(|c| c.id).collect();
        for (id, d) in self.disks.iter().filter(|(_, d)| !d.dead) {
            strays += d
                .shards
                .keys()
                .filter(|(c, p)| committed.contains(c) && !wanted.contains(&(*id, *c, *p)))
                .count();
        }
        if short > 0 {
            problems.push(format!(
                "repair did not converge: {short} shard positions missing after the heal"
            ));
        }
        if strays > 0 {
            problems.push(format!("{strays} stray shards left after the heal"));
        }
        let mut unread = 0usize;
        for (obj, hash) in &self.acked {
            let mut joined = Vec::new();
            for c in self.meta.objects.get(obj).into_iter().flatten() {
                match self.read_chunk(c) {
                    Some(b) => joined.extend(b),
                    None => break,
                }
            }
            if blake3::hash(&joined).as_bytes() != hash {
                unread += 1;
            }
        }
        if unread > 0 {
            problems.push(format!("{unread} acknowledged objects do not read back"));
        }
        self.stale_read();
        self.report.problems.extend(problems);
    }
}

/// The BLAKE3 of shard `pos` of a committed chunk, from its receipts; none for a position no
/// receipt names (the sixth shard of a chunk acked at 5).
fn shard_hash(c: &CommittedChunk, pos: u8) -> Option<[u8; 32]> {
    c.receipts.iter().find(|r| r.pos == pos).map(|r| r.blake3)
}

/// Whether shard bytes may feed a decode: they match their receipt's BLAKE3, or no receipt names
/// the position (the sixth shard of a chunk acked at 5). The chunk's BLAKE3 after the decode
/// catches a wrong one either way.
fn shard_ok(c: &CommittedChunk, pos: u8, bytes: &[u8]) -> bool {
    match shard_hash(c, pos) {
        Some(h) => &h == blake3::hash(bytes).as_bytes(),
        None => true,
    }
}

/// Runs one seed to the end and checks the invariants.
pub fn run_seed(seed: u64, o: &StoreSimOpts) -> StoreSeedReport {
    run_sim(Sim::new(seed, o))
}

/// Runs `sim` to the end and checks the invariants.
fn run_sim(mut sim: Sim) -> StoreSeedReport {
    let mut healed = false;
    while let Some(((t, _), ev)) = sim.queue.pop_first() {
        if t > sim.end {
            break;
        }
        sim.now = t;
        if !healed && t >= sim.faults_end {
            sim.heal_all();
            healed = true;
        }
        sim.step(ev);
        sim.check_bounded();
    }
    sim.final_checks();
    let mut r = std::mem::take(&mut sim.report);
    r.trace = sim.trace.finalize().to_hex().to_string();
    // a seed that acknowledged nothing judged nothing (the CLI run had no such check)
    if r.acked == 0 {
        r.problems
            .push("nothing was acknowledged: the checks judged nothing".into());
    }
    // every fault of the schedule came: one that did not judged a store it never touched
    let came = r.faults_fired + r.faults_idle;
    if came != r.faults {
        r.problems.push(format!(
            "{came} of {} scheduled faults came: the rest judged a store they never touched",
            r.faults
        ));
    }
    r.ok = r.problems.is_empty();
    r
}

/// `azctl test sim --store`: one check per seed, and one that the first seed replays to the
/// same trace.
pub fn run(o: &StoreSimOpts) -> Suite {
    let mut suite = Suite::new(&format!("sim-store/stage-{}", o.stage));
    let mut first_trace = None;
    for seed in o.start_seed..o.start_seed.saturating_add(o.seeds) {
        let started = std::time::Instant::now();
        let r = run_seed(seed, o);
        if first_trace.is_none() {
            first_trace = Some((seed, r.trace.clone()));
        }
        let detail = format!(
            "{} of {} writes confirmed ({} of them also refused, as a request that came twice), {} failed, {} without an answer, {} of {} faults had an effect ({} changed nothing, {} drawn past the fault period), {} repaired, {} maps refused, {} disputes settled, {} commits refused, {} alerts, {} events at most{}",
            r.acked,
            r.writes,
            r.acked_and_refused,
            r.failed,
            r.writes.saturating_sub(r.acked).saturating_sub(r.failed),
            r.faults_fired,
            r.faults,
            r.faults_idle,
            r.faults_late,
            r.repaired,
            r.refused_maps,
            r.settled,
            r.refused_commits,
            r.alerts,
            r.max_events,
            if r.problems.is_empty() {
                String::new()
            } else {
                format!(": {}", r.problems.join("; "))
            }
        );
        if o.verbose {
            say!("seed {seed}: {detail}");
        }
        suite.add(
            &format!("seed {seed}"),
            started,
            if r.ok { Ok(detail) } else { Err(detail) },
        );
    }
    if let Some((seed, trace)) = first_trace {
        let started = std::time::Instant::now();
        let again = run_seed(seed, o).trace;
        suite.add(
            &format!("seed {seed} replays exactly"),
            started,
            if again == trace {
                Ok(format!("trace {}", trace.get(..16).unwrap_or("")))
            } else {
                Err(format!(
                    "trace {} then {}",
                    trace.get(..16).unwrap_or(""),
                    again.get(..16).unwrap_or("")
                ))
            },
        );
    }
    suite
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quick(stage: u8) -> StoreSimOpts {
        StoreSimOpts {
            seeds: 1,
            start_seed: 1,
            hours: 2,
            writes: 60,
            stage,
            faults_per_hour: 6,
            verbose: false,
        }
    }

    #[test]
    fn a_seed_replays_to_the_same_trace() {
        let o = quick(0);
        let a = run_seed(3, &o);
        let b = run_seed(3, &o);
        assert_eq!(a.trace, b.trace);
        assert_eq!(a.acked, b.acked);
        let c = run_seed(4, &o);
        assert_ne!(a.trace, c.trace, "another seed, another run");
    }

    /// REVIEW28 C4-TS4: the report says how many faults FIRED, not how many were scheduled. The
    /// schedule drew faults past the end of the fault period and the run dropped them without a
    /// word (the stale disk's return, scheduled up to three and a half hours after the death it
    /// followed, mostly): a seed "survived" faults that never happened. Now only faults that can
    /// fire are scheduled, the late ones are counted apart, and a seed whose fired count differs
    /// from its scheduled count fails.
    #[test]
    fn c4_ts4_every_scheduled_fault_fires_and_the_late_ones_are_counted_not_hidden() {
        let o = quick(0);
        let mut late = 0;
        for seed in 1..=12 {
            let r = run_seed(seed, &o);
            assert!(r.faults > 0, "seed {seed}: no fault was scheduled: {r:?}");
            assert_eq!(
                r.faults_fired + r.faults_idle,
                r.faults,
                "seed {seed}: a scheduled fault never came: {r:?}"
            );
            late += r.faults_late;
        }
        assert!(
            late > 0,
            "no seed of 12 drew a fault past the fault period: the late ones are not exercised"
        );
    }

    /// The split keeps what fires and counts what cannot; a fault at the very end of the period
    /// (the run heals everything there) cannot fire.
    #[test]
    fn c4_ts4_a_fault_past_the_fault_period_is_late_and_not_scheduled() {
        let drawn = vec![
            (10, Fault::Jitter(5)),
            (99, Fault::Jitter(5)),
            (100, Fault::Jitter(5)),
            (500, Fault::DiskReturnsStale(1)),
        ];
        let (inside, late) = split_late(drawn, 100);
        assert_eq!(inside.len(), 2);
        assert_eq!(late, 2);
        assert_eq!(inside.iter().map(|(t, _)| *t).max(), Some(99));
    }

    /// A seed whose run dropped a scheduled fault fails: the planted fault is a late fault put
    /// into the queue the way the old schedule did.
    #[test]
    fn c4_ts4_a_seed_that_dropped_a_scheduled_fault_fails() {
        let o = quick(0);
        let clean = run_seed(5, &o);
        assert!(clean.ok, "{:?}", clean.problems);
        let mut sim = Sim::new(5, &o);
        let end = sim.faults_end;
        sim.report.faults += 1;
        sim.at(end + MIN, Event::Fault(Fault::Jitter(MIN)));
        let r = run_sim(sim);
        assert!(!r.ok, "a scheduled fault that never fired passed: {r:?}");
        assert!(
            r.problems
                .iter()
                .any(|p| p.contains("scheduled faults came")),
            "{:?}",
            r.problems
        );
        assert_eq!(r.faults_fired + r.faults_idle + 1, r.faults);
    }

    /// A map must be one that a server would take but for its signature or its epoch, else the servers never have to
    /// refuse it. RED when a stage has a map that nobody can sign, or when a server takes one of the three.
    #[test]
    fn a_fork_and_a_forged_map_reach_the_servers_in_every_stage() {
        for stage in 0..=3 {
            let mut sim = Sim::new(1, &quick(stage));
            assert_eq!(sim.fault(Fault::Fork), Effect::Changed);
            assert_eq!(sim.fault(Fault::Forged), Effect::Changed);
            let servers: Vec<ServerId> = sim.servers.keys().copied().collect();
            for sid in servers {
                let held = sim.servers[&sid].held.clone();
                let now = sim.clock(sid);
                let out = sign::accept(&sim.trust, held.as_ref(), CLUSTER, &sim.rows, now);
                let refused: Vec<(u64, sign::Refusal)> = out
                    .refused
                    .into_iter()
                    .map(|r| (r.epoch, r.refusal))
                    .collect();
                assert!(
                    matches!(
                        refused.as_slice(),
                        [
                            (3, sign::Refusal::BadSignature { .. }),
                            (2, sign::Refusal::Fork { .. }),
                            (2, sign::Refusal::Disputed { .. })
                        ]
                    ),
                    "stage {stage}, server {sid}: {refused:?}"
                );
                sim.poll(sid);
                let after = &sim.servers[&sid];
                assert_eq!(after.held.as_ref().map(|h| h.epoch), Some(1));
                assert_eq!(after.map.epoch, 1, "stage {stage}, server {sid}");
            }
            assert!(
                sim.report.problems.is_empty(),
                "stage {stage}: {:?}",
                sim.report.problems
            );
        }
    }

    fn poll_all(sim: &mut Sim) {
        let servers: Vec<ServerId> = sim.servers.keys().copied().collect();
        for sid in servers {
            sim.poll(sid);
        }
    }

    fn epochs(sim: &Sim) -> BTreeSet<u64> {
        sim.servers.values().map(|s| s.map.epoch).collect()
    }

    /// RED when a server takes a map on top of a disputed one, or when it does not take the one with the owner's word.
    #[test]
    fn the_map_after_a_disputed_one_waits_for_the_owner() {
        for stage in 0..=3 {
            let mut sim = Sim::new(1, &quick(stage));
            assert_eq!(sim.fault(Fault::Fork), Effect::Changed);
            poll_all(&mut sim);
            sim.now = 31 * MIN;
            assert_eq!(sim.fault(Fault::Reweight(1, 700)), Effect::Changed);
            poll_all(&mut sim);
            assert_eq!(epochs(&sim), BTreeSet::from([1]), "stage {stage}");
            assert_eq!(sim.current().epoch, 3);
            sim.now = SETTLE_AFTER;
            sim.settle();
            poll_all(&mut sim);
            assert_eq!(epochs(&sim), BTreeSet::from([4]), "stage {stage}");
            assert_eq!(sim.behind(), Vec::<String>::new());
            assert!(!sim.in_dispute(1), "stage {stage}");
            assert!(sim.report.problems.is_empty(), "{:?}", sim.report.problems);
        }
    }

    fn run_to(sim: &mut Sim, until: Ms) {
        while sim.queue.keys().next().is_some_and(|(t, _)| *t <= until) {
            let ((t, _), event) = sim.queue.pop_first().expect("an event");
            sim.now = t;
            sim.step(event);
        }
        sim.now = until;
    }

    /// RED when a write is confirmed that began before two maps got one number and was committed after that, when one is confirmed that
    /// began later, or when the servers still refuse writes after the owner's word.
    #[test]
    fn a_write_waits_while_a_dispute_is_open() {
        let mut sim = Sim::new(1, &quick(1));
        sim.queue.retain(|_, e| !matches!(e, Event::Fault(_)));
        sim.writes_left = 0;
        run_to(&mut sim, 40 * MIN);
        let mut write = |sim: &mut Sim| {
            sim.writes_left = 1;
            sim.client_write();
        };

        write(&mut sim);
        let commits = |sim: &Sim| {
            let mut writes = sim.servers.values().flat_map(|s| s.writes.values());
            writes.any(|w| w.committing)
        };
        while !commits(&sim) {
            let ((t, _), event) = sim.queue.pop_first().expect("an event");
            sim.now = t;
            sim.step(event);
        }
        assert_eq!(sim.fault(Fault::Fork), Effect::Changed);
        poll_all(&mut sim);
        let settled = sim.now + SETTLE_AFTER;
        run_to(&mut sim, settled - 20 * MIN);
        assert_eq!((sim.report.acked, sim.report.failed), (0, 1));
        write(&mut sim);
        run_to(&mut sim, settled - SEC);
        assert_eq!((sim.report.acked, sim.report.failed), (0, 2));

        run_to(&mut sim, settled + 10 * MIN);
        write(&mut sim);
        run_to(&mut sim, settled + 20 * MIN);
        assert_eq!((sim.report.acked, sim.report.failed), (1, 2));
        assert!(sim.report.problems.is_empty(), "{:?}", sim.report.problems);
    }

    /// RED when a write that was answered twice is counted twice: once saved and once refused, or refused both times.
    #[test]
    fn a_write_that_is_answered_twice_is_counted_once() {
        let mut sim = Sim::new(1, &quick(1));
        sim.queue.retain(|_, e| !matches!(e, Event::Fault(_)));
        sim.writes_left = 0;
        run_to(&mut sim, 40 * MIN);
        let write = |sim: &mut Sim| {
            sim.writes_left = 1;
            sim.client_write();
            sim.next_obj - 1
        };
        // the second copy of the request, as a slow network delivers it
        let again = |sim: &mut Sim, obj: u64| {
            let data = sim.sent[&obj].clone();
            sim.ingest(1, obj, data);
        };
        let counts = |sim: &Sim| {
            let r = &sim.report;
            (r.writes, r.acked, r.failed, r.acked_and_refused)
        };

        let saved = write(&mut sim);
        run_to(&mut sim, 50 * MIN);
        assert_eq!(counts(&sim), (1, 1, 0, 0));
        // two maps have one number, so every server refuses
        assert_eq!(sim.fault(Fault::Fork), Effect::Changed);
        poll_all(&mut sim);
        again(&mut sim, saved);
        run_to(&mut sim, 51 * MIN);
        assert_eq!(counts(&sim), (1, 1, 0, 1));

        let refused = write(&mut sim);
        again(&mut sim, refused);
        run_to(&mut sim, 52 * MIN);
        assert_eq!(counts(&sim), (2, 1, 1, 1));
        assert!(sim.report.problems.is_empty(), "{:?}", sim.report.problems);
    }

    /// Three pieces lie on each other's servers, and a fourth server is down: two pieces are at home, and five can be
    /// reached. RED when a read that finds too little at the first servers of each position does not ask the others
    /// (iso/mutants/READ-ELSEWHERE.patch), and when the check here does not see that.
    #[test]
    fn every_server_finds_pieces_that_lie_on_other_servers_than_the_map_says() {
        let mut sim = Sim::new(1, &quick(2));
        sim.queue.retain(|_, e| !matches!(e, Event::Fault(_)));
        run_to(&mut sim, 40 * MIN);
        let obj = *sim.acked.keys().next().expect("a saved object");
        let c = sim.meta.objects[&obj][0].clone();
        let homes = Placer::new(sim.current()).place(pg_of(&c.id)).unwrap();
        let homes = homes.disks;
        let mut pieces = Vec::new();
        for pos in 0..3u8 {
            let home = sim.disks.get_mut(&homes[usize::from(pos)]).unwrap();
            let piece = home.shards.remove(&(c.id, pos));
            pieces.push(piece.expect("setup: every piece is at home"));
        }
        for (pos, piece) in (0..3u8).zip(pieces) {
            let other = homes[(usize::from(pos) + 1) % 3];
            let other = sim.disks.get_mut(&other).unwrap();
            other.shards.insert((c.id, pos), piece);
        }
        let down = sim.disks[&homes[5]].server;
        sim.servers.get_mut(&down).unwrap().down_until = sim.now + HOUR;
        assert_eq!(sim.servers_with(&c).len(), 5, "setup: five can be reached");

        sim.stale_read();
        assert!(sim.report.problems.is_empty(), "{:?}", sim.report.problems);
    }

    /// RED when a read that found nothing, or found it too late, passes for a good one.
    #[test]
    fn a_read_that_finds_too_little_is_seen() {
        let mut sim = Sim::new(1, &quick(2));
        sim.queue.retain(|_, e| !matches!(e, Event::Fault(_)));
        let belief = |sim: &Sim| {
            let s = &sim.servers[&1];
            Belief::new(&s.map, &s.out_view, &s.skip_view)
        };
        let plan = belief(&sim).plan(0).expect("a plan");
        let all: BTreeSet<ServerId> = (1..=6).collect();
        let on = |n: u8| -> BTreeMap<u8, BTreeSet<ServerId>> {
            (0..n).map(|pos| (pos, all.clone())).collect()
        };
        assert_eq!(sim.read_by(plan.clone(), 1, &on(4)), ReadEnd::Found);
        assert_eq!(sim.read_by(plan.clone(), 1, &on(3)), ReadEnd::NotFound);
        // with four servers down, only what the other two have can be read
        for sid in 3..=6 {
            sim.servers.get_mut(&sid).unwrap().down_until = HOUR;
        }
        assert_eq!(sim.read_by(plan.clone(), 1, &on(4)), ReadEnd::Found);
        assert_eq!(sim.read_by(plan, 1, &on(3)), ReadEnd::NotFound);
    }

    /// Disk 1 is being emptied when two maps get one number. RED when repair then no longer copies its pieces to the other disks, when
    /// it deletes them on disk 1 before the owner has settled it, or when it leaves them there afterwards.
    #[test]
    fn while_a_dispute_is_open_nothing_is_deleted_and_repair_copies() {
        let mut sim = Sim::new(1, &quick(1));
        sim.queue.retain(|_, e| !matches!(e, Event::Fault(_)));
        let on_disk_1 = |sim: &Sim| sim.disks[&1].shards.clone();
        run_to(&mut sim, 40 * MIN);
        sim.writes_left = 0;
        run_to(&mut sim, 41 * MIN);
        let pieces = on_disk_1(&sim);
        assert!(!pieces.is_empty(), "no write came to disk 1");
        assert_eq!(sim.fault(Fault::Drain(1)), Effect::Changed);
        poll_all(&mut sim);
        sim.last_change = None;
        assert_eq!(sim.fault(Fault::Fork), Effect::Changed);
        poll_all(&mut sim);
        assert_eq!(epochs(&sim), BTreeSet::from([2]));

        let repaired = sim.report.repaired;
        run_to(&mut sim, 41 * MIN + SETTLE_AFTER - SEC);
        assert!(sim.report.repaired > repaired, "repair copied nothing");
        assert_eq!(on_disk_1(&sim), pieces);
        assert_eq!(epochs(&sim), BTreeSet::from([2]));

        run_to(&mut sim, 41 * MIN + SETTLE_AFTER + 30 * MIN);
        assert_eq!(epochs(&sim), BTreeSet::from([4]));
        assert_eq!(on_disk_1(&sim), BTreeMap::new());
        assert_eq!(sim.report.settled, 1);
        assert!(sim.report.problems.is_empty(), "{:?}", sim.report.problems);
    }

    /// RED when a run ends well although a server never took the newest map.
    #[test]
    fn a_server_without_the_newest_map_at_the_end_is_a_problem_of_the_run() {
        let mut sim = Sim::new(1, &quick(1));
        assert_eq!(sim.behind(), Vec::<String>::new());
        assert_eq!(sim.fault(Fault::Reweight(1, 900)), Effect::Changed);
        let servers: Vec<ServerId> = sim.servers.keys().copied().collect();
        for sid in &servers[1..] {
            sim.poll(*sid);
        }
        let late = format!(
            "server {} holds map epoch 1 at the end, and the newest is 2",
            servers[0]
        );
        assert_eq!(sim.behind(), [late.clone()]);
        sim.final_checks();
        assert!(
            sim.report.problems.contains(&late),
            "{:?}",
            sim.report.problems
        );
        sim.poll(servers[0]);
        assert_eq!(sim.behind(), Vec::<String>::new());
    }

    /// The operator signs one change of the map in half an hour. RED when a change that he does not sign, or a map that he
    /// signs without a change, counts as one that the store withstood, or when a real change does not count.
    #[test]
    fn a_fault_that_changed_nothing_is_counted_apart() {
        // the last fault here comes after two hours, and none fires once the time for faults is over
        let three_hours = StoreSimOpts {
            hours: 3,
            ..quick(0)
        };
        let mut sim = Sim::new(1, &three_hours);
        let mut fire = |now: Ms, fault: Fault| {
            sim.now = now;
            sim.step(Event::Fault(fault));
            let r = &sim.report;
            (r.faults_fired, r.faults_idle, sim.rows.len())
        };
        assert_eq!(fire(0, Fault::Reweight(1, 900)), (1, 0, 2));
        assert_eq!(fire(MIN, Fault::Reweight(1, 800)), (1, 1, 2));
        assert_eq!(fire(29 * MIN, Fault::AddDisk(1)), (1, 2, 2));
        assert_eq!(fire(29 * MIN, Fault::Drain(2)), (1, 3, 2));
        assert_eq!(fire(29 * MIN, Fault::Fork), (1, 4, 2));
        assert_eq!(fire(30 * MIN, Fault::Fork), (2, 4, 4));
        // a disk that did not die, and one of which no copy was made
        assert_eq!(fire(30 * MIN, Fault::DiskReturnsStale(3)), (2, 5, 4));
        assert_eq!(fire(30 * MIN, Fault::DiskDies(3)), (3, 5, 4));
        assert_eq!(fire(30 * MIN, Fault::DiskReturnsStale(3)), (3, 6, 4));
        // the operator signs a map each time, and only the first one says something new about disk 2
        assert_eq!(fire(60 * MIN, Fault::Drain(2)), (4, 6, 5));
        assert_eq!(fire(90 * MIN, Fault::Drain(2)), (4, 7, 6));
        assert_eq!(fire(120 * MIN, Fault::Reweight(2, 500)), (4, 8, 7));
        assert!(sim.report.problems.is_empty(), "{:?}", sim.report.problems);
    }

    /// RED when a fault whose map cannot be signed counts as fired and nobody hears that nothing happened.
    #[test]
    fn a_fault_whose_map_cannot_be_signed_is_a_problem_of_the_run() {
        let mut sim = Sim::new(1, &quick(0));
        for (_, map) in sim.chain.values_mut() {
            map.servers.iter_mut().for_each(|s| s.udp.clear());
        }
        let _effects = [sim.fault(Fault::Fork), sim.fault(Fault::Forged)];
        for what in ["the second map of a fork", "a forged map"] {
            let said = format!("{what} could not be signed");
            assert!(
                sim.report.problems.iter().any(|p| p.starts_with(&said)),
                "{what}: {:?}",
                sim.report.problems
            );
        }
    }

    #[test]
    fn stage_0_keeps_every_acknowledged_object_through_its_faults() {
        let o = quick(0);
        for seed in 1..=3 {
            let r = run_seed(seed, &o);
            assert!(r.acked > 0, "seed {seed}: nothing was acknowledged: {r:?}");
            assert!(r.ok, "seed {seed}: {:?}", r.problems);
        }
    }

    #[test]
    fn three_datacenters_keep_every_acknowledged_object_through_their_faults() {
        let o = quick(1);
        let r = run_seed(1, &o);
        assert!(r.acked > 0, "{r:?}");
        assert!(r.ok, "{:?}", r.problems);
    }
}
