//! The storage's health from the operator's laptop: `azctl check` ("is everything OK?"),
//! `azctl repair now|pause|resume|status`, `azctl scrub start` and `azctl disk compact`.
//!
//! Every server of the published map does the work on its own disks, and gets a signed order for it
//! (`super::server_orders`): the check reads the sampled chunks' shards where they lie, so no data
//! reaches the laptop, only the verdicts. azctl adds what only it sees (each server's
//! configuration check, the SMART snapshots in Turso, which nodes answered) and
//! `azlin_proto::pghealth::assess` turns it all into one green, amber or red verdict with its
//! reasons. AzCtl's Health page shows the same documents (`--json`).

use std::collections::BTreeMap;

use azinit::contract::orders::pieces::{
    Chunks, First, Groups, Pause, PiecesDone, PiecesOrder, Reads,
};
use azlin_proto::control::Node;
use azlin_proto::hwcheck::{Level, Row};
use azlin_proto::pghealth::{
    assess, eta_secs, CheckInput, Histogram, NodeCheck, PgHealth, Priority, SmartFlag,
};
use azlin_proto::placement::{ClusterMap, DiskId, Placer, ServerId};
use azlin_proto::units::Secs;
use serde::Serialize;
use serde_json::json;

use super::ops::{DiskRow, Ops};
use super::out;
use super::signed::Signed;
use super::{map, servers};
use azinit::util::{human_bytes, human_secs, now};

/// The published map and the nodes of its servers.
async fn servers_of(ops: &Ops, cluster: &str) -> anyhow::Result<(ClusterMap, Vec<Signed<Node>>)> {
    let Some((_, m)) = map::published(&ops.ctl, &ops.env, cluster).await? else {
        return Err(out::err(
            out::NOT_FOUND,
            format!("cluster {cluster} has no published map (`azctl map apply`)"),
        ));
    };
    let nodes = ops
        .ctl
        .nodes(None)
        .await?
        .into_iter()
        .filter(|n| m.members().any(|s| i64::from(s.id) == n.id))
        .collect();
    Ok((m, nodes))
}

/// The node that holds `disk` in the map.
fn owner<'a>(
    m: &ClusterMap,
    nodes: &'a [Signed<Node>],
    disk: DiskId,
) -> anyhow::Result<&'a Signed<Node>> {
    let server = m
        .disk(disk)
        .map(|d| d.server)
        .ok_or_else(|| out::err(out::NOT_FOUND, format!("disk {disk} is not in the map")))?;
    nodes
        .iter()
        .find(|n| n.id == i64::from(server))
        .ok_or_else(|| out::err(out::NOT_FOUND, format!("server {server} has no node row")))
}

/// The server that acts for `pg` while every disk is up: the server of its first position.
pub fn acting_server(m: &ClusterMap, pg: u32) -> Option<ServerId> {
    let p = Placer::new(m).place(pg).ok()?;
    let d = p.disks.first()?;
    m.disk(*d).map(|k| k.server)
}

/// The SMART part of the check's input from the read of the disks: the flags, why the read failed, and
/// how many disks were read. An empty list of flags beside disks that were read is a green "No SMART
/// warnings"; a read that failed (REVIEW28 C2-19) and a read that found no disk at all (X-AR3-N8) must not
/// look like one: the verdict counts the disks.
pub fn smart_input(read: Result<Vec<DiskRow>, String>) -> (Vec<SmartFlag>, Option<String>, usize) {
    match read {
        Ok(rows) => (smart_flags(&rows), None, rows.len()),
        Err(why) => (Vec::new(), Some(why), 0),
    }
}

