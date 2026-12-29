//! `azctl disk life`, `disk burnin` and `disk burnin-abort`: the data disks as their nodes see
//! them.
//!
//! Each node writes a signed row per data disk to Turso's `disk_states` (`s3d::disklife`). `disk
//! life` verifies every row against its node's key, joins the serials from the operator's sealed
//! inventory (the rows carry only tags), and says what each disk needs: a burn-in, a lower weight,
//! a drain, the step out of the map, or "safe to remove: Slot 03, serial ZL2ABC12". `disk burnin`
//! asks a node to burn a disk in; the run overwrites the disk's free space, so the operator types
//! the disk's serial to confirm it.

use std::collections::BTreeMap;

use azinit::util::{human_bytes, now};
use azlin_proto::control::Node;
use azlin_proto::disklife::burnin::Progress;
use azlin_proto::disklife::{DiskRow, Lifecycle, SignedRow};
use azlin_proto::placement::DiskState;
use serde::Serialize;
use serde_json::{json, Value};

use super::config;
use super::ops::Ops;
use super::out::{self, Action};
use super::signed::Signed;
use super::servers;
use super::sites::admin_post;
use super::target::{Target, TargetKind, Targets};

/// A row older than this is stale: its node stopped looking at its disks (or reporting them).
/// A node writes each row at least every [`ROW_SECS`](azinit::s3d::disklife::ROW_SECS), at
/// one of its looks, so a healthy row is up to that and a look old; stale is a look past it
/// (ARCH27 K1-8: at 30 minutes every healthy disk showed stale for half of each hour).
pub const STALE_SECS: azlin_proto::units::Secs = azlin_proto::cadence::DISK_ROW_STALE;
/// At most this many rows are read (64 disks on each of 64 servers).
const MAX_ROWS: usize = 4096;

/// The SMART counters `disk life` shows.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct SmartBrief {
    pub passed: Option<bool>,
    pub reallocated: Option<u64>,
    pub pending: Option<u64>,
    pub uncorrectable: Option<u64>,
    pub offline_uncorrectable: Option<u64>,
    pub temp_c: Option<i64>,
    pub power_on_hours: Option<u64>,
    /// The newest self-test in the disk's log, in words (`long passed at 31000 h`).
    pub last_self_test: Option<String>,
}

/// A burn-in as `disk life` shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct BurnInBrief {
    pub run_id: String,
    pub phase: String,
    /// The whole run's progress, permille.
    pub permille: u32,
    /// The time left, estimated from the time so far.
    pub eta_secs: Option<azlin_proto::units::Secs>,
    pub result: Option<String>,
    pub reason: String,
    pub write_mbps: Option<u32>,
    pub read_mbps: Option<u32>,
}

/// One data disk.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct LifeRow {
    pub node: String,
    pub node_id: u64,
    pub label: String,
    pub slot: String,
    pub tag: String,
    /// From the operator's sealed inventory; empty without the inventory key.
    pub serial: String,
    pub model: String,
    pub map_disk: Option<u32>,
    pub map_state: Option<String>,
    pub lifecycle: String,
    pub burnin: Option<BurnInBrief>,
    pub smart: Option<SmartBrief>,
    /// The monitoring rules' level, reasons and the weight they would give the disk.
    pub level: Option<String>,
    pub reasons: Vec<String>,
    pub weight_milli: Option<u32>,
    pub hot: bool,
    /// What a drain must still move.
    pub live_bytes: Option<azlin_proto::units::ByteSize>,
    /// "safe to remove: Slot 03, serial ZL2ABC12", once it is.
    pub safe_to_remove: Option<String>,
    /// What the operator does next, as commands.
    pub advice: Vec<String>,
    pub updated_at: i64,
    pub stale: bool,
    /// The row's signature did not verify: shown with the reason, never acted on.
    pub unverified: Option<String>,
}

