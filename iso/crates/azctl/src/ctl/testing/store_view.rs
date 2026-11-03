//! What the storage tests read from a v1 node and from Turso: the node's store status (features,
//! map epoch, placement-group health, disks, repair, the off-site copy), the events that must
//! reach `node_events` and the alerts the watcher opens. The chaos scenarios, the soak harness
//! and the invariants share these, so "no silent failure" is checked the same way everywhere.
//!
//! The node reports its v1 store under `store_v1` in `/admin/status`. A node without that object
//! runs the block store, and every v1 scenario is pending on it.

use std::collections::BTreeMap;
use std::time::Duration;

use azlin_proto::admin_doc::{DiskLifeDoc, DisksDoc, NodeAdminStatus, StoreV1};
use azlin_proto::disklife::{DiskRow, Lifecycle};
use azlin_proto::pghealth::PgHealth;
use serde_json::{json, Value};

use super::super::dev::DevNode;
use super::dev_helpers::{admin_doc, node_status, DevView};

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
///
/// `a|b` means any of them counts: the read path, the scrub and the check each report a bad
/// shard under their own kind.
pub mod kind {
    use azlin_proto::events::EventKind as K;

    /// A disk's write or read failed and the disk was marked failed.
    pub const DISK_FAILED: &str = K::DiskFailed.as_str();
    /// A failed disk answered again on a rescan and was taken back under its map id.
    pub const DISK_RETURNED: &str = K::DiskReturned.as_str();
    /// A disk refused a write for space.
    pub const DISK_FULL: &str = K::DiskFull.as_str();
    /// A shard's bytes did not match its BLAKE3 on a read, a scrub or a check.
    pub const SHARD_CORRUPT: &str = "shard_corrupt|scrub_finding|shard_wrong";
    /// A shard a PG member should hold is not there.
    pub const SHARD_MISSING: &str = "shard_missing|scrub_finding";
    /// A decoded chunk did not match its chunk BLAKE3 (wrong parity, a buggy writer): the check
    /// and the repair replace the shard that does not fit.
    pub const CHUNK_MISMATCH: &str = "chunk_mismatch|shard_wrong";
    /// A chunk has fewer than k shards anywhere: it needs the off-site copy.
    pub const CHUNK_LOST: &str = K::PieceLost.as_str();
    /// PGs stayed at 4 of 6 or below for more than an hour (the PG engine; the watcher pages
    /// with `pg-at-risk`).
    pub const PG_AT_RISK: &str = K::PgAtRisk.as_str();
    /// A repair started and finished (the old store's passes, and the PG engine's since K9-9).
    pub const REPAIR_STARTED: &str = K::RepairStarted.as_str();
    pub const REPAIR_FINISHED: &str = K::RepairFinished.as_str();
    /// A volume's torn tail was cut or the disk index was rebuilt at start.
    pub const STORE_RECOVERED: &str = K::StoreRecovered.as_str();
    /// A receipt or a commit with receipts was refused (forged, replayed, wrong epoch or disk).
    pub const RECEIPT_REFUSED: &str = K::ReceiptRefused.as_str();
    /// A map was refused as forged, older than the node's, forked or off the hash chain (the
    /// watcher pages `map-refused`).
    pub const MAP_REFUSED: &str = K::MapRefused.as_str();
    /// The off-site copier failed to copy, or its lag passed the threshold.
    pub const OFFSITE_ERROR: &str = K::OffsiteError.as_str();
    pub const OFFSITE_LAG: &str = K::OffsiteLag.as_str();
    /// The copy's audit found objects the target lost or damaged (each written again).
    pub const OFFSITE_GAP: &str = K::OffsiteGap.as_str();
    /// Chunks were restored from the off-site copy.
    pub const OFFSITE_REPAIR: &str = K::OffsiteRepair.as_str();
    /// A data disk needs the operator: admission refused it, it should drain, failed its
    /// burn-in, runs hot, or the map lets it in without this node's burn-in (the watcher's
    /// `disk-attention`).
    pub const DISK_ATTENTION: &str = K::DiskAttention.as_str();
    /// Admission refused a disk (SMR, SMART, not on the allow list): the operator's attention.
    pub const DISK_REFUSED: &str = DISK_ATTENTION;
    /// A disk the rules say to drain: the operator's attention.
    pub const DISK_DRAINING: &str = DISK_ATTENTION;
    /// A maintenance compaction finished, stopped or could not bring its disk back.
    pub const COMPACTION: &str = K::Compaction.as_str();
    /// A burn-in started, passed, failed (an error, with the reasons) or was refused.
    pub const BURNIN: &str = K::Burnin.as_str();
    /// The shard store left a disk out or gave it no shards (no valid burn-in marker of this
    /// node, a disk that would not open).
    pub const SHARD_DISK: &str = K::ShardDisk.as_str();
    /// The metadata group restored its log or state from the second copy or a snapshot.
    pub const META_RESTORED: &str = K::MetaRestored.as_str();
    /// A checksum, a snapshot's verification or SQLite's integrity check found metadata damage.
    pub const META_CORRUPT: &str = K::MetaCorrupt.as_str();

