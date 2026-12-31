//! The health of the placement groups, as the nodes' PG engine, `azctl check` and AzCtl see it.
//!
//! Every node repairs, backfills and scrubs the placement groups it acts for, and reports their
//! health in a [`PgHealth`]. The pieces here are the rules all three sides share, so they agree
//! on what "healthy" means:
//!
//! - [`Histogram`]: placement groups by the fewest shards any of their chunks has (6/6, 5/6, ...).
//! - [`Priority`] and [`order`]: least redundancy first, then the most bytes at risk.
//! - [`DiskSpeed`] and [`TimeBucket`]: background work pays in measured disk time (and link time),
//!   half of it while users are active, most of it when they are idle, so HDDs keep serving.
//! - [`may_start_maintenance`]: when a disk may leave service for a compaction.
//! - [`ChunkCheck`], [`NodeCheck`], [`assess`]: the operator's "is everything OK?" check, a
//!   green, amber or red verdict with its reasons, in the same rows as the configuration check.
//!
//! Everything here is pure: callers pass the time and the facts in.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::hwcheck::{row, worst, Level, Row};
use crate::placement::{DiskId, Placement, DATA_SHARDS, PG_COUNT, SHARDS};

/// A placement group at 4 of 6 for longer than this pages the operator (the user's rule).
pub const AT_RISK_PAGE_SECS: crate::units::Secs = crate::units::Secs::new(3600);
/// A node's survey of its groups older than this proves nothing about them now: `azctl check`
/// says so instead of reading the old histogram as today's (K5).
pub const SURVEY_STALE_SECS: crate::units::Secs = crate::units::Secs::mins(30);
/// Every disk is read end to end and checked against its hashes this often.
pub const DEEP_SCRUB_SECS: crate::units::Secs = crate::units::Secs::new(28 * 86_400);
/// A deep scrub older than this is reported: the 4 weeks plus a week of slack for busy disks.
pub const DEEP_SCRUB_LATE_SECS: crate::units::Secs = crate::units::Secs::new(35 * 86_400);
/// A survey older than this cannot clear a disk for maintenance: something may have failed since.
pub const SURVEY_FRESH_SECS: crate::units::Secs = crate::units::Secs::new(3600);
/// The off-site copy of the one-server stage may lag this much before it is an alert.
pub const OFFSITE_LAG_SECS: crate::units::Secs = crate::units::Secs::new(3600);
/// A sealed volume with more dead bytes than this (permille) is worth compacting.
pub const COMPACT_DEAD_PERMILLE: u32 = 300;
/// Background work's share of a disk's time while users are active.
pub const ACTIVE_SHARE_PERMILLE: u32 = 500;
/// Background work's share of a disk's time while users are idle.
pub const IDLE_SHARE_PERMILLE: u32 = 900;
/// The longest a [`TimeBucket`] asks a caller to wait at once; then it asks again, so a changed
/// share takes effect.
pub const MAX_WAIT_US: u64 = 60_000_000;

/// Placement groups by the fewest shards any of their chunks has: `pgs[i]` counts the groups
/// whose worst chunk has `i` of its 6 shards. An empty group counts as 6.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Histogram {
    pub pgs: [u64; SHARDS + 1],
}

impl Histogram {
    /// Counts one group whose worst chunk has `shards` shards (more than 6 counts as 6).
    pub fn add(&mut self, shards: u8) {
        let i = usize::from(shards).min(SHARDS);
        if let Some(c) = self.pgs.get_mut(i) {
            *c = c.saturating_add(1);
        }
    }

    /// Adds another node's groups.
    pub fn merge(&mut self, other: &Histogram) {
        for (a, b) in self.pgs.iter_mut().zip(other.pgs.iter()) {
            *a = a.saturating_add(*b);
        }
    }

    /// Groups counted.
    pub fn total(&self) -> u64 {
        self.pgs.iter().fold(0u64, |a, b| a.saturating_add(*b))
    }

    /// Groups whose worst chunk has fewer than `shards` shards.
    pub fn below(&self, shards: u8) -> u64 {
        self.pgs
            .iter()
            .take(usize::from(shards))
            .fold(0u64, |a, b| a.saturating_add(*b))
    }

    /// The fewest shards of any group counted; none when nothing was counted.
    pub fn worst(&self) -> Option<u8> {
        self.pgs.iter().position(|c| *c > 0).map(|i| i as u8)
    }

    /// Every group counted has all 6 shards of every chunk.
    pub fn complete(&self) -> bool {
        self.below(SHARDS as u8) == 0
    }
}

/// What a piece of background work is for, most urgent first: a chunk that lost data comes
/// before one at 4 of 6, which comes before one at 5 of 6, then substitutes going home, backfill
/// after a map change, balancing moves, scrub.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Priority {
    /// Fewer than 4 shards: not rebuildable from the cluster; the off-site copy has to help.
    Lost,
    /// 4 of 6: readable with no margin; rebuilt at once, and paged after an hour.
    Critical,
    /// 5 of 6.
    Degraded,
    /// Shards on substitutes whose home is back.
    Home,
    /// Shards whose home moved with a map change or a draining disk.
    Backfill,
    /// Moves for balance only.
    Balance,
    /// Checking what is there.
    Scrub,
}

impl Priority {
    /// The priority of repairing a group whose worst chunk has `present` shards; a whole group
    /// that still needs work (its shards are in the wrong place) is backfill.
    pub fn of_shards(present: u8) -> Priority {
        match present {
            0..=3 => Priority::Lost,
            4 => Priority::Critical,
            5 => Priority::Degraded,
            _ => Priority::Backfill,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Priority::Lost => "lost",
            Priority::Critical => "critical",
            Priority::Degraded => "degraded",
            Priority::Home => "home",
            Priority::Backfill => "backfill",
            Priority::Balance => "balance",
            Priority::Scrub => "scrub",
        }
    }
}

