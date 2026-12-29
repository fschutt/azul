//! Sites, placement and migrations (§7.14): where servers stand (a provider's location, our own rack),
//! which image each site boots, which site new buckets prefer, and how a site is emptied without
//! downtime (`site drain --move`). Also the runtime disk operations of a node (`azctl disk ...`) and
//! the planned move of a node to another server with its disks (`azctl node move --keep-data`).

use std::collections::BTreeMap;

use azlin_proto::admin_doc::DisksDoc;
use azlin_proto::args;
use azlin_proto::control::rows::row_site;
use azlin_proto::control::{Block, Bucket, Node, Site};
use serde::Serialize;
use serde_json::{json, Value};

use super::command_spec;
use super::config::{confirm, CtlConfig};
use super::control::Ctl;
use super::operation::{self, Operation};
use super::ops::Ops;
use super::out::{self, Action};
use super::signed::Signed;
use super::target::{self, Claim, Intent, Target, TargetKind, Targets};
use super::{fleet, providers};
use azinit::util::{human_bytes, now};

pub async fn sites(ctl: &Ctl) -> anyhow::Result<Vec<Site>> {
    Ok(ctl
        .client
        .query("select * from sites order by weight desc, name", vec![])
        .await?
        .iter()
        .map(row_site)
        .collect())
}

pub async fn site_by_name(ctl: &Ctl, name: &str) -> anyhow::Result<Site> {
    sites(ctl)
        .await?
        .into_iter()
        .find(|s| s.name == name)
        .ok_or_else(|| anyhow::anyhow!("no site {name} (`azctl site list`)"))
}

pub async fn create(
    ctl: &Ctl,
    name: &str,
    provider: &str,
    location: Option<&str>,
    profile: &str,
    weight: i64,
    notes: Option<&str>,
) -> anyhow::Result<Site> {
    anyhow::ensure!(
        super::providers::configured::valid_name(provider),
        "--provider {provider:?}: the name of the site's provider (`azctl providers list`), or own for our own rack"
    );
    super::profiles::require_registered(ctl, profile).await?;
    ctl.client
        .execute(
            "insert into sites(name, provider, location, profile, weight, draining, notes, created_at) values(?,?,?,?,?,0,?,?)",
            args![name, provider, location, profile, weight, notes, now()],
        )
        .await?;
    site_by_name(ctl, name).await
}

pub async fn set(
    ctl: &Ctl,
    name: &str,
    weight: Option<i64>,
    profile: Option<&str>,
    provider: Option<&str>,
    location: Option<&str>,
    notes: Option<&str>,
) -> anyhow::Result<Site> {
    site_by_name(ctl, name).await?;
    if let Some(p) = profile {
        super::profiles::require_registered(ctl, p).await?;
    }
    let fields: Vec<(&str, azlin_proto::hrana::Value)> = [
        weight.map(|w| ("weight", azlin_proto::hrana::Value::from(w))),
        profile.map(|t| ("profile", t.into())),
        provider.map(|p| ("provider", p.into())),
        location.map(|l| ("location", l.into())),
        notes.map(|n| ("notes", n.into())),
    ]
    .into_iter()
    .flatten()
    .collect();
    for (col, v) in fields {
        ctl.client
            .execute(
                &format!("update sites set {col} = ? where name = ?"),
                vec![v, name.into()],
            )
            .await?;
    }
    site_by_name(ctl, name).await
}

/// `site prefer <name>`: this site gets `weight`, every other site at most `others`.
pub async fn prefer(ctl: &Ctl, name: &str, weight: i64, others: i64) -> anyhow::Result<Vec<Site>> {
    site_by_name(ctl, name).await?;
    ctl.client
        .execute(
            "update sites set weight = min(weight, ?) where name != ?",
            args![others, name],
        )
        .await?;
    ctl.client
        .execute(
            "update sites set weight = ? where name = ?",
            args![weight, name],
        )
        .await?;
    ctl.log_done(
        "ctl",
        "site-prefer",
        Some(&format!("{name}: weight {weight}, others <= {others}")),
    )
    .await;
    sites(ctl).await
}

pub async fn set_draining(ctl: &Ctl, name: &str, on: bool) -> anyhow::Result<()> {
    site_by_name(ctl, name).await?;
    ctl.client
        .execute(
            "update sites set draining = ? where name = ?",
            args![on, name],
        )
        .await?;
    ctl.log_done(
        "ctl",
        if on { "site-drain" } else { "site-undrain" },
        Some(name),
    )
    .await;
    Ok(())
}

pub async fn node_set_site(
    ctl: &Ctl,
    node: &str,
    site: Option<&str>,
    profile: Option<&str>,
) -> anyhow::Result<()> {
    let n = ctl.node_by_name(node).await?;
    if let Some(s) = site {
        site_by_name(ctl, s).await?;
    }
    if let Some(p) = profile {
        super::profiles::require_registered(ctl, p).await?;
    }
    // signed (AZLINSEC17 fix 5)
    ctl.node_change(n.id, |row| {
        if let Some(s) = site {
            row.site = Some(s.to_string());
        }
        if let Some(t) = profile {
            row.profile = Some(t.to_string());
        }
    })
    .await
}

/// Records the datacenter (building) a node stands in (`node set-site --datacenter`; providers'
/// servers are synced by `node sync-datacenters`); an empty name clears it.
pub async fn node_set_datacenter(ctl: &Ctl, node: &str, datacenter: &str) -> anyhow::Result<()> {
    let n = ctl.node_by_name(node).await?;
    let dc = Some(datacenter.trim().to_string()).filter(|d| !d.is_empty());
    // signed (AZLINSEC17 fix 5)
    ctl.node_change(n.id, |row| row.datacenter = dc.clone())
        .await
}

/// One block's placement view: its sites, the lowest weight among them, whether any site drains, and
/// the free bytes from the latest heartbeats.
#[derive(Debug, Clone)]
pub struct Placement {
    pub block: Signed<Block>,
    pub sites: Vec<String>,
    pub weight: i64,
    pub draining: bool,
    pub free: i64,
    pub buckets: usize,
}

impl Placement {
    pub fn score(&self) -> i128 {
        if self.draining || self.weight <= 0 || self.block.backend != "local" {
            return -1;
        }
        self.free.max(0) as i128 * self.weight as i128
    }
}

pub async fn placements(ops: &Ops) -> anyhow::Result<Vec<Placement>> {
    let (blocks, nodes, statuses) = ops.fleet().await?;
    let sites: BTreeMap<String, Site> = sites(&ops.ctl)
        .await?
        .into_iter()
        .map(|s| (s.name.clone(), s))
        .collect();
    let buckets = ops.ctl.buckets(None).await?;
    Ok(blocks
        .into_iter()
        .map(|b| {
            let bnodes: Vec<&Signed<Node>> = nodes.iter().filter(|n| n.block_id == b.id).collect();
            let site_names: Vec<String> = bnodes
                .iter()
                .filter_map(|n| n.site.clone())
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .collect();
            let bsites: Vec<&Site> = site_names.iter().filter_map(|s| sites.get(s)).collect();
            let weight = bsites.iter().map(|s| s.weight).min().unwrap_or(100);
            let draining = bsites.iter().any(|s| s.draining);
            let (used, total) = bnodes
                .iter()
                .filter_map(|n| statuses.iter().find(|s| s.node_id == n.id))
                .map(|s| (s.disk_used.unwrap_or(0), s.disk_total.unwrap_or(0)))
                .fold((0i64, 0i64), |a, x| (a.0 + x.0, a.1 + x.1));
            Placement {
                buckets: buckets
                    .iter()
                    .filter(|x| x.block_id == b.id && x.deleted_at.is_none())
                    .count(),
                block: b,
                sites: site_names,
                weight,
                draining,
                free: total - used,
            }
        })
        .collect())
}

