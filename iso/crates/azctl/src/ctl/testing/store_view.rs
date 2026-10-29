//! What the storage tests read from a v1 node and from Turso: the node's store status (features,
//! map epoch, placement-group health, disks, repair, the off-site copy), the events that must
//! reach `node_events` and the alerts the watcher opens. The chaos scenarios, the soak harness
//! and the invariants share these, so "no silent failure" is checked the same way everywhere.
//!
//! The node reports its v1 store under `store_v1` in `/admin/status`. A node without that object
//! runs the block store, and every v1 scenario is pending on it.

use std::collections::BTreeMap;
use std::time::Duration;

use azlin_proto::disklife::{DiskRow, Lifecycle};
use azlin_proto::pghealth::PgHealth;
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
    /// The daily encrypted export of Turso and its restore (P3, metadata protection): azctl's
    /// `backup` command, which no node reports, so no scenario waits for it.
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
    /// A failed disk answered again on a rescan and was taken back under its map id.
    pub const DISK_RETURNED: &str = "disk_returned";
    /// A disk refused a write for space (exists today).
    pub const DISK_FULL: &str = "disk_full";
    // A value `a|b` means any of these kinds counts: the read path, the scrub and the check each
    // report a bad shard under their own kind.

    /// A shard's bytes did not match its BLAKE3 on a read, a scrub or a check.
    pub const SHARD_CORRUPT: &str = "shard_corrupt|scrub_finding|shard_wrong";
    /// A shard a PG member should hold is not there.
    pub const SHARD_MISSING: &str = "shard_missing|scrub_finding";
    /// A decoded chunk did not match its chunk BLAKE3 (wrong parity, a buggy writer): the check
    /// and the repair replace the shard that does not fit.
    pub const CHUNK_MISMATCH: &str = "chunk_mismatch|shard_wrong";
    /// A chunk has fewer than k shards anywhere: it needs the off-site copy.
    pub const CHUNK_LOST: &str = "chunk_lost|piece_lost";
    /// A PG dropped below 6 of 6 shards because a server or datacenter is away (the liveness
    /// overlay; a dead disk shows as `disk_failed`).
    pub const PG_DEGRADED: &str = "pg_degraded";
    /// PGs stayed at 4 of 6 or below for more than an hour (the PG engine; the watcher pages
    /// with `pg-at-risk`).
    pub const PG_AT_RISK: &str = "pg_at_risk";
    /// A repair pass started and finished (the old store's kinds, or the PG engine's).
    pub const REPAIR_STARTED: &str = "repair_started|pg_repair";
    pub const REPAIR_FINISHED: &str = "repair_finished|pg_repair";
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
    /// The copy's audit found objects the target lost or damaged (each written again).
    pub const OFFSITE_GAP: &str = "offsite_gap";
    /// Chunks were restored from the off-site copy.
    pub const OFFSITE_REPAIR: &str = "offsite_repair";
    /// Admission refused a disk (SMR, SMART, not on the allow list); the node's disk monitor
    /// reports a change of a disk's level or life under `disk`, and one that needs the operator
    /// under `disk_attention`.
    pub const DISK_REFUSED: &str = "disk_refused|disk_attention|disk";
    /// A disk was drained automatically (SMART growth, read errors, scrub, latency).
    pub const DISK_DRAINING: &str = "disk_draining|disk_attention|disk";
    /// A data disk needs the operator: it should drain, failed its burn-in, runs hot, or the map
    /// lets it in without this node's burn-in (the watcher's `disk-attention`).
    pub const DISK_ATTENTION: &str = "disk_attention";
    /// A maintenance compaction finished, stopped or could not bring its disk back.
    pub const COMPACTION: &str = "compaction";
    /// A burn-in started, passed, failed (an error, with the reasons) or was refused.
    pub const BURNIN: &str = "burnin";
    /// The shard store left a disk out or gave it no shards (no valid burn-in marker of this
    /// node, a disk that would not open).
    pub const SHARD_DISK: &str = "shard_disk";
    /// The metadata group restored its log or state from the second copy or a snapshot.
    pub const META_RESTORED: &str = "meta_restored";
    /// A checksum, a snapshot's verification or SQLite's integrity check found metadata damage.
    pub const META_CORRUPT: &str = "meta_corrupt";
    /// A write was refused because the quota (stored bytes) would be exceeded. No scenario
    /// checks it yet; it names the kind the contract fixes.
    #[allow(dead_code)]
    pub const QUOTA_REFUSED: &str = "quota_refused";
}

