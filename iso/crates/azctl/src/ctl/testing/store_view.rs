//! What the storage tests read from a v1 node and from Turso: the node's store status (features,
//! map epoch, placement-group health, disks, repair, the off-site copy), the events that must
//! reach `node_events` and the alerts the watcher opens. The chaos scenarios, the soak harness
//! and the invariants share these, so "no silent failure" is checked the same way everywhere.
//!
//! The node reports its v1 store under `store_v1` in `/admin/status`. A node without that object
//! runs the block store, and every v1 scenario is pending on it.

use std::collections::BTreeMap;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{json, Value};

use super::super::dev::DevNode;
use super::dev_helpers::{admin_json, DevView};

/// The features a v1 node reports in `store_v1.features`, each with the phase that builds it.
/// A scenario names the features it needs; it runs only on nodes that report all of them.
pub mod feature {
    /// The signed cluster map, read, verified and used for placement (P1).
    pub const PLACEMENT: &str = "placement";
    /// Shards in needle v2 with signed receipts and the shard RPCs (P2).
    pub const RECEIPTS: &str = "receipts";
    /// Mode (b): the S3 front codes 4+2, places, collects receipts, acks at 5 (P3).
    pub const INGEST: &str = "ingest";
    /// Upload sessions, idempotent commits and the receipt check at commit (P3).
    pub const SESSIONS: &str = "sessions";
    /// The off-site copier, its lag, ranged repair and restore (P3).
    pub const OFFSITE: &str = "offsite";
    /// The metadata group's log on the SSD with a second copy on an HDD (P3).
    pub const META_SSD: &str = "meta_ssd";
    /// PG states, recovery, backfill, substitutes, priorities and budgets (P4).
    pub const REPAIR: &str = "repair";
    /// Light and deep scrub and the codeword audit (P4).
    pub const SCRUB: &str = "scrub";
    /// `azctl check`: parity verified locally on sampled chunks (P4).
    pub const CHECK: &str = "check";
    /// Admission, burn-in, SMART monitoring and automatic draining (P5).
    pub const LIFECYCLE: &str = "lifecycle";
    /// Delete queues, the Bloom sweep and compaction of shards (P6).
    pub const GC: &str = "gc";
    /// Client-side coding (P7).
    pub const MODE_A: &str = "mode_a";
    /// More than one server: the growth stages, datacenters, the liveness overlay (P8).
    pub const MULTI_SERVER: &str = "multi_server";
    /// The metadata group's protections: a second synchronous copy of the Raft log, checksummed
    /// log entries, verified snapshots with fallback, SQLite integrity checks at start (P3).
    pub const META_PROTECT: &str = "meta_protect";
    /// The daily encrypted export of Turso and its restore (P3, metadata protection).
    pub const TURSO_EXPORT: &str = "turso_export";

    /// The phase that builds a feature, for the "pending" line of a scenario.
    pub fn phase(f: &str) -> &'static str {
        match f {
            PLACEMENT => "P1 placement",
            RECEIPTS => "P2 store v2",
            INGEST | SESSIONS | OFFSITE | META_SSD | META_PROTECT | TURSO_EXPORT => {
                "P3 metadata group + mode (b)"
            }
            REPAIR | SCRUB | CHECK => "P4 PG engine",
            LIFECYCLE => "P5 disk lifecycle",
            GC => "P6 garbage",
            MODE_A => "P7 mode (a)",
            MULTI_SERVER => "P8 growth",
            _ => "an unknown phase",
        }
    }
}