/// The block new buckets go to: the best score among the local, non-draining blocks with weight > 0
/// (§7.3: the block with the most free space; §7.14: scaled by the site preference).
pub async fn pick_block(ops: &Ops, exclude: Option<i64>) -> anyhow::Result<Signed<Block>> {
    let ps = placements(ops).await?;
    best_block(&ps, exclude.as_slice())
        .map(|p| p.block.clone())
        .ok_or_else(|| anyhow::anyhow!(NO_BLOCK_TAKES_BUCKETS))
}

const NO_BLOCK_TAKES_BUCKETS: &str =
    "no block takes new buckets (every block drains, has weight 0, or is an overflow block)";

/// The placement that takes new buckets best (the highest score, none that drains), except the
/// blocks `not`. Pure: a drain's plan asks it with the draining site's own blocks left out, so it
/// needs no flag in the database to tell them apart.
pub fn best_block<'a>(ps: &'a [Placement], not: &[i64]) -> Option<&'a Placement> {
    ps.iter()
        .filter(|p| p.score() >= 0 && !not.contains(&p.block.id))
        .max_by_key(|p| p.score())
}

pub fn placement_text(ps: &[Placement]) -> String {
    let mut out = String::from(
        "block  layout  sites                 weight  free        buckets  placement\n",
    );
    for p in ps {
        out.push_str(&format!(
            "{:<6} {}+{:<4}  {:<21} {:>6}  {:>10}  {:>7}  {}\n",
            p.block.name,
            p.block.k,
            p.block.m,
            if p.sites.is_empty() {
                "-".into()
            } else {
                p.sites.join(",")
            },
            p.weight,
            human_bytes(p.free.max(0) as u64),
            p.buckets,
            if p.draining {
                "draining"
            } else if p.score() < 0 {
                "never"
            } else {
                "yes"
            }
        ));
    }
    out
}

/// The pending bucket moves (`bucket_move:<bucket>` = `<old block id>:<moved at>[:<new block id>]`,
/// [`azlin_proto::control::parse_bucket_move`]).
async fn pending_moves(ctl: &Ctl) -> anyhow::Result<BTreeMap<String, (i64, i64)>> {
    Ok(ctl
        .rows(
            "select key, value from node_config where key like 'bucket_move:%'",
            vec![],
        )
        .await?
        .into_iter()
        .filter_map(|r| {
            let key = r.get("key")?.strip_prefix("bucket_move:")?.to_string();
            let (old, at, _) = azlin_proto::control::parse_bucket_move(r.get("value")?)?;
            Some((key, (old, at)))
        })
        .collect())
}

pub async fn status_text(ops: &Ops) -> anyhow::Result<String> {
    let sites = sites(&ops.ctl).await?;
    let (blocks, nodes, statuses) = ops.fleet().await?;
    let buckets = ops.ctl.buckets(None).await?;
    let moves = pending_moves(&ops.ctl).await?;
    let mut out = String::new();
    if sites.is_empty() {
        out.push_str("no sites (`azctl site create --name dc-a --provider <provider> --location <where> --profile <profile>`)\n");
    }
    for s in &sites {
        let snodes: Vec<&Signed<Node>> = nodes
            .iter()
            .filter(|n| n.site.as_deref() == Some(&s.name))
            .collect();
        let block_ids: std::collections::BTreeSet<i64> =
            snodes.iter().map(|n| n.block_id).collect();
        let sblocks: Vec<&Signed<Block>> = blocks
            .iter()
            .filter(|b| block_ids.contains(&b.id))
            .collect();
        let sbuckets: Vec<&Bucket> = buckets
            .iter()
            .filter(|b| block_ids.contains(&b.block_id) && b.deleted_at.is_none())
            .collect();
        let (used, total) = snodes
            .iter()
            .filter_map(|n| statuses.iter().find(|st| st.node_id == n.id))
            .map(|st| (st.disk_used.unwrap_or(0), st.disk_total.unwrap_or(0)))
            .fold((0i64, 0i64), |a, x| (a.0 + x.0, a.1 + x.1));
        out.push_str(&format!(
            "site {:<14} {:<13} {:<8} profile {:<22} weight {:>4}  {}\n",
            s.name,
            s.provider,
            s.location.clone().unwrap_or_else(|| "-".into()),
            s.profile,
            s.weight,
            if s.draining { "DRAINING" } else { "placing" }
        ));
        out.push_str(&format!(
            "  nodes {:<3} blocks {:<3} buckets {:<4} used {} of {}\n",
            snodes.len(),
            sblocks.len(),
            sbuckets.len(),
            human_bytes(used.max(0) as u64),
            human_bytes(total.max(0) as u64)
        ));
        for n in &snodes {
            out.push_str(&format!(
                "    {:<6} block {:<4} slot {}  {}  {}\n",
                n.name,
                blocks
                    .iter()
                    .find(|b| b.id == n.block_id)
                    .map(|b| b.name.as_str())
                    .unwrap_or("?"),
                n.slot,
                n.profile.clone().unwrap_or_else(|| s.profile.clone()),
                n.ipv4.clone().unwrap_or_default()
            ));
        }
        if s.draining {
            let left: Vec<&str> = sbuckets.iter().map(|b| b.name.as_str()).collect();
            out.push_str(&format!(
                "  draining: {} bucket(s) still here{}\n",
                left.len(),
                if left.is_empty() {
                    String::new()
                } else {
                    format!(": {}", left.join(", "))
                }
            ));
        }
    }
    let unassigned: Vec<&str> = nodes
        .iter()
        .filter(|n| n.site.is_none())
        .map(|n| n.name.as_str())
        .collect();
    if !unassigned.is_empty() {
        out.push_str(&format!(
            "nodes without a site: {} (`azctl node set-site <node> --site <name>`)\n",
            unassigned.join(", ")
        ));
    }
    if !moves.is_empty() {
        out.push_str("pending bucket moves (old copy kept 7 days):\n");
        for (b, (old, at)) in &moves {
            out.push_str(&format!(
                "  {b}: from {} since {}\n",
                blocks
                    .iter()
                    .find(|x| x.id == *old)
                    .map(|x| x.name.as_str())
                    .unwrap_or("?"),
                azinit::util::human_secs(now() - at)
            ));
        }
    }
    out.push_str("\nplacement of new buckets:\n");
    out.push_str(&placement_text(&placements(ops).await?));
    Ok(out)
}