/// What the tests know about a node's v1 store, gathered from the node's reports: `store_v1` in
/// `/admin/status` (the map epoch, the shard disks, the metadata files), the PG engine's report,
/// the disk monitor's rows and the disks' usage.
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
    /// The directory of the Raft log, the state and the snapshots (on the SSD when there is one).
    pub primary: String,
    /// The directory of the log's synchronous second copy (on a data disk); none without an SSD.
    pub mirror: Option<String>,
    /// The log's copies as the node sees them.
    pub copies: Vec<LogCopy>,
    /// The newest verified snapshot and the one before it.
    pub snapshots: Snapshots,
}

/// One copy of the Raft log.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct LogCopy {
    pub name: String,
    /// Its `raft.db`.
    pub path: String,
    /// It failed and is left out until it is rebuilt.
    pub failed: bool,
    /// Writes it took (its generation).
    pub writes: Option<u64>,
    pub entries: Option<i64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Snapshots {
    pub current: Option<SnapshotInfo>,
    pub previous: Option<SnapshotInfo>,
}

/// A verified snapshot: its file in the snapshot directory, the log index it covers, its hash.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct SnapshotInfo {
    pub file: String,
    pub index: Option<u64>,
    pub blake3: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct DiskStatus {
    /// The data directory's name (`azlin-data3`): what `/admin/fault` takes.
    pub label: String,
    /// The disk's id in the map, once it has one.
    #[serde(alias = "disk")]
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
    /// The shard store counted `shards` itself; a node that does not count them leaves the count
    /// to the disk monitor's row.
    #[serde(skip)]
    pub counted: bool,
    /// Why the disk takes no shards (no valid burn-in marker of this node); None when it does.
    pub burnin: Option<String>,
    /// Shards written to it since the node started.
    pub puts: u64,
    /// It refused a write for space.
    pub full: bool,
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
    /// Shards copied or rebuilt since the node started: stands still while repair is paused.
    pub shards_repaired: u64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct OffsiteStatus {
    /// The age of the oldest version not copied yet; none before the copier's first round.
    pub lag_secs: Option<i64>,
    /// A version waits for the copier (none: the node cannot say). Exact where the lag is an
    /// age in whole seconds: a version written this second waits with a lag of 0.
    pub waiting: Option<bool>,
    /// Versions the copier set aside because their bytes did not read; each round tries them.
    pub unreadable: Option<u64>,
    pub last_error: Option<String>,
    pub copied_objects: Option<u64>,
    pub copied_bytes: Option<u64>,
    /// The newest Raft snapshot in the copy.
    pub snapshot_index: Option<u64>,
    /// The copy's base URL; none when no copy is configured.
    pub target: Option<String>,
    /// A restore from the copy: running, or how it ended.
    pub restore: Option<Value>,
    /// The audit of the copy: whether a pass runs, and the last one (its counts and gaps).
    pub audit: Option<Value>,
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

/// The node's v1 store status; none when it runs the block store or does not answer. Each
/// part comes from the report that has it, so a phase's scenarios run as soon as its part exists.
pub async fn status(n: &DevNode) -> Option<StoreStatus> {
    let all = admin_json(n, "/admin/status").await;
    let v1 = all.get("store_v1").filter(|v| v.is_object());
    let pg = pg_health(n).await;
    if v1.is_none() && pg.is_none() {
        return None;
    }
    let mut st = v1.map(from_store_v1).unwrap_or_default();
    if let Some(h) = &pg {
        with_pg_health(&mut st, h, azinit::util::now());
    }
    let life = admin_json(n, "/admin/disks/life").await;
    let rows: Vec<DiskRow> = life
        .get("disks")
        .and_then(|d| serde_json::from_value(d.clone()).ok())
        .unwrap_or_default();
    let usage = admin_json(n, "/admin/disks").await;
    with_disks(&mut st, &rows, &usage["disks"]);
    Some(st)
}

/// One field of a report, its default when it is missing or has another shape, so one changed
/// field does not hide the others.
fn field<T: serde::de::DeserializeOwned + Default>(v: &Value, key: &str) -> T {
    v.get(key)
        .cloned()
        .and_then(|x| serde_json::from_value(x).ok())
        .unwrap_or_default()
}

fn add_feature(st: &mut StoreStatus, f: &str) {
    if !st.has(f) {
        st.features.push(f.to_string());
    }
}

/// The `store_v1` object, field by field. Placed storage that is on stands for the shard store,
/// mode (b) and its sessions; a mirrored log or a verified snapshot for the metadata
/// protections.
pub fn from_store_v1(v: &Value) -> StoreStatus {
    let mut st = StoreStatus {
        features: field(v, "features"),
        map_epoch: v["map_epoch"].as_u64().unwrap_or(0),
        pgs: field(v, "pgs"),
        disks: v["disks"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|d| {
                        let mut disk: DiskStatus = serde_json::from_value(d.clone()).ok()?;
                        disk.counted = d.get("shards").is_some_and(Value::is_u64);
                        Some(disk)
                    })
                    .collect()
            })
            .unwrap_or_default(),
        repair: field(v, "repair"),
        offsite: field(v, "offsite"),
        meta: field(v, "meta"),
    };
    if v["placed"].as_bool().unwrap_or(false) {
        // placed storage takes servers in by the map: every server of a map without named voters
        // votes in the metadata group, a new one is added by its leader
        for f in [
            feature::RECEIPTS,
            feature::INGEST,
            feature::SESSIONS,
            feature::MULTI_SERVER,
        ] {
            add_feature(&mut st, f);
        }
    }
    if st.meta.mirror.is_some() {
        add_feature(&mut st, feature::META_SSD);
    }
    if !st.meta.copies.is_empty() || st.meta.snapshots.current.is_some() {
        add_feature(&mut st, feature::META_PROTECT);
    }
    if st.offsite.as_ref().is_some_and(|o| o.target.is_some()) {
        add_feature(&mut st, feature::OFFSITE);
    }
    // the delete queues' pass reports itself (M31): GC runs, `/admin/gc-now` asks for a pass
    if v.get("gc").is_some_and(Value::is_object) {
        add_feature(&mut st, feature::GC);
    }
    st
}