/// One placement group's work.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Task {
    pub pg: u32,
    pub priority: Priority,
    /// Bytes of the group's chunks at this priority: within a priority, more at risk goes first.
    pub bytes_at_risk: u64,
}

/// Sorts `tasks` into the order they run: priority, then bytes at risk (most first), then the
/// group number, so every node orders the same tasks the same way.
pub fn order(tasks: &mut [Task]) {
    tasks.sort_by(|a, b| {
        a.priority
            .cmp(&b.priority)
            .then(b.bytes_at_risk.cmp(&a.bytes_at_risk))
            .then(a.pg.cmp(&b.pg))
    });
}

/// What a disk (or a link) can do: its sequential rate and its random operations per second,
/// measured at burn-in. Background work is charged in this disk's time, not in a guessed number
/// of operations, so a disk slower than its datasheet is not overloaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiskSpeed {
    pub seq_bytes_per_sec: u64,
    pub iops: u32,
}

impl DiskSpeed {
    /// An enterprise HDD until its burn-in measured it: 150 MB/s, 120 random reads per second.
    pub const HDD: DiskSpeed = DiskSpeed {
        seq_bytes_per_sec: 150_000_000,
        iops: 120,
    };

    /// A network link: a rate and no seeks.
    pub fn link(bytes_per_sec: u64) -> DiskSpeed {
        DiskSpeed {
            seq_bytes_per_sec: bytes_per_sec,
            iops: 0,
        }
    }

    /// Microseconds of this disk's time for `seeks` random positionings and `bytes` transferred.
    /// A zero rate counts as 1 byte (or 1 seek) per second, so a broken measurement throttles
    /// hard instead of dividing by zero.
    pub fn cost_us(&self, bytes: crate::units::ByteSize, seeks: u32) -> u64 {
        let seek_us = if seeks == 0 {
            0
        } else {
            u64::from(seeks).saturating_mul(1_000_000) / u64::from(self.iops.max(1))
        };
        let transfer_us =
            u128::from(bytes.get()) * 1_000_000 / u128::from(self.seq_bytes_per_sec.max(1));
        seek_us.saturating_add(u64::try_from(transfer_us).unwrap_or(u64::MAX))
    }
}

/// A token bucket in microseconds of a disk's (or a link's) time. Work takes its cost at once;
/// the bucket refills at the background share of real time, up to `burst_us`. The answer is how
/// long to wait before the work may start, so a big piece of work waits once instead of being
/// starved by small ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimeBucket {
    /// Microseconds of disk time available; negative after work that has not been paid off.
    tokens_us: i64,
    /// When the bucket was last refilled, in the caller's microsecond clock.
    last_us: u64,
    /// The most time that can pile up while nothing runs.
    burst_us: u64,
}

impl TimeBucket {
    /// A full bucket of `burst_us`.
    pub fn new(burst_us: u64) -> TimeBucket {
        TimeBucket {
            tokens_us: i64::try_from(burst_us).unwrap_or(i64::MAX),
            last_us: 0,
            burst_us,
        }
    }

    /// Takes `cost_us` at `now_us` with background work allowed `share_permille` of the time,
    /// and returns the microseconds to wait first (at most [`MAX_WAIT_US`]; 0 to start now). A
    /// clock that goes back refills nothing.
    pub fn take(&mut self, now_us: u64, cost_us: u64, share_permille: u32) -> u64 {
        let share = u64::from(share_permille.clamp(1, 1000));
        let elapsed = now_us.saturating_sub(self.last_us);
        if now_us > self.last_us {
            self.last_us = now_us;
        }
        let refill = i64::try_from(elapsed.saturating_mul(share) / 1000).unwrap_or(i64::MAX);
        let burst = i64::try_from(self.burst_us).unwrap_or(i64::MAX);
        self.tokens_us = self.tokens_us.saturating_add(refill).min(burst);
        let cost = i64::try_from(cost_us).unwrap_or(i64::MAX);
        self.tokens_us = self.tokens_us.saturating_sub(cost);
        if self.tokens_us >= 0 {
            return 0;
        }
        let owed = self.tokens_us.unsigned_abs();
        (owed.saturating_mul(1000) / share).min(MAX_WAIT_US)
    }
}

/// Seconds until `bytes_left` are done at `bytes_per_sec`, rounded up; none without a rate.
pub fn eta_secs(bytes_left: u64, bytes_per_sec: u64) -> Option<crate::units::Secs> {
    if bytes_left == 0 {
        return Some(crate::units::Secs::ZERO);
    }
    if bytes_per_sec == 0 {
        return None;
    }
    Some(crate::units::Secs::new(bytes_left.div_ceil(bytes_per_sec)))
}

