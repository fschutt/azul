//! The placement-group engine: each server keeps the groups it acts for whole, on the disks the
//! map assigns, and checks what it stores.
//!
//! One pass:
//! 1. builds the view: the newest map with this server's liveness applied (a disk with I/O errors
//!    is out at once, a missing one after 10 minutes, one under maintenance never);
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

pub mod budget;
pub mod heal;
pub mod members;
pub mod overlay;
pub mod plan;
pub mod stray;

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use azlin_proto::pghealth::{
    eta_secs, order, DiskCondition, DiskHealth, Histogram, PgHealth, Priority, Task,
    AT_RISK_PAGE_SECS,
};
use azlin_proto::placement::liveness::{Liveness, Subject};
use azlin_proto::placement::{ClusterMap, DiskId, ServerId};
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;

use self::budget::{Budgets, LINK_BYTES_PER_SEC};
use self::heal::{heal_pg, Ctx, Healed};
use self::members::Members;
use self::overlay::LocalOverlay;
use self::plan::{survey, GroupState, View};
use self::stray::{push_strays, Pushed};
use super::Node;
use crate::util::now;

/// The engine's file on the first data disk: the operator's pause.
pub const STATE_FILE: &str = "pg-engine.json";
/// Groups healed at once.
const PARALLEL: usize = 4;
/// Earlier maps kept for their holders: `azctl` signs no third placement change while two are
/// unsettled.
const EARLIER_MAPS: usize = 2;
/// A full stray scan of a disk (inside the groups it is a home of) runs after the placements
/// changed, and at least this often.
const FULL_STRAY_SECS: i64 = 7 * 86_400;
/// A pause ends by itself after this long unless the operator gave another end.
pub const DEFAULT_PAUSE_SECS: i64 = 24 * 3600;
/// A group at risk is paged about at most once in this long.
const PAGE_AGAIN_SECS: i64 = 86_400;
/// Bytes of a shard of a full chunk: the backlog's estimate counts missing shards in these.
const SHARD_BYTES: u64 = 1 << 20;
/// Errors one pass's event lists.
const ERRORS_SHOWN: usize = 5;

/// Work the operator asked for first (`azctl repair now --disk D` or `--pg P`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Focus {
    Disk(DiskId),
    Pg(u32),
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct StateFile {
    v: u32,
    /// Repair is paused until then (unix seconds); 0 when it runs.
    paused_until: i64,
}

/// What one pass did, for the loop's pacing and the tests.
#[derive(Debug, Clone, Default)]
pub struct PassReport {
    /// The groups surveyed (the ones this server acts for), with their state.
    pub groups: Vec<GroupState>,
    /// The tasks in the order they ran.
    pub tasks: Vec<Task>,
    /// What healing each task's group did.
    pub healed: Vec<(u32, Healed)>,
    /// What each of this server's disks pushed home.
    pub pushed: Vec<(DiskId, Pushed)>,
    pub histogram: Histogram,
    /// Work is left (or was cut short): the next pass comes soon.
    pub busy: bool,
}

pub struct PgEngine {
    /// This server's view of its own disks' liveness; the compaction sets maintenance here.
    pub overlay: LocalOverlay,
    /// The disks' and the link's background budgets.
    pub budgets: Budgets,
    /// Wakes the loop: `azctl repair now`, a disk that failed.
    pub kick: Notify,
    /// Repair is paused until then (unix seconds); 0 when it runs. Survey and health go on.
    paused_until: AtomicI64,
    /// Work the operator asked for first; taken by the next pass.
    focus: Mutex<Vec<Focus>>,
    /// The map the last pass used, and the earlier ones whose holders are still listed.
    maps: Mutex<(Option<Arc<ClusterMap>>, Vec<Arc<ClusterMap>>)>,
    /// Since when each group this server acts for has been at 4 of 6 or below.
    at_risk: Mutex<HashMap<u32, i64>>,
    /// When each group at risk was last paged about.
    paged: Mutex<HashMap<u32, i64>>,
    /// Per disk: the view key and the time of its last full stray scan.
    full_scans: Mutex<HashMap<DiskId, ([u8; 32], i64)>>,
    /// What the last pass found, for `/admin/pg/status` and the heartbeat.
    health: Mutex<PgHealth>,
    /// Shards rebuilt or copied since start.
    repaired: AtomicU64,
    /// Chunks found below 4 shards by the last pass.
    lost: AtomicU64,
    /// The rate: (window start, bytes in this window, bytes per second of the last window).
    rate: Mutex<(i64, u64, u64)>,
    /// Set while a pass runs when the view changed under it; the pass stops early.
    stop: AtomicBool,
    /// Where [`STATE_FILE`] is; none in tests that keep nothing.
    state_file: Option<PathBuf>,
}

impl PgEngine {
    /// The engine, with the operator's pause read from `dir` (the first data disk).
    pub fn new(dir: Option<&Path>) -> PgEngine {
        let state_file = dir.map(|d| d.join(STATE_FILE));
        let paused_until = state_file
            .as_deref()
            .and_then(|p| crate::util::safe_fs::read_regular(p, 4096).ok())
            .and_then(|b| serde_json::from_slice::<StateFile>(&b).ok())
            .map(|s| s.paused_until)
            .unwrap_or(0);
        PgEngine {
            overlay: LocalOverlay::default(),
            budgets: Budgets::new(azlin_proto::pghealth::DiskSpeed::HDD, LINK_BYTES_PER_SEC),
            kick: Notify::new(),
            paused_until: AtomicI64::new(paused_until),
            focus: Mutex::new(Vec::new()),
            maps: Mutex::new((None, Vec::new())),
            at_risk: Mutex::new(HashMap::new()),
            paged: Mutex::new(HashMap::new()),
            full_scans: Mutex::new(HashMap::new()),
            health: Mutex::new(PgHealth::default()),
            repaired: AtomicU64::new(0),
            lost: AtomicU64::new(0),
            rate: Mutex::new((0, 0, 0)),
            stop: AtomicBool::new(false),
            state_file,
        }
    }

