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
pub const AT_RISK_PAGE_SECS: i64 = 3600;
/// Every disk is read end to end and checked against its hashes this often.
pub const DEEP_SCRUB_SECS: i64 = 28 * 86_400;
/// A deep scrub older than this is reported: the 4 weeks plus a week of slack for busy disks.
pub const DEEP_SCRUB_LATE_SECS: i64 = 35 * 86_400;
/// A survey older than this cannot clear a disk for maintenance: something may have failed since.
pub const SURVEY_FRESH_SECS: i64 = 3600;
/// The off-site copy of the one-server stage may lag this much before it is an alert.
pub const OFFSITE_LAG_SECS: i64 = 3600;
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
        let _ = shards;
    }

    /// Adds another node's groups.
    pub fn merge(&mut self, other: &Histogram) {
        let _ = other;
    }

    /// Groups counted.
    pub fn total(&self) -> u64 {
        0
    }

    /// Groups whose worst chunk has fewer than `shards` shards.
    pub fn below(&self, shards: u8) -> u64 {
        let _ = shards;
        0
    }

    /// The fewest shards of any group counted; none when nothing was counted.
    pub fn worst(&self) -> Option<u8> {
        None
    }

    /// Every group counted has all 6 shards of every chunk.
    pub fn complete(&self) -> bool {
        true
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
        let _ = present;
        Priority::Scrub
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
        let _ = tasks;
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
    pub fn cost_us(&self, bytes: u64, seeks: u32) -> u64 {
        let _ = (bytes, seeks);
        0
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
        let _ = (now_us, cost_us, share_permille);
        0
    }
}

/// Seconds until `bytes_left` are done at `bytes_per_sec`, rounded up; none without a rate.
pub fn eta_secs(bytes_left: u64, bytes_per_sec: u64) -> Option<u64> {
        let _ = (bytes_left, bytes_per_sec);
    None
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
    survey_age_secs: Option<i64>,
) -> Result<(), String> {
        let _ = (disk, placements, unavailable, histogram, survey_age_secs);
    Ok(())
    }

/// Whether `now` (unix seconds, UTC) lies in the hours `from` .. `to` (the end hour excluded);
/// the window may wrap around midnight, and equal hours mean the whole day.
pub fn in_window(now: i64, from: u8, to: u8) -> bool {
        let _ = (now, from, to);
    false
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
    /// The receipts the metadata holds for the chunk name shards that are there.
    pub receipts_ok: Option<bool>,
    /// Shards the check found wrong and replaced with ones rebuilt from the others (by
    /// position), so a finding is repaired as it is found.
    #[serde(default)]
    pub fixed: Vec<u8>,
}

impl ChunkCheck {
    /// Shards read whole and intact.
    pub fn present(&self) -> u8 {
        0
    }

    /// Red when the chunk is short of 4 shards or anything disagrees, amber when a shard is
    /// missing, green when all 6 are there and agree.
    pub fn level(&self) -> Level {
        Level::Green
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
    /// Chunks found with fewer than 4 shards (lost here: only the off-site copy has them).
    pub lost_chunks: u64,
    /// Groups waiting for work, by priority.
    pub backlog: BTreeMap<Priority, u64>,
    /// Bytes still to copy or rebuild, and the rate of the last minute.
    pub bytes_left: u64,
    pub rate: u64,
    pub eta_secs: Option<u64>,
    /// Shards copied or rebuilt since the node started.
    pub repaired: u64,
    /// The operator paused repair (`azctl repair pause`).
    pub paused: bool,
    /// When the last survey of every acting group finished.
    pub survey_at: Option<i64>,
    /// Every acting group is whole and in place under the current epoch.
    pub settled: bool,
    pub disks: Vec<DiskHealth>,
}

/// One node's answer to `azctl check`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct NodeCheck {
    pub node: u64,
    pub name: String,
    /// The map epoch the node holds.
    pub epoch: Option<u64>,
    /// The sampled chunks.
    pub chunks: Vec<ChunkCheck>,
    pub health: PgHealth,
    /// What the node could not do (a placement group it could not list, ...).
    pub errors: Vec<String>,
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
    /// How far the off-site copy is behind; none when nothing reports it.
    pub offsite_lag_secs: Option<i64>,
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

/// The verdict of `azctl check`: one row per thing looked at, the worst row decides.
pub fn assess(input: &CheckInput) -> Assessment {
        let _ = input;
    Assessment { verdict: Level::Green, rows: Vec::new(), histogram: Histogram::default() }
    }

#[cfg(test)]
#[path = "tests/pghealth_tests.rs"]
mod tests;