/// Whether `disk` may leave service for maintenance now. Its groups are then read from their
/// other shards (any 4) and their writes go to substitutes, so every one of them must be whole
/// (the last survey, at most [`SURVEY_FRESH_SECS`] old, found every group at 6 of 6) and no group
/// of the disk may have another disk away (down, out, failed or in maintenance): at most one disk
/// per group is away for planned work. The error says why not, in a sentence.
pub fn may_start_maintenance(
    disk: DiskId,
    placements: &[Placement],
    unavailable: &BTreeSet<DiskId>,
    histogram: &Histogram,
    survey_age_secs: Option<crate::units::Secs>,
) -> Result<(), String> {
    match survey_age_secs {
        None => return Err("no survey of the placement groups has finished yet".into()),
        Some(age) if age > SURVEY_FRESH_SECS => {
            return Err(format!(
                "the last survey of the placement groups is {} minutes old",
                age.get() / 60
            ))
        }
        Some(_) => {}
    }
    let below = histogram.below(SHARDS as u8);
    if below > 0 {
        return Err(format!(
            "{below} placement groups are below 6 of 6 shards: they are repaired first"
        ));
    }
    for (pg, p) in placements.iter().enumerate() {
        if !p.disks.contains(&disk) {
            continue;
        }
        if let Some(other) = p
            .disks
            .iter()
            .find(|d| **d != disk && unavailable.contains(d))
        {
            return Err(format!(
                "disk {other} is away and shares placement group {pg} with disk {disk}"
            ));
        }
    }
    Ok(())
}

/// Whether `now` (unix seconds, UTC) lies in the hours `from` .. `to` (the end hour excluded);
/// the window may wrap around midnight, and equal hours mean the whole day.
pub fn in_window(now: i64, from: u8, to: u8) -> bool {
    let hour = now.rem_euclid(86_400) / 3600;
    let (from, to) = (i64::from(from % 24), i64::from(to % 24));
    if from == to {
        return true;
    }
    if from < to {
        hour >= from && hour < to
    } else {
        hour >= from || hour < to
    }
}

/// What a check found for one shard of a sampled chunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ShardState {
    /// Read whole, its bytes match the BLAKE3 in its header, and its header agrees with the
    /// chunk's other shards.
    Ok,
    /// No disk asked holds it.
    Missing,
    /// Its bytes do not match its own hash.
    Corrupt,
    /// Its header names another chunk length, hash or code than the other shards.
    Mismatch,
    /// Its server did not answer.
    Unreachable,
    /// Its header on the disk names another epoch than the store recorded for it: the bytes there
    /// are not the write the store indexed (a shard placed under an epoch its group moved on from).
    Stale,
}

/// One shard of a sampled chunk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShardSeen {
    pub pos: u8,
    /// The disk it was read from (its home, or a substitute); none when no disk had it.
    pub disk: Option<DiskId>,
    pub state: ShardState,
}

/// What the check of one sampled chunk found. The node reads all 6 shards locally, checks each
/// against its own hash, recomputes the parity shards from the data shards and compares, and
/// checks the chunk's hash; no data travels to the operator's machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChunkCheck {
    pub pg: u32,
    /// The chunk id, hex.
    pub chunk: String,
    /// The 6 shards, by position.
    pub shards: Vec<ShardSeen>,
    /// The parity recomputed from the data matches every stored shard; none with fewer than 4.
    pub parity_ok: Option<bool>,
    /// The chunk rebuilt from its shards matches the BLAKE3 in their headers.
    pub chunk_hash_ok: Option<bool>,
    /// The chunk matches the object's chunk list (length and BLAKE3); none where the node has no
    /// metadata to compare with.
    pub catalog_ok: Option<bool>,
    /// Every shard read matches the receipt the metadata holds for it. A shard that is not there
    /// (a dead disk's) counts as missing in [`ChunkCheck::present`], not here.
    pub receipts_ok: Option<bool>,
    /// Shards the check found wrong and replaced with ones rebuilt from the others (by
    /// position), so a finding is repaired as it is found.
    #[serde(default)]
    pub fixed: Vec<u8>,
}

impl ChunkCheck {
    /// Shards read whole and intact.
    pub fn present(&self) -> u8 {
        let n = self
            .shards
            .iter()
            .filter(|s| s.state == ShardState::Ok)
            .count();
        u8::try_from(n).unwrap_or(u8::MAX)
    }

    /// Red when the chunk is short of 4 shards or anything disagrees, amber when a shard is
    /// missing, green when all 6 are there and agree.
    pub fn level(&self) -> Level {
        let wrong = [
            self.parity_ok,
            self.chunk_hash_ok,
            self.catalog_ok,
            self.receipts_ok,
        ]
        .contains(&Some(false));
        let present = usize::from(self.present());
        if wrong || present < DATA_SHARDS {
            Level::Red
        } else if present < SHARDS {
            Level::Amber
        } else {
            Level::Green
        }
    }
}

/// How one of a node's disks is doing, as the PG engine sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DiskCondition {
    /// Serving.
    #[default]
    In,
    /// A write or sync failed: it takes nothing more, and its shards are rebuilt elsewhere.
    Failed,
    /// The map lists it for this server, but it is not there (pulled, dead, not mounted).
    Missing,
    /// Taken out of service for a compaction: read via the other shards, written via
    /// substitutes, back when the job ends.
    Compacting,
}

/// A compaction's progress.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompactProgress {
    /// Of the live bytes the job started with.
    pub permille: u32,
    pub started_at: i64,
    /// `running`, `aborting`, `done`, `aborted` or `failed: <why>`.
    pub status: String,
}

/// One disk's line in a node's health.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DiskHealth {
    pub disk: DiskId,
    /// Its directory's name (`azlin-data3`).
    pub label: String,
    pub condition: DiskCondition,
    /// When the last light scrub (headers against the index) finished.
    pub light_scrub_at: Option<i64>,
    /// When the last deep scrub (every byte against its hash) finished.
    pub deep_scrub_at: Option<i64>,
    /// How far the running deep scrub is.
    pub deep_permille: u32,
    /// Bad shards the scrubs and checks found on it since the node started (each one repaired).
    pub findings: u64,
    /// Placement groups whose shards are being rebuilt onto it right now.
    pub rebuilding_pgs: u32,
    /// Its compaction, while one runs or after it ended.
    pub compaction: Option<CompactProgress>,
}