/// Each disk's shards and state from the disk monitor's rows, its usage from `/admin/disks`; a
/// monitor that reports rows stands for the disk lifecycle.
pub fn with_disks(st: &mut StoreStatus, rows: &[DiskRow], usage: &Value) {
    // the shard store's own count (each status request) is newer than the monitor's row (each
    // look); the row's stands for the disks the store did not count
    for row in rows {
        let at = match st.disks.iter().position(|d| d.label == row.label) {
            Some(i) => i,
            None => {
                st.disks.push(DiskStatus {
                    label: row.label.clone(),
                    ..Default::default()
                });
                st.disks.len() - 1
            }
        };
        if let Some(d) = st.disks.get_mut(at) {
            if d.id.is_none() {
                d.id = row.map_disk;
            }
            if let Some(live) = row.live.filter(|_| !d.counted) {
                d.shards = live;
            }
            // a disk the rules say to drain is drained by the node itself while the map still
            // has it in
            d.state = match (row.lifecycle, row.map_state) {
                (Lifecycle::DrainAdvised, _) => "draining".to_string(),
                (_, Some(s)) => s.as_str().to_string(),
                (l, None) => l.as_str().to_string(),
            };
        }
    }
    for u in usage.as_array().map(Vec::as_slice).unwrap_or_default() {
        let label = u["label"].as_str().unwrap_or_default();
        if let Some(d) = st.disks.iter_mut().find(|d| d.label == label) {
            d.used = u["used"].as_u64().unwrap_or(d.used);
            d.total = u["total"].as_u64().unwrap_or(d.total);
            d.failed |= u["failed"].as_bool().unwrap_or(false);
        }
    }
    if !rows.is_empty() {
        add_feature(st, feature::LIFECYCLE);
    }
}

