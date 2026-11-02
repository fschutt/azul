//! How the data moves in the local environment: per disk and per node how full it is, what moved
//! and what is left, the rate, the time to go, and whether it rebalances, evacuates or rests -
//! from what the nodes report. The block store's nodes answer `GET /admin/disks` (their disks'
//! fill, a running rebalance's moves so far, each evacuation's); the v1 store's servers also
//! `GET /admin/pg/status` (their PG engine's bytes left, rate and bytes moved), and the published
//! map says which disks drain.
//!
//! `dev rebalance` prints one look, `--watch` one every few seconds until the moves are done; the
//! AzCtl GUI polls [`rebalance`] and keeps a [`Tracker`], which measures the rate and the time to
//! go where the nodes give none (the block store) and how far a run is.

use std::collections::VecDeque;
use std::time::Duration;

use azinit::util::{human_bytes, human_secs};
use azlin_proto::admin_doc::DisksDoc;
use azlin_proto::pghealth::{eta_secs, PgHealth};
use azlin_proto::placement::map::{ClusterMap, DiskId, DiskState, ServerId};
use serde::{Deserialize, Serialize};

use super::dev::{self, DevNode};
use super::devsim::StoreKind;
use super::sites::DiskStatusDoc;
use super::testing::dev_helpers as dh;

/// What the data does.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MoveState {
    /// Nothing moves.
    #[default]
    Idle,
    /// Pieces or shards move to even out the fill: after a disk or a server joined, or in the v1
    /// store any move a new map epoch asks for.
    Rebalancing,
    /// Everything moves off a disk so it can be pulled.
    Evacuating,
}

impl MoveState {
    pub fn name(self) -> &'static str {
        match self {
            MoveState::Idle => "idle",
            MoveState::Rebalancing => "rebalancing",
            MoveState::Evacuating => "evacuating",
        }
    }

    /// Which of two states a sum of nodes is in: evacuating over rebalancing over idle.
    fn busiest(self, other: MoveState) -> MoveState {
        let rank = |s: MoveState| match s {
            MoveState::Idle => 0,
            MoveState::Rebalancing => 1,
            MoveState::Evacuating => 2,
        };
        if rank(other) > rank(self) {
            other
        } else {
            self
        }
    }
}

/// One data disk.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DiskFill {
    pub label: String,
    pub used: u64,
    pub total: u64,
    /// `used` of `total` in thousandths (0 when the total is unknown).
    pub fill_permille: u32,
    pub failed: bool,
    /// Its evacuation runs (the block store), or the map drains it (the v1 store).
    pub evacuating: bool,
    /// What its evacuation moved so far, bytes (the block store).
    pub moved_bytes: Option<u64>,
}

/// One node and its disks.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NodeFill {
    pub name: String,
    pub used: u64,
    pub total: u64,
    pub fill_permille: u32,
    pub state: MoveState,
    pub disks: Vec<DiskFill>,
    /// What its running rebalance or evacuation moved so far, or its last one when it rests (the
    /// block store); what its PG engine copied or rebuilt since it started (the v1 store).
    pub moved_bytes: u64,
    pub moved_pieces: u64,
    /// Bytes still to move: the block store's from the fills (an estimate by the node's own stop
    /// rule), the v1 store's from its PG engine.
    pub remaining_bytes: u64,
    /// Bytes a second the node reports (the v1 store's PG engine, over its last minute); none:
    /// the [`Tracker`] measures it.
    pub rate: Option<u64>,
    /// Why it did not answer (its figures are then zero and left out of the sums).
    pub error: Option<String>,
}

impl NodeFill {
    /// A node that did not answer.
    pub fn unanswered(name: &str, why: &str) -> NodeFill {
        NodeFill {
            name: name.to_string(),
            error: Some(why.to_string()),
            ..Default::default()
        }
    }
}

/// One look at the moves of the whole environment.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RebalanceDoc {
    /// When the nodes were asked, unix milliseconds: the tracker's clock.
    pub at_ms: i64,
    pub store: StoreKind,
    pub state: MoveState,
    pub nodes: Vec<NodeFill>,
    pub moved_bytes: u64,
    pub moved_pieces: u64,
    pub remaining_bytes: u64,
    /// The nodes' rates together (the v1 store); none from the block store.
    pub rate: Option<u64>,
    /// The time to go at that rate.
    pub eta_secs: Option<u64>,
    /// The v1 store: the newest published map epoch, and whether every server settled under it.
    pub map_epoch: Option<u64>,
    pub settled: Option<bool>,
}