/// The most runs a [`PgHealth::repair_order`] keeps: the start of an episode shows its order, the
/// rest of a long one adds nothing a reader needs (a bound on what a heartbeat carries).
pub const MAX_REPAIR_RUNS: usize = 16;

/// Groups of one priority that a repair finished one after the other: one entry of
/// [`PgHealth::repair_order`], the log of the ORDER a pass healed its groups in (REVIEW28 C4-3: the
/// histogram is the state a pass FOUND, so no check could see an inverted order inside a pass).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepairRun {
    pub priority: Priority,
    /// The groups of the run that had a shard rebuilt.
    pub groups: u32,
    /// The shards those groups had rebuilt.
    pub shards: u64,
}

impl RepairRun {
    /// Adds a group that finished with `shards` rebuilt (none: nothing to record, the group was
    /// whole or only moved) at `priority` to `order`: it joins the last run when that has the same
    /// priority, else it opens a run of its own while there is room ([`MAX_REPAIR_RUNS`]; a full
    /// log keeps its first runs, which are the start of the order).
    pub fn push(order: &mut Vec<RepairRun>, priority: Priority, shards: u64) {
        if shards == 0 {
            return;
        }
        if let Some(run) = order.last_mut().filter(|r| r.priority == priority) {
            run.groups = run.groups.saturating_add(1);
            run.shards = run.shards.saturating_add(shards);
        } else if order.len() < MAX_REPAIR_RUNS {
            order.push(RepairRun {
                priority,
                groups: 1,
                shards,
            });
        }
    }
}

/// What a node's PG engine reports: in `/admin/pg/status`, in the heartbeat
/// (`node_status.pg_health`) and in each `azctl check`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PgHealth {
    /// When this was taken, unix seconds.
    pub at: i64,
    /// The map epoch the engine works under.
    pub epoch: Option<u64>,
    /// Placement groups this node acts for (repairs and reports).
    pub acting_pgs: u32,
    /// Those groups by their worst chunk.
    pub histogram: Histogram,
    /// The oldest time one of its groups fell to 4 of 6 (or below) and stayed there.
    pub at_risk_since: Option<i64>,
    /// Chunks with fewer than 4 shards that can be read now. An update waits while there is one.
    pub lost_chunks: u64,
    /// Of `lost_chunks`, those that come back with a server that is away, or of which nobody can say yet whether a
    /// server has the rest. The operator looks after the servers then, and gives nothing up. The others are lost here.
    #[serde(default)]
    pub may_come_back: u64,
    /// Groups waiting for work, by priority.
    pub backlog: BTreeMap<Priority, u64>,
    /// Bytes still to copy or rebuild, and the rate of the last minute.
    pub bytes_left: u64,
    pub rate: u64,
    pub eta_secs: Option<crate::units::Secs>,
    /// Shards copied or rebuilt since the node started.
    pub repaired: u64,
    /// Bytes of those shards: what the growth and drain drills compare with `map plan`'s
    /// estimate, and the Health page's progress. Absent from older nodes' reports.
    #[serde(default)]
    pub bytes_moved: u64,
    /// The operator paused repair (`azctl repair pause`).
    pub paused: bool,
    /// When the last survey of every acting group finished.
    pub survey_at: Option<i64>,
    /// Every acting group is whole and in place under the current epoch.
    pub settled: bool,
    pub disks: Vec<DiskHealth>,
    /// Chunks still being written (some shards missing, the newest moments old): their writer is
    /// still sending, so they are counted here and not against their group in the histogram.
    /// Absent from older nodes' reports.
    #[serde(default)]
    pub in_flight: u64,
    /// Chunks that are not whole at home and that no saved file has: somebody began an upload and did not end it. They
    /// are left out of the histogram and hold no update, so "6 of 6" does not speak of them. Absent from older nodes'
    /// reports.
    #[serde(default)]
    pub unsaved: u64,
    /// The newest map epoch under which every group this node acts for was whole and in place
    /// (none before the first settled pass): `azctl map apply` counts the epochs above it as
    /// unsettled. Absent from older nodes' reports.
    #[serde(default)]
    pub settled_epoch: Option<u64>,
    /// The groups of the newest repair, in the order their heals finished, as runs of one
    /// priority (at most [`MAX_REPAIR_RUNS`]). A repair is the stretch from the first pass that
    /// rebuilt a shard to the pass that settled; a later idle pass republishes it, so a reader
    /// after `settled` still sees it. Absent from older nodes' reports, and empty before any
    /// shard was rebuilt: a reader then has no order to judge, which is not a good order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub repair_order: Vec<RepairRun>,
    /// The last change of who is away that the last pass knew when it began. While another server names a newer one,
    /// `settled` here says nothing about what was written since. None before the first pass that knew who is away.
    #[serde(default)]
    pub away: Option<AwayMark>,
}

/// The last change of who is away that somebody knows: the place of its entry in the log of the metadata group. An entry
/// that says again what was known, like the report of a server that is up all the time, is no change. All servers read
/// the same number, so two of them can say whether they mean the same change.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct AwayMark(u64);

impl AwayMark {
    /// No disk and no server was ever away.
    pub const NEVER: AwayMark = AwayMark(0);

