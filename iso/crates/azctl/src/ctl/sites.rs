//! Sites, placement and migrations (§7.14): where servers stand (a Hetzner location, our own rack),
//! which image each site boots, which site new buckets prefer, and how a site is emptied without
//! downtime (`site drain --move`). Also the runtime disk operations of a node (`azctl disk ...`) and
//! the planned move of a node to another server with its disks (`azctl node move --keep-data`).

use std::collections::BTreeMap;

use azlin_proto::args;
use azlin_proto::control::rows::row_site;
use azlin_proto::control::{Block, Bucket, Node, Site};
use serde_json::Value;

use super::config::{confirm, CtlConfig};
use super::control::Ctl;
use super::ops::Ops;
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
    target: &str,
    weight: i64,
    notes: Option<&str>,
) -> anyhow::Result<Site> {
    anyhow::ensure!(
        ["hetzner-robot", "hetzner-cloud", "own"].contains(&provider),
        "provider must be hetzner-robot, hetzner-cloud or own"
    );
    ctl.client
        .execute(
            "insert into sites(name, provider, location, target, weight, draining, notes, created_at) values(?,?,?,?,?,0,?,?)",
            args![name, provider, location, target, weight, notes, now()],
        )
        .await?;
    site_by_name(ctl, name).await
}