/// The `node_events.kind` values the v1 store must write for the faults the tests inject. A
/// fault that leaves none of its kinds in Turso failed silently.
pub mod kind {
    /// A disk's write or read failed and the disk was marked failed (exists today).
    pub const DISK_FAILED: &str = "disk_failed";
    /// A disk refused a write for space (exists today).
    pub const DISK_FULL: &str = "disk_full";
    /// A shard's bytes did not match its BLAKE3 on a read, a scrub or a check.
    pub const SHARD_CORRUPT: &str = "shard_corrupt";
    /// A shard a PG member should hold is not there.
    pub const SHARD_MISSING: &str = "shard_missing";
    /// A decoded chunk did not match its chunk BLAKE3 (wrong parity, a buggy writer).
    pub const CHUNK_MISMATCH: &str = "chunk_mismatch";
    /// A chunk has fewer than k shards anywhere: it needs the off-site copy.
    pub const CHUNK_LOST: &str = "chunk_lost";
    /// A PG dropped below 6 of 6 shards.
    pub const PG_DEGRADED: &str = "pg_degraded";
    /// Repair started and finished (exist today).
    pub const REPAIR_STARTED: &str = "repair_started";
    pub const REPAIR_FINISHED: &str = "repair_finished";
    /// A volume's torn tail was cut or the disk index was rebuilt at start.
    pub const STORE_RECOVERED: &str = "store_recovered";
    /// A receipt or a commit with receipts was refused (forged, replayed, wrong epoch or disk).
    pub const RECEIPT_REFUSED: &str = "receipt_refused";
    /// A map was refused as forged, older than the node's, forked or off the hash chain: the
    /// node logs it under `map_refused` and the watcher pages (`map-refused`); a lesser refusal
    /// (an unknown key, a bad body) is a `map` warning.
    pub const MAP_REFUSED: &str = "map_refused";
    /// The off-site copier failed to copy, or its lag passed the threshold.
    pub const OFFSITE_ERROR: &str = "offsite_error";
    pub const OFFSITE_LAG: &str = "offsite_lag";
    /// Chunks were restored from the off-site copy.
    pub const OFFSITE_REPAIR: &str = "offsite_repair";
    /// Admission refused a disk (SMR, SMART, not on the allow list).
    pub const DISK_REFUSED: &str = "disk_refused";
    /// A disk was drained automatically (SMART growth, read errors, scrub, latency).
    pub const DISK_DRAINING: &str = "disk_draining";
    /// A burn-in started, passed, failed (an error, with the reasons) or was refused.
    pub const BURNIN: &str = "burnin";
    /// The shard store left a disk out or gave it no shards (no valid burn-in marker of this
    /// node, a disk that would not open).
    pub const SHARD_DISK: &str = "shard_disk";
    /// The metadata group restored its log or state from the second copy or a snapshot.
    pub const META_RESTORED: &str = "meta_restored";
    /// A checksum, a snapshot's verification or SQLite's integrity check found metadata damage.
    pub const META_CORRUPT: &str = "meta_corrupt";
    /// A write was refused because the quota (stored bytes) would be exceeded.
    pub const QUOTA_REFUSED: &str = "quota_refused";
}

/// The `store_v1` object of `/admin/status`: the contract between the v1 node and its tests.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct StoreStatus {
    /// What this build of the store can do ([`feature`]).
    pub features: Vec<String>,
    /// The newest map epoch the node accepted.
    pub map_epoch: u64,
    /// PGs by the shards the worst chunk of each has: `"6"`, `"5"`, `"4"`, `"lost"` (below 4).
    pub pgs: BTreeMap<String, u64>,
    pub disks: Vec<DiskStatus>,
    pub repair: RepairStatus,
    pub offsite: Option<OffsiteStatus>,
    pub meta: MetaStatus,
}