/// `disk life`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct LifeDoc {
    pub disks: Vec<LifeRow>,
    /// Every disk to pull now, as `<node>: safe to remove: <slot>, serial <serial>`.
    pub safe_to_remove: Vec<String>,
}

impl LifeDoc {
    pub fn from_rows(disks: Vec<LifeRow>) -> LifeDoc {
        let safe_to_remove = disks
            .iter()
            .filter_map(|d| {
                d.safe_to_remove
                    .as_ref()
                    .map(|s| format!("{}: {s}", d.node))
            })
            .collect();
        LifeDoc {
            disks,
            safe_to_remove,
        }
    }
}

fn brief(p: &Progress) -> BurnInBrief {
    let permille = p.total_permille();
    let elapsed = p.updated_at.saturating_sub(p.started_at).max(0);
    let eta_secs = (permille > 0 && permille < 1000 && p.result.is_none())
        .then(|| elapsed.saturating_mul(i64::from(1000 - permille)) / i64::from(permille))
        .and_then(azlin_proto::units::Secs::from_i64);
    BurnInBrief {
        run_id: p.run_id.clone(),
        phase: p.phase.as_str().to_string(),
        permille,
        eta_secs,
        result: p.result.map(|r| format!("{r:?}").to_lowercase()),
        reason: p.reason.clone(),
        write_mbps: p.write_mbps,
        read_mbps: p.read_mbps,
    }
}

/// One verified row as `disk life` shows it. `serials` maps tags to serials.
pub fn life_row(node: &str, r: &DiskRow, serials: &BTreeMap<String, String>, now: i64) -> LifeRow {
    let serial = serials.get(&r.tag).cloned().unwrap_or_default();
    let smart = r.health.as_ref().filter(|h| h.smart.readable).map(|h| {
        let s = &h.smart;
        SmartBrief {
            passed: s.passed,
            reallocated: s.reallocated,
            pending: s.pending,
            uncorrectable: s.uncorrectable,
            offline_uncorrectable: s.offline_uncorrectable,
            temp_c: s.temp_c,
            power_on_hours: s.power_on_hours,
            last_self_test: h.tests.log.first().map(|e| {
                format!(
                    "{} {} at {} h",
                    e.kind
                        .map(|k| format!("{k:?}").to_lowercase())
                        .unwrap_or_else(|| "other".into()),
                    format!("{:?}", e.outcome).to_lowercase(),
                    e.power_on_hours
                )
            }),
        }
    });
    let safe_to_remove = (r.lifecycle == Lifecycle::SafeToRemove).then(|| {
        let bay = if r.slot.is_empty() {
            "the bay is unknown"
        } else {
            r.slot.as_str()
        };
        if serial.is_empty() {
            format!(
                "safe to remove: {bay}, disk {} (the serial needs the inventory key)",
                r.tag
            )
        } else {
            format!("safe to remove: {bay}, serial {serial}")
        }
    });
    LifeRow {
        node: node.to_string(),
        node_id: r.node_id,
        label: r.label.clone(),
        slot: r.slot.clone(),
        tag: r.tag.clone(),
        serial,
        model: r
            .health
            .as_ref()
            .and_then(|h| h.identity.as_ref())
            .map(|i| i.model.clone())
            .unwrap_or_default(),
        map_disk: r.map_disk,
        map_state: r.map_state.map(|s| s.as_str().to_string()),
        lifecycle: r.lifecycle.as_str().to_string(),
        burnin: r.burnin.as_ref().map(brief),
        smart,
        level: r.assessment.as_ref().map(|a| a.level.as_str().to_string()),
        reasons: r
            .assessment
            .as_ref()
            .map(|a| a.reasons.clone())
            .unwrap_or_default(),
        weight_milli: r.assessment.as_ref().map(|a| a.weight_milli),
        hot: r.assessment.as_ref().is_some_and(|a| a.hot),
        live_bytes: r.live_bytes,
        safe_to_remove,
        advice: advice(node, r),
        updated_at: r.updated_at,
        stale: now.saturating_sub(r.updated_at) > STALE_SECS.to_i64(),
        unverified: None,
    }
}