pub async fn set(
    ctl: &Ctl,
    name: &str,
    weight: Option<i64>,
    target: Option<&str>,
    provider: Option<&str>,
    location: Option<&str>,
    notes: Option<&str>,
) -> anyhow::Result<Site> {
    site_by_name(ctl, name).await?;
    let fields: Vec<(&str, azlin_proto::hrana::Value)> = [
        weight.map(|w| ("weight", azlin_proto::hrana::Value::from(w))),
        target.map(|t| ("target", t.into())),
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
    ctl.rollout_log(
        "ctl",
        "site-prefer",
        Some(&format!("{name}: weight {weight}, others <= {others}")),
    )
    .await?;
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
    ctl.rollout_log(
        "ctl",
        if on { "site-drain" } else { "site-undrain" },
        Some(name),
    )
    .await?;
    Ok(())
}

pub async fn node_set_site(
    ctl: &Ctl,
    node: &str,
    site: Option<&str>,
    target: Option<&str>,
) -> anyhow::Result<()> {
    let n = ctl.node_by_name(node).await?;
    if let Some(s) = site {
        site_by_name(ctl, s).await?;
        ctl.client
            .execute("update nodes set site = ? where id = ?", args![s, n.id])
            .await?;
    }
    if let Some(t) = target {
        ctl.client
            .execute("update nodes set target = ? where id = ?", args![t, n.id])
            .await?;
    }
    Ok(())
}

/// One block's placement view: its sites, the lowest weight among them, whether any site drains, and
/// the free bytes from the latest heartbeats.
#[derive(Debug, Clone)]
pub struct Placement {
    pub block: Block,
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
            let bnodes: Vec<&Node> = nodes.iter().filter(|n| n.block_id == b.id).collect();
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
pub async fn pick_block(ops: &Ops, exclude: Option<i64>) -> anyhow::Result<Block> {
    placements(ops)
        .await?
        .into_iter()
        .filter(|p| p.score() >= 0 && Some(p.block.id) != exclude)
        .max_by_key(|p| p.score())
        .map(|p| p.block)
        .ok_or_else(|| anyhow::anyhow!("no block takes new buckets (every block drains, has weight 0, or is an overflow block)"))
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

/// The pending bucket moves (`bucket_move:<bucket>` = `<old block id>:<moved at>`).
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
            let v = r.get("value")?;
            let mut it = v.split(':');
            let old: i64 = it.next()?.parse().ok()?;
            let at: i64 = it.next()?.parse().ok()?;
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
        out.push_str("no sites (`azctl site create --name hetzner-fsn1 --provider hetzner-robot --location fsn1 --target sx65`)\n");
    }
    for s in &sites {
        let snodes: Vec<&Node> = nodes
            .iter()
            .filter(|n| n.site.as_deref() == Some(&s.name))
            .collect();
        let block_ids: std::collections::BTreeSet<i64> =
            snodes.iter().map(|n| n.block_id).collect();
        let sblocks: Vec<&Block> = blocks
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
            "site {:<14} {:<13} {:<8} image {:<10} weight {:>4}  {}\n",
            s.name,
            s.provider,
            s.location.clone().unwrap_or_else(|| "-".into()),
            s.target,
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
                n.target.clone().unwrap_or_else(|| s.target.clone()),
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
/// once the 7 days are over (or with `--yes`). Without `--move` only the plan is printed.
pub async fn drain(
    ops: &Ops,
    name: &str,
    do_move: bool,
    finish: bool,
    yes: bool,
) -> anyhow::Result<()> {
    let ctl = &ops.ctl;
    set_draining(ctl, name, true).await?;
    let ps = placements(ops).await?;
    let here: Vec<&Placement> = ps
        .iter()
        .filter(|p| p.sites.iter().any(|s| s == name))
        .collect();
    let moves = pending_moves(ctl).await?;
    let buckets = ctl.buckets(None).await?;
    println!(
        "site {name} drains: no new buckets go to {}",
        if here.is_empty() {
            "it (no block has a node there)".to_string()
        } else {
            here.iter()
                .map(|p| p.block.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        }
    );
    let mut plan: Vec<(Bucket, Block)> = Vec::new();
    for p in &here {
        for b in buckets
            .iter()
            .filter(|b| b.block_id == p.block.id && b.deleted_at.is_none())
        {
            if moves.contains_key(&b.name) {
                continue;
            }
            match pick_block(ops, Some(p.block.id)).await {
                Ok(dst) if !dst.sites_overlap(&here) => plan.push((b.clone(), dst)),
                Ok(dst) => println!("  {}: the best destination {} is at the draining site too; add capacity elsewhere first", b.name, dst.name),
                Err(e) => println!("  {}: {e}", b.name),
            }
        }
    }
    for (b, dst) in &plan {
        println!(
            "  move {} ({}) -> {}",
            b.name,
            human_bytes(b.quota_bytes as u64),
            dst.name
        );
    }
    let pending_here: Vec<(&String, &(i64, i64))> = moves
        .iter()
        .filter(|(_, (old, _))| here.iter().any(|p| p.block.id == *old))
        .collect();
    for (b, (_, at)) in &pending_here {
        println!(
            "  {b}: moved {} ago; `--finish` deletes the old copy{}",
            azinit::util::human_secs(now() - at),
            if now() - at >= 7 * 86_400 {
                ""
            } else {
                " (7 days not over; --yes forces it)"
            }
        );
    }
    if !do_move && !finish {
        println!("(plan only; `--move` moves the buckets, `--finish` deletes the old copies)");
        return Ok(());
    }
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
            fleet::bucket_move(ctl, &b.name, &dst.name, false, true).await?;
        }
    }
    if finish {
        for (b, (old, _)) in pending_here {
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
            let Some(to) = to else { continue };
            if let Err(e) = fleet::bucket_move(ctl, b, &to, true, yes).await {
                println!("  {b} (from block {old}): {e}");
            }
        }
    }
    Ok(())
}

trait SitesOverlap {
    fn sites_overlap(&self, here: &[&Placement]) -> bool;
}

impl SitesOverlap for Block {
    fn sites_overlap(&self, here: &[&Placement]) -> bool {
        here.iter().any(|p| p.block.id == self.id)
    }
}

// ---- disks (§7.14): the node's runtime disk operations through its admin endpoint

pub async fn admin_post(ops: &Ops, n: &Node, path: &str, body: Value) -> anyhow::Result<String> {
    let mut r = ops
        .http
        .post(format!("{}{path}", ops.admin_url(n)))
        .timeout(std::time::Duration::from_secs(30))
        .json(&body);
    if let Some(t) = ops.admin_token(n) {
        r = r.bearer_auth(t);
    }
    let resp = r.send().await?;
    let st = resp.status();
    let text = resp.text().await.unwrap_or_default();
    anyhow::ensure!(st.is_success(), "{} {path}: {st} {}", n.name, text.trim());
    Ok(text)
}

pub async fn disk_status_text(ops: &Ops, node: &str) -> anyhow::Result<String> {
    let n = ops.ctl.node_by_name(node).await?;
    let v: Value = serde_json::from_str(
        &ops.admin_get(&n, "/admin/disks")
            .await
            .map_err(|e| anyhow::anyhow!("{node}: {e}"))?,
    )?;
    let mut out = format!("{node}: disks\n");
    for d in v["disks"].as_array().cloned().unwrap_or_default() {
        out.push_str(&format!(
            "  {:<14} used {:>10} of {:>10}  {}{}\n",
            d["label"].as_str().unwrap_or("?"),
            human_bytes(d["used"].as_u64().unwrap_or(0)),
            human_bytes(d["total"].as_u64().unwrap_or(0)),
            if d["failed"].as_bool().unwrap_or(false) {
                "FAILED "
            } else {
                ""
            },
            if d["evacuating"].as_bool().unwrap_or(false) {
                "evacuating"
            } else {
                "ok"
            }
        ));
    }
    for e in v["evacuations"].as_array().cloned().unwrap_or_default() {
        out.push_str(&format!(
            "  evacuation {}: {} ({} pieces, {}){}\n",
            e["label"].as_str().unwrap_or("?"),
            e["state"].as_str().unwrap_or("?"),
            e["moved"].as_u64().unwrap_or(0),
            human_bytes(e["bytes"].as_u64().unwrap_or(0)),
            e["error"]
                .as_str()
                .map(|x| format!(": {x}"))
                .unwrap_or_default()
        ));
    }
    if let Some(ev) = v["evacuated"].as_array().filter(|a| !a.is_empty()) {
        out.push_str(&format!(
            "  evacuated, can be pulled: {}\n",
            ev.iter()
                .filter_map(|x| x.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if v["rebalancing"].as_bool().unwrap_or(false) {
        out.push_str("  rebalancing\n");
    } else if let Some(r) = v.get("last_rebalance").filter(|r| !r.is_null()) {
        out.push_str(&format!(
            "  last rebalance: {} ({} pieces, {})\n",
            r["state"].as_str().unwrap_or("?"),
            r["moved"].as_u64().unwrap_or(0),
            human_bytes(r["bytes"].as_u64().unwrap_or(0))
        ));
    }
    Ok(out)
}

pub async fn disk_evacuate(ops: &Ops, node: &str, label: &str, yes: bool) -> anyhow::Result<()> {
    let n = ops.ctl.node_by_name(node).await?;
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
        .rollout_log("ctl", "disk-evacuate", Some(&format!("{node}: {label}")))
        .await?;
    print!("{r}");
    Ok(())
}

pub async fn disk_rebalance(ops: &Ops, node: &str) -> anyhow::Result<()> {
    let n = ops.ctl.node_by_name(node).await?;
    let r = admin_post(ops, &n, "/admin/disks/rebalance", serde_json::json!({})).await?;
    ops.ctl
        .rollout_log("ctl", "disk-rebalance", Some(node))
        .await?;
    print!("{r}");
    Ok(())
}

pub async fn disk_rescan(ops: &Ops, node: &str) -> anyhow::Result<Vec<String>> {
    let n = ops.ctl.node_by_name(node).await?;
    let r = admin_post(ops, &n, "/admin/disks/rescan", serde_json::json!({})).await?;
    let v: Value = serde_json::from_str(&r)?;
    let added: Vec<String> = v["added"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    if added.is_empty() {
        println!("{node}: no new disks");
    } else {
        println!("{node}: added {}", added.join(", "));
        ops.ctl
            .rollout_log(
                "ctl",
                "disk-added",
                Some(&format!("{node}: {}", added.join(","))),
            )
            .await?;
    }
    Ok(added)
}

// ---- node move (§7.14): the same node identity on another server, with or without its disks

pub struct MoveOpts {
    pub node: String,
    pub new_server: String,
    pub cloud: Option<String>,
    pub location: String,
    pub site: Option<String>,
    pub target: Option<String>,
    pub ip: Option<String>,
    pub ipv6: Option<String>,
    pub image_url: Option<String>,
    pub data_disks: Vec<String>,
    pub keep_data: bool,
    pub ssh_key: Option<String>,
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
pub async fn node_move(
    _cfg: &CtlConfig,
    _env: &str,
    ops: &Ops,
    api: &providers::Api,
    o: MoveOpts,
) -> anyhow::Result<()> {
    let ctl = &ops.ctl;
    let n = ctl.node_by_name(&o.node).await?;
    let block = ctl
        .blocks()
        .await?
        .into_iter()
        .find(|b| b.id == n.block_id)
        .ok_or_else(|| anyhow::anyhow!("block of {}", o.node))?;
    let site = match &o.site {
        Some(s) => Some(site_by_name(ctl, s).await?),
        None => None,
    };
    let target = o
        .target
        .clone()
        .or_else(|| site.as_ref().map(|s| s.target.clone()))
        .or_else(|| n.target.clone())
        .unwrap_or_else(|| {
            if o.cloud.is_some() {
                "cloud-x86".into()
            } else {
                "sx65".into()
            }
        });
    let toml_path = super::config::config_dir()
        .join("nodes")
        .join(format!("{}.toml", o.node));
    anyhow::ensure!(
        toml_path.exists() || o.dry_run,
        "{} is not here: `node move` needs the node's own node.toml (written by `node provision`)",
        toml_path.display()
    );
    let what = format!(
        "move {} (block {}, slot {}) to server {}{}: the node keeps its identity{}",
        o.node,
        block.name,
        n.slot,
        o.new_server,
        site.as_ref()
            .map(|s| format!(" at site {}", s.name))
            .unwrap_or_default(),
        if o.keep_data {
            "; the data disks keep their contents (no mkfs)"
        } else {
            "; the data disks are formatted and the slot refills from the peers"
        }
    );
    anyhow::ensure!(
        o.dry_run || confirm(&format!("{what}?"), o.yes)?,
        "cancelled"
    );
    // 1. drain: new requests go elsewhere; the balancer drops the node after its health pass
    if !o.dry_run {
        match admin_post(ops, &n, "/admin/drain", serde_json::json!({})).await {
            Ok(_) => println!("{} drains", o.node),
            Err(e) => println!("{} is not answering ({e}); moving anyway", o.node),
        }
    }
    // 2. the new server: created (cloud) or found (robot), then the rescue system
    let (server, ip) = fleet::resolve_server(
        api,
        &o.new_server,
        o.cloud.as_deref(),
        &o.location,
        o.ip.clone(),
    )
    .await?;
    let password = fleet::boot_rescue(api, &server, o.ssh_key.as_deref()).await?;
    // 3. the node's own node.toml with the new addresses
    let mut toml = if toml_path.exists() {
        azlin_proto::node_toml::NodeToml::parse(&std::fs::read_to_string(&toml_path)?)
            .map_err(|e| anyhow::anyhow!("{}: {e}", toml_path.display()))?
    } else {
        anyhow::bail!(
            "no node.toml for {} (dry run cannot continue past here)",
            o.node
        )
    };
    toml.net = vec![fleet::hetzner_net(&ip, o.ipv6.as_deref())];
    let moved_path = toml_path.with_extension("moved.toml");
    std::fs::write(&moved_path, toml.to_toml())?;
    #[cfg(unix)]
    std::fs::set_permissions(
        &moved_path,
        std::os::unix::fs::PermissionsExt::from_mode(0o600),
    )?;
    let image_url = fleet::image_url_for(ctl, &block, &target, o.image_url.clone()).await;
    let disks = if o.data_disks.is_empty() {
        fleet::default_disks(&server)
    } else {
        o.data_disks.clone()
    };
    fleet::flash(
        &ip,
        &image_url,
        &moved_path,
        &disks,
        o.keep_data,
        &password,
        o.dry_run,
    )?;
    if o.dry_run {
        println!("[dry-run] then: update nodes row (cluster_addr {ip}:7000, ipv4 {ip}, site {:?}, target {target}), wait for /health", o.site);
        return Ok(());
    }
    // 4. the fleet learns the new addresses; the peers re-read `nodes` on their next poll
    ctl.client
        .execute(
            "update nodes set cluster_addr = ?, ipv4 = ?, ipv6 = coalesce(?, ipv6), site = coalesce(?, site), target = ? where id = ?",
            args![format!("{ip}:7000"), ip.clone(), o.ipv6.clone(), o.site.clone(), target.clone(), n.id],
        )
        .await?;
    std::fs::rename(&moved_path, &toml_path)?;
    ctl.rollout_log(
        "ctl",
        "node-move",
        Some(&format!(
            "{} -> server {} ({ip}){}{}",
            o.node,
            o.new_server,
            o.site
                .as_ref()
                .map(|s| format!(" site {s}"))
                .unwrap_or_default(),
            if o.keep_data { " keep-data" } else { "" }
        )),
    )
    .await?;
    let url = n.public_url.clone();
    println!("waiting for {url}/health ...");
    fleet::wait_health(&ops.http, &url, 600).await?;
    println!(
        "{} is back on {ip}{}",
        o.node,
        if o.keep_data {
            "; repair fetches what was written meanwhile"
        } else {
            "; the slot refills from the peers"
        }
    );
    if o.cancel_old {
        if let Some(old_ip) = n.ipv4.as_deref() {
            fleet::cancel_by_ip(api, old_ip, o.yes).await?;
        }
    }
    Ok(())
}