/// SMART warnings from the newest `disk_health` row of every disk: a failed or unhealthy disk
/// is red, growing defects, I/O errors and heat amber.
pub fn smart_flags(rows: &[DiskRow]) -> Vec<SmartFlag> {
    let mut out = Vec::new();
    for r in rows {
        let mut what = Vec::new();
        let mut level = Level::Amber;
        match r.state.as_str() {
            "failed" => {
                level = Level::Red;
                what.push("failed (the node says so)".to_string());
            }
            "unhealthy" => {
                level = Level::Red;
                what.push("SMART overall health failed".to_string());
            }
            _ => {}
        }
        if let Some(n) = r.pending.filter(|n| *n > 0) {
            what.push(format!("{n} pending sectors"));
        }
        if let Some(n) = r.reallocated.filter(|n| *n > 0) {
            what.push(format!("{n} reallocated sectors"));
        }
        if r.io_errors > 0 {
            what.push(format!("{} I/O errors", r.io_errors));
        }
        if r.temp_c.is_some_and(|t| t > 55) {
            what.push(format!("{} °C", r.temp_c.unwrap_or(0)));
        }
        if !what.is_empty() {
            out.push(SmartFlag {
                node: r.node.clone(),
                disk: r.disk.clone(),
                level,
                what: what.join(", "),
            });
        }
    }
    out
}

/// `azctl check`'s document.
#[derive(Debug, Clone, Serialize)]
pub struct CheckDoc {
    pub cluster: String,
    pub at: azlin_proto::units::UnixSecs<azlin_proto::units::OperatorClock>,
    /// The published map's epoch.
    pub epoch: Option<u64>,
    pub verdict: Level,
    /// The reasons, one per thing looked at; the worst decides the verdict.
    pub rows: Vec<Row>,
    /// Every node's placement groups added up.
    pub histogram: Histogram,
    /// What each node answered.
    pub nodes: Vec<NodeCheck>,
    pub unreachable: Vec<String>,
    pub sample: u32,
    pub pg: Option<u32>,
    pub deep: bool,
}

/// `azctl check [--sample N] [--pg P] [--deep]`.
pub async fn check(
    ops: &Ops,
    cluster: &str,
    sample: u32,
    pg: Option<u32>,
    deep: bool,
) -> anyhow::Result<CheckDoc> {
    let (m, nodes) = servers_of(ops, cluster).await?;
    let acting = pg.and_then(|p| acting_server(&m, p));
    let chunks = if deep { Chunks::All } else { Chunks::OneOfEach };
    let mut answers = Vec::new();
    let mut unreachable = Vec::new();
    for n in &nodes {
        // a named group goes to the server that acts for it; the others report their health
        let groups = match pg {
            Some(p) if acting.is_some_and(|a| i64::from(a) == n.id) => Groups::This(p),
            Some(_) => Groups::ByChance(0),
            None => Groups::ByChance(sample),
        };
        match ops.check_pieces(n, groups, chunks).await {
            Ok(check) => answers.push(check),
            Err(e) => unreachable.push(format!("{} ({e:#})", n.name)),
        }
    }
    // what could not be read goes into the verdict as unverified, not into the stderr only
    // (REVIEW28 C2-19: an empty list of flags read as "No SMART warnings", GREEN)
    let mut config = Vec::new();
    let mut unread = Vec::new();
    for s in m.members() {
        match servers::status(&ops.ctl, &ops.env, cluster, s.id).await {
            Ok(doc) => config.push((s.name.clone(), doc.check)),
            Err(e) => {
                say!("{}: no configuration check: {e}", s.name);
                unread.push(format!("the configuration check of {} ({e:#})", s.name));
            }
        }
    }
    let read = ops
        .disks_doc()
        .await
        .map(|d| d.disks)
        .map_err(|e| format!("{e:#}"));
    if let Err(e) = &read {
        say!("SMART snapshots not read: {e}");
    }
    let (smart, smart_unread, smart_disks) = smart_input(read);
    // the off-site copy's lag: the leader copies, every server says what it knows
    let mut offsite = Vec::new();
    for n in &nodes {
        match super::offsite::status_of(ops, n).await {
            Ok(v) => offsite.push(v),
            Err(e) => say!("{}: no off-site status: {e:#}", n.name),
        }
    }
    let input = CheckInput {
        now: now(),
        published_epoch: Some(m.epoch),
        servers: m.members().count(),
        nodes: answers,
        unreachable,
        config,
        smart,
        smart_unread,
        smart_disks,
        unread,
        offsite_lag_secs: super::offsite::lag_of(&offsite)
            .and_then(azlin_proto::units::Secs::from_i64),
        offsite_unreadable: super::offsite::unreadable_of(&offsite),
    };
    let a = assess(&input);
    // what only azctl sees: the newest export a server made, opened with this computer's key
    // (B4-8) - the control plane's backup is no backup until something opens it
    let mut rows = a.rows;
    let export = super::backup::node_export(&ops.cfg, &ops.env, &ops.ctl).await;
    rows.push(super::backup::node_export_row(&export));
    Ok(CheckDoc {
        cluster: cluster.to_string(),
        at: azlin_proto::units::UnixSecs::new(input.now),
        epoch: Some(m.epoch),
        verdict: azlin_proto::hwcheck::worst(&rows),
        rows,
        histogram: a.histogram,
        nodes: input.nodes,
        unreachable: input.unreachable,
        sample,
        pg,
        deep,
    })
}