/// `used` of `total` in thousandths, at most 1000.
pub fn fill_permille(used: u64, total: u64) -> u32 {
    if total == 0 {
        return 0;
    }
    let p = u128::from(used) * 1000 / u128::from(total);
    u32::try_from(p.min(1000)).unwrap_or(1000)
}

/// The least slack a node's rebalance leaves a disk above the mean (1 MiB), as `s3d/disks.rs`.
const MIN_SLACK: u64 = 1024 * 1024;

/// What a block-store node's rebalance still has to move off its fuller disks: the bytes above
/// the mean fill plus its slack (5 % of the mean, at least 1 MiB) over the writable disks. The
/// node stops exactly when nothing lies above it, so this reaches 0 when it does.
pub fn block_remaining(disks: &[DiskFill]) -> u64 {
    let writable: Vec<u64> = disks
        .iter()
        .filter(|d| !d.failed && !d.evacuating)
        .map(|d| d.used)
        .collect();
    let Ok(n) = u64::try_from(writable.len()) else {
        return 0;
    };
    if n < 2 {
        return 0;
    }
    let mean = writable.iter().sum::<u64>() / n;
    let ceiling = mean.saturating_add((mean / 20).max(MIN_SLACK));
    writable.iter().map(|u| u.saturating_sub(ceiling)).sum()
}

/// The disks of a node's `GET /admin/disks`.
fn disk_fills(d: &DiskStatusDoc) -> Vec<DiskFill> {
    d.disks
        .iter()
        .map(|x| DiskFill {
            label: x.label.clone(),
            used: x.used,
            total: x.total,
            fill_permille: fill_permille(x.used, x.total),
            failed: x.failed,
            evacuating: x.evacuating,
            moved_bytes: d
                .evacuations
                .iter()
                .find(|e| e.label == x.label && e.state == "running")
                .map(|e| e.bytes),
        })
        .collect()
}

/// A node with its disks and their sums, nothing moving yet.
fn node_of(name: &str, disks: Vec<DiskFill>) -> NodeFill {
    let used = disks.iter().map(|d| d.used).sum();
    let total = disks.iter().map(|d| d.total).sum();
    NodeFill {
        name: name.to_string(),
        used,
        total,
        fill_permille: fill_permille(used, total),
        disks,
        ..Default::default()
    }
}

/// A block-store node from its `GET /admin/disks` (as `disk status` reads it).
pub fn node_fill_block(d: &DiskStatusDoc) -> NodeFill {
    let mut n = node_of(&d.node, disk_fills(d));
    let running: Vec<_> = d
        .evacuations
        .iter()
        .filter(|e| e.state == "running")
        .collect();
    if !running.is_empty() {
        n.state = MoveState::Evacuating;
        n.moved_pieces = running.iter().map(|e| e.moved).sum();
        n.moved_bytes = running.iter().map(|e| e.bytes).sum();
        // what of each evacuating disk did not move yet (its volumes keep their bytes until
        // the disk is let go, so its use less what moved is what is left)
        n.remaining_bytes = n
            .disks
            .iter()
            .filter(|x| running.iter().any(|e| e.label == x.label))
            .map(|x| x.used.saturating_sub(x.moved_bytes.unwrap_or(0)))
            .sum();
        return n;
    }
    if let Some(r) = &d.last_rebalance {
        n.moved_pieces = r.moved;
        n.moved_bytes = r.bytes;
    }
    if d.rebalancing {
        n.state = MoveState::Rebalancing;
        n.remaining_bytes = block_remaining(&n.disks);
    }
    n
}

/// A v1-store server from its `GET /admin/disks` and its PG engine (`pg`; none: it has none
/// yet, it is not in the map); `draining` are the map's disks that drain.
pub fn node_fill_v1(d: &DiskStatusDoc, pg: Option<&PgHealth>, draining: &[DiskId]) -> NodeFill {
    let mut disks = disk_fills(d);
    let Some(h) = pg else {
        return node_of(&d.node, disks);
    };
    let drained: Vec<&str> = h
        .disks
        .iter()
        .filter(|x| draining.contains(&x.disk))
        .map(|x| x.label.as_str())
        .collect();
    for x in &mut disks {
        x.evacuating |= drained.contains(&x.label.as_str());
    }
    with_pg(node_of(&d.node, disks), h, !drained.is_empty())
}