    /// Every kind the scenarios name, for the test that each is one the node writes.
    #[cfg(test)]
    pub const ALL: &[&str] = &[
        DISK_FAILED,
        DISK_RETURNED,
        DISK_FULL,
        SHARD_CORRUPT,
        SHARD_MISSING,
        CHUNK_MISMATCH,
        CHUNK_LOST,
        PG_AT_RISK,
        REPAIR_STARTED,
        REPAIR_FINISHED,
        STORE_RECOVERED,
        RECEIPT_REFUSED,
        MAP_REFUSED,
        OFFSITE_ERROR,
        OFFSITE_LAG,
        OFFSITE_GAP,
        OFFSITE_REPAIR,
        DISK_ATTENTION,
        COMPACTION,
        BURNIN,
        SHARD_DISK,
        META_RESTORED,
        META_CORRUPT,
    ];
}

/// What the tests know about a node's v1 store, gathered from the node's reports: `store_v1` in
/// `/admin/status` (the map epoch, the shard disks, the metadata files), the PG engine's report,
/// the disk monitor's rows and the disks' usage. Each part comes from its report's own type; a
/// report that does not answer or read is an error, never a default (ARCH27 K9-7, K13: the view
/// read `store_v1.features`, `pgs`, `repair` and `index_digest`, which no node writes, and a
/// node that did not answer read as one with nothing to check).
#[derive(Debug, Clone, Default)]
pub struct StoreStatus {
    /// What this build of the store can do ([`feature`]), from what its reports show.
    pub features: Vec<String>,
    /// The newest map epoch the node accepted; 0 before any.
    pub map_epoch: u64,
    /// PGs by the shards the worst chunk of each has: `"6"`, `"5"`, `"4"`, `"lost"` (below 4);
    /// empty while the PG engine has not surveyed.
    pub pgs: BTreeMap<String, u64>,
    pub disks: Vec<DiskStatus>,
    pub repair: RepairStatus,
    pub offsite: Option<OffsiteStatus>,
    pub meta: MetaStatus,
}

/// Where the metadata group keeps its files on this node: the node's own type.
pub use azlin_proto::admin_doc::MetaFiles as MetaStatus;

#[derive(Debug, Clone, Default)]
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
    /// Shards on the disk.
    pub shards: u64,
    /// The shard store counted `shards` itself; a node that does not count them leaves the count
    /// to the disk monitor's row.
    pub counted: bool,
    /// Why the disk takes no shards (no valid burn-in marker of this node); None when it does.
    pub burnin: Option<String>,
    /// Shards written to it since the node started.
    pub puts: u64,
    /// It refused a write for space.
    #[allow(dead_code)] // read by the disk-full scenarios to come
    pub full: bool,
}