    #[must_use]
    pub const fn at(entry: u64) -> AwayMark {
        AwayMark(entry)
    }

    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// How old (or how far ahead) a server's PG report may be and still say whether it settled: an
/// older one says nothing about now. `azctl map apply` counts its servers' heartbeats by the same
/// bound.
pub const SETTLED_FRESH: crate::units::Secs = crate::cadence::SETTLED_FRESH;

impl PgHealth {
    /// The newest map epoch this report says its server settled under: `settled_epoch`, or for a
    /// report of a node from before it, the epoch it works under while settled.
    #[must_use]
    pub fn settled_through(&self) -> Option<u64> {
        self.settled_epoch
            .or(if self.settled { self.epoch } else { None })
    }
}

/// Whether one server has settled under map `epoch` at `now` (unix seconds, on the clock of the
/// report's `at`), by its PG engine's report `h` (none: it did not answer, or never reported): the
/// report is no older or further ahead than `fresh`, says every group it acts for is whole and in
/// place, and names `epoch` or a later one as settled. The one rule for the node's upgrade gate,
/// `azctl map apply` and `map progress`, the rebalance view and AzCtl's watch (ARCH27 K1-4, RF6:
/// "settled" was decided four ways, and a server that did not answer, had no report, or settled
/// under an older version counted as settled).
#[must_use]
pub fn settled_under(
    h: Option<&PgHealth>,
    epoch: u64,
    now: crate::units::UnixSecs,
    fresh: crate::units::Secs,
) -> bool {
    let Some(h) = h else {
        return false;
    };
    now.get().abs_diff(h.at) <= fresh.get()
        && h.settled
        && h.settled_through().is_some_and(|e| e >= epoch)
}

/// One node's answer to `azctl check`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct NodeCheck {
    pub node: u64,
    pub name: String,
    /// The map epoch the node holds.
    pub epoch: Option<u64>,
    /// The sampled chunks, those with a fault first.
    pub chunks: Vec<ChunkCheck>,
    /// So many more were checked and are fine. An answer has room for 1 MiB, and a deep check reads thousands of chunks.
    #[serde(default)]
    pub also_fine: u64,
    pub health: PgHealth,
    /// What the node could not do (a placement group it could not list, ...).
    pub errors: Vec<String>,
}

impl NodeCheck {
    /// How many chunks the node checked.
    #[must_use]
    pub fn checked(&self) -> u64 {
        self.also_fine.saturating_add(self.chunks.len() as u64)
    }
}

/// A disk's SMART warning, from the hourly `disk_health` rows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmartFlag {
    pub node: String,
    pub disk: String,
    pub level: Level,
    /// What is wrong, in words (`3 pending sectors`).
    pub what: String,
}

/// What `azctl check` gathered.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CheckInput {
    pub now: i64,
    /// The newest published map's epoch.
    pub published_epoch: Option<u64>,
    /// Servers in the map: one server is the stage that needs the off-site copy.
    pub servers: usize,
    pub nodes: Vec<NodeCheck>,
    /// Nodes of the map that did not answer.
    pub unreachable: Vec<String>,
    /// Each server's configuration check, by server name.
    pub config: Vec<(String, Vec<Row>)>,
    pub smart: Vec<SmartFlag>,
    /// Why the SMART snapshots could not be read (none: they were). A list that did not read is no
    /// list of no warnings: the row says it is unverified, never "no SMART warnings" (REVIEW28
    /// C2-19).
    pub smart_unread: Option<String>,
    /// How many disks' SMART snapshots the check read (the flags above are the ones among them that warn).
    /// Green needs evidence (X-AR3-N8): a read that found no disk at all is no reading, and an empty list of
    /// flags beside no disks was a green "No SMART warnings" about things nobody looked at.
    pub smart_disks: usize,
    /// Other things the command could not read (a server's configuration check), each in words:
    /// what could not be read is unverified, not healthy.
    pub unread: Vec<String>,
    /// How far the off-site copy is behind; none when nothing reports it.
    pub offsite_lag_secs: Option<crate::units::Secs>,
    /// How many versions the copier set aside, which the copy lacks; none when nothing reports it.
    pub offsite_unreadable: Option<u64>,
}

/// The verdict and its reasons.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Assessment {
    pub verdict: Level,
    pub rows: Vec<Row>,
    /// Every node's groups added up.
    pub histogram: Histogram,
}

fn minutes(secs: i64) -> String {
    let m = secs.max(0) / 60;
    if m >= 120 {
        format!("{} h", m / 60)
    } else {
        format!("{m} min")
    }
}

/// The few names a reason lists, then how many more.
fn some(items: &[String]) -> String {
    let shown: Vec<&str> = items.iter().take(5).map(String::as_str).collect();
    let more = items.len().saturating_sub(shown.len());
    if more > 0 {
        format!("{} and {more} more", shown.join(", "))
    } else {
        shown.join(", ")
    }
}

/// The time `h`'s node took its report, on its own clock: what the node's stamps are read
/// against. A report without one (from before the field), this computer's now.
fn node_now(input: &CheckInput, h: &PgHealth) -> i64 {
    if h.at > 0 {
        h.at
    } else {
        input.now
    }
}