/// What the operator does next with the disk, as commands.
pub fn advice(node: &str, r: &DiskRow) -> Vec<String> {
    let id = r.map_disk;
    let state = r.map_state;
    let mut out = Vec::new();
    match r.lifecycle {
        Lifecycle::Untested => match state {
            Some(DiskState::In | DiskState::Draining) => {
                if let Some(id) = id {
                    out.push(format!(
                        "the map has it in, but this node never burned it in: azctl disk state {id} draining, then azctl disk burnin {node} {}",
                        r.label
                    ));
                }
            }
            _ => out.push(format!("azctl disk burnin {node} {}", r.label)),
        },
        Lifecycle::BurnInFailed => out.push(format!(
            "azctl disk replace <serial of {}> (or try again: azctl disk burnin {node} {})",
            r.tag, r.label
        )),
        Lifecycle::Ready if state != Some(DiskState::In) => {
            out.push("azctl map plan (the disk can come in)".to_string());
        }
        Lifecycle::Suspect => {
            if let (Some(id), Some(w)) = (id, r.assessment.as_ref().map(|a| a.weight_milli)) {
                out.push(format!("azctl disk weight {id} {w}"));
            }
        }
        Lifecycle::DrainAdvised => {
            if let Some(id) = id {
                out.push(format!("azctl disk state {id} draining"));
            }
        }
        Lifecycle::Drained => {
            if let Some(id) = id {
                out.push(format!("azctl disk state {id} out"));
            }
        }
        Lifecycle::SafeToRemove => out.push(format!(
            "pull the disk{}",
            if r.slot.is_empty() {
                String::new()
            } else {
                format!(" from {}", r.slot)
            }
        )),
        Lifecycle::BurnIn
        | Lifecycle::Ready
        | Lifecycle::Serving
        | Lifecycle::Draining
        | Lifecycle::Out => {}
    }
    out
}

/// `disk life` as text.
pub fn life_text(d: &LifeDoc) -> String {
    let mut out = String::new();
    if d.disks.is_empty() {
        out.push_str("no node reported its disks yet\n");
    }
    for r in &d.disks {
        let who = if r.serial.is_empty() {
            format!("disk {}", r.tag)
        } else {
            format!("serial {}", r.serial)
        };
        let bay = if r.slot.is_empty() {
            String::new()
        } else {
            format!("{}, ", r.slot)
        };
        out.push_str(&format!(
            "{} {} ({bay}{who}): {}{}{}\n",
            r.node,
            r.label,
            r.lifecycle,
            r.map_state
                .as_ref()
                .map(|s| format!(", map {s}"))
                .unwrap_or_default(),
            if r.stale { ", stale" } else { "" }
        ));
        if let Some(why) = &r.unverified {
            out.push_str(&format!("    not trusted: {why}\n"));
            continue;
        }
        if let Some(s) = &r.smart {
            let n = |v: Option<u64>| v.map(|v| v.to_string()).unwrap_or_else(|| "-".into());
            out.push_str(&format!(
                "    SMART: 5={} 197={} 187={} 198={}{}{}{}\n",
                n(s.reallocated),
                n(s.pending),
                n(s.uncorrectable),
                n(s.offline_uncorrectable),
                s.temp_c.map(|t| format!(", {t} C")).unwrap_or_default(),
                s.power_on_hours
                    .map(|h| format!(", {h} h"))
                    .unwrap_or_default(),
                s.last_self_test
                    .as_ref()
                    .map(|t| format!(", last self-test {t}"))
                    .unwrap_or_default()
            ));
        }
        if let Some(b) = &r.burnin {
            match &b.result {
                None => out.push_str(&format!(
                    "    burn-in {}.{} % ({}){}\n",
                    b.permille / 10,
                    b.permille % 10,
                    b.phase,
                    b.eta_secs
                        .map(|s| format!(", about {} h left", (s.get() + 1800) / 3600))
                        .unwrap_or_default()
                )),
                Some(res) => out.push_str(&format!(
                    "    burn-in {}: {res}{}\n",
                    b.run_id,
                    if b.reason.is_empty() {
                        String::new()
                    } else {
                        format!(" ({})", b.reason)
                    }
                )),
            }
        }
        if let Some(level) = r.level.as_ref().filter(|l| l.as_str() != "ok") {
            out.push_str(&format!(
                "    {level}: {}{}\n",
                r.reasons.join("; "),
                r.weight_milli
                    .map(|w| format!("; weight {w}"))
                    .unwrap_or_default()
            ));
        }
        if r.hot {
            out.push_str("    hotter than 55 C\n");
        }
        if let (Some(b), Some("draining" | "drained" | "out")) =
            (r.live_bytes, r.map_state.as_deref())
        {
            out.push_str(&format!("    live data left: {}\n", human_bytes(b.get())));
        }
        for a in &r.advice {
            out.push_str(&format!("    next: {a}\n"));
        }
    }
    if !d.safe_to_remove.is_empty() {
        out.push_str("to pull now:\n");
        for s in &d.safe_to_remove {
            out.push_str(&format!("  {s}\n"));
        }
    }
    out
}