#[derive(Debug, Clone, Default)]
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

/// The off-site copier and restore: the node's own type (`store_v1.offsite`, `/admin/offsite`).
pub use azlin_proto::admin_doc::OffsiteStatus;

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

/// The node's v1 store status from its reports; an error when one of them does not answer or
/// does not read. A node that runs the block store reports `store_v1` too, with `placed` false.
pub async fn status(n: &DevNode) -> Result<StoreStatus, String> {
    let all = node_status(n).await?;
    let pg = pg_health(n).await?;
    let mut st = from_store_v1(&all.store_v1);
    if let Some(h) = &pg {
        with_pg_health(&mut st, h, azinit::util::now());
    }
    let life: DiskLifeDoc = admin_doc(n, "/admin/disks/life").await?;
    let usage: DisksDoc = admin_doc(n, "/admin/disks").await?;
    with_disks(&mut st, &life.disks, &usage);
    Ok(st)
}

fn add_feature(st: &mut StoreStatus, f: &str) {
    if !st.has(f) {
        st.features.push(f.to_string());
    }
}

/// The `store_v1` part. Placed storage that is on stands for the shard store, mode (b) and its
/// sessions; a mirrored log or a verified snapshot for the metadata protections.
pub fn from_store_v1(v: &StoreV1) -> StoreStatus {
    let mut st = StoreStatus {
        features: Vec::new(),
        map_epoch: v.map_epoch.unwrap_or(0),
        pgs: BTreeMap::new(),
        disks: v
            .disks
            .iter()
            .flatten()
            .map(|d| DiskStatus {
                label: d.label.clone(),
                id: Some(d.disk),
                state: String::new(),
                used: 0,
                total: 0,
                failed: d.failed,
                shards: d.shards.unwrap_or(0),
                counted: d.shards.is_some(),
                burnin: d.burnin.clone(),
                puts: d.puts,
                full: d.full,
            })
            .collect(),
        repair: RepairStatus::default(),
        offsite: Some(v.offsite.clone()),
        meta: v.meta.clone(),
    };
    if v.placed {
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
    if v.offsite.target.is_some() {
        add_feature(&mut st, feature::OFFSITE);
    }
    // the delete queues' pass reports itself (M31): GC runs, `/admin/gc-now` asks for a pass
    add_feature(&mut st, feature::GC);
    st
}

/// Each disk's shards and state from the disk monitor's rows, its usage from `/admin/disks`; a
/// monitor that reports rows stands for the disk lifecycle.
pub fn with_disks(st: &mut StoreStatus, rows: &[DiskRow], usage: &DisksDoc) {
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
    for u in &usage.disks {
        if let Some(d) = st.disks.iter_mut().find(|d| d.label == u.label) {
            d.used = u.used;
            d.total = u.total;
            d.failed |= u.failed;
        }
    }
    if !rows.is_empty() {
        add_feature(st, feature::LIFECYCLE);
    }
}

/// The node's disk monitor's row for the data disk `label` (`/admin/disks/life`): its life,
/// the rules' verdict with the reasons, the live shards a drain still has to move. None while
/// the monitor does not report the disk; an error when the node does not answer.
pub async fn disk_life(n: &DevNode, label: &str) -> Result<Option<DiskRow>, String> {
    let v: DiskLifeDoc = admin_doc(n, "/admin/disks/life").await?;
    Ok(v.disks.into_iter().find(|r| r.label == label))
}

/// The PG engine's report (`/admin/pg/status`); None without an engine working under a map,
/// which is what a block-store node has; an error when the node does not answer or its report
/// does not read.
pub async fn pg_health(n: &DevNode) -> Result<Option<PgHealth>, String> {
    let h: PgHealth = admin_doc(n, "/admin/pg/status").await?;
    Ok(Some(h).filter(|h| h.epoch.is_some()))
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

/// Whether the environment runs the v1 store (its first node runs placed storage or its PG
/// engine reports under a map); an error when it does not answer.
pub async fn is_v1(dev: &DevView) -> Result<bool, String> {
    let Some(n) = dev.nodes.first() else {
        return Err("the environment has no node".into());
    };
    let all = node_status(n).await?;
    Ok(runs_v1(&all, pg_health(n).await?.is_some()))
}

/// Whether a node runs the v1 store, from its `/admin/status` (`store_v1.placed`) and whether
/// its PG engine reports under a map (`pg`).
pub fn runs_v1(all: &NodeAdminStatus, pg: bool) -> bool {
    all.store_v1.placed || pg
}

/// The map a node holds, from `/admin/status` `cluster_map`: the node's own type.
pub use azlin_proto::admin_doc::HeldMap;

/// The map node `n` holds; None before it holds one (no placed storage); an error when the node
/// does not answer.
pub async fn held_map(n: &DevNode) -> Result<Option<HeldMap>, String> {
    Ok(node_status(n).await?.cluster_map)
}

/// The features of `needs` that some node of the environment does not report. A node that
/// holds a usable signed map has placement's map side even before it reports `store_v1`. A node
/// that does not answer misses every feature it was asked for.
pub async fn missing_features(dev: &DevView, needs: &[&str]) -> Vec<String> {
    let mut missing = Vec::new();
    for n in &dev.nodes {
        let st = status(n).await.ok();
        let usable = held_map(n).await.ok().flatten().is_some_and(|m| m.usable);
        for f in needs {
            let has =
                st.as_ref().is_some_and(|st| st.has(f)) || (*f == feature::PLACEMENT && usable);
            if !has && !missing.iter().any(|m: &String| m == f) {
                missing.push(f.to_string());
            }
        }
    }
    missing
}

/// The data disks of a node: from its store status, else its `azlin-data*` directories; an
/// error when neither names one (a scenario over no disk would inject nothing).
pub async fn disk_labels(n: &DevNode) -> Result<Vec<String>, String> {
    let status = status(n).await;
    if let Ok(st) = &status {
        if !st.disks.is_empty() {
            return Ok(st.labels());
        }
    }
    let rd = std::fs::read_dir(&n.dir).map_err(|e| format!("{}: {e}", n.dir))?;
    let mut labels: Vec<String> = rd
        .flatten()
        .filter_map(|e| e.file_name().to_str().map(String::from))
        .filter(|name| name.starts_with("azlin-data"))
        .collect();
    labels.sort_by_key(|l| {
        l.trim_start_matches("azlin-data")
            .parse::<u32>()
            .unwrap_or(u32::MAX)
    });
    if labels.is_empty() {
        return Err(format!(
            "{}: no data disk in its status ({}) nor in {}",
            n.name,
            status.err().unwrap_or_else(|| "none listed".into()),
            n.dir
        ));
    }
    Ok(labels)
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
                Ok(Some(h)) if h.settled && h.epoch.is_some_and(|e| e >= epoch) => {}
                Ok(Some(h)) => waiting.push(format!(
                    "{}: epoch {:?}, {} groups to work on, {} bytes left",
                    n.name,
                    h.epoch,
                    h.backlog.values().sum::<u64>(),
                    h.bytes_left
                )),
                Ok(None) => waiting.push(format!("{}: no PG engine under a map", n.name)),
                Err(e) => waiting.push(e),
            }
        }
        if dev.nodes.is_empty() {
            return Err("the environment has no node".into());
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

/// Waits until no PG of any node is below `min` shards (6: fully healed) and none is lost, as a
/// survey that finished after this call saw it, with no chunk still being written. A survey from
/// before the fault healed read 6 of 6 and passed (ARCH27 K13, the root of R07's check), and the
/// engine counts a chunk younger than 70 s as in flight, not in the histogram (I5 could not see
/// them): a node's report counts once `survey_at` is after the call and `in_flight` is 0.
pub async fn wait_pgs(dev: &DevView, min: u8, timeout: Duration) -> Result<String, String> {
    let since = azinit::util::now();
    let deadline = tokio::time::Instant::now() + timeout;
    if dev.nodes.is_empty() {
        return Err("the environment has no node".into());
    }
    loop {
        // a pass now, so a survey after `since` comes
        let _ = super::dev_helpers::kick_repair(dev).await;
        let mut worst = Vec::new();
        let mut done = true;
        let mut surveyed_all = 0u64;
        for n in &dev.nodes {
            let h = match pg_health(n).await {
                Ok(Some(h)) => h,
                Ok(None) => {
                    done = false;
                    worst.push(format!("{}: no PG engine under a map", n.name));
                    continue;
                }
                Err(e) => {
                    done = false;
                    worst.push(e);
                    continue;
                }
            };
            if !h.survey_at.is_some_and(|t| t > since) {
                done = false;
                worst.push(format!(
                    "{}: no survey since {since} (last {:?})",
                    n.name, h.survey_at
                ));
                continue;
            }
            if h.in_flight > 0 {
                done = false;
                worst.push(format!("{}: {} chunks in flight", n.name, h.in_flight));
                continue;
            }
            let mut st = StoreStatus::default();
            with_pg_health(&mut st, &h, azinit::util::now());
            let below: u64 = match min {
                6 => st.degraded(),
                5 => st.pgs_at("4") + st.pgs_at("lost"),
                _ => st.pgs_at("lost"),
            };
            let surveyed: u64 = h.histogram.pgs.iter().sum();
            surveyed_all += surveyed;
            // a server that holds no group once its epoch settled is a drained one (server-drain
            // waited on n3's empty survey for ever; TESTROUND28); unsettled, it may not know its
            // groups yet
            if below > 0 || (surveyed == 0 && !h.settled) {
                done = false;
            }
            worst.push(format!("{}: {:?}", n.name, st.pgs));
        }
        // a survey of no group anywhere proves nothing
        if done && surveyed_all > 0 {
            return Ok(worst.join("; "));
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(format!(
                "PGs below {min} of 6 after {} s: {}",
                timeout.as_secs(),
                worst.join("; ")
            ));
        }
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

/// Every alert the watcher has open at `now`, by its key (`pg-at-risk:n1`), none merged: two
/// alerts of one class are two here ([`open_alerts_at`] lists the classes).
pub async fn open_alert_keys_at(now: i64) -> Result<Vec<String>, String> {
    let ops = super::chaos::ops_for_dev().map_err(|e| e.to_string())?;
    let w = azlin_proto::watcher::run_once(&ops.ctl.client, now, Some(ops.down_secs))
        .await
        .map_err(|e| e.to_string())?;
    Ok(w.opened.iter().chain(&w.open).map(|a| a.key()).collect())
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

    /// ARCH27 K9-8, K9-10: the scenarios waited for kinds nothing writes (`pg_degraded`,
    /// `disk_refused`, `chunk_lost`, `quota_refused`) or for `disk`, any of 28 emitters. Each
    /// kind they name is one the node writes.
    #[test]
    fn every_kind_the_scenarios_wait_for_is_one_the_node_writes() {
        use azlin_proto::events::{EventKind, Origin};
        for named in kind::ALL {
            for k in named.split('|') {
                let kind = EventKind::parse(k).unwrap_or_else(|| panic!("{k} is no EventKind"));
                assert_eq!(kind.origin(), Origin::Node, "{k}");
                assert_ne!(
                    kind,
                    EventKind::Disk,
                    "`disk` matches any of the disk monitor's notes"
                );
            }
        }
    }

    use super::*;
    use azlin_proto::admin_doc::{
        DiskUsage, IndexOpened, LogCopy, ReadStats, ShardDiskStats, SnapshotInfo, Snapshots,
    };
    use azlin_proto::pghealth::Priority;

    fn shard_disk(disk: u32, label: &str, puts: u64, shards: Option<u64>) -> ShardDiskStats {
        ShardDiskStats {
            disk,
            label: label.into(),
            failed: false,
            full: false,
            queued_bytes: azlin_proto::units::ByteSize::new(0),
            queued_peak_bytes: azlin_proto::units::ByteSize::new(0),
            puts,
            written_bytes: azlin_proto::units::ByteSize::new(0),
            batches: 0,
            index_on_hdd: None,
            opened: IndexOpened::Kept,
            read: ReadStats::default(),
            burnin: None,
            shards,
        }
    }

    /// The node's reports as the phases write them make one status: the shard store's disks
    /// with their ids, puts and burn-in verdicts, the metadata files, the features they stand
    /// for, and the monitor's live shards and states with the disks' usage.
    #[test]
    fn the_reports_of_the_phases_make_one_status() {
        let mut second = shard_disk(2, "azlin-data2", 0, None);
        second.burnin = Some("no burn-in marker".into());
        let v1 = StoreV1 {
            map_epoch: Some(4),
            placed: true,
            disks: Some(vec![shard_disk(1, "azlin-data1", 9, None), second]),
            meta: MetaStatus {
                primary: "/m".into(),
                mirror: Some("/d1/meta".into()),
                copies: vec![LogCopy {
                    name: "ssd".into(),
                    path: "/m/raft.db".into(),
                    failed: false,
                    writes: Some(3),
                    entries: Some(10),
                }],
                snapshots: Snapshots {
                    current: Some(SnapshotInfo {
                        file: "snap-1".into(),
                        index: Some(7),
                        blake3: Some("ab".into()),
                    }),
                    previous: None,
                },
            },
            offsite: OffsiteStatus {
                target: Some("http://127.0.0.1:8797/".into()),
                ..Default::default()
            },
            ..Default::default()
        };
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
            feature::GC,
        ] {
            assert!(st.has(f), "{f}");
        }
        assert_eq!(st.offsite.as_ref().and_then(|o| o.lag_secs), None);
        assert!(!st.has(feature::LIFECYCLE));
        let rows: Vec<DiskRow> = serde_json::from_value(json!([
            {"node_id": 1, "tag": "t1", "label": "azlin-data1", "dev": "/x", "lifecycle": "serving",
             "map_disk": 1, "map_state": "in", "live": 40, "updated_at": 5},
            {"node_id": 1, "tag": "t3", "label": "azlin-data3", "dev": "/y", "lifecycle": "untested",
             "updated_at": 5}
        ]))
        .unwrap();
        let usage = DisksDoc {
            disks: vec![DiskUsage {
                label: "azlin-data1".into(),
                dir: "/d1".into(),
                failed: false,
                evacuating: false,
                used: 10,
                total: 100,
            }],
            ..Default::default()
        };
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
        let counted = StoreV1 {
            disks: Some(vec![shard_disk(1, "azlin-data1", 0, Some(7))]),
            ..Default::default()
        };
        let mut counted = from_store_v1(&counted);
        with_disks(&mut counted, &rows, &usage);
        assert_eq!(counted.disk("azlin-data1").map(|d| d.shards), Some(7));
    }

    /// Every node reports `store_v1`, a block-store node with `placed` false: only a node that
    /// runs placed storage (or whose PG engine reports under a map) is judged by the v1 store's
    /// invariants. A block node judged so had its pages read as the v1 store's alerts and its
    /// healing as empty placement groups.
    #[test]
    fn only_a_node_running_placed_storage_is_a_v1_node() {
        let block = NodeAdminStatus::default();
        assert!(!runs_v1(&block, false));
        let mut placed = NodeAdminStatus::default();
        placed.store_v1.placed = true;
        assert!(runs_v1(&placed, false));
        assert!(runs_v1(&block, true), "a PG engine under a map");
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