/// `n` with what its PG engine `h` says it moved, has left and does (`draining`: one of its
/// disks is drained by the map).
fn with_pg(mut n: NodeFill, h: &PgHealth, draining: bool) -> NodeFill {
    n.moved_bytes = h.bytes_moved;
    n.moved_pieces = h.repaired;
    n.remaining_bytes = h.bytes_left;
    n.rate = Some(h.rate);
    let busy = !h.settled || h.bytes_left > 0;
    n.state = match (busy, draining) {
        (false, _) => MoveState::Idle,
        (true, false) => MoveState::Rebalancing,
        (true, true) => MoveState::Evacuating,
    };
    n
}

/// A server of a real environment from its heartbeat: its disks' bytes `used` of `total` and its
/// PG engine's report (`pg`; none before its first), `draining` the map's disks that drain. The
/// heartbeat has no disk of its own, so the node has none.
pub fn node_fill_heartbeat(
    name: &str,
    used: u64,
    total: u64,
    pg: Option<&PgHealth>,
    draining: &[DiskId],
) -> NodeFill {
    let n = NodeFill {
        name: name.to_string(),
        used,
        total,
        fill_permille: fill_permille(used, total),
        ..Default::default()
    };
    match pg {
        Some(h) => {
            let drains = h.disks.iter().any(|x| draining.contains(&x.disk));
            with_pg(n, h, drains)
        }
        None => n,
    }
}

/// How old (or how far ahead) a server's PG report may be and still say whether it settled: an
/// older one says nothing about now (`map apply` counts its servers by the same bound).
pub const SETTLED_FRESH_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(600);

/// Whether one server has settled under the published map `epoch` at `now` (unix seconds): its
/// PG engine's report `pg` (none: it did not answer, or never reported) is fresh, says every
/// group it acts for is whole and in place, and names `epoch` or a later one as settled. ARCH27
/// K1-4: a server that did not answer, had no report, or settled under an older version counted
/// as settled, and the watch stopped before any server had polled the new version.
pub fn settled_under(pg: Option<&PgHealth>, epoch: u64, now: i64) -> bool {
    let Some(h) = pg else {
        return false;
    };
    // a report from before `settled_epoch` names the epoch it works under while settled
    let under = h.settled_epoch.or(if h.settled { h.epoch } else { None });
    now.abs_diff(h.at) <= SETTLED_FRESH_SECS.get() && h.settled && under.is_some_and(|e| e >= epoch)
}

/// A node's PG report with its time `at` (the node's clock) moved onto the control database's
/// clock by the node's clock offset at the heartbeat that carried it (ARCH27 K8-5), so it is
/// judged against the database's clock; as it is without `received_at` (a node of an older
/// release).
pub fn on_db_clock(h: &PgHealth, heard: Option<azlin_proto::control::Heard>) -> PgHealth {
    let mut h = h.clone();
    if let Some(offset) = heard.and_then(|x| x.clock_offset()) {
        h.at = h.at.saturating_sub(offset);
    }
    h
}

/// Whether every server of `map` that has a disk not out has settled under the map's epoch at
/// `now` ([`settled_under`]); `reports` are the servers' PG reports by server id, and a server
/// missing from them has not. A server whose disks are all out holds nothing and is not asked.
pub fn map_settled(
    map: &ClusterMap,
    reports: &std::collections::BTreeMap<ServerId, PgHealth>,
    now: i64,
) -> bool {
    map.servers
        .iter()
        .filter(|s| map.disks_of(s.id).any(|k| k.state != DiskState::Out))
        .all(|s| settled_under(reports.get(&s.id), map.epoch, now))
}