/// The row a request names: label, tag, kernel name or serial.
pub fn pick_row<'a>(
    rows: &'a [DiskRow],
    serials: &BTreeMap<String, String>,
    name: &str,
) -> Option<&'a DiskRow> {
    let n = name.trim();
    if n.is_empty() {
        return None;
    }
    rows.iter().find(|r| {
        r.label == n
            || r.tag == n
            || r.dev == n
            || serials.get(&r.tag).is_some_and(|s| s.trim() == n)
    })
}

/// The typed confirmation names the disk: exactly its serial, or its tag.
pub fn typed_ok(typed: &str, serial: &str, tag: &str) -> bool {
    let t = typed.trim();
    !t.is_empty() && (t == serial.trim() || t == tag.trim())
}

/// `disk_states` rows (as Turso returns them) verified against their nodes' keys (`keys`: node
/// id -> (name, sign_pubkey)): the node's name and the row, or why it does not count.
pub fn verified_rows(
    raw: &[BTreeMap<String, String>],
    keys: &BTreeMap<i64, (String, String)>,
) -> Vec<(String, Result<DiskRow, String>)> {
    raw.iter()
        .map(|r| {
            let get = |c: &str| r.get(c).cloned().unwrap_or_default();
            let id: i64 = get("node_id").parse().unwrap_or(-1);
            let Some((name, pk)) = keys.get(&id) else {
                return (
                    format!("node {id}"),
                    Err(format!("node {id} is not in the nodes table")),
                );
            };
            let signed = SignedRow {
                node_id: u64::try_from(id).unwrap_or(0),
                tag: get("disk_tag"),
                lifecycle: get("lifecycle"),
                updated_at: get("updated_at").parse().unwrap_or(0),
                body: get("body"),
                sig: get("sig"),
            };
            (name.clone(), signed.verify(pk))
        })
        .collect()
}

/// The serials of a server's disks by tag, from its sealed hardware report; empty without the
/// inventory key or a report.
async fn serials_of(ops: &Ops, env: &str, node_id: i64) -> BTreeMap<String, String> {
    let Ok(server) = u32::try_from(node_id) else {
        return BTreeMap::new();
    };
    match servers::report(&ops.ctl, env, server).await {
        Ok(Some((_, serials, _))) => serials,
        Ok(None) => BTreeMap::new(),
        Err(e) => {
            say!("node {node_id}'s hardware report: {e}");
            BTreeMap::new()
        }
    }
}