/// The verdict of `azctl check`: one row per thing looked at, the worst row decides.
pub fn assess(input: &CheckInput) -> Assessment {
    let mut rows = Vec::new();
    let mut hist = Histogram::default();
    for n in &input.nodes {
        hist.merge(&n.health.histogram);
    }

    // the nodes that answered
    if input.unreachable.is_empty() {
        rows.push(row(
            "nodes",
            Level::Green,
            format!("{} nodes answered", input.nodes.len()),
            "Every server of the map took part in the check.",
            "",
        ));
    } else {
        rows.push(row(
            "nodes",
            Level::Red,
            format!("No answer from {}", some(&input.unreachable)),
            "Their disks could not be checked and their shards count as unreachable.",
            "Look at the node (`azctl status`, `azctl logs --node <name>`); a node down for an hour is rebuilt elsewhere.",
        ));
    }

    // K5: what a node could not check is no evidence of health (a group it could not list)
    let errors: Vec<String> = input
        .nodes
        .iter()
        .flat_map(|n| n.errors.iter().map(move |e| format!("{}: {e}", n.name)))
        .collect();
    if !errors.is_empty() {
        rows.push(row(
            "node_errors",
            Level::Amber,
            format!("{} thing(s) could not be checked: {}", errors.len(), some(&errors)),
            "A node could not list or read part of what the check covers: that part is unverified, not healthy.",
            "Run the check again; `azctl logs --node <name>` says why a node could not read.",
        ));
    }

    // K5: a histogram from a survey that is old, or never ran, says nothing about now. The survey's
    // stamp is the node's own, read against the time of the node's report on the node's clock, as
    // the at-risk and scrub rows read theirs (K8; REVIEW28 P2-13: against this computer's clock a
    // node 40 minutes behind was never green and one 2 hours ahead never stale)
    let stale: Vec<String> = input
        .nodes
        .iter()
        .filter(|n| {
            n.health.survey_at.is_none_or(|t| {
                node_now(input, &n.health).saturating_sub(t) > SURVEY_STALE_SECS.to_i64()
            })
        })
        .map(|n| match n.health.survey_at {
            Some(t) => format!(
                "{} ({} ago)",
                n.name,
                minutes(node_now(input, &n.health).saturating_sub(t))
            ),
            None => format!("{} (never)", n.name),
        })
        .collect();
    if !stale.is_empty() {
        rows.push(row(
            "survey",
            Level::Amber,
            format!("Not surveyed recently: {}", some(&stale)),
            "Their placement groups' counts are from an older survey, or none: the redundancy below is not known for now.",
            "A node surveys every few minutes; one that does not is stuck or starting (`azctl logs --node <name>`).",
        ));
    }

    // the sampled chunks
    let chunks: Vec<&ChunkCheck> = input.nodes.iter().flat_map(|n| n.chunks.iter()).collect();
    let checked: u64 = input.nodes.iter().map(NodeCheck::checked).sum();
    let red: Vec<String> = chunks
        .iter()
        .filter(|c| c.level() == Level::Red)
        .map(|c| format!("{} (PG {})", c.chunk, c.pg))
        .collect();
    let amber = chunks.iter().filter(|c| c.level() == Level::Amber).count();
    let fixed: usize = chunks.iter().map(|c| c.fixed.len()).sum();
    if !red.is_empty() {
        rows.push(row(
            "chunks",
            Level::Red,
            format!("{} of {checked} sampled chunks failed their check", red.len()),
            &format!("Short of 4 shards, or parity or hashes that do not match: {}.", some(&red)),
            "The node replaced the shards it could rebuild; run the check again. A chunk short of 4 shards comes back from the off-site copy.",
        ));
    } else if checked == 0 {
        // K5: no sample verifies nothing
        rows.push(row(
            "chunks",
            Level::Amber,
            "No chunk was sampled".to_string(),
            "No node read a chunk end to end: the cluster holds no data yet, or the nodes could not sample one.",
            "Run the check again (`azctl check --sample 20`) once objects are stored.",
        ));
    } else if amber > 0 || fixed > 0 {
        rows.push(row(
            "chunks",
            Level::Amber,
            format!(
                "{checked} sampled chunks verified, {amber} with a shard missing, {fixed} shards replaced"
            ),
            "Every chunk could be read and matched its hashes; the missing shards are being rebuilt.",
            "Nothing to do unless it stays: `azctl repair status` shows the backlog.",
        ));
    } else {
        rows.push(row(
            "chunks",
            Level::Green,
            format!(
                "{checked} sampled chunks verified: all 6 shards, parity and hashes match"
            ),
            "Each node read every shard of its samples, recomputed the parity and checked the chunk's hash.",
            "",
        ));
    }

    // redundancy per placement group
    let short: u64 = input.nodes.iter().map(|n| n.health.lost_chunks).sum();
    let back: u64 = input.nodes.iter().map(|n| n.health.may_come_back).sum();
    let lost = short.saturating_sub(back);
    // how long a group has been at risk: each node's stamp read on its own clock, against the
    // time that node took its report (ARCH27 K8 PATTERN: against this computer's now, a node
    // whose clock ran two hours behind paged at once, one ahead never did)
    let at_risk_age = input
        .nodes
        .iter()
        .filter_map(|n| {
            let since = n.health.at_risk_since?;
            Some(node_now(input, &n.health).saturating_sub(since))
        })
        .max();
    let gap = u64::from(PG_COUNT).saturating_sub(hist.total());
    let low4 = hist.below(5);
    let low5 = hist.below(6).saturating_sub(low4);
    let counts = format!(
        "6/6: {}, 5/6: {}, 4/6: {}, below: {}",
        hist.pgs[6],
        hist.pgs[5],
        hist.pgs[4],
        hist.below(4)
    );
    if lost == 0 && back > 0 {
        rows.push(row(
            "redundancy",
            Level::Red,
            format!("{back} chunks cannot be read now ({counts})"),
            "Fewer than 4 of their shards answer. The others are on a server that is away, or a server has not said whether it has them.",
            "Bring the servers and disks back that do not answer (`azctl servers`). Do not restore anything yet.",
        ));
    } else if lost > 0 || hist.below(4) > 0 {
        rows.push(row(
            "redundancy",
            Level::Red,
            format!("{lost} chunks have fewer than 4 shards ({counts})"),
            "These chunks cannot be rebuilt from the cluster.",
            "Restore them from the off-site copy (`azctl offsite repair`); check the disks that failed together.",
        ));
    } else if low4 > 0 {
        // K5: groups at 4 of 6 since a time nobody reported may be past the page already
        let since = at_risk_age;
        let level = match since {
            Some(s) if s <= AT_RISK_PAGE_SECS.to_i64() => Level::Amber,
            Some(_) | None => Level::Red,
        };
        let how_long = since.map_or_else(|| "an unknown time".to_string(), minutes);
        rows.push(row(
            "redundancy",
            level,
            format!("{low4} placement groups at 4 of 6 for {how_long} ({counts})"),
            "Readable, with no margin left: one more failure in them loses data. They are rebuilt first.",
            "Find the failed disks (`azctl disks`); keep the server running; after an hour the operator is paged.",
        ));
    } else if low5 > 0 {
        rows.push(row(
            "redundancy",
            Level::Amber,
            format!("{low5} placement groups at 5 of 6 ({counts})"),
            "Each can still lose one more shard; they are being rebuilt.",
            "Nothing to do unless it stays: `azctl repair status` shows the backlog.",
        ));
    } else if gap > 0 {
        rows.push(row(
            "redundancy",
            Level::Amber,
            format!("{gap} placement groups were not surveyed ({counts})"),
            "No node reported them yet: a node is starting, or the map changed a moment ago.",
            "Run the check again in a few minutes.",
        ));
    } else {
        rows.push(row(
            "redundancy",
            Level::Green,
            format!("Every placement group at 6 of 6 ({counts})"),
            "Every chunk has all 6 shards on the disks the map assigns.",
            "",
        ));
    }

    // map epochs
    let behind: Vec<String> = input
        .nodes
        .iter()
        .filter(|n| input.published_epoch.is_some() && n.epoch != input.published_epoch)
        .map(|n| {
            format!(
                "{} ({})",
                n.name,
                n.epoch
                    .map(|e| e.to_string())
                    .unwrap_or_else(|| "none".into())
            )
        })
        .collect();
    if behind.is_empty() {
        rows.push(row(
            "epochs",
            Level::Green,
            match input.published_epoch {
                Some(e) => format!("Every node holds map epoch {e}"),
                None => "No map is published yet".to_string(),
            },
            "All nodes place shards by the same map.",
            "",
        ));
    } else {
        rows.push(row(
            "epochs",
            Level::Amber,
            format!("Nodes on another map epoch: {}", some(&behind)),
            "A new epoch spreads with the next control poll (30 s); a node that stays behind cannot read Turso or refuses the map.",
            "`azctl map progress`; `azctl logs --node <name>` for map refusals.",
        ));
    }

    // receipts, only where a node could compare them
    let receipts: Vec<&ChunkCheck> = chunks
        .iter()
        .copied()
        .filter(|c| c.receipts_ok.is_some())
        .collect();
    if !receipts.is_empty() {
        let bad = receipts
            .iter()
            .filter(|c| c.receipts_ok == Some(false))
            .count();
        rows.push(row(
            "receipts",
            if bad > 0 { Level::Red } else { Level::Green },
            format!("{bad} of {} sampled chunks have a shard that differs from its receipt", receipts.len()),
            "The metadata holds a receipt (the BLAKE3 its write signed) for every shard of an object; a shard on a disk must still match it. Missing shards count in the groups' health.",
            "Run `azctl repair now --pg <pg>` for the groups named in the details.",
        ));
    }

    // repair
    let paused: Vec<String> = input
        .nodes
        .iter()
        .filter(|n| n.health.paused)
        .map(|n| n.name.clone())
        .collect();
    let left: u64 = input.nodes.iter().map(|n| n.health.bytes_left).sum();
    let rate: u64 = input.nodes.iter().map(|n| n.health.rate).sum();
    if !paused.is_empty() {
        rows.push(row(
            "repair",
            Level::Amber,
            format!("Repair is paused on {}", some(&paused)),
            "Missing shards are not rebuilt while it is paused.",
            "`azctl repair resume`",
        ));
    } else if left > 0 {
        let eta = eta_secs(left, rate)
            .map(|s| minutes(s.to_i64()))
            .unwrap_or_else(|| "unknown".into());
        rows.push(row(
            "repair",
            Level::Amber,
            format!("{} MB to copy or rebuild, done in {eta}", left / 1_000_000),
            "Repair and backfill run in the background within the disks' budgets.",
            "Nothing to do; `azctl repair status` shows the progress.",
        ));
    } else {
        rows.push(row(
            "repair",
            Level::Green,
            "Nothing to repair".to_string(),
            "No missing shards and no backfill waiting.",
            "",
        ));
    }

    // scrub coverage and findings
    let mut late = Vec::new();
    let mut findings = 0u64;
    for n in &input.nodes {
        for d in &n.health.disks {
            findings = findings.saturating_add(d.findings);
            let old = match d.deep_scrub_at {
                Some(t) => {
                    node_now(input, &n.health).saturating_sub(t) > DEEP_SCRUB_LATE_SECS.to_i64()
                }
                None => true,
            };
            if old && d.condition == DiskCondition::In {
                late.push(format!("{}/{}", n.name, d.label));
            }
        }
    }
    if !late.is_empty() || findings > 0 {
        rows.push(row(
            "scrub",
            Level::Amber,
            format!(
                "{} disks without a deep scrub in 5 weeks, {findings} bad shards found and repaired",
                late.len()
            ),
            &format!(
                "Every disk is read end to end every 4 weeks.{}",
                if late.is_empty() {
                    String::new()
                } else {
                    format!(" Late or never: {}.", some(&late))
                }
            ),
            "`azctl scrub start --disk <id> --deep`; many findings on one disk: look at its SMART values.",
        ));
    } else {
        rows.push(row(
            "scrub",
            Level::Green,
            "Every disk deep-scrubbed within 5 weeks, no findings".to_string(),
            "Each disk reads every shard against its hash every 4 weeks.",
            "",
        ));
    }

    // maintenance
    let compacting: Vec<String> = input
        .nodes
        .iter()
        .flat_map(|n| {
            n.health
                .disks
                .iter()
                .filter(|d| d.condition == DiskCondition::Compacting)
                .map(move |d| {
                    let pct = d.compaction.as_ref().map(|c| c.permille / 10).unwrap_or(0);
                    format!(
                        "{}/{} compacting: {pct} % - temporarily read via parity",
                        n.name, d.label
                    )
                })
        })
        .collect();
    if !compacting.is_empty() {
        rows.push(row(
            "maintenance",
            Level::Amber,
            some(&compacting),
            "A disk under compaction is out of service on purpose: its groups are read from their other shards and new shards go to substitutes until it is back.",
            "Nothing to do; `azctl disk compact <disk> --abort` returns it at once.",
        ));
    }

    // off-site copy (the one-server stage)
    if input.servers <= 1 {
        match input.offsite_lag_secs {
            Some(lag) if lag > OFFSITE_LAG_SECS => rows.push(row(
                "offsite",
                Level::Red,
                format!("The off-site copy is {} behind", minutes(lag.to_i64())),
                "On one server the off-site copy is what survives a lost server; a disaster now loses that much.",
                "`azctl offsite status`; check the target's reachability and space.",
            )),
            Some(lag) => rows.push(row(
                "offsite",
                Level::Green,
                format!("The off-site copy is {} behind", minutes(lag.to_i64())),
                "The copy follows the commits within minutes.",
                "",
            )),
            None => rows.push(row(
                "offsite",
                Level::Amber,
                "The off-site copy reports nothing".to_string(),
                "On one server the off-site copy is required; nothing reported its lag.",
                "`azctl offsite status`",
            )),
        }
    }

    // versions the copier set aside are not in the copy, however small its lag (REVIEW28 B4-3)
    if input.servers <= 1 {
        if let Some(n) = input.offsite_unreadable.filter(|n| *n > 0) {
            rows.push(row(
                "offsite-set-aside",
                Level::Amber,
                format!("{n} object(s) are not in the off-site copy"),
                "The copier set these versions aside (the target refuses them, or this server cannot read them); a restore would not bring them back.",
                "`azctl offsite status` says how many and why. A target that refuses big files needs another provider or a raised limit; a version this server cannot read is a lost chunk (`azctl offsite repair`).",
            ));
        }
    }

    // SMART
    let flagged: Vec<String> = input
        .smart
        .iter()
        .map(|f| format!("{}/{}: {}", f.node, f.disk, f.what))
        .collect();
    let smart_worst = input.smart.iter().map(|f| f.level).max();
    if let Some(why) = &input.smart_unread {
        // K5: a list that did not read says nothing: the snapshots may hold a disk that is dying
        rows.push(row(
            "smart",
            Level::Amber.max(smart_worst.unwrap_or(Level::Amber)),
            "SMART snapshots not read".to_string(),
            &format!("The hourly SMART snapshots could not be read ({why}): their warnings, if any, are unverified, not absent."),
            "Run the check again; `azctl disks` reads the same snapshots.",
        ));
    } else {
        match smart_worst {
            Some(level) => rows.push(row(
                "smart",
                level,
                format!("{} disks with SMART warnings", flagged.len()),
                &format!("{}.", some(&flagged)),
                "`azctl disks`; a disk whose defects grow is drained (`azctl disk state <id> draining`).",
            )),
            // no flag: Green only when some disk's snapshot was read and did not raise one
            None if input.smart_disks > 0 => rows.push(row(
                "smart",
                Level::Green,
                "No SMART warnings".to_string(),
                "The hourly SMART snapshots show no growing defects.",
                "`azctl disks`; a disk whose defects grow is drained (`azctl disk state <id> draining`).",
            )),
            None => rows.push(row(
                "smart",
                Level::Amber,
                "No SMART snapshot was read".to_string(),
                "No disk's hourly SMART snapshot reached the check: nothing is verified, not even that no disk warns.",
                "Run the check again; `azctl disks` reads the same snapshots, and each node's disk monitor writes them hourly.",
            )),
        }
    }
    if !input.unread.is_empty() {
        rows.push(row(
            "unread",
            Level::Amber,
            format!(
                "{} thing(s) could not be read: {}",
                input.unread.len(),
                some(&input.unread)
            ),
            "What the command could not read is unverified, not healthy.",
            "Run the check again; the line above names what failed.",
        ));
    }

    // the configuration of each server
    for (server, check) in &input.config {
        for r in check {
            rows.push(Row {
                id: format!("{server}/{}", r.id),
                ..r.clone()
            });
        }
    }

    Assessment {
        verdict: worst(&rows),
        rows,
        histogram: hist,
    }
}

#[cfg(test)]
#[path = "tests/pghealth_tests.rs"]
mod tests;
