//! The placement-group engine: each server keeps the groups it acts for whole, on the disks the
//! map assigns, and checks what it stores.
//!
//! One pass:
//! 1. builds the view: the newest map with the liveness overlay applied, this server's own disks
//!    as it sees them and the rest as the metadata group committed it (a disk with I/O errors is
//!    out at once, a missing one after 10 minutes, one under maintenance never);
//! 2. surveys every group it acts for by comparing its holders' digests (cheap: no data read);
//! 3. heals the groups that differ, least redundancy first (4 of 6 before 5 of 6, then the most
//!    bytes at risk): missing shards are rebuilt on their homes from any 4 others, within each
//!    disk's time budget so users keep being served;
//! 4. pushes the shards its own disks hold for other homes (substitutes, old holders, draining
//!    disks) home, and deletes its copies once the homes hold them.
//!
//! The pass is planned again whenever the view changes (a disk fails, a new epoch), so a group
//! that drops to 4 of 6 mid-pass is next. A group at 4 of 6 for more than an hour is an error
//! event the watcher pages on; a chunk below 4 shards is a `piece_lost` event.
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented
    )
)]

pub mod admin;
pub mod budget;
pub mod check;
pub mod compact;
pub mod heal;
pub mod members;
pub mod orders;
pub mod overlay;
pub mod plan;
mod returns;
pub mod scrub;
pub mod stray;
pub mod unsaved;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use azlin_proto::outcome::Read;
use azlin_proto::pghealth::{
    eta_secs, order, DiskCondition, DiskHealth, Histogram, PgHealth, Priority, RepairRun, Task,
    AT_RISK_PAGE_SECS,
};
use azlin_proto::placement::liveness::{Liveness, Subject};
use azlin_proto::placement::{ClusterMap, DiskId, ServerId};
use azlin_proto::shard::ShardKey;
use azlin_proto::units::{NodeClock, Secs, UnixSecs};
use futures::future::MaybeDone;
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;
use tokio::time::Instant;

use self::budget::{Budgets, LINK_BYTES_PER_SEC};
use self::heal::{heal_pg, Ctx, Healed};
use self::members::Members;
pub use self::overlay::ClusterView;
use self::overlay::LocalOverlay;
use self::plan::{survey, GroupState, View};
pub use self::returns::Seen;
use self::returns::{Change, Goes, Look, Returns};
use self::stray::{push_newest, push_strays, Homecoming, Newer, Pushed, Refusing, NEWEST_MOST};
use self::unsaved::{Freshness, Unsaved};
use super::store::shard::ShardStore;
use super::Node;
use crate::util::durable::{Durable, DurableFile, Volatile};
use crate::util::now;

/// The engine's file in the state home: the operator's pause.
pub const STATE_FILE: &str = "pg-engine.json";
/// The engine's file in the state home with the maps whose holders it still lists (the one
/// the last pass used, the unsettled epochs before it), so a restart in the middle of a
/// placement change still looks for the shards on their old disks.
pub const MAPS_FILE: &str = "pg-maps.json";
/// The most [`MAPS_FILE`] is read of: three maps of the largest size.
const MAPS_FILE_MAX: u64 = 64 << 20;
/// Groups healed at once.
const PARALLEL: usize = 4;
/// Earlier maps kept for their holders: `azctl` signs no third placement change while two are
/// unsettled.
const EARLIER_MAPS: usize = 2;
/// A full stray scan of a disk (inside the groups it is a home of) runs after the placements
/// changed, and at least this often.
const FULL_STRAY_SECS: i64 = 7 * 86_400;
/// A pause ends by itself after this long unless the operator gave another end.
pub const DEFAULT_PAUSE_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(24 * 3600);
/// A group at risk is paged about at most once in this long.
const PAGE_AGAIN_SECS: i64 = 86_400;
/// Bytes of a shard of a full chunk: the backlog's estimate counts missing shards in these.
const SHARD_BYTES: u64 =
    azlin_proto::raft::CHUNK_SIZE.get() / azlin_proto::placement::DATA_SHARDS as u64;
/// Errors one pass's event lists.
const ERRORS_SHOWN: usize = 5;
/// Lost chunks one pass names for the off-site repair.
const LOST_PER_PASS: usize = 64;

/// Work the operator asked for first (`azctl repair now --disk D` or `--pg P`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Focus {
    Disk(DiskId),
    Pg(u32),
}

/// [`STATE_FILE`]: what the engine keeps across a restart (RF3). Before, only the pause was kept:
/// the settled epoch (K4-4: after any restart `map apply` refused the change that would heal the
/// cluster), the groups at risk and their pages (K4-11: a crash loop shorter than the hour never
/// paged), the full stray scans (every disk scanned whole at every start) and the operator's
/// focus started over.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct EngineFile {
    v: u32,
    /// Repair is paused until then (unix seconds); 0 when it runs.
    paused_until: i64,
    /// The newest map epoch under which a pass found every group whole and in place; none
    /// before. The report carries it: `azctl map apply` counts the epochs above it as unsettled.
    #[serde(default)]
    settled_epoch: Option<u64>,
    /// Since when each group this server acts for has been at 4 of 6 or below.
    #[serde(default)]
    at_risk: BTreeMap<u32, i64>,
    /// When each group at risk was last paged about.
    #[serde(default)]
    paged: BTreeMap<u32, i64>,
    /// Per disk: the view key and the time of its last full stray scan.
    #[serde(default)]
    full_scans: BTreeMap<DiskId, ([u8; 32], i64)>,
    /// Work the operator asked for first; taken by the next pass.
    #[serde(default)]
    focus: Vec<Focus>,
    /// This server's disks that failed and are left out (K4-9: a restart opened them again as
    /// up, with no event, no deep scrub and no repair of their groups).
    #[serde(default)]
    failed_disks: BTreeSet<DiskId>,
    /// When the last codeword audit ran (the node's clock; none: never). Kept so that a node
    /// restarted more often than hourly still audits: the clock was `now()` at every start, and
    /// the first audit came an hour after it (REVIEW28 B6-11).
    #[serde(default)]
    audited_at: UnixSecs<NodeClock>,
}

/// The longest [`STATE_FILE`] read (a few thousand groups at risk at most).
const STATE_FILE_MAX: u64 = 16 << 20;

/// [`MAPS_FILE`]: the engine's maps as they were last changed.
#[derive(Debug, Default, Serialize, Deserialize)]
struct MapsFile {
    v: u32,
    /// The map the last pass used.
    last: Option<ClusterMap>,
    /// The earlier epochs whose groups had not settled, newest first.
    earlier: Vec<ClusterMap>,
}

/// What [`MAPS_FILE`] at `path` holds: none when it is not there; when it does not read or decode
/// also none, and the second value says why (K5: it was dropped without a word, and a restart
/// forgot the earlier epochs' holders unseen).
fn load_maps(path: &Path) -> (MapsFile, Option<String>) {
    match crate::util::safe_fs::read_regular(path, MAPS_FILE_MAX) {
        Ok(b) => match serde_json::from_slice::<MapsFile>(&b) {
            Ok(f) => (f, None),
            Err(e) => (
                MapsFile::default(),
                Some(format!("{}: does not decode: {e}", path.display())),
            ),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (MapsFile::default(), None),
        Err(e) => (
            MapsFile::default(),
            Some(format!("{}: {e}", path.display())),
        ),
    }
}

/// This server's disks the passes and the scrub work on, and the changes since the last look.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Serving {
    /// The open disks that have not failed, in id order.
    pub disks: Vec<DiskId>,
    /// Disks left out from now on (they failed), to be said once.
    pub left_out: Vec<DiskId>,
    /// Disks that serve again after they were left out (a returning disk), to be said once.
    pub back: Vec<DiskId>,
}

/// What one pass did, for the loop's pacing and the tests.
#[derive(Debug, Clone, Default)]
pub struct PassReport {
    /// The groups surveyed (the ones this server acts for), with their state.
    pub groups: Vec<GroupState>,
    /// The tasks in the order they ran.
    pub tasks: Vec<Task>,
    /// What went home beside the groups at 4 of 6 and before all others: the shards written while a disk was away
    /// that serves again. Empty in a pass that had no reason to look for them.
    pub came_home: Homecoming,
    /// What healing each task's group did.
    pub healed: Vec<(u32, Healed)>,
    /// What each of this server's disks pushed home.
    pub pushed: Vec<(DiskId, Pushed)>,
    pub histogram: Histogram,
    /// Work is left (or was cut short): the next pass comes soon.
    pub busy: bool,
    /// Chunks below 4 of 6, neither in flight nor being deleted, by group (at most
    /// [`LOST_PER_PASS`]). The off-site copy can bring them back, and so can a disk that is only away.
    pub lost: Vec<(u32, [u8; 16])>,
    /// How many chunks are short of 4 shards.
    pub short: Short,
}

/// The chunks with fewer than 4 shards that can be read now, neither in flight nor being deleted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Short {
    /// All of them.
    pub all: u64,
    /// Those that have 4 shards again when disks that are quiet for a short time answer ([`Healed::away`]).
    pub away: u64,
    /// Those that need a disk for it that is quiet for long ([`Healed::long_away`]).
    pub long_away: u64,
    /// Those of which nobody can say it yet, because a disk that is there did not answer ([`Healed::not_asked`]).
    pub not_asked: u64,
    /// The same, after [`UNANSWERED_PASSES`] passes without the answer.
    pub silent: u64,
    /// Those of which nobody can say it, because a disk may have the rest that is quiet for a short time
    /// ([`Healed::maybe`]).
    pub maybe: u64,
    /// The same with a disk that is quiet for long ([`Healed::long_maybe`]).
    pub long_maybe: u64,
    /// Those of which nobody can say whether a saved file has them ([`Healed::behind`]).
    pub behind: u64,
}

/// How long a group may go on without an answer of all its disks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Patience {
    /// The next pass asks again.
    Waits,
    /// It asked [`UNANSWERED_PASSES`] times. Somebody has to look at the disk now.
    Over,
}

/// So many passes in a row a disk may leave a question about a short chunk without an answer. After that it rings.
const UNANSWERED_PASSES: u32 = 5;

/// How loudly the operator hears of the short chunks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ring {
    /// They come back by themselves, or the next pass knows more.
    Warning,
    /// Something is lost, or stays away until somebody does something: `piece_lost`, which rings.
    Alarm,
}