/// `site drain <name> [--move] [--finish]`: the site takes no new buckets; `--move` moves every bucket
/// of its blocks to the best other block (copy + switch, §7.10); `--finish` deletes the old copies
/// once their time is over ([`fleet::old_copy_kept`]: 7 days, or the bucket's version history when
/// that is longer; or with `--yes`). Without `--move` or `--finish`, or with `--dry-run`, only the
/// plan is returned and nothing is changed: the site is not marked draining (REVIEW28 C2-12 - it
/// was, and `bucket create` stopped placing there while the output said "plan only").
///
/// The answer is the action document (REVIEW28 WO-6): the plan names the buckets that move and the
/// old copies that go; the run's result lists what moved, what was finished and what failed (a
/// finish that failed for some bucket makes the run degraded, as it exits 1).
///
/// A run holds the site's lease (`site-drain:<site>`) from its first change to its end and goes on
/// from one bucket to the next only while it is its own (X-AR1-7); a plan holds none.
pub async fn drain(
    ops: &Ops,
    name: &str,
    do_move: bool,
    finish: bool,
    dry_run: bool,
    yes: bool,
) -> anyhow::Result<Action> {
    let plan_only = drain_is_plan(do_move, finish, dry_run);
    command_spec::within(
        &ops.ctl,
        "site drain",
        name,
        plan_only,
        |admitted| async move {
            drain_held(ops, name, do_move, finish, plan_only, yes, admitted.op()).await
        },
    )
    .await
}

/// Whether a `site drain` only plans: `--dry-run`, or neither `--move` nor `--finish`. The run's own
/// rule, which the command's admission asks too: a plan holds no lease.
#[must_use]
pub fn drain_is_plan(do_move: bool, finish: bool, dry_run: bool) -> bool {
    dry_run || !(do_move || finish)
}