fn verdict_word(l: Level) -> &'static str {
    match l {
        Level::Green => "GREEN - everything is OK",
        Level::Amber => "AMBER - working, with something to watch",
        Level::Red => "RED - needs you now",
    }
}

pub fn check_text(d: &CheckDoc) -> String {
    let mut t = format!(
        "cluster {}, map epoch {}: {}\n",
        d.cluster,
        d.epoch.map(|e| e.to_string()).unwrap_or_else(|| "-".into()),
        verdict_word(d.verdict)
    );
    for r in &d.rows {
        t.push_str(&format!("  [{}] {}\n", servers::mark(r.level), r.title));
        if r.level != Level::Green {
            t.push_str(&format!("         {}\n", r.detail));
            if !r.fix.is_empty() {
                t.push_str(&format!("         fix: {}\n", r.fix));
            }
        }
    }
    let h = &d.histogram;
    t.push_str(&format!(
        "placement groups: 6/6 {}, 5/6 {}, 4/6 {}, below {}\n",
        h.pgs[6],
        h.pgs[5],
        h.pgs[4],
        h.below(4)
    ));
    for n in &d.nodes {
        t.push_str(&format!(
            "  {}: {} chunks checked, {} groups, epoch {}\n",
            n.name,
            n.checked(),
            n.health.acting_pgs,
            n.epoch.map(|e| e.to_string()).unwrap_or_else(|| "-".into())
        ));
        for e in n.errors.iter().take(3) {
            t.push_str(&format!("    {e}\n"));
        }
    }
    t
}

/// One node in `azctl repair status`.
#[derive(Debug, Clone, Serialize)]
pub struct NodeRepair {
    pub name: String,
    /// Its engine's health; none when it did not answer.
    pub health: Option<PgHealth>,
    pub error: Option<String>,
}

/// `azctl repair status`: the backlog by priority, bytes left and the time to go, per node and
/// together; backfill and substitutes going home are the rebalancing after a map change.
#[derive(Debug, Clone, Serialize)]
pub struct RepairStatusDoc {
    pub cluster: String,
    pub epoch: Option<u64>,
    pub nodes: Vec<NodeRepair>,
    pub backlog: BTreeMap<Priority, u64>,
    pub bytes_left: u64,
    pub rate: u64,
    pub eta_secs: Option<azlin_proto::units::Secs>,
    /// Nodes whose repair is paused.
    pub paused: Vec<String>,
    /// Every node answered and has every group whole and in place.
    pub settled: bool,
}

pub async fn repair_status(ops: &Ops, cluster: &str) -> anyhow::Result<RepairStatusDoc> {
    let (m, nodes) = servers_of(ops, cluster).await?;
    let mut doc = RepairStatusDoc {
        cluster: cluster.to_string(),
        epoch: Some(m.epoch),
        nodes: Vec::new(),
        backlog: BTreeMap::new(),
        bytes_left: 0,
        rate: 0,
        eta_secs: None,
        paused: Vec::new(),
        settled: true,
    };
    for n in &nodes {
        match ops.pieces_health(n).await {
            Ok(h) => {
                for (p, c) in &h.backlog {
                    *doc.backlog.entry(*p).or_default() += c;
                }
                doc.bytes_left = doc.bytes_left.saturating_add(h.bytes_left);
                doc.rate = doc.rate.saturating_add(h.rate);
                if h.paused {
                    doc.paused.push(n.name.clone());
                }
                doc.settled &= h.settled;
                doc.nodes.push(NodeRepair {
                    name: n.name.clone(),
                    health: Some(h),
                    error: None,
                });
            }
            Err(e) => {
                doc.settled = false;
                doc.nodes.push(NodeRepair {
                    name: n.name.clone(),
                    health: None,
                    error: Some(format!("{e:#}")),
                });
            }
        }
    }
    doc.eta_secs = eta_secs(doc.bytes_left, doc.rate);
    Ok(doc)
}