/// Where the metadata group keeps its files on this node.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct MetaStatus {
    /// The directory of the Raft log and state on the SSD (the primary copy).
    pub primary: String,
    /// The synchronous second copy of the log (on an HDD at stage 0).
    pub copies: Vec<String>,
    /// The verified snapshots, newest first.
    pub snapshots: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct DiskStatus {
    /// The data directory's name (`azlin-data3`): what `/admin/fault` takes.
    pub label: String,
    /// The disk's id in the map, once it has one.
    pub id: Option<u32>,
    /// `new`, `burn-in`, `in`, `draining`, `out` (the map's state, or the overlay's).
    pub state: String,
    pub used: u64,
    pub total: u64,
    pub failed: bool,
    /// BLAKE3 (hex) of the canonical dump of the disk's shard index: equal before a loss and
    /// after the rebuild from the needles.
    pub index_digest: Option<String>,
    /// Shards on the disk.
    pub shards: u64,
    /// Why the disk takes no shards (no valid burn-in marker of this node); None when it does.
    pub burnin: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct RepairStatus {
    /// Chunks waiting for recovery or backfill.
    pub queued: u64,
    pub bytes_left: u64,
    pub running: bool,
    /// Background bytes per second over the last minute (the budget check).
    pub bytes_per_sec: u64,
    /// Bytes backfill and recovery wrote since the node started (the growth drill compares them
    /// with `map plan`).
    pub bytes_moved: u64,
    /// PGs below 5 of 6 for longer than the page threshold.
    pub pgs_at_4_over_1h: u64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct OffsiteStatus {
    /// Seconds between the newest commit and the newest copied one.
    pub lag_secs: i64,
    pub last_error: Option<String>,
    pub copied_objects: u64,
    pub target: String,
}

impl StoreStatus {
    pub fn has(&self, f: &str) -> bool {
        self.features.iter().any(|x| x == f)
    }

    /// PGs with `n` shards (`"6"`, `"5"`, `"4"`, `"lost"`).
    pub fn pgs_at(&self, n: &str) -> u64 {
        self.pgs.get(n).copied().unwrap_or(0)
    }

    /// PGs below 6 of 6.
    pub fn degraded(&self) -> u64 {
        self.pgs_at("5") + self.pgs_at("4") + self.pgs_at("lost")
    }

    pub fn labels(&self) -> Vec<String> {
        self.disks.iter().map(|d| d.label.clone()).collect()
    }

    pub fn disk(&self, label: &str) -> Option<&DiskStatus> {
        self.disks.iter().find(|d| d.label == label)
    }
}

/// The node's v1 store status; none when it runs the block store or does not answer.
pub async fn status(n: &DevNode) -> Option<StoreStatus> {
    let v = admin_json(n, "/admin/status").await;
    let s = v.get("store_v1")?;
    serde_json::from_value(s.clone()).ok()
}

/// Whether the environment runs the v1 store (its first node reports `store_v1`).
pub async fn is_v1(dev: &DevView) -> bool {
    match dev.nodes.first() {
        Some(n) => status(n).await.is_some(),
        None => false,
    }
}

/// The map a node holds, from `/admin/status` `cluster_map`: its epoch and hash, and whether the
/// node can use it (a verified map is installed).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct HeldMap {
    pub cluster: String,
    pub epoch: Option<u64>,
    pub hash: Option<String>,
    pub usable: bool,
}

pub async fn held_map(n: &DevNode) -> HeldMap {
    let v = admin_json(n, "/admin/status").await;
    v.get("cluster_map")
        .cloned()
        .and_then(|m| serde_json::from_value(m).ok())
        .unwrap_or_default()
}

/// The features of `needs` that some node of the environment does not report. A node that
/// holds a usable signed map has placement's map side even before it reports `store_v1`.
pub async fn missing_features(dev: &DevView, needs: &[&str]) -> Vec<String> {
    let mut missing = Vec::new();
    for n in &dev.nodes {
        let st = status(n).await.unwrap_or_default();
        let map = held_map(n).await;
        for f in needs {
            let has = st.has(f) || (*f == feature::PLACEMENT && map.usable);
            if !has && !missing.iter().any(|m: &String| m == f) {
                missing.push(f.to_string());
            }
        }
    }
    missing
}

/// The data disks of a node: from its store status, else its `azlin-data*` directories.
pub async fn disk_labels(n: &DevNode) -> Vec<String> {
    if let Some(st) = status(n).await {
        if !st.disks.is_empty() {
            return st.labels();
        }
    }
    let mut labels: Vec<String> = std::fs::read_dir(&n.dir)
        .map(|rd| {
            rd.flatten()
                .filter_map(|e| e.file_name().to_str().map(String::from))
                .filter(|name| name.starts_with("azlin-data"))
                .collect()
        })
        .unwrap_or_default();
    labels.sort_by_key(|l| {
        l.trim_start_matches("azlin-data")
            .parse::<u32>()
            .unwrap_or(u32::MAX)
    });
    labels
}

/// Sets one disk's fault through `/admin/fault`.
pub async fn disk_fault(n: &DevNode, label: &str, fault: Value) -> Result<(), String> {
    super::dev_helpers::set_fault(n, json!({"disk": label, "fault": fault})).await
}

/// Waits until no PG of any node is below `min` shards (6: fully healed) and none is lost.
pub async fn wait_pgs(dev: &DevView, min: u8, timeout: Duration) -> Result<String, String> {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let mut worst = Vec::new();
        let mut done = true;
        for n in &dev.nodes {
            let Some(st) = status(n).await else {
                done = false;
                worst.push(format!("{}: no store_v1 status", n.name));
                continue;
            };
            let below: u64 = match min {
                6 => st.degraded(),
                5 => st.pgs_at("4") + st.pgs_at("lost"),
                _ => st.pgs_at("lost"),
            };
            if below > 0 {
                done = false;
            }
            worst.push(format!("{}: {:?}", n.name, st.pgs));
        }
        if done {
            return Ok(worst.join("; "));
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(format!(
                "PGs below {min} of 6 after {} s: {}",
                timeout.as_secs(),
                worst.join("; ")
            ));
        }
        let _ = super::dev_helpers::kick_repair(dev).await;
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

/// One count of `node_events` rows of a kind since a time.
async fn events_since(dev: &DevView, kind: &str, since: i64) -> Result<i64, String> {
    let rows = dev
        .ctl()
        .rows(
            "select coalesce(sum(count), 0) as n from node_events where kind = ? and at >= ?",
            azlin_proto::args![kind, since],
        )
        .await
        .map_err(|e| e.to_string())?;
    Ok(rows
        .first()
        .and_then(|r| r.get("n"))
        .and_then(|v| v.parse().ok())
        .unwrap_or(0))
}

/// No silent failure: every kind in `kinds` has at least one `node_events` row since `since`.
/// The nodes ship events with their heartbeat, so this waits up to `timeout` for them.
pub async fn expect_events(
    dev: &DevView,
    since: i64,
    kinds: &[&str],
    timeout: Duration,
) -> Result<String, String> {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let mut seen = Vec::new();
        let mut missing = Vec::new();
        for k in kinds {
            let n = events_since(dev, k, since).await?;
            if n > 0 {
                seen.push(format!("{k}:{n}"));
            } else {
                missing.push(k.to_string());
            }
        }
        if missing.is_empty() {
            return Ok(if seen.is_empty() {
                "no events expected".into()
            } else {
                seen.join(" ")
            });
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(format!(
                "silent failure: no node_events of kind {} since {since} (seen: {})",
                missing.join(", "),
                seen.join(" ")
            ));
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

/// The ids of the alerts the watcher has open now (one run, nothing sent).
pub async fn open_alerts(dev: &DevView) -> Result<Vec<String>, String> {
    open_alerts_at(dev, azinit::util::now()).await
}

/// The ids of the alerts the watcher would have open at `now` (one run, nothing sent): a later
/// `now` shows what pages after a condition has held for an hour without waiting the hour. The
/// watcher reads the environment's Turso, the one `azctl` is configured for.
pub async fn open_alerts_at(_dev: &DevView, now: i64) -> Result<Vec<String>, String> {
    let ops = super::chaos::ops_for_dev().map_err(|e| e.to_string())?;
    let w = azlin_proto::watcher::run_once(&ops.ctl.client, now, Some(ops.down_secs))
        .await
        .map_err(|e| e.to_string())?;
    let mut ids: Vec<String> = w
        .opened
        .iter()
        .chain(&w.open)
        .map(|a| a.class.id().to_string())
        .collect();
    ids.sort();
    ids.dedup();
    Ok(ids)
}

/// The watcher opens an alert of class `id` within `timeout`.
pub async fn expect_alert(dev: &DevView, id: &str, timeout: Duration) -> Result<String, String> {
    if azlin_proto::alerts::Class::from_id(id).is_none() {
        return Err(format!(
            "the alert class {id} does not exist yet (azlin-proto alerts)"
        ));
    }
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let open = open_alerts(dev).await?;
        if open.iter().any(|a| a == id) {
            return Ok(format!("open: {}", open.join(", ")));
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(format!("no {id} alert; open: {}", open.join(", ")));
        }
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
}

/// No critical alert is open (a single, healed fault must not page).
pub async fn expect_no_page(dev: &DevView) -> Result<String, String> {
    let open = open_alerts(dev).await?;
    let critical: Vec<&String> = open
        .iter()
        .filter(|id| {
            azlin_proto::alerts::Class::from_id(id)
                .map(|c| c.rule().severity == azlin_proto::alerts::Severity::Critical)
                .unwrap_or(false)
        })
        .collect();
    if critical.is_empty() {
        Ok(format!("open: [{}]", open.join(", ")))
    } else {
        Err(format!("critical alerts open: {critical:?}"))
    }
}