/// The environment's look from its nodes' (`map_epoch`, `settled`: the v1 store's map).
pub fn combine(
    store: StoreKind,
    at_ms: i64,
    nodes: Vec<NodeFill>,
    map_epoch: Option<u64>,
    settled: Option<bool>,
) -> RebalanceDoc {
    let answered = || nodes.iter().filter(|n| n.error.is_none());
    let state = answered().fold(MoveState::Idle, |s, n| s.busiest(n.state));
    let moved_bytes = answered().map(|n| n.moved_bytes).sum();
    let moved_pieces = answered().map(|n| n.moved_pieces).sum();
    let remaining_bytes = answered().map(|n| n.remaining_bytes).sum();
    let rates: Vec<u64> = answered().filter_map(|n| n.rate).collect();
    let rate = (!rates.is_empty()).then(|| rates.iter().sum::<u64>());
    let eta = rate.and_then(|r| eta_secs(remaining_bytes, r));
    RebalanceDoc {
        at_ms,
        store,
        state,
        moved_bytes,
        moved_pieces,
        remaining_bytes,
        rate,
        eta_secs: eta,
        map_epoch,
        settled,
        nodes,
    }
}

// ---- the tracker ----------------------------------------------------------------------------------

/// How far back the measured rate looks.
pub const WINDOW_MS: azlin_proto::units::Millis = azlin_proto::units::Millis::new(60_000);

/// Successive looks at one run of moves: its rate and time to go where the nodes give none, and
/// how far it is. A run ends when nothing moves; a new one (or counters that went back, a node
/// that restarted) starts it again.
#[derive(Debug, Clone, Default)]
pub struct Tracker {
    /// The run's looks within [`WINDOW_MS`] of the newest: (at ms, bytes moved, bytes left).
    samples: VecDeque<(i64, u64, u64)>,
    /// The bytes moved when the run was first seen: what the run moved is above it.
    start_moved: u64,
}

/// One look with what the tracker adds.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RebalanceView {
    pub doc: RebalanceDoc,
    /// Bytes a second: the nodes' own, else measured over the last minute; none before two
    /// looks of a run.
    pub rate: Option<u64>,
    pub eta_secs: Option<u64>,
    /// What this run moved since it was first seen.
    pub moved_run_bytes: u64,
    /// How far the run is: moved of moved and left, thousandths; none when nothing moves.
    pub done_permille: Option<u32>,
}

impl Tracker {
    /// The view of `doc`, the newest look.
    pub fn push(&mut self, doc: RebalanceDoc) -> RebalanceView {
        if doc.state == MoveState::Idle {
            self.samples.clear();
            return RebalanceView {
                doc,
                ..Default::default()
            };
        }
        let went_back = self
            .samples
            .back()
            .is_some_and(|&(_, moved, _)| doc.moved_bytes < moved);
        if went_back {
            self.samples.clear();
        }
        if self.samples.is_empty() {
            self.start_moved = doc.moved_bytes;
        }
        self.samples
            .push_back((doc.at_ms, doc.moved_bytes, doc.remaining_bytes));
        while self.samples.len() > 2
            && self
                .samples
                .front()
                .zip(self.samples.back())
                .is_some_and(|(f, b)| b.0 - f.0 > WINDOW_MS.get() as i64)
        {
            self.samples.pop_front();
        }
        let measured = match (self.samples.front(), self.samples.back()) {
            (Some(&(t0, m0, r0)), Some(&(t1, m1, r1))) if t1 > t0 => {
                // the bytes moved; a node that reports none still has fewer left
                let progress = match m1.saturating_sub(m0) {
                    0 => r0.saturating_sub(r1),
                    moved => moved,
                };
                let dt = u128::try_from(t1 - t0).unwrap_or(1);
                u64::try_from(u128::from(progress) * 1000 / dt).ok()
            }
            _ => None,
        };
        let rate = doc.rate.filter(|r| *r > 0).or(measured);
        let eta = rate.and_then(|r| eta_secs(doc.remaining_bytes, r));
        let moved_run = doc.moved_bytes.saturating_sub(self.start_moved);
        let whole = u128::from(moved_run) + u128::from(doc.remaining_bytes);
        // nothing to move is all done
        let done = match (u128::from(moved_run) * 1000).checked_div(whole) {
            None => Some(1000),
            Some(permille) => u32::try_from(permille).ok(),
        };
        RebalanceView {
            doc,
            rate,
            eta_secs: eta,
            moved_run_bytes: moved_run,
            done_permille: done,
        }
    }
}

/// `n` thousandths as a percentage.
fn percent(permille: u32) -> String {
    format!("{} %", permille / 10)
}