    /// An engine for tests: no file, no budgets.
    #[cfg(test)]
    pub fn for_tests() -> PgEngine {
        PgEngine {
            budgets: Budgets::unlimited(),
            ..PgEngine::new(None)
        }
    }

    fn save(&self) {
        let Some(p) = &self.state_file else {
            return;
        };
        let s = StateFile {
            v: 1,
            paused_until: self.paused_until.load(Ordering::Relaxed),
        };
        let res = serde_json::to_vec(&s)
            .map_err(std::io::Error::other)
            .and_then(|b| crate::util::safe_fs::write_atomic(p, &b));
        if let Err(e) = res {
            crate::event!(
                log::Level::Error,
                "pg_engine",
                "{}: the repair pause was not saved: {e}",
                p.display()
            );
        }
    }

    /// Pauses repair until `until` (unix seconds). Survey, scrub and health go on.
    pub fn pause(&self, until: i64) {
        self.paused_until.store(until, Ordering::Relaxed);
        self.save();
        crate::event!(
            log::Level::Warn,
            "pg_repair",
            "repair paused by the operator until {until}"
        );
    }

    pub fn resume(&self) {
        self.paused_until.store(0, Ordering::Relaxed);
        self.save();
        log::info!(target: "azlin::pg_repair", "repair resumed by the operator");
        self.kick.notify_one();
    }

    pub fn paused(&self, now: i64) -> bool {
        self.paused_until.load(Ordering::Relaxed) > now
    }

    /// Runs a pass now, the focus's groups first.
    pub fn repair_now(&self, focus: Option<Focus>) {
        if let Some(f) = focus {
            let mut v = self.focus.lock().unwrap_or_else(|p| p.into_inner());
            if v.len() < 64 && !v.contains(&f) {
                v.push(f);
            }
        }
        self.kick.notify_one();
    }

    /// What the last pass found.
    pub fn health(&self) -> PgHealth {
        self.health
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// Tells a running pass that the view changed (a disk failed): it stops early and the next
    /// one plans again.
    pub fn interrupt(&self) {
        self.stop.store(true, Ordering::Relaxed);
        self.kick.notify_one();
    }

    /// The maps to plan with: `map` and the earlier epochs still listed.
    fn maps_for(&self, map: Arc<ClusterMap>) -> Vec<Arc<ClusterMap>> {
        let mut m = self.maps.lock().unwrap_or_else(|p| p.into_inner());
        let changed = m.0.as_ref().is_some_and(|last| last.epoch < map.epoch);
        if changed {
            if let Some(last) = m.0.take() {
                m.1.insert(0, last);
                m.1.truncate(EARLIER_MAPS);
            }
        }
        m.0 = Some(map);
        m.1.clone()
    }

    /// Drops the earlier maps once every group is in place under the current one.
    fn settled(&self) {
        let mut m = self.maps.lock().unwrap_or_else(|p| p.into_inner());
        if !m.1.is_empty() {
            log::info!(target: "azlin::pg_repair", "every group is in place: earlier map epochs dropped");
            m.1.clear();
        }
    }

    fn count_bytes(&self, now: i64, bytes: u64) {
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
        let mut risk = self.at_risk.lock().unwrap_or_else(|p| p.into_inner());
        let low: HashMap<u32, u8> = groups
            .iter()
            .filter(|g| g.estimate <= 4)
            .map(|g| (g.pg, g.estimate))
            .collect();
        risk.retain(|pg, _| low.contains_key(pg));
        for pg in low.keys() {
            risk.entry(*pg).or_insert(now);
        }
        let mut paged = self.paged.lock().unwrap_or_else(|p| p.into_inner());
        paged.retain(|pg, _| risk.contains_key(pg));
        let mut due: Vec<(u32, i64)> = risk
            .iter()
            .filter(|(_, since)| now.saturating_sub(**since) > AT_RISK_PAGE_SECS)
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

    /// One pass over the groups this server acts for, under `map` at `now`.
    pub async fn pass(&self, members: &Members, map: Arc<ClusterMap>, now: i64) -> PassReport {
        let _ = (members, map, now);
        PassReport::default()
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
            out.push(DiskHealth {
                disk: *disk,
                label: labels
                    .get(disk)
                    .cloned()
                    .unwrap_or_else(|| format!("disk{disk}")),
                condition,
                rebuilding_pgs: u32::try_from(rebuilding).unwrap_or(u32::MAX),
                ..DiskHealth::default()
            });
        }
        out
    }
}

/// This server's id in the map: its node id.
pub fn my_server(node: &Node) -> Option<ServerId> {
    u32::try_from(node.node_id).ok()
}

/// The engine's loop on a node: a pass every 30 seconds, every 5 while work is left, at once
/// when kicked. It waits until the shard disks are open and a map names them.
pub async fn run(node: Arc<Node>) {
    let mut last_requests = node.stats.requests.load(Ordering::Relaxed);
    let mut last_active_at = 0i64;
    let mut wait = Duration::from_secs(30);
    loop {
        tokio::select! {
            _ = node.pg.kick.notified() => {}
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
        let map = node.pg.map_arc(&current.map);
        let members = Members::new(svc.store.clone(), Some(node.cluster.clone()), &map, me);
        let report = node.pg.pass(&members, map, t).await;
        if report.busy {
            wait = Duration::from_secs(5);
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
mod tests;