pub fn repair_status_text(d: &RepairStatusDoc) -> String {
    let mut t = if d.settled {
        format!(
            "cluster {}: every placement group is whole and in place\n",
            d.cluster
        )
    } else if d.backlog.is_empty() && d.bytes_left == 0 {
        // a node has just started, did not answer, or has not looked since a server went or came back
        format!(
            "cluster {}: not known yet whether there is something to copy or rebuild; ask again in a minute and \
             stop no server until then\n",
            d.cluster
        )
    } else {
        format!(
            "cluster {}: {} to copy or rebuild at {}/s, done in {}\n",
            d.cluster,
            human_bytes(d.bytes_left),
            human_bytes(d.rate),
            d.eta_secs
                .map(|s| human_secs(s.to_i64()))
                .unwrap_or_else(|| "unknown".into())
        )
    };
    for (p, n) in &d.backlog {
        t.push_str(&format!("  {:<9} {n} groups\n", p.as_str()));
    }
    if !d.paused.is_empty() {
        t.push_str(&format!(
            "  paused on {} (`azctl repair resume`)\n",
            d.paused.join(", ")
        ));
    }
    for n in &d.nodes {
        if let Some(e) = &n.error {
            t.push_str(&format!("  {}: no answer ({e})\n", n.name));
        }
        if let Some(unsaved) = n.health.as_ref().map(|h| h.unsaved).filter(|n| *n > 0) {
            t.push_str(&format!(
                "  {}: {unsaved} chunks of uploads that were not finished are left out; they hold no update\n",
                n.name
            ));
        }
    }
    t
}

/// One node's answer to a trigger.
#[derive(Debug, Clone, Serialize)]
pub struct NodeAnswer {
    pub node: String,
    /// What it answered, for example how far a compaction is; none when it failed.
    pub answer: Option<PiecesDone>,
    /// Why it refused or did not answer.
    pub error: Option<String>,
}

/// What a trigger did on each node.
#[derive(Debug, Clone, Serialize)]
pub struct TriggerDoc {
    pub action: String,
    pub nodes: Vec<NodeAnswer>,
}

impl TriggerDoc {
    fn push(&mut self, node: &str, r: anyhow::Result<PiecesDone>) {
        let (answer, error) = match r {
            Ok(done) => (Some(done), None),
            Err(e) => (None, Some(format!("{e:#}"))),
        };
        self.nodes.push(NodeAnswer {
            node: node.to_string(),
            answer,
            error,
        });
    }

    pub fn text(&self) -> String {
        let mut t = String::new();
        for n in &self.nodes {
            match &n.error {
                None => t.push_str(&format!("{}: {} done\n", n.node, self.action)),
                Some(e) => t.push_str(&format!("{}: {} failed: {e}\n", n.node, self.action)),
            }
        }
        t
    }

    pub fn ok(&self) -> bool {
        self.nodes.iter().all(|n| n.error.is_none())
    }
}

/// `azctl repair now [--disk D | --pg P]`: on the disk's server, or on every server of the map.
pub async fn repair_now(ops: &Ops, cluster: &str, first: First) -> anyhow::Result<TriggerDoc> {
    let (m, nodes) = servers_of(ops, cluster).await?;
    let targets: Vec<&Signed<Node>> = match first {
        First::Disk(disk) => vec![owner(&m, &nodes, disk)?],
        First::TheWorst | First::Group(_) => nodes.iter().collect(),
    };
    Ok(tell(ops, "repair now", &targets, &PiecesOrder::Repair(first)).await)
}