/// The look as text: the state and the moves on the first line, then each node and its disks.
pub fn view_text(v: &RebalanceView) -> String {
    let d = &v.doc;
    let mut t = match d.state {
        MoveState::Idle => format!(
            "{}: nothing moves (the last moves: {})\n",
            d.state.name(),
            human_bytes(d.moved_bytes)
        ),
        _ => format!(
            "{}: {} moved, {} left{}{}\n",
            d.state.name(),
            human_bytes(v.moved_run_bytes),
            human_bytes(d.remaining_bytes),
            v.rate
                .map(|r| format!(" at {}/s", human_bytes(r)))
                .unwrap_or_default(),
            v.eta_secs
                .map(|s| format!(
                    ", about {} to go",
                    human_secs(i64::try_from(s).unwrap_or(i64::MAX))
                ))
                .unwrap_or_default(),
        ),
    };
    if let Some(e) = d.map_epoch {
        t.push_str(&format!("  map epoch {e}\n"));
    }
    for n in &d.nodes {
        if let Some(e) = &n.error {
            t.push_str(&format!("  {}: no answer ({e})\n", n.name));
            continue;
        }
        let disks: Vec<String> = n
            .disks
            .iter()
            .map(|x| {
                format!(
                    "{} {}{}",
                    x.label,
                    percent(x.fill_permille),
                    if x.failed {
                        " failed"
                    } else if x.evacuating {
                        " evacuating"
                    } else {
                        ""
                    }
                )
            })
            .collect();
        t.push_str(&format!(
            "  {}: {} full, {} ({})\n",
            n.name,
            percent(n.fill_permille),
            n.state.name(),
            disks.join(", ")
        ));
    }
    t
}

/// The text of one look without a tracker (`dev rebalance`).
pub fn doc_text(d: &RebalanceDoc) -> String {
    view_text(&RebalanceView {
        doc: d.clone(),
        rate: d.rate,
        eta_secs: d.eta_secs,
        moved_run_bytes: d.moved_bytes,
        done_permille: None,
    })
}

// ---- asking the nodes -----------------------------------------------------------------------------

/// Now in unix milliseconds.
fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// A node's `GET path` answer as its document type; `Err` with why when it gave none or one that
/// does not read.
async fn ask<T: serde::de::DeserializeOwned>(nd: &DevNode, path: &str) -> Result<T, String> {
    dh::admin_doc(nd, path).await
}

/// `dev rebalance`: one look at every node of the running environment.
///
/// # Errors
/// No running environment.
pub async fn rebalance() -> anyhow::Result<RebalanceDoc> {
    let dev = dev::load_dev()?;
    let store = dev.store_kind();
    let at_ms = now_ms();
    let (mut map, mut draining) = (None, Vec::new());
    if store == StoreKind::V1 {
        let ctl = dev::dev_ctl(&dev);
        if let Ok(Some((_, m))) = super::map::published(&ctl, dev::DEV_ENV, dev::DEV_CLUSTER).await
        {
            draining = m
                .disks
                .iter()
                .filter(|d| d.state == DiskState::Draining)
                .map(|d| d.id)
                .collect();
            map = Some(m);
        }
    }
    let map_epoch = map.as_ref().map(|m| m.epoch);
    // each map server's PG report, by its id (a dev node is the map's server of its name)
    let mut reports = std::collections::BTreeMap::new();
    let mut nodes = Vec::new();
    for nd in &dev.nodes {
        let disks = match ask::<DisksDoc>(nd, "/admin/disks").await {
            Ok(v) => super::sites::disk_status_from(&nd.name, &v),
            Err(why) => {
                nodes.push(NodeFill::unanswered(&nd.name, &why));
                continue;
            }
        };
        let fill = match store {
            StoreKind::Block => node_fill_block(&disks),
            StoreKind::V1 => {
                // a report that does not answer or read is a node that did not answer (it was its
                // fills alone, as if it had no PG engine)
                let pg = match ask::<PgHealth>(nd, "/admin/pg/status").await {
                    Ok(h) => Some(h),
                    Err(why) => {
                        nodes.push(NodeFill::unanswered(&nd.name, &why));
                        continue;
                    }
                };
                let server = map
                    .as_ref()
                    .and_then(|m| m.servers.iter().find(|s| s.name == nd.name));
                if let (Some(s), Some(h)) = (server, pg.as_ref()) {
                    reports.insert(s.id, h.clone());
                }
                node_fill_v1(&disks, pg.as_ref(), &draining)
            }
        };
        nodes.push(fill);
    }
    // a store without a map has nothing to settle; a node that did not answer has not settled
    let settled = match store {
        StoreKind::V1 => Some(
            map.as_ref()
                .is_none_or(|m| map_settled(m, &reports, at_ms / 1000)),
        ),
        StoreKind::Block => None,
    };
    Ok(combine(store, at_ms, nodes, map_epoch, settled))
}