/// `disk life [<node>]`.
pub async fn life(ops: &Ops, env: &str, node: Option<&str>) -> anyhow::Result<LifeDoc> {
    let nodes = ops.ctl.nodes(None).await?;
    if let Some(name) = node {
        if !nodes.iter().any(|n| n.name == name) {
            return Err(out::err(out::NOT_FOUND, format!("no node named {name}")));
        }
    }
    let keys: BTreeMap<i64, (String, String)> = nodes
        .iter()
        .map(|n| (n.id, (n.name.clone(), n.sign_pubkey.clone())))
        .collect();
    let raw = ops
        .ctl
        .rows(
            &format!("select node_id, disk_tag, lifecycle, updated_at, body, sig from disk_states order by node_id, disk_tag limit {MAX_ROWS}"),
            vec![],
        )
        .await?;
    let t = now();
    let mut serials: BTreeMap<u64, BTreeMap<String, String>> = BTreeMap::new();
    let mut disks = Vec::new();
    for (name, verdict) in verified_rows(&raw, &keys) {
        if node.is_some_and(|n| n != name) {
            continue;
        }
        match verdict {
            Ok(r) => {
                if let std::collections::btree_map::Entry::Vacant(e) = serials.entry(r.node_id) {
                    let s = serials_of(ops, env, i64::try_from(r.node_id).unwrap_or(-1)).await;
                    e.insert(s);
                }
                let s = serials.get(&r.node_id).cloned().unwrap_or_default();
                disks.push(life_row(&name, &r, &s, t));
            }
            Err(why) => disks.push(LifeRow {
                node: name,
                unverified: Some(why),
                lifecycle: "unknown".into(),
                ..LifeRow::default()
            }),
        }
    }
    Ok(LifeDoc::from_rows(disks))
}

async fn node_rows(ops: &Ops, n: &Signed<Node>) -> anyhow::Result<Vec<DiskRow>> {
    let life: azlin_proto::admin_doc::DiskLifeDoc = ops
        .admin_doc(n, "/admin/disks/life")
        .await
        .map_err(|e| anyhow::anyhow!(e))?;
    Ok(life.disks)
}

