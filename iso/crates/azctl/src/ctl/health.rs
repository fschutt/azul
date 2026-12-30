//! The storage's health from the operator's laptop: `azctl check` ("is everything OK?"),
//! `azctl repair now|pause|resume|status`, `azctl scrub start` and `azctl disk compact`.
//!
//! Every server of the published map does the work on its own disks through its admin endpoint
//! (`/admin/pg/...`): the check reads the sampled chunks' shards where they lie, so no data
//! reaches the laptop, only the verdicts. azctl adds what only it sees (each server's
//! configuration check, the SMART snapshots in Turso, which nodes answered) and
//! `azlin_proto::pghealth::assess` turns it all into one green, amber or red verdict with its
//! reasons. AzCtl's Health page shows the same documents (`--json`).

use std::collections::BTreeMap;
use std::time::Duration;

use azlin_proto::control::Node;
use azlin_proto::hwcheck::{Level, Row};
use azlin_proto::pghealth::{
    assess, eta_secs, CheckInput, Histogram, NodeCheck, PgHealth, Priority, SmartFlag,
};
use azlin_proto::placement::{ClusterMap, DiskId, Placer, ServerId};
use serde::Serialize;
use serde_json::{json, Value};

use super::ops::{DiskRow, Ops};
use super::out;
use super::signed::Signed;
use super::{map, servers, sites};
use azinit::util::{human_bytes, human_secs, now};

/// How long one server's check may take: a survey of its groups and the sampled reads.
const CHECK_TIMEOUT: Duration = Duration::from_secs(300);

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
    let mut answers = Vec::new();
    let mut unreachable = Vec::new();
    for n in &nodes {
        // a named group goes to the server that acts for it; the others report their health
        let body = match pg {
            Some(p) if acting.is_some_and(|a| i64::from(a) == n.id) => {
                json!({ "pg": p, "deep": deep })
            }
            Some(_) => json!({ "sample": 0 }),
            None => json!({ "sample": sample, "deep": deep }),
        };
        match sites::admin_post_with(ops, n, "/admin/pg/check", body, CHECK_TIMEOUT).await {
            Ok(text) => match serde_json::from_str::<NodeCheck>(&text) {
                Ok(c) => answers.push(c),
                Err(e) => {
                    unreachable.push(format!("{} (an answer that does not parse: {e})", n.name))
                }
            },
            Err(e) => unreachable.push(format!("{} ({e})", n.name)),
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
            n.chunks.len(),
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
        let r = ops.admin_get(n, "/admin/pg/status").await;
        let parsed =
            r.and_then(|t| serde_json::from_str::<PgHealth>(&t).map_err(|e| e.to_string()));
        match parsed {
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
                    error: Some(e),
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
    /// What it answered (a compaction's progress, `{"ok": true}`); none when it failed.
    pub answer: Option<Value>,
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
    fn push(&mut self, node: &str, r: Result<Value, String>) {
        let (answer, error) = match r {
            Ok(v) => (Some(v), None),
            Err(e) => (None, Some(e)),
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

async fn post(ops: &Ops, n: &Signed<Node>, path: &str, body: Value) -> Result<Value, String> {
    let text = sites::admin_post(ops, n, path, body)
        .await
        .map_err(|e| e.to_string())?;
    serde_json::from_str(&text).map_err(|e| format!("{e}: {text}"))
}

/// `azctl repair now [--disk D | --pg P]`, `pause [--for 4h]`, `resume`: on the disk's server,
/// or on every server of the map.
pub async fn repair_trigger(
    ops: &Ops,
    cluster: &str,
    action: &str,
    disk: Option<DiskId>,
    pg: Option<u32>,
    for_secs: Option<azlin_proto::units::Secs>,
) -> anyhow::Result<TriggerDoc> {
    let (m, nodes) = servers_of(ops, cluster).await?;
    let targets: Vec<&Signed<Node>> = match disk {
        Some(d) => vec![owner(&m, &nodes, d)?],
        None => nodes.iter().collect(),
    };
    let body = json!({ "action": action, "disk": disk, "pg": pg, "for_secs": for_secs });
    let mut doc = TriggerDoc {
        action: format!("repair {action}"),
        nodes: Vec::new(),
    };
    for n in targets {
        let r = post(ops, n, "/admin/pg/repair", body.clone()).await;
        doc.push(&n.name, r);
    }
    Ok(doc)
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
    let r = post(
        ops,
        n,
        "/admin/pg/scrub",
        json!({ "disk": disk, "deep": deep }),
    )
    .await;
    let mut doc = TriggerDoc {
        action: format!(
            "{} scrub of disk {disk}",
            if deep { "deep" } else { "light" }
        ),
        nodes: Vec::new(),
    };
    doc.push(&n.name, r);
    Ok(doc)
}

/// `azctl disk compact <disk> --abort`: the disk comes back at once, as it was.
pub async fn compact_abort(ops: &Ops, cluster: &str, disk: DiskId) -> anyhow::Result<TriggerDoc> {
    let (m, nodes) = servers_of(ops, cluster).await?;
    let n = owner(&m, &nodes, disk)?;
    let body = json!({ "disk": disk, "action": "abort" });
    let r = post(ops, n, "/admin/pg/compact", body).await;
    let mut doc = TriggerDoc {
        action: format!("compaction abort of disk {disk}"),
        nodes: Vec::new(),
    };
    doc.push(&n.name, r);
    Ok(doc)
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
    let action = if dry_run { "check" } else { "start" };
    let answer = post(
        ops,
        n,
        "/admin/pg/compact",
        json!({ "disk": disk, "action": action }),
    )
    .await
    .map_err(|e| out::err(out::REFUSED, format!("{}: {e}", n.name)))?;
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
    a.finish(answer);
    Ok(a)
}

#[cfg(test)]
#[path = "health_tests.rs"]
mod tests;