/// `azctl repair pause [--for 4h]`: on every server of the map.
pub async fn repair_pause(ops: &Ops, cluster: &str, for_: Secs) -> anyhow::Result<TriggerDoc> {
    let (_, nodes) = servers_of(ops, cluster).await?;
    let how_long = Pause::For(for_);
    let order = PiecesOrder::Pause { how_long };
    let targets: Vec<&Signed<Node>> = nodes.iter().collect();
    Ok(tell(ops, "repair pause", &targets, &order).await)
}

/// `azctl repair resume`: on every server of the map.
pub async fn repair_resume(ops: &Ops, cluster: &str) -> anyhow::Result<TriggerDoc> {
    let (_, nodes) = servers_of(ops, cluster).await?;
    let targets: Vec<&Signed<Node>> = nodes.iter().collect();
    Ok(tell(ops, "repair resume", &targets, &PiecesOrder::Resume).await)
}

/// Gives each of these servers the order. What one says does not stop the others.
async fn tell(
    ops: &Ops,
    action: &str,
    targets: &[&Signed<Node>],
    order: &PiecesOrder,
) -> TriggerDoc {
    let mut doc = TriggerDoc {
        action: action.to_string(),
        nodes: Vec::new(),
    };
    for n in targets {
        doc.push(&n.name, ops.tell(n, order.clone()).await);
    }
    doc
}

/// `azctl scrub start --disk D [--deep]`.
pub async fn scrub_start(
    ops: &Ops,
    cluster: &str,
    disk: DiskId,
    deep: bool,
) -> anyhow::Result<TriggerDoc> {
    let (m, nodes) = servers_of(ops, cluster).await?;
    let n = owner(&m, &nodes, disk)?;
    let (which, reads) = if deep {
        ("deep", Reads::Everything)
    } else {
        ("light", Reads::Heads)
    };
    let action = format!("{which} scrub of disk {disk}");
    let order = PiecesOrder::Scrub { disk, reads };
    Ok(tell(ops, &action, &[n], &order).await)
}

/// `azctl disk compact <disk> --abort`: the disk comes back at once, as it was.
pub async fn compact_abort(ops: &Ops, cluster: &str, disk: DiskId) -> anyhow::Result<TriggerDoc> {
    let (m, nodes) = servers_of(ops, cluster).await?;
    let n = owner(&m, &nodes, disk)?;
    let action = format!("compaction abort of disk {disk}");
    let order = PiecesOrder::StopCompacting { disk };
    Ok(tell(ops, &action, &[n], &order).await)
}

/// `azctl disk compact <disk> [--dry-run]`: the plan asks the disk's node whether it may start
/// (every group whole, no other disk of its groups away, nothing else compacting); the run
/// starts it. The node refuses with its reason either way.
pub async fn compact(
    ops: &Ops,
    cluster: &str,
    disk: DiskId,
    dry_run: bool,
) -> anyhow::Result<out::Action> {
    let (m, nodes) = servers_of(ops, cluster).await?;
    let n = owner(&m, &nodes, disk)?;
    let order = if dry_run {
        PiecesOrder::MayCompact { disk }
    } else {
        PiecesOrder::Compact { disk }
    };
    let answer = ops.tell(n, order).await?;
    let mut a = out::Action::new(
        "disk compact",
        dry_run,
        format!(
            "Disk {disk} on {} leaves service for a compaction and comes back when it is done",
            n.name
        ),
    );
    a.steps = vec![
        format!("{} puts disk {disk} into maintenance: its placement groups are read from their other shards, new shards go to substitutes; no repair starts for it", n.name),
        "its sealed volumes are rewritten oldest first, the live shards in group order, each checked against its hashes (a deep scrub for free)".into(),
        "the old volumes go once the index points at the new copies: the dead space is free".into(),
        "the disk comes back and the substitutes' shards move home".into(),
    ];
    a.warnings = vec![
        "while it runs, the disk's placement groups have 5 of 6 shards".into(),
        "another disk failing stops it at once and brings this disk back as it was".into(),
    ];
    a.details = json!({ "disk": disk, "node": n.name });
    a.finish(json!(answer));
    Ok(a)
}

#[cfg(test)]
#[path = "health_tests.rs"]
mod tests;