/// `disk burnin <node> <disk> --format [--confirm <serial>]`: a blank disk of the node's
/// hardware report (a hot-swapped new disk, no file system yet) formatted by the node as its next
/// data disk, then burned in. The serial or tag typed confirms it.
pub async fn burnin_blank(
    ops: &Ops,
    env: &str,
    node: &str,
    disk: &str,
    confirm: Option<String>,
    dry_run: bool,
) -> anyhow::Result<Action> {
    use azlin_proto::inventory::DiskRole;
    let n = ops.ctl.node_by_name(node).await?;
    let server = u32::try_from(n.id).map_err(|_| anyhow::anyhow!("node id {} too large", n.id))?;
    let (inv, serials) = match servers::report(&ops.ctl, env, server).await? {
        Some((inv, serials, _)) => (inv, serials),
        None => {
            return Err(out::err(
                out::NOT_FOUND,
                format!("{node} has sent no hardware report yet"),
            ))
        }
    };
    let blank: Vec<_> = inv
        .disks
        .iter()
        .filter(|d| d.role == DiskRole::Blank)
        .collect();
    let Some(d) = blank
        .iter()
        .find(|d| d.dev == disk || d.tag == disk || serials.get(&d.tag).is_some_and(|s| s == disk))
    else {
        return Err(out::err(
            out::NOT_FOUND,
            format!(
                "no blank disk {disk} on {node} (blank: {}); after a hot-swap, `azctl disk rescan {node}` first",
                blank.iter().map(|d| d.dev.as_str()).collect::<Vec<_>>().join(", ")
            ),
        ));
    };
    let serial = serials.get(&d.tag).cloned().unwrap_or_default();
    let mut a = Action::destructive(
        "disk burnin",
        dry_run,
        format!(
            "Format {} ({}, {}) on {node} as its next data disk, then burn it in: 3 to 4 days",
            d.dev,
            d.model,
            human_bytes(d.size_bytes)
        ),
        Targets::one(Target::own(
            TargetKind::Disk,
            format!(
                "{} ({}, {}) on {node}: formatted as its next data disk",
                d.dev,
                d.model,
                human_bytes(d.size_bytes)
            ),
        )),
    );
    a.steps.push(format!(
        "{node} checks the disk is still blank (its start all zero) and its model passes admission (enterprise CMR, no SMR)"
    ));
    a.steps
        .push("init formats it with mkfs.xfs and mounts it as the next azlin-data<N>".to_string());
    a.steps.push(
        "the burn-in runs on it as on any new data disk (SMART read once it is mounted)"
            .to_string(),
    );
    a.details =
        json!({ "node": node, "dev": d.dev, "tag": d.tag, "serial": serial, "model": d.model });
    if dry_run {
        return Ok(a);
    }
    let name = if serial.is_empty() {
        format!("the tag {}", d.tag)
    } else {
        format!("the serial {serial}")
    };
    let typed = match confirm {
        Some(c) => c,
        None if out::json() => {
            return Err(out::needs_confirmation(&format!(
                "format {} on {node}? confirm with --confirm and {name}",
                d.dev
            )))
        }
        None => config::prompt(
            &format!("This formats {} on {node}. Type {name} to go on", d.dev),
            None,
        )?,
    };
    if !typed_ok(&typed, &serial, &d.tag) {
        return Err(out::err(
            out::REFUSED,
            format!("{:?} is not {name}: nothing was started", typed.trim()),
        ));
    }
    let reply = admin_post(
        ops,
        &n,
        "/admin/disks/burnin",
        json!({ "disk": d.dev, "confirm": typed.trim(), "wipe": true, "format": true }),
    )
    .await?;
    ops.ctl
        .log_done(
            "ctl",
            "disk-format",
            Some(&format!("{node}: {} ({})", d.dev, d.tag)),
        )
        .await;
    a.finish(
        serde_json::from_str::<Value>(&reply).unwrap_or_else(|_| json!({ "reply": reply.trim() })),
    );
    Ok(a)
}