/// [`drain`] under the lease of the run that calls it (`op`: none for the plan): `site drain` takes
/// it by its admission, before its arm runs.
pub async fn drain_held(
    ops: &Ops,
    name: &str,
    do_move: bool,
    finish: bool,
    plan_only: bool,
    yes: bool,
    op: Option<&Operation>,
) -> anyhow::Result<Action> {
    let ctl = &ops.ctl;
    site_by_name(ctl, name).await?;
    if !plan_only {
        set_draining(ctl, name, true).await?;
    }
    let ps = placements(ops).await?;
    let here: Vec<&Placement> = ps
        .iter()
        .filter(|p| p.sites.iter().any(|s| s == name))
        .collect();
    let here_ids: Vec<i64> = here.iter().map(|p| p.block.id).collect();
    let moves = pending_moves(ctl).await?;
    let buckets = ctl.buckets(None).await?;
    let blocks_here = if here.is_empty() {
        "it (no block has a node there)".to_string()
    } else {
        here.iter()
            .map(|p| p.block.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    // the best block outside the site: its own blocks are left out by id, whether or not the site
    // is marked draining yet
    let mut plan: Vec<(Bucket, Signed<Block>)> = Vec::new();
    let mut no_destination: Vec<String> = Vec::new();
    for p in &here {
        for b in buckets
            .iter()
            .filter(|b| b.block_id == p.block.id && b.deleted_at.is_none())
        {
            if moves.contains_key(&b.name) {
                continue;
            }
            match best_block(&ps, &here_ids) {
                Some(dst) => plan.push((b.clone(), dst.block.clone())),
                None => no_destination.push(b.name.clone()),
            }
        }
    }
    let pending_here: Vec<(&String, &(i64, i64))> = moves
        .iter()
        .filter(|(_, (old, _))| here.iter().any(|p| p.block.id == *old))
        .collect();
    // how long each old copy stays: 7 days, or the bucket's version history when that is longer
    let retention_of = |bucket: &str| {
        buckets
            .iter()
            .find(|x| x.name == bucket)
            .map_or(azlin_proto::units::Days::new(0), |x| x.retention_days)
    };
    let kept_of = |bucket: &str| fleet::old_copy_kept(retention_of(bucket));
    let block_name = |id: i64| {
        ps.iter()
            .find(|p| p.block.id == id)
            .map_or_else(|| format!("#{id}"), |p| p.block.name.clone())
    };
    // what each flag does is listed beside it; a bare plan lists both as "with --move" and
    // "with --finish"
    let bare = !do_move && !finish;
    let (show_moves, show_finish) = (do_move || bare, finish || bare);
    let mut targets = Vec::new();
    let mut steps = vec![format!(
        "mark site {name} draining: no new buckets go to {blocks_here}"
    )];
    let mut warnings = Vec::new();
    if show_moves {
        for (b, dst) in &plan {
            let days = fleet::old_copy_days(retention_of(&b.name)).get();
            steps.push(format!(
                "{}move bucket {} ({}) to block {} (copy, switch, redirect)",
                if bare { "with --move: " } else { "" },
                b.name,
                human_bytes(b.quota_bytes.get()),
                dst.name
            ));
            targets.push(Target::own(
                TargetKind::Bucket,
                format!(
                    "bucket {} is copied to block {} and switched to it; the old copy stays {days} days",
                    b.name, dst.name
                ),
            ));
        }
        for b in &no_destination {
            warnings.push(format!(
                "{b}: no block outside {name} takes new buckets; add capacity elsewhere first"
            ));
        }
    }
    if show_finish {
        for (b, (old, at)) in &pending_here {
            let kept = kept_of(b);
            let over = u64::try_from(now() - at).is_ok_and(|age| age >= kept.get());
            steps.push(format!(
                "{}delete the old copy of {b} on block {} (moved {} ago)",
                if bare { "with --finish: " } else { "" },
                block_name(*old),
                azinit::util::human_secs(now() - at)
            ));
            targets.push(Target::own(
                TargetKind::Bucket,
                format!("the old copy of bucket {b} on block {}", block_name(*old)),
            ));
            if !over {
                warnings.push(format!(
                    "{b}: its old copy has {} days to stay and they are not over; --yes forces it, and the versions a restore needs go with it",
                    fleet::old_copy_days(retention_of(b)).get()
                ));
            }
        }
    }
    let summary = if bare && plan_only {
        format!("Plan to drain site {name} (add --move to move its buckets, --finish to delete the old copies)")
    } else {
        format!("Drain site {name}: no new buckets go to {blocks_here}")
    };
    let mut a = Action::destroying("site drain", plan_only, summary, Targets::of(targets));
    a.steps = steps;
    a.warnings = warnings;
    a.details = json!({
        "site": name,
        "blocks": here.iter().map(|p| p.block.name.clone()).collect::<Vec<_>>(),
        "moves": plan.iter().map(|(b, dst)| json!({
            "bucket": b.name, "quota_bytes": b.quota_bytes.get(), "to": dst.name,
        })).collect::<Vec<_>>(),
        "old_copies": pending_here.iter().map(|(b, (old, at))| json!({
            "bucket": b, "from": block_name(*old), "moved_at": at,
            "over": u64::try_from(now() - at).is_ok_and(|age| age >= kept_of(b).get()),
        })).collect::<Vec<_>>(),
        "without_destination": no_destination,
        "move": do_move,
        "finish": finish,
    });
    if plan_only {
        return Ok(a);
    }
    let mut moved: Vec<Value> = Vec::new();
    if do_move {
        anyhow::ensure!(
            plan.is_empty()
                || confirm(
                    &format!("move {} bucket(s) off {name} now?", plan.len()),
                    yes
                )?,
            "cancelled"
        );
        for (b, dst) in &plan {
            // between buckets: a run whose lease went to another stops before the next move
            operation::checkpoint(op)?;
            fleet::bucket_move(ctl, &b.name, &dst.name, false, true).await?;
            moved.push(json!({ "bucket": b.name, "to": dst.name }));
        }
    }
    let mut finished: Vec<String> = Vec::new();
    let mut failed: Vec<Value> = Vec::new();
    if finish {
        for (b, (old, _)) in pending_here {
            operation::checkpoint(op)?;
            let to = ctl
                .buckets(None)
                .await?
                .into_iter()
                .find(|x| &x.name == b)
                .and_then(|x| {
                    ps.iter()
                        .find(|p| p.block.id == x.block_id)
                        .map(|p| p.block.name.clone())
                });
            if to.is_none() {
                continue;
            }
            match fleet::bucket_move_finish(ops, b, yes).await {
                Ok(()) => finished.push(b.clone()),
                Err(e) => {
                    let why = format!("{e:#}");
                    say!("  {b} (from block {}): {why}", block_name(*old));
                    a.warnings.push(format!(
                        "{b} (old copy on block {}) was not finished: {why}",
                        block_name(*old)
                    ));
                    failed.push(json!({ "bucket": b, "error": why }));
                }
            }
        }
    }
    let degraded = !failed.is_empty();
    a.finish(json!({
        "site": name,
        "moved": moved,
        "finished": finished,
        "failed": failed,
    }));
    Ok(if degraded { a.degraded() } else { a })
}

// ---- disks (§7.14): the node's runtime disk operations through its admin endpoint

pub async fn admin_post(
    ops: &Ops,
    n: &Signed<Node>,
    path: &str,
    body: Value,
) -> anyhow::Result<String> {
    admin_post_with(ops, n, path, body, std::time::Duration::from_secs(30)).await
}

/// [`admin_post`] with its own timeout (`azctl check` waits for a node's survey and reads).
pub async fn admin_post_with(
    ops: &Ops,
    n: &Signed<Node>,
    path: &str,
    body: Value,
    timeout: std::time::Duration,
) -> anyhow::Result<String> {
    let post = reqwest::Method::POST;
    let (st, text) = ops
        .admin_send(n, post, path, Some(&body), timeout)
        .await
        .map_err(|e| anyhow::anyhow!(e))?;
    let st = reqwest::StatusCode::from_u16(st).unwrap_or(reqwest::StatusCode::BAD_GATEWAY);
    anyhow::ensure!(st.is_success(), "{} {path}: {st} {}", n.name, text.trim());
    Ok(text)
}

#[derive(Debug, Clone, Serialize)]
pub struct DiskStatusDoc {
    pub node: String,
    pub disks: Vec<DiskState>,
    pub evacuations: Vec<Evacuation>,
    pub evacuated: Vec<String>,
    pub rebalancing: bool,
    pub last_rebalance: Option<Rebalance>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DiskState {
    pub label: String,
    pub used: u64,
    pub total: u64,
    pub failed: bool,
    pub evacuating: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Evacuation {
    pub label: String,
    pub state: String,
    pub moved: u64,
    pub bytes: azlin_proto::units::ByteSize,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Rebalance {
    pub state: String,
    pub moved: u64,
    pub bytes: azlin_proto::units::ByteSize,
}

/// The wire word of a move's state (`running`), as `disk status` shows it.
pub fn move_state_name(s: azlin_proto::admin_doc::MoveState) -> &'static str {
    use azlin_proto::admin_doc::MoveState;
    match s {
        MoveState::Running => "running",
        MoveState::Done => "done",
        MoveState::Error => "error",
    }
}

/// The node's `/admin/disks` answer as a document.
pub fn disk_status_from(node: &str, v: &DisksDoc) -> DiskStatusDoc {
    DiskStatusDoc {
        node: node.to_string(),
        disks: v
            .disks
            .iter()
            .map(|d| DiskState {
                label: d.label.clone(),
                used: d.used,
                total: d.total,
                failed: d.failed,
                evacuating: d.evacuating,
            })
            .collect(),
        evacuations: v
            .evacuations
            .iter()
            .map(|e| Evacuation {
                label: e.label.clone(),
                state: move_state_name(e.state).to_string(),
                moved: e.moved,
                bytes: e.bytes,
                error: e.error.clone(),
            })
            .collect(),
        evacuated: v.evacuated.clone(),
        rebalancing: v.rebalancing,
        last_rebalance: v.last_rebalance.as_ref().map(|r| Rebalance {
            state: move_state_name(r.state).to_string(),
            moved: r.moved,
            bytes: r.bytes,
        }),
    }
}

/// `disk status <node>`.
pub async fn disk_status_doc(ops: &Ops, node: &str) -> anyhow::Result<DiskStatusDoc> {
    let n = ops.ctl.node_by_name(node).await?;
    let v: DisksDoc = ops
        .admin_doc(&n, "/admin/disks")
        .await
        .map_err(|e| out::err(out::UNREACHABLE, format!("{node}: {e}")))?;
    Ok(disk_status_from(node, &v))
}

pub fn disk_status_text(doc: &DiskStatusDoc) -> String {
    let mut out = format!("{}: disks\n", doc.node);
    for d in &doc.disks {
        out.push_str(&format!(
            "  {:<14} used {:>10} of {:>10}  {}{}\n",
            d.label,
            human_bytes(d.used),
            human_bytes(d.total),
            if d.failed { "FAILED " } else { "" },
            if d.evacuating { "evacuating" } else { "ok" }
        ));
    }
    for e in &doc.evacuations {
        out.push_str(&format!(
            "  evacuation {}: {} ({} pieces, {}){}\n",
            e.label,
            e.state,
            e.moved,
            human_bytes(e.bytes.get()),
            e.error
                .as_ref()
                .map(|x| format!(": {x}"))
                .unwrap_or_default()
        ));
    }
    if !doc.evacuated.is_empty() {
        out.push_str(&format!(
            "  evacuated, can be pulled: {}\n",
            doc.evacuated.join(", ")
        ));
    }
    if doc.rebalancing {
        out.push_str("  rebalancing\n");
    } else if let Some(r) = &doc.last_rebalance {
        out.push_str(&format!(
            "  last rebalance: {} ({} pieces, {})\n",
            r.state,
            r.moved,
            human_bytes(r.bytes.get())
        ));
    }
    out
}

/// `disk evacuate <node> <disk>`: the plan (`dry_run`), or every piece of the disk moving to the
/// node's other disks so it can be pulled.
pub async fn disk_evacuate(
    ops: &Ops,
    node: &str,
    label: &str,
    yes: bool,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let n = ops.ctl.node_by_name(node).await?;
    let disks = disk_status_doc(ops, node).await?;
    let Some(disk) = disks.disks.iter().find(|d| d.label == label) else {
        return Err(out::err(
            out::NOT_FOUND,
            format!(
                "no disk {label} on {node} (it has {})",
                disks
                    .disks
                    .iter()
                    .map(|d| d.label.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        ));
    };
    let others: Vec<&DiskState> = disks
        .disks
        .iter()
        .filter(|d| d.label != label && !d.failed && !d.evacuating)
        .collect();
    let free: u64 = others.iter().map(|d| d.total.saturating_sub(d.used)).sum();
    let mut a = Action::destructive(
        "disk evacuate",
        dry_run,
        format!("Evacuate {label} on {node}: its pieces move to the node's other disks"),
        Targets::one(Target::own(
            TargetKind::Disk,
            format!("disk {label} on {node} ({} used)", human_bytes(disk.used)),
        )),
    );
    a.steps.push(format!(
        "{node} moves the pieces of {label} ({} used) to {}",
        human_bytes(disk.used),
        if others.is_empty() {
            "no other disk".to_string()
        } else {
            others
                .iter()
                .map(|d| d.label.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        }
    ));
    a.steps.push(format!(
        "pull the disk once `azctl disk status {node}` lists it as evacuated"
    ));
    if others.is_empty() {
        a.warnings.push(format!(
            "{node} has no other healthy disk: the evacuation cannot finish"
        ));
    } else if free < disk.used {
        a.warnings.push(format!(
            "the other disks have {} free for {} of pieces",
            human_bytes(free),
            human_bytes(disk.used)
        ));
    }
    a.details = json!({
        "node": node,
        "disk": label,
        "pieces_move_to": others.iter().map(|d| d.label.clone()).collect::<Vec<_>>(),
    });
    if dry_run {
        return Ok(a);
    }
    anyhow::ensure!(
        confirm(&format!("evacuate {label} on {node}? Its pieces move to the node's other disks; pull it once `azctl disk status {node}` says evacuated"), yes)?,
        "cancelled"
    );
    let r = admin_post(
        ops,
        &n,
        "/admin/disks/evacuate",
        serde_json::json!({"label": label}),
    )
    .await?;
    ops.ctl
        .log_done("ctl", "disk-evacuate", Some(&format!("{node}: {label}")))
        .await;
    a.finish(json!({ "reply": r.trim() }));
    Ok(a)
}

/// `disk rebalance <node>`: the plan (`dry_run`), or the node spreading its pieces over its disks.
pub async fn disk_rebalance(ops: &Ops, node: &str, dry_run: bool) -> anyhow::Result<Action> {
    let n = ops.ctl.node_by_name(node).await?;
    let mut a = Action::new(
        "disk rebalance",
        dry_run,
        format!("Rebalance {node}: spread its pieces over its disks evenly"),
    );
    a.steps.push(format!(
        "{node} moves pieces from its fullest disks to its emptiest, in the background"
    ));
    a.details = json!({ "node": node });
    if dry_run {
        return Ok(a);
    }
    let r = admin_post(ops, &n, "/admin/disks/rebalance", serde_json::json!({})).await?;
    ops.ctl.log_done("ctl", "disk-rebalance", Some(node)).await;
    a.finish(json!({ "reply": r.trim() }));
    Ok(a)
}

/// `disk rescan <node>`: the node picks up disks that appeared since boot.
pub async fn disk_rescan(ops: &Ops, node: &str) -> anyhow::Result<Action> {
    let n = ops.ctl.node_by_name(node).await?;
    // the node waits up to a minute for init to mount new disks and look at every disk's head
    let r = admin_post_with(
        ops,
        &n,
        "/admin/disks/rescan",
        serde_json::json!({}),
        std::time::Duration::from_secs(90),
    )
    .await?;
    let v: azlin_proto::admin_doc::DiskRescan = serde_json::from_str(&r)
        .map_err(|e| anyhow::anyhow!("{node}: /admin/disks/rescan: {e}"))?;
    let added = v.added.clone();
    if !added.is_empty() {
        ops.ctl
            .log_done(
                "ctl",
                "disk-added",
                Some(&format!("{node}: {}", added.join(","))),
            )
            .await;
    }
    // failed disks the map still places that answer again (plugged back) are taken back
    let returned = v.returned.clone();
    let not_back: Vec<String> = v
        .not_back
        .iter()
        .map(|(d, why)| format!("disk {d}: {why}"))
        .collect();
    if !returned.is_empty() {
        let ids: Vec<String> = returned.iter().map(|d| d.to_string()).collect();
        ops.ctl
            .log_done(
                "ctl",
                "disk-returned",
                Some(&format!("{node}: {}", ids.join(","))),
            )
            .await;
    }
    let mut said = Vec::new();
    if !added.is_empty() {
        said.push(format!("added {}", added.join(", ")));
    }
    if !returned.is_empty() {
        let ids: Vec<String> = returned.iter().map(|d| format!("disk {d}")).collect();
        said.push(format!(
            "took back {} (a deep scrub of each runs now)",
            ids.join(", ")
        ));
    }
    if !not_back.is_empty() {
        said.push(format!("not back: {}", not_back.join("; ")));
    }
    let mut a = Action::new(
        "disk rescan",
        false,
        if said.is_empty() {
            format!("{node}: no new disks")
        } else {
            format!("{node}: {}", said.join("; "))
        },
    );
    a.details = json!({ "node": node });
    a.finish(json!({ "added": added, "returned": returned, "not_back": v.not_back }));
    Ok(a)
}

// ---- node move (§7.14): the same node identity on another server, with or without its disks

pub struct MoveOpts {
    pub node: String,
    pub new_server: String,
    /// The new server's provider (its name in the environment); none: the only one that can.
    pub provider: Option<String>,
    /// A server type: the provider creates a virtual server of it first.
    pub create: Option<String>,
    /// Where a created server goes; none: the provider's own `location`.
    pub location: Option<String>,
    pub site: Option<String>,
    /// The new server's hardware profile (default: the site's, else the node's).
    pub profile: Option<String>,
    pub ip: Option<String>,
    pub ipv6: Option<String>,
    pub data_disks: Vec<String>,
    /// The new server's boot disk (`node provision --boot-disk`; required for a dedicated server).
    pub boot_disk: Option<String>,
    pub no_boot_disk_data: bool,
    /// The new server's metadata SSD (`node provision --meta-disk`, R01): required when the node's
    /// node.toml names `[meta] dir`.
    pub meta_disk: Option<String>,
    pub keep_data: bool,
    /// `--wipe-labelled`: the new server held an azlin node before, so a disk that carries a
    /// node's label is formatted too ([`fleet::Labelled`]); not together with `keep_data`. The
    /// node's own server needs no flag.
    pub wipe_labelled: bool,
    pub ssh_key: Option<String>,
    /// `--host-key`: the new server's rescue system's SSH host key fingerprint as the provider's
    /// console shows it ([`fleet::ProvisionOpts::host_key`], ARCH27 C43).
    pub host_key: Option<String>,
    pub cancel_old: bool,
    pub dry_run: bool,
    pub yes: bool,
}

/// `node move <node> <new-server> [--keep-data]`: drains the node, boots the new server into the
/// rescue system, writes the image and the node's own node.toml (same id, slot and keys; new
/// addresses), keeps the data disks' contents with `--keep-data` (the disks were moved over, or copied
/// with their labels), reboots and waits for `/health`. The node catches up from the Raft log; repair
/// fetches only what was written while it was away. Without `--keep-data` the slot refills from the
/// peers like `node replace`.
///
/// A run holds the node's lease (`node-provision:<node>`, shared with `node provision`) from its
/// first read to its end, and goes on from one step to the next only while it is its own
/// (X-AR1-7); a plan holds none. The command line's run takes it by its admission and calls
/// [`node_move_held`]; the tests drive this standalone form, which takes the lease of the row
/// `node move` by [`command_spec::within`].
#[cfg(test)]
pub async fn node_move(
    cfg: &CtlConfig,
    env: &str,
    ops: &Ops,
    api: &providers::Api,
    o: MoveOpts,
) -> anyhow::Result<Action> {
    let (node, plan) = (o.node.clone(), o.dry_run);
    command_spec::within(&ops.ctl, "node move", &node, plan, |admitted| async move {
        node_move_held(cfg, env, ops, api, o, admitted.op()).await
    })
    .await
}

/// [`node_move`] under the lease of the run that calls it (`op`: none for a plan).
pub async fn node_move_held(
    cfg: &CtlConfig,
    env: &str,
    ops: &Ops,
    api: &providers::Api,
    o: MoveOpts,
    op: Option<&Operation>,
) -> anyhow::Result<Action> {
    let ctl = &ops.ctl;
    let n = ctl.node_by_name(&o.node).await?;
    let block = ctl
        .blocks()
        .await?
        .into_iter()
        .find(|b| b.id == n.block_id)
        .ok_or_else(|| anyhow::anyhow!("block of {}", o.node))?;
    let need = if o.create.is_some() {
        providers::Capability::Create
    } else {
        providers::Capability::Servers
    };
    let provider = providers::configured::pick(&api.cfg, &api.env, o.provider.as_deref(), need)?;
    // the new server against the provider's own record and the registry (REVIEW28 C2-4): a
    // number typed for another node's server is a refusal in the plan and stops the run before
    // anything else is read or asked, the drain and the first reset included. The node's own
    // server is allowed (the hard reset, and the finish of a provision that stopped).
    let intent = Intent {
        name: &o.node,
        allowed: Some(&o.node),
    };
    let (checked, listed) = match &o.create {
        Some(_) => (None, None),
        None => {
            let all = target::list_for_check(api, &provider).await;
            let nodes = ctl.all_nodes(None).await?;
            let check = target::check_server(
                &provider.name,
                &o.new_server,
                all.as_deref().map_err(String::as_str),
                &nodes,
                o.ip.as_deref(),
                intent,
            );
            let row = all
                .ok()
                .and_then(|rows| rows.into_iter().find(|s| s.id == o.new_server));
            (Some(check), row)
        }
    };
    if let (false, Some(c)) = (o.dry_run, &checked) {
        if !c.refuses.is_empty() {
            return Err(out::err(
                out::REFUSED,
                format!("{}: {}", c.words, c.refuses.join("; ")),
            ));
        }
    }
    let site = match &o.site {
        Some(s) => Some(site_by_name(ctl, s).await?),
        None => None,
    };
    let profile = super::profiles::resolve(o.profile.as_deref(), site.as_ref(), Some(&n))?;
    if !o.dry_run {
        super::profiles::require_registered(ctl, &profile).await?;
    }
    let planned = match (&o.create, &listed) {
        (Some(_), _) => fleet::Server::vm(&provider.name, &o.new_server),
        (None, Some(row)) => fleet::Server::of(&provider, row),
        (None, None) => fleet::Server::dedicated(&provider.name, &o.new_server),
    };
    // what the run refuses is a plan's warning, as `node provision` carries it: the disks the
    // run needs named, not an error before the plan (LANE-1-1)
    let mut refuses: Vec<String> = checked
        .as_ref()
        .map(|c| c.refuses.clone())
        .unwrap_or_default();
    if let Err(e) = fleet::Labelled::of(o.keep_data, o.wipe_labelled) {
        refuses.push(e.to_string());
    }
    let boot =
        fleet::boot_disk(&planned, o.boot_disk.as_deref(), o.no_boot_disk_data).map(|mut b| {
            b.meta = o.meta_disk.clone();
            b
        });
    if let Err(e) = &boot {
        refuses.push(e.to_string());
    }
    let shown_boot = boot.as_ref().map_or_else(
        |_| fleet::BootDisk {
            device: "(no --boot-disk)".to_string(),
            data: false,
            meta: o.meta_disk.clone(),
        },
        Clone::clone,
    );
    if o.data_disks.is_empty() {
        // M59: refused before anything changes, not after the new server is in its rescue system
        if let Err(e) = fleet::default_data_disks(&planned, &shown_boot) {
            refuses.push(e.to_string());
        }
    } else if boot.is_ok() {
        if let Err(e) = fleet::check_disks(&shown_boot, &o.data_disks) {
            refuses.push(e.to_string());
        }
    }
    // checked before the plan is shown and before the drain: a move without an image to write would
    // stop with the new server in its rescue system
    let image = super::image::for_profile(ctl, &profile).await;
    if let Err(e) = &image {
        refuses.push(format!("{e:#}"));
    }
    let toml_path = super::config::config_dir()
        .join("nodes")
        .join(format!("{}.toml", o.node));
    let shown = toml_path.display().to_string();
    let has_toml = super::look::present(&toml_path)?;
    // the machine the node leaves, when the new server is another one (the hard reset of a node's
    // own server leaves nothing behind)
    let leaves = n
        .ipv4
        .as_deref()
        .filter(|_| !checked.as_ref().is_some_and(|c| c.own));
    let mut a = move_plan(
        &o,
        &planned,
        &block.name,
        n.slot,
        &profile,
        &shown_boot,
        has_toml.then_some(shown.as_str()),
        Some(&MoveCheck {
            server: checked.as_ref(),
            refuses: &refuses,
            leaves,
            image: image.as_ref().ok(),
        }),
    );
    if o.dry_run {
        return Ok(a);
    }
    if !refuses.is_empty() {
        return Err(out::err(out::REFUSED, refuses.join("; ")));
    }
    let boot = boot?;
    let image = image?;
    anyhow::ensure!(
        has_toml,
        "{shown} is not here: `node move` needs the node's own node.toml (written by `node provision`)"
    );
    // R01: a node whose metadata is on an SSD needs the new server's named, before anything changes.
    // A copy that exists and cannot be read or parsed stops the run here, before the drain: it was
    // read as "not on an SSD", and the move failed at its own read after the node was drained and
    // the server reset (X-DELTA-OPS-CMD-24, the twin of `node_admin::copy_set`)
    let on_ssd = match super::config::node_copy(&o.node)? {
        Some((path, text)) => azlin_proto::node_toml::NodeToml::parse(&text)
            .map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?
            .meta
            .dir
            .is_some(),
        None => false,
    };
    anyhow::ensure!(
        !on_ssd || boot.meta.is_some(),
        "{}: its node.toml keeps the metadata on an SSD ([meta] dir): name the new server's with --meta-disk",
        o.node
    );
    anyhow::ensure!(confirm(&format!("{}?", a.summary), o.yes)?, "cancelled");
    // the question may have waited for hours
    operation::checkpoint(op)?;
    let mut p = out::Progress::new();
    // 1. drain: new requests go elsewhere; the balancer drops the node after its health pass
    let drained = match admin_post(
        ops,
        &n,
        azlin_proto::admin_doc::Route::Drain.path(),
        serde_json::json!({}),
    )
    .await
    {
        Ok(_) => {
            say!("{} drains", o.node);
            p.did(format!("drained {} on its old server", o.node));
            true
        }
        Err(e) => {
            say!("{} is not answering ({e}); moving anyway", o.node);
            false
        }
    };
    // 2.-3. the new server and its image: until the nodes row changes, the old server is the
    // node, so a stop here undrains it again (the exact undo)
    let ready = match move_to_server(
        cfg, env, ctl, api, &provider, &o, &block, &profile, &image, &boot, &toml_path, &mut p,
    )
    .await
    {
        Ok(r) => r,
        Err(e) => {
            if drained {
                // only a run whose lease is still its own puts the node back: one that lost it
                // leaves the node to the run that has the move now
                let mine = match op {
                    Some(op) => op.own(ctl, Vec::new()).await.is_ok(),
                    None => true,
                };
                if !mine {
                    p.next(format!(
                        "{} stays drained: another run holds the move of {} now",
                        o.node, o.node
                    ));
                } else {
                    match admin_post(ops, &n, azlin_proto::admin_doc::Route::Undrain.path(), serde_json::json!({})).await {
                        Ok(_) => p.did(format!(
                            "undid the drain: {} serves again on its old server",
                            o.node
                        )),
                        Err(u) => p.next(format!(
                            "{} stays drained ({u:#}): run the move again, or POST /admin/undrain at its admin port",
                            o.node
                        )),
                    }
                }
            }
            return Err(p.fail(e));
        }
    };
    let ip = ready.ip.clone();
    // the nodes row is the move's point of no return: it changes only while the lease is this
    // run's (a stalled run that another took over writes nothing)
    p.check(operation::checkpoint(op))?;
    // 4. the fleet learns the new addresses; the peers re-read `nodes` on their next poll (signed,
    // AZLINSEC17 fix 5: a node row no generation signed is refused)
    let r = ctl
        .node_change(n.id, |row| {
            row.cluster_addr = format!("{ip}:7000");
            row.ipv4 = Some(ip.clone());
            if let Some(v6) = &o.ipv6 {
                row.ipv6 = Some(v6.clone());
            }
            if let Some(site) = &o.site {
                row.site = Some(site.clone());
            }
            row.profile = Some(profile.clone());
        })
        .await;
    p.check(r)?;
    p.did(format!("the nodes row of {} names {ip}", o.node));
    p.next(format!("azctl status {}", block.name));
    let r = std::fs::rename(&ready.moved_path, &toml_path);
    p.check(r.map_err(anyhow::Error::from))?;
    let detail = format!(
        "{} -> {} ({ip}){}{}",
        o.node,
        ready.words,
        o.site
            .as_ref()
            .map(|s| format!(" site {s}"))
            .unwrap_or_default(),
        if o.keep_data { " keep-data" } else { "" }
    );
    if let Some(w) = ctl.log_done("ctl", "node-move", Some(&detail)).await {
        a.warnings.push(w);
    }
    // at the new IP: DNS still names the old one until `azctl lb sync`
    let has_cert = fleet::has_cert(ctl, &block).await;
    let (probe, pin) = fleet::health_probe(&n.public_url, &ip, &ready.tls, has_cert);
    say!("waiting for {probe} ...");
    let r = fleet::wait_health_at(&probe, pin, 600).await;
    p.check(r)?;
    let r = super::node_admin::promote(env, &o.node, &ready.fresh);
    p.check(r)?;
    say!("{}: the new admin token is the keychain's now", o.node);
    say!(
        "{} is back on {ip}{}",
        o.node,
        if o.keep_data {
            "; repair fetches what was written meanwhile"
        } else {
            "; the slot refills from the peers"
        }
    );
    let mut cancelled = false;
    if o.cancel_old {
        let r = fleet::cancel_server_of(ctl, api, &n, o.yes).await;
        p.check(r)?;
        cancelled = n.ipv4.is_some();
    }
    // the old machine is still up with the node's id and keys (and, drained, answers nobody's
    // requests but still takes part in the group): azctl has no power-off, and a rescue boot would
    // leave a public one-time password on it, so the operator is told, in the document too
    if let Some(old_ip) = leaves {
        let w = format!(
            "the old server {old_ip} still runs {} with its id and keys: power it off now (azctl does not stop it)",
            o.node
        );
        say!("{w}");
        a.warnings.push(w);
    }
    a.finish(json!({
        "node": o.node,
        "ip": ip,
        "healthy": true,
        "old_server_cancelled": cancelled,
        "old_server": leaves,
    }));
    Ok(a)
}

/// What `node move`'s plan knows about the new server before anything runs (REVIEW28 C2-4,
/// LANE-1-1).
pub struct MoveCheck<'a> {
    /// The provider's and the registry's record of the server (none: this run creates it).
    pub server: Option<&'a target::ServerCheck>,
    /// Everything that makes the run refuse, the server's included: a plan carries them as
    /// warnings and in `details.refuses`, as `node provision`'s does.
    pub refuses: &'a [String],
    /// The address of the server the node leaves, when it is another machine than the new
    /// server: it keeps running the node's image with its id and keys after the move
    /// (REVIEW28 C2-13).
    pub leaves: Option<&'a str>,
    /// The image the new server gets, by its signed manifest; none when there is none to write.
    pub image: Option<&'a super::image::CheckedImage>,
}

/// `node move`'s document: every step in order, and whether the run refuses (no node.toml, a
/// server that is another node's, disks not named).
#[allow(clippy::too_many_arguments)]
pub fn move_plan(
    o: &MoveOpts,
    server: &fleet::Server,
    block: &str,
    slot: u32,
    profile: &str,
    boot: &fleet::BootDisk,
    node_toml: Option<&str>,
    check: Option<&MoveCheck<'_>>,
) -> Action {
    // the server in the provider's and the registry's words when they were read: the question
    // names whose server it is, not the number typed
    let words = check
        .and_then(|c| c.server)
        .map_or_else(|| format!("server {}", o.new_server), |c| c.words.clone());
    let summary = format!(
        "Move {} (block {block}, slot {slot}) to {words}: the node keeps its identity{}",
        o.node,
        if o.keep_data {
            "; the data disks keep their contents (no mkfs)"
        } else {
            "; the data disks are formatted and the slot refills from the peers"
        }
    );
    let aimed = match check.and_then(|c| c.server) {
        Some(c) => c.target(),
        None => {
            Target::new(TargetKind::Server, server.to_string()).claimed(if o.create.is_some() {
                Claim::Free
            } else {
                Claim::Unknown
            })
        }
    };
    let mut a = Action::destructive("node move", o.dry_run, summary, Targets::one(aimed));
    a.costs_money = o.create.is_some();
    a.steps.push(format!(
        "drain {}: new requests go elsewhere (a stop before the nodes row changes undrains it)",
        o.node
    ));
    match &o.create {
        Some(t) => a.steps.push(format!(
            "create the virtual server {} ({t}) at {}{}",
            o.new_server,
            server.provider,
            o.location
                .as_ref()
                .map(|l| format!(" in {l}"))
                .unwrap_or_default()
        )),
        None => a.steps.push(format!(
            "find {server} (its IP{})",
            o.ip.as_ref().map(|i| format!(": {i}")).unwrap_or_default()
        )),
    }
    a.steps
        .push("boot the new server into the rescue system".to_string());
    a.steps.push(format!(
        "write {}'s node.toml with the new addresses, a fresh admin token and the keychain's token-master anchor",
        o.node
    ));
    // a disk that carries a node's label: kept with --keep-data; else formatted when the node's own
    // server is the new one or the operator said the server held a node that is gone; else the
    // script stops at the first before it writes
    let wipe_labelled =
        !o.keep_data && (o.wipe_labelled || check.and_then(|c| c.server).is_some_and(|c| c.own));
    a.steps.push(format!(
        "over SSH into the rescue system: write {} to {}{}",
        check.and_then(|c| c.image).map_or_else(
            || format!("the active image of profile {profile}"),
            |i| format!("the image {} {} (profile {profile})", i.slug(), i.version())
        ),
        boot.device,
        if o.keep_data {
            ", the data disks kept".to_string()
        } else {
            format!(
                ", XFS on the data disks; {}",
                if wipe_labelled {
                    "a disk that carries a node's label is formatted too"
                } else {
                    "a disk that carries a node's label stops the script before it writes (--wipe-labelled when the server held a node that is gone)"
                }
            )
        }
    ));
    if server.kind == providers::ServerKind::Dedicated {
        a.steps.push(fleet::DISKS_COMPARED.to_string());
    }
    a.steps.push(format!(
        "update {}'s nodes row (cluster_addr, ipv4, site, profile), signed: the peers follow on their next poll",
        o.node
    ));
    a.steps.push(
        "wait up to 10 minutes for /health at the new IP; then the fresh admin token is the keychain's"
            .to_string(),
    );
    if let Some(old_ip) = check.and_then(|c| c.leaves) {
        a.steps.push(format!(
            "then it is yours to power the old server {old_ip} off: it still runs {} with its id and keys, and azctl does not stop it",
            o.node
        ));
    }
    if o.cancel_old {
        a.steps
            .push("cancel the old server at its provider (asks first)".to_string());
    }
    if node_toml.is_none() {
        a.warnings.push(format!(
            "no node.toml for {} on this computer (`node move` needs the one `node provision` wrote): the run refuses",
            o.node
        ));
    }
    if let Some(c) = check {
        for r in c.refuses {
            a.warnings.push(format!("{r}: the run refuses"));
        }
        if let Some(s) = c.server {
            a.warnings.extend(s.notes.iter().cloned());
        }
    }
    a.details = json!({
        "node": o.node,
        "block": block,
        "slot": slot,
        "new_server": o.new_server,
        "provider": server.provider,
        "create": o.create,
        "location": o.location,
        "profile": profile,
        "target": profile,
        "site": o.site,
        "boot_disk": {"device": boot.device, "data_partition": boot.data},
        "keep_data": o.keep_data,
        "wipe_labelled": wipe_labelled,
        "node_toml": node_toml,
        "cancel_old": o.cancel_old,
        "server": check.and_then(|c| c.server).map(|c| json!({
            "words": c.words,
            "provider_name": c.provider_name,
            "held_by": c.held_by,
            "own": c.own,
        })),
        "refuses": check.map_or_else(Vec::new, |c| c.refuses.to_vec()),
        "old_server": check.and_then(|c| c.leaves),
    });
    a
}

/// What [`move_to_server`] leaves for the rest of the move.
struct MoveReady {
    ip: String,
    /// The server in the provider's and the registry's words, for the audit row.
    words: String,
    tls: azlin_proto::node_toml::Tls,
    fresh: String,
    moved_path: std::path::PathBuf,
}

/// Steps 2 and 3 of `node move`: the new server (created or found), its rescue system, the node's
/// node.toml with the new addresses, the image. Each change goes into `p`.
async fn move_to_server(
    cfg: &CtlConfig,
    env: &str,
    ctl: &Ctl,
    api: &providers::Api,
    provider: &providers::Configured,
    o: &MoveOpts,
    block: &Signed<Block>,
    profile: &str,
    image: &super::image::CheckedImage,
    boot: &fleet::BootDisk,
    toml_path: &std::path::Path,
    p: &mut out::Progress,
) -> anyhow::Result<MoveReady> {
    // the flags first: a pair that cannot go together stops here, before the first reset
    let labelled = fleet::Labelled::of(o.keep_data, o.wipe_labelled)?;
    // claimed again on what the destructive calls below act on: the plan's read may be minutes
    // old, and the drain has happened since (REVIEW28 C2-4)
    let intent = Intent {
        name: &o.node,
        allowed: Some(&o.node),
    };
    let claim = fleet::resolve_server(
        api,
        ctl,
        provider,
        &o.new_server,
        o.create.as_deref(),
        o.location.as_deref(),
        o.ip.clone(),
        intent,
    )
    .await
    .map_err(|e| fleet::note_create_unknown(p, e))?;
    let server = claim.get().clone();
    let ip = claim.ip().to_string();
    if let Some(t) = &o.create {
        p.did(format!(
            "created {server} ({}, {t}, IP {ip}; billed by the hour until it is deleted)",
            o.new_server
        ));
    }
    // what the script must not write, read before the reset (the other nodes' disks, and the label
    // wall as the flags ask for it); what cannot be compared is said among what the move did
    // (X-AR4-24, X-DELTA-OPS-CMD-9)
    let walls = fleet::Walls::read(ctl, env, &claim, intent, labelled).await;
    for why in walls.uncompared() {
        say!("  {why}");
        p.did(why.clone());
    }
    let answer = super::rescue::Answer::of(o.host_key.as_deref(), o.yes);
    let rescue =
        super::rescue::session(api, provider, &claim, o.ssh_key.as_deref(), answer).await?;
    p.did(format!("booted {server} into the rescue system"));
    // 3. the node's own node.toml with the new addresses
    let mut toml = azlin_proto::node_toml::NodeToml::parse(&std::fs::read_to_string(toml_path)?)
        .map_err(|e| anyhow::anyhow!("{}: {e}", toml_path.display()))?;
    toml.net = vec![fleet::server_net(api, provider, &server, &ip, o.ipv6.as_deref()).await];
    // the hard reset (§18.9): a fresh admin token (kept beside the current one until /health
    // answers) and the keychain's token-master generation as the node's anchor
    let fresh = super::node_admin::new_token();
    super::node_admin::set_pending(env, &o.node, Some(&fresh))?;
    p.did(format!(
        "kept a fresh admin token for {} beside its current one (keychain)",
        o.node
    ));
    toml.admin_token_sha256 = Some(azinit::util::sha256_hex(fresh.as_bytes()));
    toml.admin_token_set_at = Some(azinit::util::now());
    if let Ok(m) = ctl.token_master() {
        toml.master_keys = vec![m.anchor()];
    }
    // R01: a node whose metadata is on an SSD moves to a server with one, named; one named now
    // gets [meta] (the log mirrored on data0)
    match (&boot.meta, toml.meta.dir.is_some()) {
        (None, true) => anyhow::bail!(
            "{}: its node.toml keeps the metadata on an SSD ([meta] dir): name the new server's with --meta-disk",
            o.node
        ),
        (Some(_), false) => toml.meta = fleet::provisioned_meta(boot),
        _ => {}
    }
    let moved_path = toml_path.with_extension("moved.toml");
    super::config::write_private(&moved_path, toml.to_toml().as_bytes())?;
    p.did(format!("wrote {}", moved_path.display()));
    let media = super::image::media(ctl, image, "disk").await?;
    let _ = block;
    let disks = if o.data_disks.is_empty() {
        fleet::default_data_disks(&server, boot)?
    } else {
        o.data_disks.clone()
    };
    let _ = (cfg, env);
    let flashed = fleet::flash(
        &claim,
        &media,
        &image.artifact("disk")?.sha256,
        &super::profiles::get(profile)?.boot_args,
        &moved_path,
        boot,
        &disks,
        &walls,
        rescue.password.expose(),
        &rescue.host_keys,
        answer,
        false,
    );
    if let Err(e) = flashed {
        fleet::note_cut_flash(p, &e, &boot.device, &ip);
        return Err(e);
    }
    p.did(format!(
        "wrote the image of profile {profile} to {} on {ip} and rebooted",
        boot.device
    ));
    Ok(MoveReady {
        words: claim.words().to_string(),
        ip,
        tls: toml.tls.clone(),
        fresh,
        moved_path,
    })
}

#[cfg(test)]
#[path = "sites_tests.rs"]
mod tests;