impl Short {
    /// Counts what `healed` found in one group to the others.
    fn add(&mut self, healed: &Healed, patience: Patience) {
        self.all = self.all.saturating_add(healed.lost);
        self.away = self.away.saturating_add(healed.away);
        self.long_away = self.long_away.saturating_add(healed.long_away);
        self.behind = self.behind.saturating_add(healed.behind);
        self.maybe = self.maybe.saturating_add(healed.maybe);
        self.long_maybe = self.long_maybe.saturating_add(healed.long_maybe);
        let unanswered = match patience {
            Patience::Waits => &mut self.not_asked,
            Patience::Over => &mut self.silent,
        };
        *unanswered = unanswered.saturating_add(healed.not_asked);
    }

    /// Those that nobody has any more: every server that is up has said so, and none is away that may have them.
    fn lost(self) -> u64 {
        self.all.saturating_sub(self.may_come_back())
    }

    /// The others: they come back with a server, or nobody knows yet.
    fn may_come_back(self) -> u64 {
        [
            self.away,
            self.long_away,
            self.not_asked,
            self.silent,
            self.maybe,
            self.long_maybe,
            self.behind,
        ]
        .into_iter()
        .fold(0, u64::saturating_add)
    }

    /// Those that stay away until somebody does something.
    fn stuck(self) -> u64 {
        self.long_away
            .saturating_add(self.silent)
            .saturating_add(self.long_maybe)
    }

    /// The worse of two looks at the same groups. One example: the first finds 10 that are all only away, the second
    /// finds 3 that nobody has. The second one counts.
    fn worse(self, other: Short) -> Short {
        let weight = |short: Short| (short.lost(), short.stuck(), short.all);
        if weight(self) >= weight(other) {
            self
        } else {
            other
        }
    }

    fn ring(self) -> Ring {
        if self.lost() > 0 || self.stuck() > 0 {
            Ring::Alarm
        } else {
            Ring::Warning
        }
    }

    /// What the operator reads. He must not fetch from the off-site copy, or give up, what comes back by itself.
    fn words(self) -> String {
        let mut parts = Vec::new();
        let mut part = |count: u64, what: String| {
            if count > 0 {
                parts.push(format!("{count} {what}"));
            }
        };
        part(
            self.lost(),
            "need the off-site copy: no disk has enough of them".into(),
        );
        part(
            self.long_away,
            format!(
                "lie on disks that do not answer for more than {} minutes: bring their server back with its disks",
                azlin_proto::placement::liveness::SERVER_OUT_SECS.to_i64() / 60
            ),
        );
        part(
            self.away,
            "come back with disks that do not answer now: bring their server back with its disks"
                .into(),
        );
        let minutes = azlin_proto::placement::liveness::SERVER_OUT_SECS.to_i64() / 60;
        part(
            self.long_maybe,
            format!(
                "are not known: every disk that answers has none of their other shards, and disks that do not answer for \
                 more than {minutes} minutes may have them: bring their server back with its disks"
            ),
        );
        part(
            self.maybe,
            "are not known yet: a server that does not answer now may have their other shards"
                .into(),
        );
        part(
            self.silent,
            format!(
                "are not known: a disk did not say what it has in {UNANSWERED_PASSES} looks, look after its server"
            ),
        );
        part(
            self.not_asked,
            "are not known yet: a disk did not say what it has, and the next pass asks again"
                .into(),
        );
        part(
            self.behind,
            "are not known yet: this server's copy of the metadata is behind, and what a killed write left looks the same"
                .into(),
        );
        format!(
            "{} chunks have fewer than 4 shards in the groups this server acts for; {}",
            self.all,
            parts.join("; ")
        )
    }
}

/// What counting the short groups found, over all of them.
#[derive(Debug, Default)]
struct Counted {
    /// Chunks still being written.
    in_flight: u64,
    /// Chunks that no saved file has, left out of the count.
    unsaved: u64,
    /// Chunks with fewer than 4 shards that are neither in flight nor being deleted.
    short: Short,
    /// The groups with a chunk that counts in [`Short::not_asked`].
    not_answered: BTreeSet<u32>,
    /// The groups that were looked at to the end.
    seen: BTreeSet<u32>,
    /// The first of them by group, for the off-site repair.
    lost_chunks: Vec<(u32, [u8; 16])>,
}

/// What the last pass found, and when it began ([`PgEngine::last_look`]).
#[derive(Debug, Clone)]
pub struct LastLook {
    pub health: PgHealth,
    /// None before the first pass since the start.
    pub began: Option<Instant>,
}

pub struct PgEngine {
    /// This server's view of its own disks' liveness and its own maintenance flag; the
    /// compaction and the upgrade gate set maintenance here. Read through [`PgEngine::own_liveness`].
    overlay: LocalOverlay,
    /// The disks' and the link's background budgets, shared with the scrubs' blocking scans.
    pub budgets: Arc<Budgets>,
    /// Where each disk's scrubs are.
    pub scrub: scrub::ScrubState,
    /// The maintenance compactions: the running one and the last of each disk.
    pub compactions: compact::Jobs,
    /// Wakes the loop: `azctl repair now`, a disk that failed.
    pub kick: Notify,
    /// The pause, the settled epoch, the groups at risk, the full scans and the focus, kept in
    /// [`STATE_FILE`] (none in tests that keep nothing): [`EngineFile`].
    kept: Durable<EngineFile>,
    /// The map the last pass used, and the earlier ones whose holders are still listed.
    maps: Mutex<(Option<Arc<ClusterMap>>, Vec<Arc<ClusterMap>>)>,
    /// What the last pass found, for `/admin/pg/status` and the heartbeat.
    health: Volatile<Mutex<PgHealth>>,
    /// Shards rebuilt or copied since start.
    repaired: AtomicU64,
    /// Bytes of those shards.
    moved: AtomicU64,
    /// Chunks found below 4 shards by the last pass.
    lost: AtomicU64,
    /// A repair is under way: a pass rebuilt or moved shards and the groups have not settled
    /// since. Its start and its end are the `repair_started` / `repair_finished` events the
    /// go-live trial and the daily report read (K9-9: under placed storage only `pg_repair`
    /// was written, so they counted no repair).
    repairing: AtomicBool,
    /// The rate: (window start, bytes in this window, bytes per second of the last window).
    rate: Volatile<Mutex<(i64, u64, u64)>>,
    /// The disks that came back, and what the passes do about it.
    returns: Volatile<Returns>,
    /// What was seen before the last pass took its view, and when it began. Written and read while `health` is held, so
    /// both are always of the same pass.
    looked: Volatile<Mutex<(Seen, Option<Instant>)>>,
    /// The groups with a short chunk about which a disk did not answer, and in how many passes in a row.
    unanswered: Volatile<Mutex<BTreeMap<u32, u32>>>,
    /// Set while a pass runs when the view changed under it; the pass stops early.
    stop: Volatile<AtomicBool>,
    /// Where [`MAPS_FILE`] is; none in tests that keep nothing.
    maps_file: Option<PathBuf>,
    /// This server's disks the disk monitor advises draining (bad counters): the passes treat
    /// them as draining, so their shards move away without waiting for the operator.
    drain_advised: Mutex<BTreeSet<DiskId>>,
    /// The failed disks the passes and the scrub leave out, as last said
    /// ([`PgEngine::serving_disks`]), so each change is said once.
    left_out: Mutex<BTreeSet<DiskId>>,
    /// The disks that were failed when the node stopped ([`EngineFile::failed_disks`]): one that
    /// opens again after the restart is welcomed back as a re-seated disk is.
    failed_at_start: Mutex<BTreeSet<DiskId>>,
    /// The copies the last pass's stray push could not read ([`heal::Ctx::unreadable`]).
    unreadable: Volatile<Mutex<HashSet<(DiskId, ShardKey)>>>,
    /// Lost chunks the off-site repair cannot bring back now ([`PgEngine::set_unrecoverable`]).
    unrecoverable: Mutex<HashSet<[u8; 16]>>,
    /// The metadata's chunk lists ([`PgEngine::set_catalog`]): a short chunk none of them holds
    /// is an orphan of a failed write, not a loss.
    catalog: Mutex<Option<Arc<dyn check::Catalog>>>,
    /// The metadata group's committed liveness table as last handed in
    /// ([`PgEngine::set_cluster_view`]): every view is [`ClusterView::with_own`] of it.
    cluster: Mutex<ClusterView>,
}

impl PgEngine {
    /// The engine, with the operator's pause read from `dir` (the state home).
    pub fn new(dir: Option<&Path>) -> PgEngine {
        let (engine_file, problem) = Durable::<EngineFile>::load(
            dir.map(|d| DurableFile::new(d.join(STATE_FILE))),
            STATE_FILE_MAX,
        );
        if let Some(why) = problem {
            crate::event!(
                log::Level::Error,
                "pg_engine",
                "{why}: the repair pause, the settled epoch and the groups at risk start over"
            );
        }
        // the maps a pass before the restart still listed holders of
        let maps_file = dir.map(|d| d.join(MAPS_FILE));
        let (kept, problem) = maps_file.as_deref().map(load_maps).unwrap_or_default();
        if let Some(why) = problem {
            crate::event!(
                log::Level::Error,
                "pg_engine",
                "{why}: the earlier maps' holders are forgotten; their groups repair from the \
                 current map's holders and the strays go home"
            );
        }
        let maps: (Option<Arc<ClusterMap>>, Vec<Arc<ClusterMap>>) = (
            kept.last.map(Arc::new),
            kept.earlier
                .into_iter()
                .take(EARLIER_MAPS)
                .map(Arc::new)
                .collect(),
        );
        let failed_at_start = engine_file.with(|k| k.failed_disks.clone());
        PgEngine {
            overlay: LocalOverlay::default(),
            budgets: Arc::new(Budgets::new(
                azlin_proto::pghealth::DiskSpeed::HDD,
                LINK_BYTES_PER_SEC,
            )),
            scrub: scrub::ScrubState::default(),
            compactions: compact::Jobs::default(),
            kick: Notify::new(),
            kept: engine_file,
            maps: Mutex::new(maps),
            health: Volatile(Mutex::new(PgHealth::default())),
            repaired: AtomicU64::new(0),
            moved: AtomicU64::new(0),
            lost: AtomicU64::new(0),
            repairing: AtomicBool::new(false),
            rate: Volatile(Mutex::new((0, 0, 0))),
            returns: Volatile(Returns::default()),
            looked: Volatile(Mutex::new((Seen::default(), None))),
            unanswered: Volatile(Mutex::new(BTreeMap::new())),
            stop: Volatile(AtomicBool::new(false)),
            maps_file,
            drain_advised: Mutex::new(BTreeSet::new()),
            left_out: Mutex::new(failed_at_start.clone()),
            failed_at_start: Mutex::new(failed_at_start),
            unreadable: Volatile(Mutex::new(HashSet::new())),
            unrecoverable: Mutex::new(HashSet::new()),
            cluster: Mutex::new(ClusterView::default()),
            catalog: Mutex::new(None),
        }
    }