/// `disk burnin <node> <disk> [--confirm <serial>]`: the plan, then (with the serial typed) the
/// node's burn-in of the disk.
pub async fn burnin(
    ops: &Ops,
    env: &str,
    node: &str,
    disk: &str,
    confirm: Option<String>,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let n = ops.ctl.node_by_name(node).await?;
    let rows = node_rows(ops, &n).await?;
    let serials = serials_of(ops, env, n.id).await;
    let Some(r) = pick_row(&rows, &serials, disk) else {
        return Err(out::err(
            out::NOT_FOUND,
            format!(
                "no data disk {disk} on {node} (it has {})",
                rows.iter()
                    .map(|r| r.label.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        ));
    };
    let serial = serials.get(&r.tag).cloned().unwrap_or_default();
    let bay = if r.slot.is_empty() {
        "bay unknown".to_string()
    } else {
        r.slot.clone()
    };
    let mut a = Action::destructive(
        "disk burnin",
        dry_run,
        format!(
            "Burn in {} ({bay}) on {node}: 3 to 4 days; it overwrites the disk's free space",
            r.label
        ),
        Targets::one(Target::own(
            TargetKind::Disk,
            format!(
                "{} ({bay}) on {node}: its free space is overwritten",
                r.label
            ),
        )),
    );
    a.steps.push(format!(
        "{node} checks the disk: the map does not use it, nothing live is on it, admission (enterprise CMR, no SMR, SMART clean)"
    ));
    a.steps
        .push("what the stores left on it goes (empty shard volumes, index, map id)".to_string());
    a.steps.push("a short self-test; every free byte written with a pattern and read back; a long self-test; SMART before and after".to_string());
    a.steps.push(
        "on a pass the signed record reaches Turso: `azctl map plan` can then take the disk in"
            .to_string(),
    );
    if matches!(r.map_state, Some(DiskState::In | DiskState::Draining)) {
        a.warnings.push(format!(
            "the map has the disk {}: {node} refuses until it is drained and out",
            r.map_state.map(|s| s.as_str()).unwrap_or("in")
        ));
    }
    if serial.is_empty() {
        a.warnings.push(format!(
            "the serial is unknown without the inventory key: confirm with the disk's tag {}",
            r.tag
        ));
    }
    a.details = json!({
        "node": node,
        "label": r.label,
        "slot": r.slot,
        "tag": r.tag,
        "serial": serial,
        "lifecycle": r.lifecycle.as_str(),
        "map_state": r.map_state.map(|s| s.as_str()),
    });
    if dry_run {
        return Ok(a);
    }
    let name = if serial.is_empty() {
        format!("the tag {}", r.tag)
    } else {
        format!("the serial {serial}")
    };
    let typed = match confirm {
        Some(c) => c,
        None if out::json() => {
            return Err(out::needs_confirmation(&format!(
                "burn in {} on {node}? It overwrites the disk's free space: confirm with --confirm and {name}",
                r.label
            )))
        }
        None => config::prompt(
            &format!(
                "This wipes {} ({bay}) on {node}. Type {name} to go on",
                r.label
            ),
            None,
        )?,
    };
    if !typed_ok(&typed, &serial, &r.tag) {
        return Err(out::err(
            out::REFUSED,
            format!("{:?} is not {name}: nothing was started", typed.trim()),
        ));
    }
    let reply = admin_post(
        ops,
        &n,
        "/admin/disks/burnin",
        json!({ "disk": r.label, "confirm": typed.trim(), "wipe": true }),
    )
    .await?;
    ops.ctl
        .log_done(
            "ctl",
            "disk-burnin",
            Some(&format!("{node}: {} ({})", r.label, r.tag)),
        )
        .await;
    a.finish(
        serde_json::from_str::<Value>(&reply).unwrap_or_else(|_| json!({ "reply": reply.trim() })),
    );
    Ok(a)
}

/// `disk burnin-abort <node> <disk>`.
pub async fn burnin_abort(
    ops: &Ops,
    env: &str,
    node: &str,
    disk: &str,
    yes: bool,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let n = ops.ctl.node_by_name(node).await?;
    let rows = node_rows(ops, &n).await?;
    let serials = serials_of(ops, env, n.id).await;
    let Some(r) = pick_row(&rows, &serials, disk) else {
        return Err(out::err(
            out::NOT_FOUND,
            format!("no data disk {disk} on {node}"),
        ));
    };
    let mut a = Action::new(
        "disk burnin-abort",
        dry_run,
        format!(
            "Stop the burn-in of {} on {node}: the disk stays untested",
            r.label
        ),
    );
    a.steps.push(format!(
        "{node} stops the run, removes its pattern files and records it as aborted"
    ));
    a.details = json!({ "node": node, "label": r.label, "tag": r.tag });
    if dry_run {
        return Ok(a);
    }
    anyhow::ensure!(
        config::confirm(&format!("stop the burn-in of {} on {node}?", r.label), yes)?,
        "cancelled"
    );
    let reply = admin_post(
        ops,
        &n,
        "/admin/disks/burnin-abort",
        json!({ "disk": r.label }),
    )
    .await?;
    ops.ctl
        .log_done(
            "ctl",
            "disk-burnin-abort",
            Some(&format!("{node}: {}", r.label)),
        )
        .await;
    a.finish(
        serde_json::from_str::<Value>(&reply).unwrap_or_else(|_| json!({ "reply": reply.trim() })),
    );
    Ok(a)
}