/// How the data of a real environment moves: each server of `cluster`'s published map from its
/// newest heartbeat in the control database (`node_status`: its fill and its PG engine's report).
/// A server that never reported is left out; so is a node the map does not list.
///
/// # Errors
/// The control database does not answer.
pub async fn of_heartbeats(
    ctl: &super::control::Ctl,
    env: &str,
    cluster: &str,
) -> anyhow::Result<RebalanceDoc> {
    let at_ms = now_ms();
    let published = super::map::published(ctl, env, cluster)
        .await?
        .map(|(_, m)| m);
    let draining: Vec<DiskId> = published
        .iter()
        .flat_map(|m| m.disks.iter())
        .filter(|d| d.state == DiskState::Draining)
        .map(|d| d.id)
        .collect();
    let names: std::collections::BTreeMap<i64, String> = ctl
        .nodes(None)
        .await?
        .into_iter()
        .map(|n| (n.id, n.name))
        .collect();
    // the control database's clock beside each row: a report's age is read on it, never on this
    // computer's (ARCH27 K8-5); `*`, so a database without `received_at` still answers
    let sql = format!(
        "select *, {} as db_now from node_status order by node_id",
        azlin_proto::control::DB_NOW_SQL
    );
    let rows = ctl.rows(&sql, vec![]).await?;
    let mut reports = std::collections::BTreeMap::new();
    let mut nodes = Vec::new();
    let mut db_now: Option<i64> = None;
    for r in &rows {
        let Some(id) = r.get("node_id").and_then(|v| v.parse::<i64>().ok()) else {
            continue;
        };
        let num = |k: &str| r.get(k).and_then(|v| v.parse::<i64>().ok());
        let heard = num("db_now")
            .map(|t| azlin_proto::control::Heard::new(t, num("received_at"), num("reported_at")));
        db_now = db_now.or(heard.map(|h| h.db_now.get()));
        let in_map = published
            .as_ref()
            .is_none_or(|m| u32::try_from(id).is_ok_and(|s| m.server(s).is_some()));
        if !in_map {
            continue;
        }
        let number = |k: &str| r.get(k).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
        let pg = r
            .get("pg_health")
            .and_then(|b| serde_json::from_str::<PgHealth>(b).ok());
        if let (Ok(server), Some(h)) = (ServerId::try_from(id), pg.as_ref()) {
            reports.insert(server, on_db_clock(h, heard));
        }
        let name = names.get(&id).cloned().unwrap_or_else(|| id.to_string());
        nodes.push(node_fill_heartbeat(
            &name,
            number("disk_used"),
            number("disk_total"),
            pg.as_ref(),
            &draining,
        ));
    }
    // every server of the map, fresh and settled under its epoch: one that never reported, went
    // quiet or settled under an older version has not
    let now = db_now.unwrap_or(at_ms / 1000);
    let settled = published.as_ref().map(|m| map_settled(m, &reports, now));
    Ok(combine(
        StoreKind::V1,
        at_ms,
        nodes,
        published.map(|m| m.epoch),
        settled,
    ))
}

/// `dev rebalance --watch`: a look every `every`, each through `on` with the tracker's view,
/// until `on` answers false.
///
/// # Errors
/// No running environment.
pub async fn watch(
    every: Duration,
    mut on: impl FnMut(&RebalanceView) -> bool,
) -> anyhow::Result<()> {
    let mut tracker = Tracker::default();
    loop {
        let view = tracker.push(rebalance().await?);
        if !on(&view) {
            return Ok(());
        }
        tokio::time::sleep(every).await;
    }
}

#[cfg(test)]
#[path = "rebalance_tests.rs"]
mod tests;