    /// The metadata's chunk lists, which tell a lost chunk (committed, short of 4 shards) from the
    /// leftovers of a write that failed (referenced by no object or part): only the first is a
    /// `piece_lost` and worth asking the off-site copy for.
    pub fn set_catalog(&self, catalog: Arc<dyn check::Catalog>) {
        *self.catalog.lock().unwrap_or_else(|p| p.into_inner()) = Some(catalog);
    }

    fn catalog(&self) -> Option<Arc<dyn check::Catalog>> {
        self.catalog
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// The metadata group's committed liveness table (the liveness loop builds it, the node's
    /// loop hands it in before each pass). A disk failing on another server is out of every view
    /// of this server too, so the groups this server acts for rebuild its shards elsewhere
    /// instead of waiting to list it; another server down or in maintenance is gone around. This
    /// server's own disks are always taken as it sees them at that moment ([`ClusterView::with_own`]).
    pub fn set_cluster_view(&self, view: ClusterView) {
        *self.cluster.lock().unwrap_or_else(|p| p.into_inner()) = view;
    }

    /// Hands in which disks of `map` are away by the liveness that was read now. When one of them serves again the
    /// next pass begins at once, instead of up to 30 seconds later, and brings home what was written around it. A
    /// pass that runs stops, because it works with a view in which the disk is away; [`returns`] says when not.
    pub fn saw_away(&self, away: BTreeSet<DiskId>, map: &ClusterMap) {
        match self
            .returns
            .look(away, map, UnixSecs::new(crate::util::now()))
        {
            Change::Nothing | Change::Others => {}
            Change::Waited => self.interrupt(),
            Change::Back(disks, goes) => {
                log::info!(target: "azlin::pg_repair", "disks {disks:?} serve again: what was written around them goes home first");
                match goes {
                    Goes::Ends => self.interrupt(),
                    Goes::On => self.kick.notify_one(),
                }
            }
        }
    }

    /// What has happened up to now. The loop asks before it takes the view of a pass, and hands it to the pass.
    pub fn seen(&self) -> Seen {
        self.returns.seen()
    }

    /// This server's own facts under `map` at `now`: its disks as it sees them, and its own
    /// maintenance flag while it holds. What its liveness report says.
    pub fn own_liveness(
        &self,
        map: &ClusterMap,
        me: ServerId,
        store: &ShardStore,
        now: azlin_proto::units::UnixSecs<azlin_proto::units::NodeClock>,
    ) -> Vec<(Subject, Liveness)> {
        self.overlay.entries(map, me, store, now.get())
    }

    /// Puts this server into maintenance until `until` (0 ends it): its next report carries the
    /// flag, and the upgrade gate proposes one at once.
    pub fn set_server_maintenance(&self, until: i64) {
        self.overlay.set_server_maintenance(until);
    }

    /// The group's table as last handed in.
    fn cluster_view(&self) -> ClusterView {
        self.cluster
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// The liveness a view is built from: [`ClusterView::with_own`] of the committed table and
    /// `own` (this server's facts under the view's map, as [`PgEngine::own_liveness`] has them now).
    fn liveness_with(&self, own: &[(Subject, Liveness)]) -> Vec<(Subject, Liveness)> {
        self.cluster
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .with_own(own)
    }

    /// The disks the disk monitor advises draining now (replaces the last set).
    pub fn set_drain_advised(&self, disks: BTreeSet<DiskId>) {
        let mut d = self.drain_advised.lock().unwrap_or_else(|p| p.into_inner());
        if *d != disks {
            log::warn!(target: "azlin::pg_repair", "disks advised to drain: {disks:?} (were {:?}): their shards move away", *d);
            *d = disks;
        }
    }

    /// The lost chunks the off-site repair found it cannot bring back now: no object holds them
    /// any more (purged garbage, a failed write's leftovers), or the copy lacks them until its
    /// cursor moves past their version. The passes still count them lost but name only the
    /// others for the off-site repair ([`LOST_PER_PASS`]), so 16 chunks that can never come back
    /// do not hold back the ones the copy has. Replaces the last set.
    pub fn set_unrecoverable(&self, chunks: HashSet<[u8; 16]>) {
        *self.unrecoverable.lock().unwrap_or_else(|p| p.into_inner()) = chunks;
    }

    fn unrecoverable(&self) -> HashSet<[u8; 16]> {
        self.unrecoverable
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    fn unreadable(&self) -> HashSet<(DiskId, ShardKey)> {
        self.unreadable
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    fn drain_advised(&self) -> BTreeSet<DiskId> {
        self.drain_advised
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// The disks the passes and the scrub work on: the open ones that have not failed. A disk
    /// that failed is left out (its groups heal from the others); that is said once when it
    /// starts, and once more when the disk serves again.
    pub fn serving_disks(&self, store: &ShardStore) -> Serving {
        let disks = store.serving_ids();
        let failed: BTreeSet<DiskId> = store
            .stats()
            .into_iter()
            .filter(|s| s.failed)
            .map(|s| s.disk)
            .collect();
        let mut out = self.left_out.lock().unwrap_or_else(|p| p.into_inner());
        let left_out: Vec<DiskId> = failed.difference(&out).copied().collect();
        let back: Vec<DiskId> = out.iter().filter(|d| disks.contains(d)).copied().collect();
        for d in &left_out {
            log::info!(target: "azlin::pg_repair", "disk {d} failed: the repair passes and the scrub leave it out; its groups heal from the other disks");
        }
        for d in &back {
            log::info!(target: "azlin::pg_repair", "disk {d} serves again: the repair passes and the scrub take it in");
        }
        // a disk failed before the restart that serves now: an event, a deep scrub of it and a
        // repair of its groups, as for a disk that came back at a rescan (K4-9)
        let returned: Vec<DiskId> = {
            let mut before = self
                .failed_at_start
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let r: Vec<DiskId> = back.iter().filter(|d| before.remove(d)).copied().collect();
            before.retain(|d| failed.contains(d));
            r
        };
        for d in &returned {
            crate::s3d::status::status_event(
                azlin_proto::events::EventKind::DiskReturned,
                format!(
                    "map disk {d} had failed before this server restarted and opens again: \
                     taken back with its shards; a deep scrub of it starts now"
                ),
            );
            // kept in the disk's scrub file: a second restart before the run does not lose it
            match store.paths(*d) {
                Some((dir, _)) => self.scrub.request_deep_kept(*d, &dir),
                None => self.scrub.request(*d, true),
            }
            self.repair_now(Some(Focus::Disk(*d)));
        }
        // a disk closed meanwhile (taken out of the map) is neither left out nor back
        self.keep(|k| k.failed_disks = failed.clone());
        *out = failed;
        Serving {
            disks,
            left_out,
            back,
        }
    }

    /// An engine for tests: no file, no budgets.
    #[cfg(test)]
    pub fn for_tests() -> PgEngine {
        PgEngine {
            budgets: Arc::new(Budgets::unlimited()),
            ..PgEngine::new(None)
        }
    }

    /// Changes what the engine keeps ([`EngineFile`]); a change that was not written is an event
    /// (a restart before the next good write forgets it).
    fn keep<R>(&self, f: impl FnOnce(&mut EngineFile) -> R) -> R {
        let (r, saved) = self.kept.update(|k| {
            k.v = 1;
            f(k)
        });
        if let Err(e) = saved {
            crate::event!(
                log::Level::Error,
                "pg_engine",
                "{}: the engine's state was not saved: {e}",
                STATE_FILE
            );
        }
        r
    }

    /// Whether a codeword audit is due at `now`: none ran, or [`AUDIT_EVERY`] passed since the
    /// last, or its stamp is ahead of `now` (a clock that was ahead and was corrected: such a
    /// stamp is no run).
    pub fn audit_due(&self, now: UnixSecs<NodeClock>) -> bool {
        self.kept.with(|k| audit_due(k.audited_at, now))
    }

    /// A codeword audit began at `now`.
    pub fn audited(&self, now: UnixSecs<NodeClock>) {
        self.keep(|k| k.audited_at = now);
    }

    /// Pauses repair until `until` (unix seconds). Survey, scrub and health go on.
    pub fn pause(&self, until: i64) {
        self.keep(|k| k.paused_until = until);
        crate::event!(
            log::Level::Warn,
            "pg_repair",
            "repair paused by the operator until {until}"
        );
    }

    pub fn resume(&self) {
        self.keep(|k| k.paused_until = 0);
        log::info!(target: "azlin::pg_repair", "repair resumed by the operator");
        self.kick.notify_one();
    }

    pub fn paused(&self, now: i64) -> bool {
        self.kept.with(|k| k.paused_until > now)
    }

    /// Runs a pass now, the focus's groups first.
    pub fn repair_now(&self, focus: Option<Focus>) {
        if let Some(f) = focus {
            self.keep(|k| {
                if k.focus.len() < 64 && !k.focus.contains(&f) {
                    k.focus.push(f);
                }
            });
        }
        self.kick.notify_one();
    }

    /// What the last pass found; the settled epoch as kept, also before the first pass after a
    /// restart (K4-4).
    pub fn health(&self) -> PgHealth {
        self.last_look().health
    }

    /// [`PgEngine::health`], and when that pass began.
    pub fn last_look(&self) -> LastLook {
        let (mut health, (seen, began)) = {
            let health = self.health.lock().unwrap_or_else(|p| p.into_inner());
            let looked = self.looked.lock().unwrap_or_else(|p| p.into_inner());
            (health.clone(), *looked)
        };
        health.settled_epoch = self.kept.with(|k| k.settled_epoch);
        // a pass from before the last change of who is away says nothing about now: the chunks written meanwhile may
        // lie on two servers only
        if seen != self.seen() {
            health.settled = false;
        }
        LastLook { health, began }
    }

    /// Whether the short chunks of group `pg` still wait for an answer that a disk owes.
    fn patience(&self, pg: u32) -> Patience {
        let unanswered = self.unanswered.lock().unwrap_or_else(|p| p.into_inner());
        match unanswered.get(&pg) {
            Some(passes) if *passes >= UNANSWERED_PASSES => Patience::Over,
            Some(_) | None => Patience::Waits,
        }
    }

    /// A pass is over, and in the groups `open` a disk did not answer about a short chunk. The groups `unseen` need
    /// work, and the pass did not look at them to the end, because it was stopped for example: they keep their count.
    /// Every other group has its answers and begins anew.
    fn not_answered(&self, open: &BTreeSet<u32>, unseen: &BTreeSet<u32>) {
        let mut unanswered = self.unanswered.lock().unwrap_or_else(|p| p.into_inner());
        unanswered.retain(|pg, _| open.contains(pg) || unseen.contains(pg));
        for pg in open {
            let passes = unanswered.entry(*pg).or_default();
            *passes = passes.saturating_add(1);
        }
    }

    /// Tells a running pass that the view changed (a disk failed): it stops early and the next
    /// one plans again.
    pub fn interrupt(&self) {
        self.stop.store(true, Ordering::Relaxed);
        self.kick.notify_one();
    }

    /// Ends the pass that runs when a disk came back after its view was made and it is its turn now.
    fn give_way(&self) {
        match self.returns.give_way() {
            Goes::On => {}
            Goes::Ends => self.interrupt(),
        }
    }

    /// The maps to plan with: `map` and the earlier epochs still listed. A change is kept in
    /// [`MAPS_FILE`].
    fn maps_for(&self, map: Arc<ClusterMap>) -> Vec<Arc<ClusterMap>> {
        let mut m = self.maps.lock().unwrap_or_else(|p| p.into_inner());
        let save = m.0.as_ref().map(|last| last.epoch) != Some(map.epoch);
        let changed = m.0.as_ref().is_some_and(|last| last.epoch < map.epoch);
        if changed {
            if let Some(last) = m.0.take() {
                m.1.insert(0, last);
                m.1.truncate(EARLIER_MAPS);
            }
        }
        m.0 = Some(map);
        if save {
            self.save_maps(&m);
        }
        m.1.clone()
    }

    /// Writes the engine's maps to [`MAPS_FILE`]; a failure is an event (a restart before the
    /// next change would forget the earlier epochs' holders).
    fn save_maps(&self, m: &(Option<Arc<ClusterMap>>, Vec<Arc<ClusterMap>>)) {
        let Some(p) = &self.maps_file else {
            return;
        };
        let file = MapsFile {
            v: 1,
            last: m.0.as_deref().cloned(),
            earlier: m.1.iter().map(|x| (**x).clone()).collect(),
        };
        let res = serde_json::to_vec(&file)
            .map_err(std::io::Error::other)
            .and_then(|b| crate::util::durable::DurableFile::new(p).replace(&b));
        if let Err(e) = res {
            crate::event!(
                log::Level::Error,
                "pg_engine",
                "{}: the maps whose holders the repair still lists were not saved: {e}",
                p.display()
            );
        }
    }

    /// Drops the earlier maps once every group is in place under the current one.
    fn settled(&self) {
        let mut m = self.maps.lock().unwrap_or_else(|p| p.into_inner());
        if !m.1.is_empty() {
            log::info!(target: "azlin::pg_repair", "every group is in place: earlier map epochs dropped");
            m.1.clear();
            self.save_maps(&m);
        }
    }

    fn count_bytes(&self, now: i64, bytes: u64) {
        self.moved.fetch_add(bytes, Ordering::Relaxed);
        let mut r = self.rate.lock().unwrap_or_else(|p| p.into_inner());
        if now.saturating_sub(r.0) >= 60 {
            let secs = u64::try_from(now.saturating_sub(r.0).max(1)).unwrap_or(1);
            r.2 = if r.0 == 0 { 0 } else { r.1 / secs };
            r.0 = now;
            r.1 = 0;
        }
        r.1 = r.1.saturating_add(bytes);
    }

    fn rate(&self) -> u64 {
        self.rate.lock().unwrap_or_else(|p| p.into_inner()).2
    }

    /// Remembers which groups are at 4 of 6 or below and pages about the ones that stayed
    /// there for more than an hour.
    fn track_risk(&self, groups: &[GroupState], now: i64) -> Option<i64> {
        self.keep(|k| Self::track_risk_in(&mut k.at_risk, &mut k.paged, groups, now))
    }

    /// [`PgEngine::track_risk`] on the kept times: `risk` since when each group is low, `paged`
    /// when it was last paged about. The earliest time a group still at risk went low.
    fn track_risk_in(
        risk: &mut BTreeMap<u32, i64>,
        paged: &mut BTreeMap<u32, i64>,
        groups: &[GroupState],
        now: i64,
    ) -> Option<i64> {
        let low: HashMap<u32, u8> = groups
            .iter()
            .filter(|g| g.estimate <= 4)
            .map(|g| (g.pg, g.estimate))
            .collect();
        risk.retain(|pg, _| low.contains_key(pg));
        for pg in low.keys() {
            risk.entry(*pg).or_insert(now);
        }
        paged.retain(|pg, _| risk.contains_key(pg));
        let mut due: Vec<(u32, i64)> = risk
            .iter()
            .filter(|(_, since)| now.saturating_sub(**since) > AT_RISK_PAGE_SECS.to_i64())
            .filter(|(pg, _)| {
                paged
                    .get(*pg)
                    .is_none_or(|t| now.saturating_sub(*t) > PAGE_AGAIN_SECS)
            })
            .map(|(pg, since)| (*pg, *since))
            .collect();
        due.sort_unstable();
        if !due.is_empty() {
            for (pg, _) in &due {
                paged.insert(*pg, now);
            }
            let names: Vec<String> = due
                .iter()
                .take(10)
                .map(|(pg, since)| {
                    let shards = low.get(pg).copied().unwrap_or(0);
                    format!(
                        "{pg} ({shards} of 6 for {} min)",
                        now.saturating_sub(*since) / 60
                    )
                })
                .collect();
            crate::event!(
                log::Level::Error,
                "pg_at_risk",
                "{} placement groups have stayed at 4 of 6 shards or below for more than an \
                 hour: {}",
                due.len(),
                names.join(", ")
            );
        }
        risk.values().min().copied()
    }

    /// Counts the groups the survey found short, chunk by chunk over every holder, and puts the
    /// count in their state. The survey's digests only bound a group from below: a chunk its
    /// writer is still sending, or shards split between a draining disk and its new home, make a
    /// whole group look like 4 of 6 or "lost". The health, the paging and the order of repair
    /// follow the count. A group that could not be listed whole keeps the survey's estimate.
    async fn count_short(
        &self,
        members: &Members,
        view: &View,
        now: i64,
        metadata: Freshness,
        groups: &mut [GroupState],
    ) -> Counted {
        let unreadable = self.unreadable();
        let unrecoverable = self.unrecoverable();
        let catalog = self.catalog();
        // counting only: nothing is written, so no home ever refuses here
        let refusing = Refusing::default();
        let cx = Ctx {
            members,
            view,
            budgets: &self.budgets,
            now,
            stop: &self.stop,
            repair: false,
            unreadable: &unreadable,
            unrecoverable: &unrecoverable,
            catalog: catalog.as_deref(),
            unsaved: &Unsaved::new(metadata),
            refusing: &refusing,
        };
        let cx = &cx;
        let short: Vec<u32> = groups
            .iter()
            .filter(|g| usize::from(g.estimate) < azlin_proto::placement::SHARDS)
            .map(|g| g.pg)
            .collect();
        let counts: HashMap<u32, Healed> = futures::stream::iter(short)
            .map(|pg| async move { (pg, heal_pg(cx, pg).await) })
            .buffer_unordered(PARALLEL)
            .collect()
            .await;
        let mut out = Counted::default();
        for g in groups.iter_mut() {
            let Some(h) = counts.get(&g.pg) else {
                continue;
            };
            out.in_flight = out.in_flight.saturating_add(h.in_flight);
            out.unsaved = out.unsaved.saturating_add(h.unsaved);
            out.short.add(h, self.patience(g.pg));
            if h.not_asked > 0 {
                out.not_answered.insert(g.pg);
            }
            if h.listed {
                out.seen.insert(g.pg);
            }
            out.lost_chunks
                .extend(h.lost_chunks.iter().map(|c| (g.pg, *c)));
            if h.listed {
                g.estimate = h.worst;
                g.priority = Priority::of_shards(h.worst);
            }
        }
        out
    }

    /// After a disk serves again: the shards that the writers put on this server's disks in its place go home, the
    /// newest first. A paused repair moves nothing here either, and does it when it goes on. The second value says
    /// whether the next pass should come soon for the rest.
    async fn bring_home(
        &self,
        members: &Members,
        view: &View,
        unsettled: BTreeSet<u32>,
        now: UnixSecs<NodeClock>,
        seen: Seen,
    ) -> (Homecoming, bool) {
        if self.paused(now.get()) {
            return (Homecoming::default(), false);
        }
        let Some(first) = self.returns.take(seen) else {
            return (Homecoming::default(), false);
        };
        let catalog = self.catalog();
        let home = push_newest(
            members,
            view,
            &self.budgets,
            catalog.as_deref(),
            self.serving_disks(&members.store).disks,
            &unsettled,
            Newer {
                until: first.until,
                most: NEWEST_MOST,
            },
            &self.stop,
        )
        .await;
        self.repaired
            .fetch_add(home.pushed.copied, Ordering::Relaxed);
        self.count_bytes(now.get(), home.pushed.bytes.get());
        // the commit of a write that runs now may come in a moment, so its shards are looked at again too
        let waits = home.more
            || home.pushed.left > 0
            || home.pushed.unsaved > 0
            || !home.pushed.errors.is_empty();
        let look = match (waits, home.pushed.copied) {
            (false, _) => Look::Done,
            (true, 0) => Look::Stuck,
            (true, _) => Look::Moved,
        };
        let again = self.returns.looked(seen, first, look);
        (home, again)
    }

    /// One pass over the groups this server acts for, under `map` at `now`. `seen` is from before the liveness of
    /// the view was read ([`PgEngine::seen`]).
    pub async fn pass(
        &self,
        members: &Members,
        map: Arc<ClusterMap>,
        now: i64,
        seen: Seen,
    ) -> PassReport {
        let began = Instant::now();
        self.returns.begins(seen);
        let stopped = self.stop.swap(false, Ordering::Relaxed);
        if stopped && self.returns.seen() != seen {
            // it was not for the pass before: a disk came back after the view of this one was made
            self.stop.store(true, Ordering::Relaxed);
        }
        let me = members.me;
        let entries: Vec<(Subject, Liveness)> = self.own_liveness(
            &map,
            me,
            &members.store,
            azlin_proto::units::UnixSecs::new(now),
        );
        let table = self.cluster_view();
        let overlay = table.with_own(&entries);
        let earlier = self.maps_for(map.clone());
        let view = view_of(map, me, overlay, now, earlier, self.drain_advised()).await;
        // before anything is looked up, so that "no file has it" means every commit from before this pass
        let metadata = match self.catalog() {
            Some(catalog) => catalog.freshness().await,
            None => Freshness::MayBeBehind,
        };
        let acting = view.acting_pgs();
        let (mut groups, survey_errors) = survey(members, &view, &acting).await;
        // The shards written around a disk that is back lie on two servers only, and a group at 4 of 6 is as close to
        // a loss. So both go on side by side, and neither waits for the end of the other. Everything else waits.
        let unsettled = groups.iter().filter(|g| !g.clean).map(|g| g.pg);
        let unsettled: BTreeSet<u32> = unsettled.collect();
        let home = self.bring_home(members, &view, unsettled, UnixSecs::new(now), seen);
        let mut home = std::pin::pin!(futures::future::maybe_done(home));
        let count = self.count_short(members, &view, now, metadata, &mut groups);
        let counted = beside(home.as_mut(), count).await;
        let mut lost_named = counted.lost_chunks.clone();
        let mut not_answered = counted.not_answered;
        let mut histogram = Histogram::default();
        for g in &groups {
            histogram.add(g.estimate);
        }
        let at_risk_since = self.track_risk(&groups, now);

        let focus: Vec<Focus> = self.keep(|k| std::mem::take(&mut k.focus));
        let focused = |pg: u32| -> bool {
            focus.iter().any(|f| match f {
                Focus::Pg(p) => *p == pg,
                Focus::Disk(d) => view.holders(pg).contains(d),
            })
        };
        let mut tasks: Vec<Task> = groups
            .iter()
            .filter(|g| !g.clean)
            .map(|g| Task {
                pg: g.pg,
                priority: g.priority,
                bytes_at_risk: g.shards,
            })
            .collect();
        order(&mut tasks);
        if !focus.is_empty() {
            // the focus's groups first, each in its own order
            tasks.sort_by_key(|t| !focused(t.pg));
        }
        let mut backlog: BTreeMap<Priority, u64> = BTreeMap::new();
        let mut missing_shards = 0u64;
        for g in groups.iter().filter(|g| !g.clean) {
            *backlog.entry(g.priority).or_default() += 1;
            let lacking = u64::from(6u8.saturating_sub(g.estimate.min(6)));
            missing_shards = missing_shards.saturating_add(lacking.saturating_mul(g.shards));
        }

        let mut report = PassReport {
            groups: Vec::new(),
            tasks: tasks.clone(),
            histogram,
            ..PassReport::default()
        };
        let paused = self.paused(now);
        let mut short = Short::default();
        let surveyed_all = survey_errors.is_empty();
        // the problems the pass met, counted; the first ERRORS_SHOWN of them kept for its event
        let mut problems = survey_errors.len() as u64;
        let mut errors: Vec<String> = survey_errors;
        errors.truncate(ERRORS_SHOWN);
        let mut note = |errors: &mut Vec<String>, kept: &[String], more: u64| {
            problems = problems
                .saturating_add(kept.len() as u64)
                .saturating_add(more);
            let room = ERRORS_SHOWN.saturating_sub(errors.len());
            errors.extend(kept.iter().take(room).cloned());
        };
        // a disk failing or leaving mid-pass changes the view: the pass stops and plans again,
        // so the groups that fall to 4 of 6 by it come first
        let disks_now = || -> (Vec<DiskId>, Vec<DiskId>) {
            let failed = members
                .store
                .stats()
                .into_iter()
                .filter(|d| d.failed)
                .map(|d| d.disk)
                .collect();
            (members.store.disk_ids(), failed)
        };
        let disks_at_start = disks_now();
        // the order the repair's heals finished in (REVIEW28 C4-3): the newest repair's log as the
        // last pass left it, so a pass that rebuilds nothing, or a paused one, republishes it
        let mut repair_order = self
            .health
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .repair_order
            .clone();
        if !paused {
            let unreadable = self.unreadable();
            let unrecoverable = self.unrecoverable();
            let catalog = self.catalog();
            // the homes that refuse a shard in this pass, for every group of it
            let refusing = Refusing::default();
            let cx = Ctx {
                members,
                view: &view,
                budgets: &self.budgets,
                now,
                stop: &self.stop,
                repair: true,
                unreadable: &unreadable,
                unrecoverable: &unrecoverable,
                catalog: catalog.as_deref(),
                unsaved: &Unsaved::new(metadata),
                refusing: &refusing,
            };
            let cx = &cx;
            // a repair is the stretch from the pass that rebuilds its first shard to the pass that
            // settles (`repairing`): its first rebuilt group drops the log of the repair before
            let new_episode = !self.repairing.load(Ordering::Relaxed);
            let mut episode_begun = false;
            let class_of: HashMap<u32, Priority> =
                tasks.iter().map(|t| (t.pg, t.priority)).collect();
            // one priority at a time: a group at 5 of 6 starts only once every group at 4 of 6
            // is done, so the critical rebuilds have the disks' background time to themselves
            let classes = by_priority(&tasks);
            let urgent = |class: &[u32]| {
                let first = class.first().and_then(|pg| class_of.get(pg));
                first.is_some_and(|priority| *priority <= Priority::Critical)
            };
            // the operator may have asked for other groups first, so the urgent ones need not be the first
            let mut urgent_left = classes.iter().filter(|class| urgent(class)).count();
            if urgent_left == 0 {
                self.returns.urgent_done();
            }
            for class in classes {
                if self.stop.load(Ordering::Relaxed) {
                    break;
                }
                let is_urgent = urgent(&class);
                if !is_urgent {
                    home.as_mut().await;
                }
                // the groups go in by value: a closure over `&Task` makes the spawned future's
                // Send proof ask for every lifetime, which rustc cannot show
                let mut runs = futures::stream::iter(class)
                    .map(|pg| async move { (pg, heal_pg(cx, pg).await) })
                    .buffered(PARALLEL);
                while let Some((pg, h)) = beside(home.as_mut(), runs.next()).await {
                    if disks_now() != disks_at_start {
                        self.stop.store(true, Ordering::Relaxed);
                    }
                    self.repaired.fetch_add(h.rebuilt, Ordering::Relaxed);
                    if h.rebuilt > 0 {
                        if new_episode && !episode_begun {
                            repair_order.clear();
                            episode_begun = true;
                        }
                        // every group of the loop is a task, so it has its class
                        if let Some(priority) = class_of.get(&pg).copied() {
                            RepairRun::push(&mut repair_order, priority, h.rebuilt);
                        }
                    }
                    self.count_bytes(now, h.bytes);
                    short.add(&h, self.patience(pg));
                    if h.not_asked > 0 {
                        not_answered.insert(pg);
                    }
                    lost_named.extend(h.lost_chunks.iter().map(|c| (pg, *c)));
                    note(&mut errors, &h.errors, h.errors_more);
                    report.healed.push((pg, h));
                    self.give_way();
                }
                if is_urgent && !self.stop.load(Ordering::Relaxed) {
                    urgent_left = urgent_left.saturating_sub(1);
                    if urgent_left == 0 {
                        self.returns.urgent_done();
                    }
                }
            }
            home.as_mut().await;
            // a group the survey found unsettled may hold a stray on one of its own homes
            let unsettled: BTreeSet<u32> = tasks.iter().map(|t| t.pg).collect();
            let catalog = self.catalog();
            for disk in self.serving_disks(&members.store).disks {
                self.give_way();
                if self.stop.load(Ordering::Relaxed) {
                    break;
                }
                let full = self.kept.with(|k| {
                    k.full_scans.get(&disk).is_none_or(|(key, at)| {
                        *key != view.key || now.saturating_sub(*at) > FULL_STRAY_SECS
                    })
                });
                let p = push_strays(
                    members,
                    &view,
                    &self.budgets,
                    catalog.as_deref(),
                    disk,
                    full,
                    &unsettled,
                    &self.stop,
                )
                .await;
                if full && p.errors.is_empty() && !self.stop.load(Ordering::Relaxed) {
                    self.keep(|k| k.full_scans.insert(disk, (view.key, now)));
                }
                self.repaired.fetch_add(p.copied, Ordering::Relaxed);
                self.count_bytes(now, p.bytes.get());
                note(&mut errors, &p.errors, p.errors_more);
                report.pushed.push((disk, p));
            }
            // what could not be read goes to the next pass's repair, rebuilt at home
            *self.unreadable.lock().unwrap_or_else(|p| p.into_inner()) = report
                .pushed
                .iter()
                .flat_map(|(d, p)| p.unreadable.iter().map(move |k| (*d, *k)))
                .collect();
        }
        home.as_mut().await;
        let (came_home, look_again) = home.as_mut().take_output().unwrap_or_default();
        note(
            &mut errors,
            &came_home.pushed.errors,
            came_home.pushed.errors_more,
        );
        report.came_home = came_home;
        let healed = report.healed.iter().filter(|(_, h)| h.listed);
        let whole = groups.iter().filter(|g| g.clean).map(|g| g.pg);
        let looked_at = counted.seen.iter().copied();
        let looked_at = looked_at.chain(healed.map(|(pg, _)| *pg)).chain(whole);
        let looked_at: BTreeSet<u32> = looked_at.collect();
        let unseen = groups.iter().map(|g| g.pg);
        let unseen = unseen.filter(|pg| !looked_at.contains(pg)).collect();
        self.not_answered(&not_answered, &unseen);
        let short = short.worse(counted.short);
        let lost = short.all;
        self.lost.store(lost, Ordering::Relaxed);
        lost_named.sort_unstable();
        lost_named.dedup();
        lost_named.truncate(LOST_PER_PASS);
        report.lost = lost_named;
        report.short = short;
        if lost > 0 {
            match short.ring() {
                Ring::Warning => {
                    crate::event!(log::Level::Warn, "pg_repair", "{}", short.words());
                }
                Ring::Alarm => {
                    crate::event!(log::Level::Error, "piece_lost", "{}", short.words());
                }
            }
        }
        if !errors.is_empty() {
            crate::event!(
                log::Level::Warn,
                "pg_repair",
                "a repair pass met {problems} problems, among them: {}",
                errors.join("; ")
            );
        }
        let rebuilt_now: u64 = report.healed.iter().map(|(_, h)| h.rebuilt).sum();
        let pushed_now: u64 = report.pushed.iter().map(|(_, p)| p.copied).sum();
        let pushed_now = pushed_now.saturating_add(report.came_home.pushed.copied);
        if (rebuilt_now > 0 || pushed_now > 0) && !self.repairing.swap(true, Ordering::Relaxed) {
            super::status::status_event(
                azlin_proto::events::EventKind::RepairStarted,
                format!(
                    "a repair started: {rebuilt_now} shards rebuilt and {pushed_now} moved by its first pass"
                ),
            );
        }
        if rebuilt_now > 0 || pushed_now > 0 {
            // every repair reaches node_events, not only the log
            super::status::status_event(
                azlin_proto::events::EventKind::PgRepair,
                format!(
                    "a repair pass rebuilt {rebuilt_now} shards in {} groups and moved \
                     {pushed_now} to their homes",
                    report.healed.iter().filter(|(_, h)| h.rebuilt > 0).count()
                ),
            );
        }
        // settled: no group needs a shard rebuilt or moved under this view. A group the survey
        // found uneven only for writes in flight counts as in place once its listing says so.
        let in_place = |pg: u32| {
            report
                .healed
                .iter()
                .find(|(p, _)| *p == pg)
                .is_some_and(|(_, h)| h.in_place())
        };
        // A shard of a saved file on one of this server's disks that belongs elsewhere holds it too, also when no
        // group of this server needs work: its group may be another server's, or no list of that
        // group names this disk. One example: a chunk lies 3 + 3 on two servers, because the third
        // was away. This server says "settled" and goes down for its update, and 3 are left. A
        // paused repair does not look at the disks, so it cannot say it either.
        let settled = !paused
            && surveyed_all
            && !self.stop.load(Ordering::Relaxed)
            && tasks.iter().all(|t| in_place(t.pg))
            && report.pushed.iter().all(|(_, p)| p.all_home(metadata));
        // A group that is only here because of such chunks needs no work either, and holds nobody.
        let priorities: HashMap<u32, Priority> = tasks.iter().map(|t| (t.pg, t.priority)).collect();
        let mut unsaved_chunks = 0u64;
        for (pg, h) in &report.healed {
            unsaved_chunks = unsaved_chunks.saturating_add(h.unsaved);
            let its = priorities.get(pg).filter(|_| h.only_unsaved());
            if let Some(groups) = its.and_then(|priority| backlog.get_mut(priority)) {
                *groups = groups.saturating_sub(1);
            }
        }
        backlog.retain(|_, groups| *groups > 0);
        let unsaved = report
            .pushed
            .iter()
            .fold(0u64, |sum, (_, p)| sum.saturating_add(p.unsaved));
        if unsaved > 0 {
            log::debug!(target: "azlin::pg_repair", "{unsaved} shards on substitutes belong to uploads without a commit: they stay, and nothing waits for them");
        }
        if settled {
            self.settled();
            self.keep(|k| k.settled_epoch = Some(view.epoch()));
            if self.repairing.swap(false, Ordering::Relaxed) {
                super::status::status_event(
                    azlin_proto::events::EventKind::RepairFinished,
                    format!(
                        "the repair finished: every group this server acts for is in place ({} shards repaired since the start)",
                        self.repaired.load(Ordering::Relaxed)
                    ),
                );
            }
        }
        report.busy = !settled && (rebuilt_now > 0 || pushed_now > 0)
            || look_again
            || self.stop.load(Ordering::Relaxed);
        let disks = self.disk_lines(members, &view, &entries, &groups);
        let bytes_left = missing_shards.saturating_mul(SHARD_BYTES);
        let rate = self.rate();
        let found = PgHealth {
            at: now,
            epoch: Some(view.epoch()),
            acting_pgs: u32::try_from(acting.len()).unwrap_or(u32::MAX),
            histogram,
            at_risk_since,
            lost_chunks: lost,
            may_come_back: short.may_come_back(),
            backlog,
            bytes_left,
            rate,
            eta_secs: eta_secs(bytes_left, rate),
            repaired: self.repaired.load(Ordering::Relaxed),
            bytes_moved: self.moved.load(Ordering::Relaxed),
            paused,
            survey_at: Some(now),
            settled,
            disks,
            in_flight: counted.in_flight,
            unsaved: counted.unsaved.max(unsaved_chunks),
            settled_epoch: self.kept.with(|k| k.settled_epoch),
            repair_order,
            away: table.mark(),
        };
        {
            let mut health = self.health.lock().unwrap_or_else(|p| p.into_inner());
            *health = found;
            *self.looked.lock().unwrap_or_else(|p| p.into_inner()) = (seen, Some(began));
        }
        if !self.stop.load(Ordering::Relaxed) {
            self.returns.pass_ended();
        }
        report.groups = groups;
        report
    }

    /// The check of sampled chunks (`azctl check`) under `map` at `now`, with the metadata's
    /// chunk lists and receipts where `catalog` has them.
    pub async fn check(
        &self,
        members: &Members,
        map: Arc<ClusterMap>,
        now: i64,
        req: &check::CheckRequest,
        catalog: Option<&dyn check::Catalog>,
    ) -> (Vec<azlin_proto::pghealth::ChunkCheck>, Vec<String>) {
        let own = self.own_liveness(
            &map,
            members.me,
            &members.store,
            azlin_proto::units::UnixSecs::new(now),
        );
        let entries = self.liveness_with(&own);
        let earlier = self
            .maps
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .1
            .clone();
        let view = view_of(map, members.me, entries, now, earlier, self.drain_advised()).await;
        check::check(members, &view, catalog, req).await
    }

    /// Where each shard of `chunk` lies as this server sees it: the map's home per position and
    /// the disk that holds a live copy, asked and not read (`POST /admin/pg/locate`).
    pub async fn locate(
        &self,
        members: &Members,
        map: Arc<ClusterMap>,
        now: i64,
        chunk: [u8; 16],
    ) -> azlin_proto::placement::locate::ChunkWhere {
        use azlin_proto::placement::locate::{ChunkWhere, ShardFound};
        use azlin_proto::placement::SHARDS;
        use azlin_proto::shard::Held;

        let own = self.own_liveness(
            &map,
            members.me,
            &members.store,
            azlin_proto::units::UnixSecs::new(now),
        );
        let entries = self.liveness_with(&own);
        let earlier = self
            .maps
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .1
            .clone();
        let view = View::build(
            map.clone(),
            members.me,
            &entries,
            azlin_proto::units::UnixSecs::new(now),
            &earlier,
            &self.drain_advised(),
        );
        let pg = azlin_proto::placement::pg_of(&chunk);
        let mut shards = Vec::with_capacity(SHARDS);
        let mut errors = Vec::new();
        for pos in 0..u8::try_from(SHARDS).unwrap_or(u8::MAX) {
            let key = ShardKey { pg, chunk, pos };
            let home = view.home(pg, usize::from(pos));
            let mut candidates: Vec<DiskId> = home.into_iter().collect();
            for d in view.holders(pg) {
                if Some(d) != home && !candidates.contains(&d) {
                    candidates.push(d);
                }
            }
            let mut found = ShardFound {
                pos,
                home,
                at: None,
                state: "missing".to_string(),
                len: None,
                written_at: None,
            };
            let mut unreachable = false;
            for d in candidates {
                if view.away.contains(&d) {
                    continue;
                }
                match members.peek(d, vec![key]).await {
                    Ok(held) => {
                        if let Some(Held::Live {
                            len, written_at, ..
                        }) = held.first()
                        {
                            found.at = Some(d);
                            found.len = Some(*len);
                            found.written_at = Some(azlin_proto::units::UnixSecs::new(*written_at));
                            found.state =
                                if Some(d) == home { "ok" } else { "substitute" }.to_string();
                            break;
                        }
                    }
                    Err(e) => {
                        unreachable = true;
                        errors.push(format!("position {pos}, disk {d}: {e}"));
                    }
                }
            }
            if found.at.is_none() && unreachable {
                found.state = "unreachable".to_string();
            }
            shards.push(found);
        }
        ChunkWhere {
            pg,
            chunk: azlin_proto::hex(&chunk),
            epoch: map.epoch,
            shards,
            errors,
        }
    }

    /// One line per disk the map lists for this server.
    fn disk_lines(
        &self,
        members: &Members,
        view: &View,
        entries: &[(Subject, Liveness)],
        groups: &[GroupState],
    ) -> Vec<DiskHealth> {
        let labels: HashMap<DiskId, String> = members
            .store
            .stats()
            .into_iter()
            .map(|s| (s.disk, s.label))
            .collect();
        let mut out = Vec::new();
        for (subject, live) in entries {
            let Subject::Disk(disk) = subject else {
                continue;
            };
            let condition = match live {
                Liveness::Up => DiskCondition::In,
                Liveness::Maintenance { .. } => DiskCondition::Compacting,
                Liveness::Down {
                    io_errors: true, ..
                } => DiskCondition::Failed,
                Liveness::Down { .. } => DiskCondition::Missing,
            };
            let rebuilding = groups
                .iter()
                .filter(|g| !g.clean)
                .filter(|g| (0..6).any(|p| view.home(g.pg, p) == Some(*disk)))
                .count();
            let scrubbed = members
                .store
                .paths(*disk)
                .map(|(dir, _)| self.scrub.get(*disk, &dir))
                .or_else(|| self.scrub.all().get(disk).cloned())
                .unwrap_or_default();
            out.push(DiskHealth {
                disk: *disk,
                label: labels
                    .get(disk)
                    .cloned()
                    .unwrap_or_else(|| format!("disk{disk}")),
                condition,
                light_scrub_at: scrubbed.light_done_at,
                deep_scrub_at: scrubbed.deep_done_at,
                deep_permille: scrubbed.deep_permille(),
                findings: scrubbed.findings,
                rebuilding_pgs: u32::try_from(rebuilding).unwrap_or(u32::MAX),
                compaction: self.compaction(*disk),
            });
        }
        out
    }
}

/// Does `work`, and goes on with `home` meanwhile. The one does not wait for the other: when `home` is over first,
/// only `work` is left, and when `work` is over the caller has its result and `home` goes on beside the next piece.
async fn beside<H: Future, T>(
    mut home: Pin<&mut MaybeDone<H>>,
    work: impl Future<Output = T>,
) -> T {
    let mut work = std::pin::pin!(work);
    std::future::poll_fn(|cx| {
        // drop: whether `home` is over is asked by the caller, who holds it and takes its result
        let _ = home.as_mut().poll(cx);
        work.as_mut().poll(cx)
    })
    .await
}

/// The groups of a pass's ordered tasks, split where the priority changes: the pass heals each
/// class to the end before it starts the next.
pub fn by_priority(tasks: &[Task]) -> Vec<Vec<u32>> {
    let mut out: Vec<(Priority, Vec<u32>)> = Vec::new();
    for t in tasks {
        match out.last_mut() {
            Some((p, pgs)) if *p == t.priority => pgs.push(t.pg),
            _ => out.push((t.priority, vec![t.pg])),
        }
    }
    out.into_iter().map(|(_, pgs)| pgs).collect()
}

/// This server's id in the map: its node id.
pub fn my_server(node: &Node) -> Option<ServerId> {
    u32::try_from(node.node_id).ok()
}

/// [`View::build`] for the async code, on the blocking pool. Placing every group of a map, and
/// of the epochs before it, is CPU work of up to seconds (a big map, a debug build); on a runtime
/// worker it would hold up every request that worker serves, the node's `/health` included.
pub(crate) async fn view_of(
    map: Arc<ClusterMap>,
    me: ServerId,
    entries: Vec<(Subject, Liveness)>,
    now: i64,
    earlier: Vec<Arc<ClusterMap>>,
    draining: BTreeSet<DiskId>,
) -> View {
    let build = move || {
        View::build(
            map,
            me,
            &entries,
            azlin_proto::units::UnixSecs::new(now),
            &earlier,
            &draining,
        )
    };
    match tokio::task::spawn_blocking(build).await {
        Ok(view) => view,
        // a panic in the placement code stays the caller's panic
        Err(e) => std::panic::resume_unwind(e.into_panic()),
    }
}

/// How often a server repeats its drain advice although it did not change: a leader that lost
/// the entry with a snapshot it did not take, or a group that did not read it then, gets it again.
const DRAIN_ADVICE_AGAIN_SECS: i64 = 600;

/// The engine's loop on a node: a pass every 30 seconds, every 5 while work is left, at once
/// when kicked, also by a disk or a server that serves again ([`PgEngine::saw_away`]). It waits
/// until the shard disks are open and a map names them.
pub async fn run(node: Arc<Node>) {
    node.pg
        .set_catalog(Arc::new(crate::s3d::placed::MetaCatalog::new(&node)));
    // the first pass and the first drain advice wait until the placed storage is decided and the
    // cluster's liveness is in: before the liveness overlay the pass took every other server's
    // disks as up. The advice waits for the disks' first look too (below)
    let _observed: crate::s3d::startup::Observed = node.startup.observed().await;
    let mut last_requests = node.stats.requests.load(Ordering::Relaxed);
    let mut last_active_at = 0i64;
    let mut wait = Duration::from_secs(30);
    // the drain advice this server's report last committed, and when
    let mut advice_sent: Option<(BTreeSet<DiskId>, i64)> = None;
    // the servers' committed drain advice as last read
    let mut shared: BTreeSet<DiskId> = BTreeSet::new();
    loop {
        // a read that took out a bad shard wakes the engine too
        let damaged = async {
            match node.shards.get() {
                Some(svc) => svc.store.damaged.notified().await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            _ = node.pg.kick.notified() => {}
            _ = damaged => {}
            _ = tokio::time::sleep(wait) => {}
        }
        wait = Duration::from_secs(30);
        if node.draining.load(Ordering::Relaxed) {
            continue;
        }
        let Some(svc) = node.shards.get() else {
            continue;
        };
        let Some(current) = node.control.map().and_then(|m| m.current()) else {
            continue;
        };
        let Some(me) = my_server(&node) else {
            continue;
        };
        let t = now();
        let requests = node.stats.requests.load(Ordering::Relaxed);
        if requests != last_requests {
            last_requests = requests;
            last_active_at = t;
        }
        node.pg
            .budgets
            .set_active(t.saturating_sub(last_active_at) < 60);
        // the disk monitor's drain advice acts at once: the engine and the writers treat those
        // disks as draining, the signed map follows at the operator's next session. Every
        // server's advice goes through the metadata group (R07), so the groups another server
        // acts for move off an advised disk too; a group not reading the entry yet (protocol 3:
        // a release before it) keeps the advice local until every member runs one.
        let advised = node.disklife.drain_advised();
        let due = drain_advice_due(&node.startup, &advised, advice_sent.as_ref(), t);
        if due {
            let req = azlin_proto::raft::RaftRequest::DrainAdvice {
                reporter: me,
                at: 0,
                disks: advised.iter().copied().collect(),
            };
            match node.propose(req).await {
                Ok(_) => advice_sent = Some((advised.clone(), t)),
                Err(e) => log::debug!(target: "azlin::liveness", "drain advice: {e}"),
            }
        }
        match node.sm.read(|db| db.drain_advice()).await {
            Read::Found(d) => shared = d,
            Read::Absent => shared.clear(),
            // unread: the advice read last stays, never forgotten (writers would place on the
            // advised disks again)
            Read::Failed(e) => {
                log::warn!(target: "azlin::liveness", "the drain advice does not read ({e}); the last one read stays")
            }
        }
        let draining: BTreeSet<DiskId> = advised.union(&shared).copied().collect();
        node.pg.set_drain_advised(draining.clone());
        node.maps.set_draining(draining);
        // what the other servers' disks, the servers and the datacenters are, as committed
        // (the liveness loop's last read of the group's table)
        let seen = node.pg.seen();
        node.pg.set_cluster_view(node.maps.cluster_view());
        let map = node.pg.map_arc(&current.map);
        let members = Members::new(svc.store.clone(), Some(node.cluster.clone()), &map, me);
        let report = node.pg.pass(&members, map, t, seen).await;
        if report.busy {
            wait = Duration::from_secs(5);
        }
        // chunks below 4 of 6 come back from the off-site copy; the next pass sees them whole
        if !report.lost.is_empty() && !node.pg.paused(t) {
            let back = super::offsite::repair_lost(&node, &report.lost).await;
            if back > 0 {
                wait = Duration::from_secs(5);
            }
        }
    }
}

/// Whether this server's drain advice (`advised`) goes to the group at `now`, the last one sent
/// being `sent` (with when): only after the disk monitor's first good look, since a report replaces
/// this server's advice in the group and an empty one before the look withdrew it cluster-wide
/// (K4-8); then when it changed, and every [`DRAIN_ADVICE_AGAIN_SECS`] anyway.
pub(crate) fn drain_advice_due(
    startup: &crate::s3d::startup::Startup,
    advised: &BTreeSet<DiskId>,
    sent: Option<&(BTreeSet<DiskId>, i64)>,
    now: i64,
) -> bool {
    startup.disks_looked()
        && sent.is_none_or(|(was, at)| {
            was != advised || now.saturating_sub(*at) >= DRAIN_ADVICE_AGAIN_SECS
        })
}

/// How often every shard disk is probed.
const PROBE_EVERY: Duration = Duration::from_secs(15);
/// How long one probe of a disk may take before the disk counts as not answering. Far above any
/// read a working disk makes under load, far below what a user waits for.
const PROBE_WAIT: Duration = Duration::from_secs(20);

/// The disks' liveness probe: every 15 seconds each shard disk reads one page from the device
/// ([`ShardStore::probe`](crate::s3d::store::shard::ShardStore::probe)). A disk that fails it is
/// failed like one whose write failed, so a disk that dies while idle is out within seconds
/// instead of at its next write: the overlay takes it out at once and its groups heal elsewhere.
/// Whenever the set of failed disks grows (by a probe or a write), the running pass stops, so the
/// groups the new failure leaves at 4 of 6 come first.
pub async fn probe_loop(node: Arc<Node>) {
    let mut failed_before: BTreeSet<DiskId> = BTreeSet::new();
    loop {
        tokio::time::sleep(PROBE_EVERY).await;
        if node.draining.load(Ordering::Relaxed) {
            continue;
        }
        let Some(svc) = node.shards.get() else {
            continue;
        };
        svc.store.probe(PROBE_WAIT).await;
        let failed: BTreeSet<DiskId> = svc
            .store
            .stats()
            .into_iter()
            .filter(|s| s.failed)
            .map(|s| s.disk)
            .collect();
        if !failed.is_subset(&failed_before) {
            node.pg.interrupt();
        }
        failed_before = failed;
    }
}

/// How often the scrub takes its next step on each disk.
const SCRUB_PACE: Duration = Duration::from_secs(10);
/// The scrub waits for a repair only while the repair gets somewhere: once it has rebuilt or
/// moved nothing for this long, its groups no longer hold the scrub and the audit back.
const SCRUB_YIELDS_SECS: i64 = 15 * 60;

/// Whether the scrub waits for the repair at `now`: groups at 4 or 5 of 6 wait for their rebuild
/// (`backlog`), and the repair rebuilt or moved a shard at `progress_at` (none since start: not
/// yet), within [`SCRUB_YIELDS_SECS`]. Lost groups (only the off-site copy can help) never hold
/// the scrub, and neither do groups whose repair is stuck (a full home, a home that cannot be
/// listed): bit rot on the server's other disks would go unseen meanwhile.
pub fn scrub_waits(backlog: &BTreeMap<Priority, u64>, progress_at: Option<i64>, now: i64) -> bool {
    let repairing = backlog
        .iter()
        .any(|(p, n)| *n > 0 && matches!(p, Priority::Critical | Priority::Degraded));
    repairing && progress_at.is_some_and(|t| now.saturating_sub(t) < SCRUB_YIELDS_SECS)
}
/// The codeword audit checks this many sampled chunks an hour (node_config `pg_audit_per_hour`).
const AUDIT_PER_HOUR: u32 = 32;

/// One hour's codeword audit: the check of a sample of chunks, read whole where they lie;
/// what it finds wrong it replaces, and a chunk that fails is an event.
async fn audit(node: &Arc<Node>, svc: &crate::s3d::cluster::shards::ShardService) {
    let Some(current) = node.control.map().and_then(|m| m.current()) else {
        return;
    };
    let Some(me) = my_server(node) else {
        return;
    };
    let sample = node
        .control
        .get()
        .config("pg_audit_per_hour")
        .and_then(|v| v.trim().parse::<u32>().ok())
        .unwrap_or(AUDIT_PER_HOUR)
        .min(1000);
    if sample == 0 {
        return;
    }
    let map = node.pg.map_arc(&current.map);
    let members = Members::new(svc.store.clone(), Some(node.cluster.clone()), &map, me);
    let req = check::CheckRequest {
        sample: Some(sample),
        pg: None,
        deep: false,
    };
    let catalog = crate::s3d::placed::MetaCatalog::new(node);
    let (chunks, errors) = node
        .pg
        .check(&members, map, now(), &req, Some(&catalog))
        .await;
    let bad: Vec<String> = chunks
        .iter()
        .filter(|c| c.level() == azlin_proto::hwcheck::Level::Red)
        .map(|c| format!("{} (group {})", c.chunk, c.pg))
        .collect();
    let fixed: usize = chunks.iter().map(|c| c.fixed.len()).sum();
    if !bad.is_empty() {
        crate::event!(
            log::Level::Error,
            "codeword_audit",
            "the audit of {} chunks found {} that fail their codeword ({fixed} shards replaced): {}",
            chunks.len(),
            bad.len(),
            bad.iter().take(5).cloned().collect::<Vec<_>>().join(", ")
        );
    } else if let Some(e) = errors.first() {
        crate::event!(
            log::Level::Warn,
            "codeword_audit",
            "the audit of {} chunks met {} problems, among them: {e}",
            chunks.len(),
            errors.len()
        );
    } else {
        log::info!(target: "azlin::codeword_audit", "{} chunks verified", chunks.len());
    }
}

/// How often the codeword audit runs.
const AUDIT_EVERY: Secs = Secs::new(3600);

/// Whether an audit whose last run began at `last` is due at `now`.
fn audit_due(last: UnixSecs<NodeClock>, now: UnixSecs<NodeClock>) -> bool {
    last.get() <= 0 || now.since(last).is_none_or(|age| age >= AUDIT_EVERY)
}

/// What the loops of this module that run on a node - the scrubs' ([`scrub_loop`]) and the night
/// compaction's ([`compact::schedule_loop`]) - read of it, and nothing more: the node itself, or in the
/// tests a stage with a clock and a pace of its own, so the loops a node runs are the loops the tests
/// drive. They were tested through the helpers they call (`night_choice`, `Step::bad_needles`), and a
/// change that went back to the old call in the loop left every test green (X-DELTA-INTEGRITY3-10, -11).
pub trait PgHost: Send + Sync + 'static {
    /// The placement-group engine.
    fn pg(&self) -> &Arc<PgEngine>;
    /// The node drains (an upgrade, a shutdown): its background work stops.
    fn draining(&self) -> bool;
    /// The shard disks, once the node has them.
    fn store(&self) -> Option<Arc<ShardStore>>;
    /// The cluster map in force and this server's id in it, when the node has both.
    fn view(&self) -> Option<(Arc<ClusterMap>, ServerId)>;
    /// The night window of the compaction (`pg_compact_hours`, UTC hours); none when it is off.
    fn night(&self) -> Option<(u8, u8)>;
    /// The clock the loops read: the node's own, as unix seconds.
    fn now(&self) -> UnixSecs<NodeClock>;
    /// The wait before a loop's next pass: `base`.
    fn wait(&self, base: Duration) -> impl std::future::Future<Output = ()> + Send;
    /// The hour's codeword audit of what the node stores.
    fn audit(&self) -> impl std::future::Future<Output = ()> + Send;
    /// The scrub found `n` bad or unreadable needles on the disk `label`: one of the counts the
    /// drain rule reads.
    fn note_scrub_bad(&self, label: &str, n: u64);
    /// How long one pass of [`scrub_loop`] waits for the steps it started before it goes on without the
    /// slow ones, which run meanwhile and are counted when they end: the pace, [`SCRUB_PACE`].
    fn scrub_bound(&self) -> Duration {
        SCRUB_PACE
    }
}

impl PgHost for Node {
    fn pg(&self) -> &Arc<PgEngine> {
        &self.pg
    }

    fn draining(&self) -> bool {
        self.draining.load(Ordering::Relaxed)
    }

    fn store(&self) -> Option<Arc<ShardStore>> {
        self.shards.get().map(|svc| svc.store.clone())
    }

    fn view(&self) -> Option<(Arc<ClusterMap>, ServerId)> {
        let current = self.control.map().and_then(|m| m.current())?;
        Some((self.pg.map_arc(&current.map), my_server(self)?))
    }

    fn night(&self) -> Option<(u8, u8)> {
        compact::night(self)
    }

    fn now(&self) -> UnixSecs<NodeClock> {
        UnixSecs::new(now())
    }

    fn wait(&self, base: Duration) -> impl std::future::Future<Output = ()> + Send {
        tokio::time::sleep(base)
    }

    async fn audit(&self) {
        if let Some(svc) = self.shards.get() {
            audit(&self.self_arc(), svc).await;
        }
    }

    fn note_scrub_bad(&self, label: &str, n: u64) {
        self.disklife.note_scrub_bad(label, n);
    }
}

/// The scrubs' loop on a node: one volume per disk per step, all disks side by side, each within
/// its own disk's budget and at its own pace, and none while groups short of shards are being rebuilt
/// (repair goes first; [`scrub_waits`]). Once an hour it also audits a sample of codewords (all 6 shards of a
/// chunk against each other). The bad or unreadable needles a step finds, and the ones a compaction
/// took out of the disk's index (X-NODE3-L-2), are told to the node's record of the disk
/// ([`PgHost::note_scrub_bad`]): the count that drains a disk that cannot be read.
///
/// Each disk's step is a task of its own: a pass starts one on every disk that has none running and waits
/// for the ones it started ([`PgHost::scrub_bound`] at most), not for the slow ones of earlier passes. A
/// step with doubts - the needles a disk will not hand over, which a rotting disk has in every volume, and
/// the shards its reads met errors on - waits twice half a minute inside the policy of
/// [`crate::s3d::store::shard::volume::settle_unread`] and takes a minute or two; the pass joined every step,
/// so one such disk set the pace of all of them, one volume in 70 to 130 seconds, and the four weeks of the
/// deep scrub were gone for the healthy disks too (X-DELTA-NODE5-10). A step that ends later is counted at
/// the next pass, and its disk is stepped again then.
pub async fn scrub_loop<H: PgHost>(host: Arc<H>) {
    // the repair's count of shards rebuilt or moved, and when it last grew
    let mut repaired = host.pg().repaired.load(Ordering::Relaxed);
    let mut progress_at: Option<i64> = None;
    // the steps that have not ended: their tasks, and the disk each is for (a task that panics or is
    // cancelled gives its disk back too)
    let mut running: tokio::task::JoinSet<(DiskId, std::io::Result<scrub::Step>)> =
        tokio::task::JoinSet::new();
    let mut busy: BTreeMap<tokio::task::Id, DiskId> = BTreeMap::new();
    loop {
        host.wait(SCRUB_PACE).await;
        if host.draining() {
            continue;
        }
        let Some(store) = host.store() else {
            continue;
        };
        let pg = host.pg().clone();
        // what the steps that ended since the last pass did counts first, whatever this pass does
        while let Some(done) = running.try_join_next_with_id() {
            ended(&*host, &pg, &store, &mut busy, done);
        }
        let h = pg.health();
        let t = host.now().get();
        let repaired_now = pg.repaired.load(Ordering::Relaxed);
        if repaired_now != repaired {
            repaired = repaired_now;
            progress_at = Some(t);
        }
        if scrub_waits(&h.backlog, progress_at, t) && !pg.paused(t) {
            continue;
        }
        if pg.audit_due(UnixSecs::new(t)) {
            pg.audited(UnixSecs::new(t));
            host.audit().await;
        }
        let mut started: BTreeSet<tokio::task::Id> = BTreeSet::new();
        for disk in pg.serving_disks(&store).disks {
            if busy.values().any(|d| *d == disk) {
                // its last step is still running: one at a time, each at its own pace
                continue;
            }
            let (store, engine) = (store.clone(), pg.clone());
            let id = running
                .spawn(async move {
                    let r =
                        scrub::step(&store, &engine.scrub, engine.budgets.clone(), disk, t).await;
                    (disk, r)
                })
                .id();
            busy.insert(id, disk);
            started.insert(id);
        }
        // the steps this pass started end within the pace, or the pass goes on without them
        let waiting = async {
            while started.iter().any(|id| busy.contains_key(id)) {
                let Some(done) = running.join_next_with_id().await else {
                    break;
                };
                ended(&*host, &pg, &store, &mut busy, done);
            }
        };
        if tokio::time::timeout(host.scrub_bound(), waiting)
            .await
            .is_err()
        {
            log::debug!(
                target: "azlin::scrub",
                "{} scrub steps are still running; the pass goes on without them",
                busy.len()
            );
        }
    }
}

/// How the task of one scrub step ended: its id, the disk it was for and what the step found - or why the task
/// has nothing to say (it panicked, or was cancelled).
type StepEnd =
    Result<(tokio::task::Id, (DiskId, std::io::Result<scrub::Step>)), tokio::task::JoinError>;

/// A scrub step ended: what it did, counted. `done` is the end of its task; the disk it was for is free again.
fn ended<H: PgHost>(
    host: &H,
    pg: &PgEngine,
    store: &ShardStore,
    busy: &mut BTreeMap<tokio::task::Id, DiskId>,
    done: StepEnd,
) {
    match done {
        Ok((id, (disk, r))) => {
            busy.remove(&id);
            counted(host, pg, store, disk, r);
        }
        Err(e) => {
            // a step that panicked or was cancelled has nothing to count, and its disk is free again
            let disk = busy.remove(&e.id());
            crate::event!(
                log::Level::Error,
                "scrub",
                "disk {}: the scrub step stopped: {e}",
                disk.map_or_else(|| "?".to_string(), |d| d.to_string())
            );
        }
    }
}

/// What one scrub step of `disk` found, told to the node: the bad or unreadable needles (and what a compaction
/// took out of the disk since) count toward the disk's health, and a disk that gave shards up is repaired
/// now.
fn counted<H: PgHost>(
    host: &H,
    pg: &PgEngine,
    store: &ShardStore,
    disk: DiskId,
    r: std::io::Result<scrub::Step>,
) {
    // what a compaction took out of this disk since the last pass counts like what a step found
    let mut bad = pg.scrub.take_bad(disk);
    match r {
        Ok(s) => {
            // bad needles count toward the disk's health (its drain advice), and so do the
            // ones the disk would not hand over in any look - unlisted now, and rebuilt - so
            // that a disk that cannot be read is not left alone for ever (X-DELTA-NODE2-1,
            // X-DELTA-NODE3-1: `Step::bad_needles` is the one count)
            bad = bad.saturating_add(s.bad_needles());
            if s.forgotten > 0 || s.unlisted > 0 {
                pg.repair_now(None);
            }
        }
        // a disk taken out meanwhile (a compaction) has nothing to scrub
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => crate::event!(
            log::Level::Error,
            "scrub",
            "disk {disk}: the scrub step failed: {e}"
        ),
    }
    if bad > 0 {
        let label = store
            .stats()
            .into_iter()
            .find(|d| d.disk == disk)
            .map(|d| d.label);
        match label {
            Some(label) => host.note_scrub_bad(&label, bad),
            // not told: kept for the next pass, never dropped
            None => pg.scrub.note_bad(disk, bad),
        }
    }
}

impl PgEngine {
    /// The current map as a shared value, cloned only when its epoch changed.
    fn map_arc(&self, map: &ClusterMap) -> Arc<ClusterMap> {
        let m = self.maps.lock().unwrap_or_else(|p| p.into_inner());
        match &m.0 {
            Some(last) if last.epoch == map.epoch => last.clone(),
            _ => Arc::new(map.clone()),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;

#[cfg(test)]
mod outcome_tests;

#[cfg(test)]
mod short_test;

#[cfg(test)]
mod dispute_test;

#[cfg(test)]
mod settled_test;

#[cfg(test)]
#[path = "../review27/pg.rs"]
mod review27;