/// The node's disk monitor's row for the data disk `label` (`/admin/disks/life`): its life,
/// the rules' verdict with the reasons, the live shards a drain still has to move.
pub async fn disk_life(n: &DevNode, label: &str) -> Option<DiskRow> {
    let v = admin_json(n, "/admin/disks/life").await;
    let rows: Vec<DiskRow> = serde_json::from_value(v.get("disks")?.clone()).ok()?;
    rows.into_iter().find(|r| r.label == label)
}

/// The PG engine's report (`/admin/pg/status`); none without an engine working under a map,
/// which is what a block-store node has.
pub async fn pg_health(n: &DevNode) -> Option<PgHealth> {
    let v = admin_json(n, "/admin/pg/status").await;
    serde_json::from_value::<PgHealth>(v)
        .ok()
        .filter(|h| h.epoch.is_some())
}

/// Takes the PG counts, the repair figures and the features the engine stands for from its
/// report. PGs whose worst chunk has fewer than 4 shards count as `lost`.
pub fn with_pg_health(st: &mut StoreStatus, h: &PgHealth, now: i64) {
    let at = |i: usize| h.histogram.pgs.get(i).copied().unwrap_or(0);
    st.pgs = BTreeMap::from([
        ("6".to_string(), at(6)),
        ("5".to_string(), at(5)),
        ("4".to_string(), at(4)),
        ("lost".to_string(), (0..4).map(at).sum()),
    ]);
    st.repair.queued = h.backlog.values().sum();
    st.repair.bytes_left = h.bytes_left;
    st.repair.bytes_per_sec = h.rate;
    st.repair.shards_repaired = h.repaired;
    st.repair.bytes_moved = h.bytes_moved;
    st.repair.running = !h.paused && (st.repair.queued > 0 || h.bytes_left > 0);
    st.repair.pgs_at_4_over_1h = if h.at_risk_since.is_some_and(|t| now - t >= 3600) {
        (0..=4).map(at).sum()
    } else {
        0
    };
    if let (0, Some(e)) = (st.map_epoch, h.epoch) {
        st.map_epoch = e;
    }
    for f in [feature::REPAIR, feature::SCRUB, feature::CHECK] {
        add_feature(st, f);
    }
}

/// Whether the environment runs the v1 store (its first node reports `store_v1`).
pub async fn is_v1(dev: &DevView) -> bool {
    match dev.nodes.first() {
        Some(n) => runs_v1(
            &admin_json(n, "/admin/status").await,
            pg_health(n).await.is_some(),
        ),
        None => false,
    }
}

/// Whether a node runs the v1 store, from its `/admin/status` (`all`: every node reports
/// `store_v1`, a block-store node with `placed` false) and whether its PG engine reports under a
/// map (`pg`).
pub fn runs_v1(all: &Value, pg: bool) -> bool {
    all["store_v1"]["placed"].as_bool().unwrap_or(false) || pg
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

/// Waits until every node's PG engine reports every group in place (settled: whole, with no
/// shard left to move) under map epoch `epoch` or later.
pub async fn wait_settled(dev: &DevView, epoch: u64, timeout: Duration) -> Result<String, String> {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let mut waiting = Vec::new();
        for n in &dev.nodes {
            match pg_health(n).await {
                Some(h) if h.settled && h.epoch.is_some_and(|e| e >= epoch) => {}
                Some(h) => waiting.push(format!(
                    "{}: epoch {:?}, {} groups to work on, {} bytes left",
                    n.name,
                    h.epoch,
                    h.backlog.values().sum::<u64>(),
                    h.bytes_left
                )),
                None => waiting.push(format!("{}: no report", n.name)),
            }
        }
        if waiting.is_empty() {
            return Ok(format!("settled under epoch {epoch} or later"));
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(waiting.join("; "));
        }
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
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
            // no histogram yet: the engine has not surveyed since the start, nothing is known
            if below > 0 || st.pgs.is_empty() {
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
/// Events of `kind` since `since`; a `kind` of `a|b` counts every one of its kinds.
async fn events_since(dev: &DevView, kind: &str, since: i64) -> Result<i64, String> {
    let mut n = 0i64;
    for one in kind.split('|') {
        let rows = dev
            .ctl()
            .rows(
                "select coalesce(sum(count), 0) as n from node_events where kind = ? and at >= ?",
                azlin_proto::args![one, since],
            )
            .await
            .map_err(|e| e.to_string())?;
        n += rows
            .first()
            .and_then(|r| r.get("n"))
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(0);
    }
    Ok(n)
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

#[cfg(test)]
mod tests {
    use super::*;
    use azlin_proto::pghealth::Priority;

    /// The node's reports as the phases write them make one status: the shard store's disks
    /// with their ids, puts and burn-in verdicts, the metadata files, the features they stand
    /// for, and the monitor's live shards and states with the disks' usage.
    #[test]
    fn the_reports_of_the_phases_make_one_status() {
        let v1 = json!({
            "map_epoch": 4,
            "placed": true,
            "disks": [
                {"disk": 1, "label": "azlin-data1", "failed": false, "full": false, "puts": 9,
                 "opened": "clean", "read": {"queued": 0}, "burnin": null},
                {"disk": 2, "label": "azlin-data2", "puts": 0, "burnin": "no burn-in marker"}
            ],
            "meta": {
                "primary": "/m",
                "mirror": "/d1/meta",
                "copies": [{"name": "ssd", "path": "/m/raft.db", "failed": false, "writes": 3, "entries": 10}],
                "snapshots": {"current": {"file": "snap-1", "index": 7, "blake3": "ab"}, "previous": null}
            },
            "offsite": {"target": "http://127.0.0.1:8797/", "lag_secs": null, "last_error": null,
                        "copied_objects": null, "restore": null}
        });
        let mut st = from_store_v1(&v1);
        assert_eq!(st.map_epoch, 4);
        assert_eq!(st.disks.len(), 2);
        assert_eq!((st.disks[0].id, st.disks[0].puts), (Some(1), 9));
        assert_eq!(st.disks[1].burnin.as_deref(), Some("no burn-in marker"));
        assert_eq!(st.meta.copies[0].path, "/m/raft.db");
        assert_eq!(
            st.meta.snapshots.current.as_ref().map(|c| c.file.as_str()),
            Some("snap-1")
        );
        for f in [
            feature::RECEIPTS,
            feature::INGEST,
            feature::SESSIONS,
            feature::META_SSD,
            feature::META_PROTECT,
            feature::OFFSITE,
        ] {
            assert!(st.has(f), "{f}");
        }
        assert_eq!(st.offsite.as_ref().and_then(|o| o.lag_secs), None);
        assert!(!st.has(feature::LIFECYCLE));
        // the delete queues' pass is GC (M31), reported before its first pass too
        assert!(!st.has(feature::GC));
        let gc = from_store_v1(&json!({"gc": {"every_secs": 300, "last": null}}));
        assert!(gc.has(feature::GC));
        let rows: Vec<DiskRow> = serde_json::from_value(json!([
            {"node_id": 1, "tag": "t1", "label": "azlin-data1", "dev": "/x", "lifecycle": "serving",
             "map_disk": 1, "map_state": "in", "live": 40, "updated_at": 5},
            {"node_id": 1, "tag": "t3", "label": "azlin-data3", "dev": "/y", "lifecycle": "untested",
             "updated_at": 5}
        ]))
        .unwrap();
        let usage = json!([{"label": "azlin-data1", "used": 10, "total": 100, "failed": false}]);
        with_disks(&mut st, &rows, &usage);
        let d1 = st.disk("azlin-data1").unwrap();
        assert_eq!(
            (d1.shards, d1.state.as_str(), d1.used, d1.total),
            (40, "in", 10, 100)
        );
        let d3 = st.disk("azlin-data3").unwrap();
        assert_eq!((d3.state.as_str(), d3.id), ("untested", None));
        assert!(st.has(feature::LIFECYCLE));
        // a store that counts its shards on each status request is newer than the monitor's look
        let mut counted =
            from_store_v1(&json!({"disks": [{"disk": 1, "label": "azlin-data1", "shards": 7}]}));
        with_disks(&mut counted, &rows, &usage);
        assert_eq!(counted.disk("azlin-data1").map(|d| d.shards), Some(7));
        // a field of another shape leaves the rest
        let odd =
            from_store_v1(&json!({"map_epoch": null, "meta": 7, "disks": [1, {"label": "a"}]}));
        assert_eq!((odd.map_epoch, odd.disks.len()), (0, 1));
    }

    /// Every node reports `store_v1`, a block-store node with `placed` false: only a node that
    /// runs placed storage (or whose PG engine reports under a map) is judged by the v1 store's
    /// invariants. A block node judged so had its pages read as the v1 store's alerts and its
    /// healing as empty placement groups.
    #[test]
    fn only_a_node_running_placed_storage_is_a_v1_node() {
        let block = json!({"store_v1": {"map_epoch": null, "placed": false, "disks": null}});
        assert!(!runs_v1(&block, false));
        let placed = json!({"store_v1": {"map_epoch": 1, "placed": true, "disks": []}});
        assert!(runs_v1(&placed, false));
        assert!(runs_v1(&block, true), "a PG engine under a map");
        assert!(!runs_v1(&json!({}), false));
    }

    /// The PG engine's report becomes the counts and figures the scenarios read: PGs below 4 of 6
    /// are lost, and PGs at 4 or below count as over the hour once the oldest went past it.
    #[test]
    fn the_pg_engines_report_fills_the_store_status() {
        let mut h = PgHealth {
            epoch: Some(9),
            at_risk_since: Some(1_000),
            bytes_left: 77,
            rate: 5,
            repaired: 12,
            backlog: [(Priority::Critical, 3), (Priority::Degraded, 4)]
                .into_iter()
                .collect(),
            ..Default::default()
        };
        h.histogram.pgs = [1, 0, 2, 3, 4, 5, 100];
        let mut st = StoreStatus::default();
        with_pg_health(&mut st, &h, 1_000 + 3_599);
        assert_eq!(
            (
                st.pgs_at("6"),
                st.pgs_at("5"),
                st.pgs_at("4"),
                st.pgs_at("lost")
            ),
            (100, 5, 4, 6)
        );
        assert_eq!(st.repair.pgs_at_4_over_1h, 0, "not an hour yet");
        assert_eq!((st.repair.queued, st.repair.bytes_left), (7, 77));
        assert_eq!(st.repair.shards_repaired, 12);
        assert!(st.repair.running);
        assert_eq!(st.map_epoch, 9);
        assert!(st.has(feature::REPAIR) && st.has(feature::CHECK));
        with_pg_health(&mut st, &h, 1_000 + 3_600);
        assert_eq!(st.repair.pgs_at_4_over_1h, 10);
        assert_eq!(
            st.features.iter().filter(|f| *f == feature::REPAIR).count(),
            1,
            "a feature is named once"
        );
        h.paused = true;
        with_pg_health(&mut st, &h, 0);
        assert!(!st.repair.running, "paused");
    }
}
