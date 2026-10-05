//! The operator's view (§7.8): `azctl status / logs / report / disks / repair / capacity / reports /
//! trace / watch`, all from the laptop, reading Turso and the nodes' admin endpoints.

use std::collections::BTreeMap;
use std::time::Duration;

use azlin_proto::args;
use azlin_proto::control::{
    Block, Node, NodeStatus, CAPACITY_ORDER, CAPACITY_STOP_PLACING, CAPACITY_WARN, FILL_TARGET,
};
use azlin_proto::paging::{self, HEARTBEAT_DOWN_SECS};
use azlin_proto::time::{parse_duration_secs, rfc3339, ymd};
use azlin_proto::watcher;
use serde_json::{json, Value};

use super::config::{secret_name, CtlConfig};
use super::control::Ctl;
use super::{dev, keychain};
use azinit::util::{human_bytes, human_secs, now};

const DAY: i64 = 86_400;

pub struct Ops {
    pub ctl: Ctl,
    pub env: String,
    pub cfg: CtlConfig,
    pub http: reqwest::Client,
    /// Heartbeat age that counts as down (the dev environment heartbeats every 10 s).
    pub down_secs: i64,
}

impl Ops {
    pub fn new(cfg: CtlConfig, env: String) -> anyhow::Result<Ops> {
        let ctl = if dev::is_dev(&env) {
            dev::dev_ctl(&dev::load_dev()?)
        } else {
            Ctl::connect(&cfg, &env)?
        };
        let down_secs = if dev::is_dev(&env) {
            30
        } else {
            HEARTBEAT_DOWN_SECS
        };
        Ok(Ops {
            ctl,
            env,
            cfg,
            http: super::testing::http_client(),
            down_secs,
        })
    }

    /// The admin endpoint of a node: the dev environment knows its ports; elsewhere `<host>:9100`.
    pub fn admin_url(&self, n: &Node) -> String {
        if dev::is_dev(&self.env) {
            if let Ok(d) = dev::load_dev() {
                if let Some(dn) = d.nodes.iter().find(|x| x.name == n.name) {
                    return format!("http://127.0.0.1:{}", dn.admin);
                }
            }
        }
        let host = n
            .public_url
            .split("://")
            .nth(1)
            .unwrap_or(&n.public_url)
            .split([':', '/'])
            .next()
            .unwrap_or("");
        let port = self
            .cfg
            .envs
            .get(&self.env)
            .and_then(|e| e.admin_port)
            .unwrap_or(9100);
        format!("http://{host}:{port}")
    }

    pub fn admin_token(&self, n: &Node) -> Option<String> {
        if dev::is_dev(&self.env) {
            if let Ok(d) = dev::load_dev() {
                return d
                    .nodes
                    .iter()
                    .find(|x| x.name == n.name)
                    .map(|x| x.admin_token.clone());
            }
        }
        self.ctl.node_admin_token(&n.name)
    }

    pub async fn admin_get(&self, n: &Node, path: &str) -> Result<String, String> {
        let mut r = self
            .http
            .get(format!("{}{path}", self.admin_url(n)))
            .timeout(Duration::from_secs(5));
        if let Some(t) = self.admin_token(n) {
            r = r.bearer_auth(t);
        }
        let resp = r.send().await.map_err(|e| e.to_string())?;
        let st = resp.status();
        let text = resp.text().await.unwrap_or_default();
        if st.is_success() {
            Ok(text)
        } else {
            Err(format!("{st}: {}", text.trim()))
        }
    }

    pub async fn fleet(&self) -> anyhow::Result<(Vec<Block>, Vec<Node>, Vec<NodeStatus>)> {
        Ok((
            self.ctl.blocks().await?,
            self.ctl.nodes(None).await?,
            self.ctl.statuses().await?,
        ))
    }

    // ---- status -----------------------------------------------------------------------------------

    pub async fn status_text(&self, block: Option<&str>) -> anyhow::Result<String> {
        let (blocks, nodes, statuses) = self.fleet().await?;
        let t = now();
        let mut out = String::new();
        let health = watcher::health(&self.ctl.client, t).await?;
        for b in blocks
            .iter()
            .filter(|b| block.map(|x| x == b.name).unwrap_or(true))
        {
            let h = health.iter().find(|h| h.block_id == b.id);
            let verdict = h.map(|h| paging::assess_with(h, self.down_secs));
            let bnodes: Vec<&Node> = nodes.iter().filter(|n| n.block_id == b.id).collect();
            let (used, total): (i64, i64) = bnodes
                .iter()
                .filter_map(|n| statuses.iter().find(|s| s.node_id == n.id))
                .map(|s| (s.disk_used.unwrap_or(0), s.disk_total.unwrap_or(0)))
                .fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
            let fill = fill_ratio(used, total, b.k, b.m);
            let page = verdict
                .as_ref()
                .and_then(|v| v.page.as_ref())
                .map(|p| format!("  PAGE: {}", p.message))
                .unwrap_or_default();
            out.push_str(&format!(
                "block {:<4} {}+{}  {}  {} nodes  fill {:.1}% of target  {}{}\n",
                b.name,
                b.k,
                b.m,
                b.endpoint,
                bnodes.len(),
                fill * 100.0,
                match verdict.as_ref() {
                    Some(v) if !v.can_serve => "CANNOT SERVE",
                    Some(v) if v.degraded => "degraded",
                    _ => "healthy",
                },
                page
            ));
            for n in bnodes {
                let st = statuses.iter().find(|s| s.node_id == n.id);
                let age = st.and_then(|s| s.reported_at).map(|r| t - r);
                let down = age.map(|a| a > self.down_secs).unwrap_or(true);
                let state = match (down, st.map(|s| s.ready).unwrap_or(false)) {
                    (true, _) => "DOWN".to_string(),
                    (false, false) => "not ready".to_string(),
                    (false, true) => "up".to_string(),
                };
                let missing = st.and_then(|s| s.missing_pieces).unwrap_or(0);
                let repair = if missing > 0 {
                    format!(
                        "  repairing {} pieces, {} left, {}/s, eta {}",
                        missing,
                        human_bytes(st.and_then(|s| s.repair_bytes_left).unwrap_or(0) as u64),
                        human_bytes(st.and_then(|s| s.repair_rate).unwrap_or(0) as u64),
                        human_secs(st.and_then(|s| s.repair_eta).unwrap_or(0))
                    )
                } else {
                    String::new()
                };
                let failed = st
                    .and_then(|s| s.failed_disks.clone())
                    .filter(|f| !f.is_empty())
                    .map(|f| format!("  FAILED DISKS {f}"))
                    .unwrap_or_default();
                out.push_str(&format!(
                    "  {:<4} slot {}  {:<9} {:<8} term {:<4} applied {:<8} release {:<10} heartbeat {}  disk {}/{}{}{}\n",
                    n.name,
                    n.slot,
                    state,
                    st.and_then(|s| s.role.clone()).unwrap_or_else(|| "-".into()),
                    st.and_then(|s| s.term).unwrap_or(0),
                    st.and_then(|s| s.applied_index).unwrap_or(0),
                    st.and_then(|s| s.release.clone()).unwrap_or_else(|| "-".into()),
                    age.map(|a| format!("{a}s ago")).unwrap_or_else(|| "never".into()),
                    human_bytes(st.and_then(|s| s.disk_used).unwrap_or(0) as u64),
                    human_bytes(st.and_then(|s| s.disk_total).unwrap_or(0) as u64),
                    repair,
                    failed
                ));
                if block.is_some() {
                    if let Ok(j) = self.admin_get(n, "/admin/status").await {
                        if let Ok(v) = serde_json::from_str::<Value>(&j) {
                            out.push_str(&format!(
                                "        live: uptime {}  objects {}  stored {}  garbage {}  tombstones {}  requests {}  errors {}  control fresh {}\n",
                                human_secs(v["uptime_secs"].as_i64().unwrap_or(0)),
                                v["objects"],
                                human_bytes(v["stored_bytes"].as_u64().unwrap_or(0)),
                                human_bytes(v["garbage_bytes"].as_u64().unwrap_or(0)),
                                v["tombstones"],
                                v["requests"],
                                v["errors"],
                                v["control_fresh"]
                            ));
                        }
                    }
                }
            }
        }
        let open = self
            .ctl
            .rows(
                "select kind, message, sent_at from pages where resolved_at is null",
                vec![],
            )
            .await?;
        for p in open {
            out.push_str(&format!(
                "open page: {} ({}) since {}\n",
                p.get("kind").cloned().unwrap_or_default(),
                p.get("message").cloned().unwrap_or_default(),
                rfc3339(p.get("sent_at").and_then(|s| s.parse().ok()).unwrap_or(0))
            ));
        }
        Ok(out)
    }

    // ---- logs -------------------------------------------------------------------------------------

    pub async fn logs(
        &self,
        follow: bool,
        node: Option<&str>,
        level: Option<&str>,
        since: &str,
        raw: bool,
    ) -> anyhow::Result<()> {
        let secs =
            parse_duration_secs(since).ok_or_else(|| anyhow::anyhow!("bad --since {since}"))?;
        let t = now();
        let nodes = self.ctl.nodes(None).await?;
        let name_of = |id: i64| {
            nodes
                .iter()
                .find(|n| n.id == id)
                .map(|n| n.name.clone())
                .unwrap_or_else(|| format!("#{id}"))
        };
        let node_id = match node {
            Some(n) => Some(
                nodes
                    .iter()
                    .find(|x| x.name == n)
                    .ok_or_else(|| anyhow::anyhow!("no node {n}"))?
                    .id,
            ),
            None => None,
        };
        let level_ok = |l: &str| match level {
            None => true,
            Some("error") => l == "error",
            Some("warn") => l == "error" || l == "warn",
            Some(_) => true,
        };
        if secs > 3 * DAY {
            // older than the raw window: the rollups, then the archives when asked
            let rows = self.ctl.rows("select day, node_id, level, kind, count, first_at, last_at, sample from event_rollups where day >= ? order by day, node_id, level, kind", args![ymd(t - secs)]).await?;
            println!(
                "{:<10} {:<5} {:<6} {:<18} {:>6}  sample",
                "day", "node", "level", "kind", "count"
            );
            for r in rows.iter().filter(|r| {
                level_ok(r.get("level").map(String::as_str).unwrap_or(""))
                    && node_id
                        .map(|id| r.get("node_id").and_then(|n| n.parse::<i64>().ok()) == Some(id))
                        .unwrap_or(true)
            }) {
                println!(
                    "{:<10} {:<5} {:<6} {:<18} {:>6}  {}",
                    r["day"],
                    name_of(r.get("node_id").and_then(|n| n.parse().ok()).unwrap_or(0)),
                    r["level"],
                    r["kind"],
                    r["count"],
                    super::testing::truncate(r.get("sample").map(String::as_str).unwrap_or(""), 80)
                );
            }
            if raw {
                self.print_archives(t - secs, level_ok, node_id, &name_of)
                    .await?;
            }
        }
        let mut last_id: i64 = 0;
        loop {
            let rows = self.ctl.rows("select id, node_id, at, level, kind, message, count from node_events where at >= ? and id > ? order by at, id limit 2000", args![t - secs, last_id]).await?;
            for r in rows {
                let id: i64 = r.get("id").and_then(|x| x.parse().ok()).unwrap_or(0);
                last_id = last_id.max(id);
                let nid: i64 = r.get("node_id").and_then(|x| x.parse().ok()).unwrap_or(0);
                if !level_ok(r.get("level").map(String::as_str).unwrap_or(""))
                    || node_id.map(|x| x != nid).unwrap_or(false)
                {
                    continue;
                }
                let count = r.get("count").cloned().unwrap_or_else(|| "1".into());
                println!(
                    "{} {:<5} {:<5} {:<18} {}{}",
                    rfc3339(r.get("at").and_then(|x| x.parse().ok()).unwrap_or(0)),
                    name_of(nid),
                    r["level"],
                    r["kind"],
                    r["message"],
                    if count != "1" {
                        format!("  (x{count})")
                    } else {
                        String::new()
                    }
                );
            }
            if let (Some(n), false) = (node, follow) {
                let nd = nodes.iter().find(|x| x.name == n).expect("checked");
                match self.admin_get(nd, "/admin/logs").await {
                    Ok(ring) => {
                        println!("--- live log ring of {n} ---");
                        for line in ring
                            .lines()
                            .rev()
                            .take(200)
                            .collect::<Vec<_>>()
                            .into_iter()
                            .rev()
                        {
                            println!("{line}");
                        }
                    }
                    Err(e) => println!("--- {n}: live ring unavailable: {e} ---"),
                }
            }
            if !follow {
                break;
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        Ok(())
    }

    async fn print_archives(
        &self,
        since: i64,
        level_ok: impl Fn(&str) -> bool,
        node_id: Option<i64>,
        name_of: &dyn Fn(i64) -> String,
    ) -> anyhow::Result<()> {
        let rows = self
            .ctl
            .rows(
                "select block_id, day, object_key from event_archives where day >= ? order by day",
                args![ymd(since)],
            )
            .await?;
        let blocks = self.ctl.blocks().await?;
        let master = self.ctl.token_master().ok();
        for r in rows {
            let bid: i64 = r.get("block_id").and_then(|x| x.parse().ok()).unwrap_or(0);
            let Some(b) = blocks.iter().find(|b| b.id == bid) else {
                continue;
            };
            let Some(master) = &master else {
                println!(
                    "(archives need the token master to mint credentials; `azctl secrets pull`)"
                );
                return Ok(());
            };
            let bucket = self
                .ctl
                .rows(
                    "select value from node_config where key = 'ops_bucket'",
                    vec![],
                )
                .await?
                .first()
                .and_then(|r| r.get("value").cloned())
                .unwrap_or_else(|| "azlin-ops".into());
            let creds = self.ctl.issue_creds(
                master,
                bid as u32,
                &bucket,
                "d_ops",
                azlin_proto::creds::Perms::Ro,
                Some("ctl".into()),
            );
            let c = azlin_proto::s3req::S3Client::new(&b.endpoint, &bucket, &creds);
            let key = r.get("object_key").cloned().unwrap_or_default();
            let (st, _, body) =
                super::testing::send(&self.http, c.get_object(now(), &key, None, vec![])).await?;
            if st != 200 {
                println!("--- {key}: {st} ---");
                continue;
            }
            let mut text = Vec::new();
            std::io::Read::read_to_end(&mut brotli::Decompressor::new(&body[..], 4096), &mut text)?;
            println!("--- {key} ---");
            for line in String::from_utf8_lossy(&text).lines() {
                let Ok(v) = serde_json::from_str::<Value>(line) else {
                    continue;
                };
                let nid = v["node_id"].as_i64().unwrap_or(0);
                if !level_ok(v["level"].as_str().unwrap_or(""))
                    || node_id.map(|x| x != nid).unwrap_or(false)
                {
                    continue;
                }
                println!(
                    "{} {:<5} {:<5} {:<18} {}",
                    rfc3339(v["at"].as_i64().unwrap_or(0)),
                    name_of(nid),
                    v["level"].as_str().unwrap_or(""),
                    v["kind"].as_str().unwrap_or(""),
                    v["message"].as_str().unwrap_or("")
                );
            }
        }
        Ok(())
    }

    // ---- the daily report -------------------------------------------------------------------------

    pub async fn report_text(&self) -> anyhow::Result<String> {
        let t = now();
        let (blocks, nodes, statuses) = self.fleet().await?;
        let yesterday = ymd(t - DAY);
        let mut out = format!("Azlin daily report, {} ({})\n\n", ymd(t), self.env);
        // uptime per block yesterday: hours with block stats (the leader writes them every 5 min)
        out.push_str("Uptime yesterday\n");
        for b in &blocks {
            let hours = self.ctl.rows("select count(*) as n from stats_rollups where block_id = ? and period = 'hour' and at >= ? and at < ?", args![b.id, t - 2 * DAY + (t % DAY), t - DAY + (t % DAY)]).await?;
            let n: i64 = hours
                .first()
                .and_then(|r| r.get("n"))
                .and_then(|x| x.parse().ok())
                .unwrap_or(0);
            let raw = self.ctl.rows("select count(distinct at / 3600) as n from block_stats where block_id = ? and at >= ? and at < ?", args![b.id, t - 2 * DAY + (t % DAY), t - DAY + (t % DAY)]).await?;
            let n2: i64 = raw
                .first()
                .and_then(|r| r.get("n"))
                .and_then(|x| x.parse().ok())
                .unwrap_or(0);
            let hours = (n + n2).min(24);
            out.push_str(&format!(
                "  {:<4} {:>5.1} %  ({hours} of 24 hours with a leader reporting)\n",
                b.name,
                hours as f64 / 24.0 * 100.0
            ));
        }
        // nodes down now
        let down: Vec<String> = nodes
            .iter()
            .filter(|n| {
                statuses
                    .iter()
                    .find(|s| s.node_id == n.id)
                    .and_then(|s| s.reported_at)
                    .map(|r| t - r > self.down_secs)
                    .unwrap_or(true)
            })
            .map(|n| n.name.clone())
            .collect();
        if !down.is_empty() {
            out.push_str(&format!("\nNODES DOWN NOW: {}\n", down.join(", ")));
            for n in nodes.iter().filter(|n| down.contains(&n.name)) {
                let since = statuses
                    .iter()
                    .find(|s| s.node_id == n.id)
                    .and_then(|s| s.reported_at)
                    .map(|r| format!("last heartbeat {}", human_secs(t - r)))
                    .unwrap_or_else(|| "never reported".into());
                let over_day = statuses
                    .iter()
                    .find(|s| s.node_id == n.id)
                    .and_then(|s| s.reported_at)
                    .map(|r| t - r > DAY)
                    .unwrap_or(true);
                out.push_str(&format!(
                    "  {} ({}){}\n",
                    n.name,
                    since,
                    if over_day {
                        "  <-- down for more than 24 h: look this week"
                    } else {
                        ""
                    }
                ));
            }
        }
        // errors by kind (yesterday's rollups + raw)
        out.push_str("\nErrors and warnings yesterday\n");
        let rows = self.ctl.rows("select level, kind, sum(count) as n from event_rollups where day = ? and level in ('error','warn') group by level, kind order by n desc", args![yesterday.clone()]).await?;
        let raw = self.ctl.rows("select level, kind, sum(count) as n from node_events where at >= ? and at < ? and level in ('error','warn') group by level, kind order by n desc", args![t - DAY - (t % DAY), t - (t % DAY)]).await?;
        let mut by_kind: BTreeMap<(String, String), i64> = BTreeMap::new();
        for r in rows.iter().chain(raw.iter()) {
            *by_kind
                .entry((
                    r.get("level").cloned().unwrap_or_default(),
                    r.get("kind").cloned().unwrap_or_default(),
                ))
                .or_default() += r.get("n").and_then(|x| x.parse::<i64>().ok()).unwrap_or(0);
        }
        if by_kind.is_empty() {
            out.push_str("  none\n");
        }
        for ((level, kind), n) in by_kind {
            out.push_str(&format!("  {:<5} {:<20} {n}\n", level, kind));
        }
        // repairs done
        let repairs = self
            .ctl
            .rows(
                "select count(*) as n from node_events where kind = 'repair_finished' and at >= ?",
                args![t - DAY],
            )
            .await?;
        let rr = self.ctl.rows("select sum(count) as n from event_rollups where kind = 'repair_finished' and day = ?", args![yesterday.clone()]).await?;
        let nrep = repairs
            .first()
            .and_then(|r| r.get("n"))
            .and_then(|x| x.parse::<i64>().ok())
            .unwrap_or(0)
            + rr.first()
                .and_then(|r| r.get("n"))
                .and_then(|x| x.parse::<i64>().ok())
                .unwrap_or(0);
        out.push_str(&format!("\nRepairs finished: {nrep}\n"));
        let repairing: Vec<String> = statuses
            .iter()
            .filter(|s| s.missing_pieces.unwrap_or(0) > 0)
            .map(|s| {
                format!(
                    "{} ({} pieces, eta {})",
                    nodes
                        .iter()
                        .find(|n| n.id == s.node_id)
                        .map(|n| n.name.clone())
                        .unwrap_or_default(),
                    s.missing_pieces.unwrap_or(0),
                    human_secs(s.repair_eta.unwrap_or(0))
                )
            })
            .collect();
        if !repairing.is_empty() {
            out.push_str(&format!("Repairs running: {}\n", repairing.join(", ")));
        }
        // disks worsening
        out.push_str("\nDisks\n");
        let worsening = self.worsening_disks().await?;
        if worsening.is_empty() {
            out.push_str("  no worsening SMART values\n");
        }
        for w in worsening {
            out.push_str(&format!(
                "  {w}  <-- request a replacement while the data still has redundancy\n"
            ));
        }
        let failed: Vec<String> = statuses
            .iter()
            .filter_map(|s| {
                s.failed_disks.clone().filter(|f| !f.is_empty()).map(|f| {
                    format!(
                        "{}: {f}",
                        nodes
                            .iter()
                            .find(|n| n.id == s.node_id)
                            .map(|n| n.name.clone())
                            .unwrap_or_default()
                    )
                })
            })
            .collect();
        if !failed.is_empty() {
            out.push_str(&format!("  FAILED: {}\n", failed.join("; ")));
        }
        // capacity
        out.push_str("\nCapacity\n");
        out.push_str(&self.capacity_text().await?);
        // signups and cancellations
        let s = self.ctl.rows("select sum(case when created_at >= ? then 1 else 0 end) as signups, sum(case when deleted_at >= ? then 1 else 0 end) as cancellations, count(*) as total from drives", args![t - DAY, t - DAY]).await?;
        if let Some(r) = s.first() {
            out.push_str(&format!(
                "\nDrives: {} signups, {} cancellations in 24 h; {} total\n",
                r.get("signups").cloned().unwrap_or_else(|| "0".into()),
                r.get("cancellations")
                    .cloned()
                    .unwrap_or_else(|| "0".into()),
                r.get("total").cloned().unwrap_or_else(|| "0".into())
            ));
        }
        // open reports
        let reports = self.ctl.rows("select id, category, received_at from reports where status = 'open' order by received_at", vec![]).await?;
        out.push_str(&format!("\nOpen content reports: {}\n", reports.len()));
        for r in &reports {
            out.push_str(&format!(
                "  #{} {} received {}\n",
                r["id"],
                r["category"],
                rfc3339(
                    r.get("received_at")
                        .and_then(|x| x.parse().ok())
                        .unwrap_or(0)
                )
            ));
        }
        // expiries: long-lived keys and block secrets
        out.push_str("\nExpiry\n");
        let keys = self.ctl.rows("select id, bucket, expires_at from access_keys where revoked_at is null and expires_at < ? order by expires_at", args![t + 14 * DAY]).await?;
        for k in &keys {
            out.push_str(&format!(
                "  key {} ({}) expires {}\n",
                k["id"],
                k["bucket"],
                rfc3339(
                    k.get("expires_at")
                        .and_then(|x| x.parse().ok())
                        .unwrap_or(0)
                )
            ));
        }
        for b in &blocks {
            let last = self
                .ctl
                .rows(
                    "select max(not_after) as until from block_secrets where block_id = ?",
                    args![b.id],
                )
                .await?;
            let until: i64 = last
                .first()
                .and_then(|r| r.get("until"))
                .and_then(|x| x.parse().ok())
                .unwrap_or(0);
            if until - t < 14 * DAY {
                out.push_str(&format!(
                    "  block {} secrets sealed until {} <-- `azctl block secret-rotate {}`\n",
                    b.name,
                    rfc3339(until),
                    b.name
                ));
            }
        }
        if keys.is_empty() {
            out.push_str("  nothing within 14 days\n");
        }
        // pending releases
        let releases = self
            .ctl
            .rows(
                "select distinct version from releases order by created_at desc limit 5",
                vec![],
            )
            .await?;
        let running: Vec<String> = statuses.iter().filter_map(|s| s.release.clone()).collect();
        let pending: Vec<String> = releases
            .iter()
            .filter_map(|r| r.get("version").cloned())
            .filter(|v| !running.contains(v))
            .collect();
        out.push_str(&format!(
            "\nPending releases: {}\n",
            if pending.is_empty() {
                "none".to_string()
            } else {
                pending.join(", ")
            }
        ));
        let pages = self
            .ctl
            .rows(
                "select kind, message from pages where sent_at >= ?",
                args![t - DAY],
            )
            .await?;
        out.push_str(&format!("Pages in 24 h: {}\n", pages.len()));
        for p in pages {
            out.push_str(&format!("  {}: {}\n", p["kind"], p["message"]));
        }
        Ok(out)
    }

    async fn worsening_disks(&self) -> anyhow::Result<Vec<String>> {
        let rows = self.ctl.rows("select node_id, disk, day, pending, reallocated, healthy from disk_health_daily where day >= ? order by node_id, disk, day", args![ymd(now() - 7 * DAY)]).await?;
        let raw = self.ctl.rows("select node_id, disk, at, pending, reallocated, healthy from disk_health order by node_id, disk, at", vec![]).await?;
        let nodes = self.ctl.nodes(None).await?;
        let mut series: BTreeMap<(i64, String), Vec<(i64, i64, bool)>> = BTreeMap::new();
        for r in rows.iter().chain(raw.iter()) {
            let nid: i64 = r.get("node_id").and_then(|x| x.parse().ok()).unwrap_or(0);
            series
                .entry((nid, r.get("disk").cloned().unwrap_or_default()))
                .or_default()
                .push((
                    r.get("pending").and_then(|x| x.parse().ok()).unwrap_or(0),
                    r.get("reallocated")
                        .and_then(|x| x.parse().ok())
                        .unwrap_or(0),
                    r.get("healthy")
                        .map(|h| h == "1" || h == "true")
                        .unwrap_or(true),
                ));
        }
        let mut out = Vec::new();
        for ((nid, disk), s) in series {
            let (first, last) = (s.first().expect("non-empty"), s.last().expect("non-empty"));
            let name = nodes
                .iter()
                .find(|n| n.id == nid)
                .map(|n| n.name.clone())
                .unwrap_or_default();
            if last.0 > first.0 || last.1 > first.1 || !last.2 || last.0 > 0 {
                out.push(format!(
                    "{name}/{disk}: pending {} -> {}, reallocated {} -> {}{}",
                    first.0,
                    last.0,
                    first.1,
                    last.1,
                    if last.2 { "" } else { ", UNHEALTHY" }
                ));
            }
        }
        Ok(out)
    }

    pub async fn report(&self, discord: bool) -> anyhow::Result<String> {
        let text = self.report_text().await?;
        if discord {
            self.post_discord(&json!({"content": format!("```\n{}\n```", super::testing::truncate(&text, 1900)), "username": "azlin daily report"})).await?;
        }
        Ok(text)
    }

    /// The Discord webhook from the keychain (`<env>/discord-webhook`) or `AZLIN_DISCORD_WEBHOOK`.
    pub fn discord_webhook(&self) -> Option<String> {
        std::env::var("AZLIN_DISCORD_WEBHOOK")
            .ok()
            .filter(|s| !s.is_empty())
            .or_else(|| keychain::get(&secret_name(&self.env, "discord-webhook")))
    }

    pub async fn post_discord(&self, body: &Value) -> anyhow::Result<()> {
        let Some(url) = self.discord_webhook() else {
            println!(
                "(no Discord webhook configured for env {}; `azctl init` sets one)",
                self.env
            );
            return Ok(());
        };
        let r = self.http.post(&url).json(body).send().await?;
        anyhow::ensure!(
            r.status().is_success() || r.status().as_u16() == 204,
            "discord webhook: {}",
            r.status()
        );
        Ok(())
    }

    // ---- disks, repair, capacity ------------------------------------------------------------------

    pub async fn disks_text(&self) -> anyhow::Result<String> {
        let nodes = self.ctl.nodes(None).await?;
        let statuses = self.ctl.statuses().await?;
        let rows = self.ctl.rows("select d.node_id, d.disk, d.at, d.healthy, d.reallocated, d.pending, d.temp_c, d.power_on_hours, d.io_errors from disk_health d join (select node_id, disk, max(at) as at from disk_health group by node_id, disk) m on d.node_id = m.node_id and d.disk = m.disk and d.at = m.at", vec![]).await?;
        let mut disks: Vec<(i64, i64, String, String)> = rows
            .iter()
            .map(|r| {
                let nid: i64 = r.get("node_id").and_then(|x| x.parse().ok()).unwrap_or(0);
                let name = nodes.iter().find(|n| n.id == nid).map(|n| n.name.clone()).unwrap_or_default();
                let failed = statuses.iter().find(|s| s.node_id == nid).and_then(|s| s.failed_disks.clone()).map(|f| f.split(',').any(|x| x == r.get("disk").map(String::as_str).unwrap_or(""))).unwrap_or(false);
                let pending: i64 = r.get("pending").and_then(|x| x.parse().ok()).unwrap_or(0);
                let realloc: i64 = r.get("reallocated").and_then(|x| x.parse().ok()).unwrap_or(0);
                let healthy = r.get("healthy").map(|h| h == "1" || h == "true").unwrap_or(false);
                let score = if failed { 1_000_000 } else { 0 } + if healthy { 0 } else { 100_000 } + pending * 100 + realloc;
                (score, nid, name.clone(), format!(
                    "{:<5} {:<14} {:<8} pending {:<6} realloc {:<6} temp {:<4} hours {:<7} io errors {:<5} at {}",
                    name,
                    r.get("disk").cloned().unwrap_or_default(),
                    if failed { "FAILED" } else if healthy { "ok" } else { "UNHEALTHY" },
                    pending,
                    realloc,
                    r.get("temp_c").cloned().unwrap_or_else(|| "-".into()),
                    r.get("power_on_hours").cloned().unwrap_or_else(|| "-".into()),
                    r.get("io_errors").cloned().unwrap_or_else(|| "0".into()),
                    rfc3339(r.get("at").and_then(|x| x.parse().ok()).unwrap_or(0))
                ))
            })
            .collect();
        disks.sort_by(|a, b| b.0.cmp(&a.0).then(a.2.cmp(&b.2)));
        let mut out = String::new();
        for d in disks {
            out.push_str(&d.3);
            out.push('\n');
        }
        if out.is_empty() {
            out.push_str("no disk health rows yet (nodes report hourly)\n");
        }
        Ok(out)
    }

    pub async fn repair_text(&self, block: &str) -> anyhow::Result<String> {
        let b = self.ctl.block_by_name(block).await?;
        let nodes = self.ctl.nodes(Some(b.id)).await?;
        let statuses = self.ctl.statuses().await?;
        let mut out = format!("block {} ({}+{})\n", b.name, b.k, b.m);
        for n in nodes {
            let st = statuses.iter().find(|s| s.node_id == n.id);
            let missing = st.and_then(|s| s.missing_pieces).unwrap_or(0);
            out.push_str(&format!(
                "  {:<4} missing {:<8} left {:<10} rate {:<10} eta {:<10} last scrub {}\n",
                n.name,
                missing,
                human_bytes(st.and_then(|s| s.repair_bytes_left).unwrap_or(0) as u64),
                format!(
                    "{}/s",
                    human_bytes(st.and_then(|s| s.repair_rate).unwrap_or(0) as u64)
                ),
                if missing > 0 {
                    human_secs(st.and_then(|s| s.repair_eta).unwrap_or(0))
                } else {
                    "-".into()
                },
                st.and_then(|s| s.last_scrub_at)
                    .filter(|t| *t > 0)
                    .map(rfc3339)
                    .unwrap_or_else(|| "never".into())
            ));
        }
        Ok(out)
    }

    pub async fn capacity_text(&self) -> anyhow::Result<String> {
        let (blocks, nodes, statuses) = self.fleet().await?;
        let t = now();
        let mut out = String::new();
        for b in &blocks {
            let bnodes: Vec<&Node> = nodes.iter().filter(|n| n.block_id == b.id).collect();
            let (used, total): (i64, i64) = bnodes
                .iter()
                .filter_map(|n| statuses.iter().find(|s| s.node_id == n.id))
                .map(|s| (s.disk_used.unwrap_or(0), s.disk_total.unwrap_or(0)))
                .fold((0, 0), |a, x| (a.0 + x.0, a.1 + x.1));
            let fill = fill_ratio(used, total, b.k, b.m);
            let sellable = total as f64 * b.k as f64 / (b.k + b.m) as f64 * FILL_TARGET;
            let quota: i64 = self
                .ctl
                .buckets(Some(b.id))
                .await?
                .iter()
                .filter(|x| x.deleted_at.is_none())
                .map(|x| x.quota_bytes)
                .sum();
            // growth from the daily rollups of the last 14 days
            let growth = self.ctl.rows("select at, stored_bytes from stats_rollups where block_id = ? and period = 'day' and at >= ? order by at", args![b.id, t - 14 * DAY]).await?;
            let per_day = match (growth.first(), growth.last()) {
                (Some(f), Some(l)) if f.get("at") != l.get("at") => {
                    let (fa, la): (f64, f64) = (
                        f.get("at").and_then(|x| x.parse().ok()).unwrap_or(0.0),
                        l.get("at").and_then(|x| x.parse().ok()).unwrap_or(0.0),
                    );
                    let (fb, lb): (f64, f64) = (
                        f.get("stored_bytes")
                            .and_then(|x| x.parse().ok())
                            .unwrap_or(0.0),
                        l.get("stored_bytes")
                            .and_then(|x| x.parse().ok())
                            .unwrap_or(0.0),
                    );
                    ((lb - fb) / ((la - fa) / DAY as f64)).max(0.0)
                }
                _ => 0.0,
            };
            let order_at = sellable * CAPACITY_ORDER;
            let used_f = used as f64 * b.k as f64 / (b.k + b.m) as f64;
            let eta = if per_day > 0.0 && used_f < order_at {
                Some((order_at - used_f) / per_day)
            } else {
                None
            };
            let flag = if fill >= CAPACITY_STOP_PLACING {
                "STOP PLACING NEW BUCKETS (85 %)"
            } else if fill >= CAPACITY_ORDER {
                "ORDER THE NEXT BLOCK (50 %)"
            } else if fill >= CAPACITY_WARN {
                "warning (40 %)"
            } else {
                "ok"
            };
            out.push_str(&format!(
                "  {:<4} fill {:>5.1} % of the {:.0} % target  used {} of {} raw  sellable {}  quota sold {}  growth {}/day  order by {}  {}\n",
                b.name,
                fill * 100.0,
                FILL_TARGET * 100.0,
                human_bytes(used as u64),
                human_bytes(total as u64),
                human_bytes(sellable as u64),
                human_bytes(quota as u64),
                human_bytes(per_day as u64),
                eta.map(|d| ymd(t + (d * DAY as f64) as i64)).unwrap_or_else(|| if fill >= CAPACITY_ORDER { "now".into() } else { "n/a (no growth data)".into() }),
                flag
            ));
        }
        Ok(out)
    }

    // ---- content reports and traces ---------------------------------------------------------------

    pub async fn reports_text(&self, all: bool) -> anyhow::Result<String> {
        let rows = self
            .ctl
            .rows(
                if all {
                    "select * from reports order by received_at desc limit 200"
                } else {
                    "select * from reports where status = 'open' order by received_at"
                },
                vec![],
            )
            .await?;
        let mut out = String::new();
        for r in &rows {
            out.push_str(&format!(
                "#{:<5} {:<10} {:<9} {} {} {}\n",
                r["id"],
                r["category"],
                r["status"],
                rfc3339(
                    r.get("received_at")
                        .and_then(|x| x.parse().ok())
                        .unwrap_or(0)
                ),
                r["url"],
                super::testing::truncate(r.get("reason").map(String::as_str).unwrap_or(""), 60)
            ));
        }
        if rows.is_empty() {
            out.push_str("no open reports\n");
        }
        Ok(out)
    }

    pub async fn report_decide(
        &self,
        id: i64,
        decision: &str,
        block_link: bool,
    ) -> anyhow::Result<()> {
        let t = now();
        let r = self
            .ctl
            .rows("select url from reports where id = ?", args![id])
            .await?;
        let url = r
            .first()
            .and_then(|r| r.get("url").cloned())
            .ok_or_else(|| anyhow::anyhow!("no report {id}"))?;
        let status = if block_link { "actioned" } else { "rejected" };
        self.ctl
            .client
            .execute(
                "update reports set status = ?, decided_at = ?, decision = ? where id = ?",
                args![status, t, decision, id],
            )
            .await?;
        if block_link {
            // the link id is the last path segment of the reported URL
            let link_id = url
                .trim_end_matches('/')
                .rsplit('/')
                .next()
                .unwrap_or("")
                .to_string();
            let link = self
                .ctl
                .rows(
                    "select bucket, object_key from public_links where id = ?",
                    args![link_id.clone()],
                )
                .await?;
            let (bucket, key) = link
                .first()
                .map(|l| {
                    (
                        l.get("bucket").cloned().unwrap_or_default(),
                        l.get("object_key").cloned(),
                    )
                })
                .unwrap_or_default();
            self.ctl.client.execute("insert into link_blocks(bucket, link_id, object_key, reason, report_id, created_at) values(?,?,?,?,?,?)", args![bucket, link_id, key, decision, id, t]).await?;
        }
        self.ctl
            .rollout_log(
                "ctl",
                "report-decide",
                Some(&format!("#{id} {status}: {decision}")),
            )
            .await?;
        Ok(())
    }

    /// `ctl trace <request id>`: the node's events and live ring lines that mention it (§6).
    pub async fn trace_text(&self, request_id: &str) -> anyhow::Result<String> {
        let nodes = self.ctl.nodes(None).await?;
        let node_name = request_id.split('-').next().unwrap_or("");
        let mut out = String::new();
        let rows = self.ctl.rows("select node_id, at, level, kind, message from node_events where message like ? order by at", args![format!("%{request_id}%")]).await?;
        for r in &rows {
            let nid: i64 = r.get("node_id").and_then(|x| x.parse().ok()).unwrap_or(0);
            out.push_str(&format!(
                "{} {:<5} {:<5} {:<18} {}\n",
                rfc3339(r.get("at").and_then(|x| x.parse().ok()).unwrap_or(0)),
                nodes
                    .iter()
                    .find(|n| n.id == nid)
                    .map(|n| n.name.clone())
                    .unwrap_or_default(),
                r["level"],
                r["kind"],
                r["message"]
            ));
        }
        if let Some(n) = nodes.iter().find(|n| n.name == node_name) {
            if let Ok(ring) = self.admin_get(n, "/admin/logs").await {
                for line in ring.lines().filter(|l| l.contains(request_id)) {
                    out.push_str(&format!("{node_name} ring: {line}\n"));
                }
            }
        }
        if out.is_empty() {
            out.push_str(&format!("nothing mentions {request_id} (events are kept raw for 3 days; `azctl logs --since 30d --raw`)\n"));
        }
        Ok(out)
    }

    // ---- the watcher, natively --------------------------------------------------------------------

    /// One watcher run: pages opened and cleared, delivered to Discord unless `dry_run`.
    pub async fn watch_once(&self, dry_run: bool) -> anyhow::Result<watcher::Outcome> {
        let out = watcher::run_once(&self.ctl.client, now(), Some(self.down_secs)).await?;
        let mut delivered = Vec::new();
        for (id, p) in &out.opened {
            println!("PAGE {}: {}", p.key, p.message);
            if !dry_run {
                self.post_discord(&watcher::discord_body(p, false)).await?;
                delivered.push(*id);
            }
        }
        for (id, key) in &out.resolved {
            println!("cleared {key}");
            if !dry_run {
                self.post_discord(
                    &json!({"content": format!("✅ cleared: {key}"), "username": "azlin watcher"}),
                )
                .await?;
                delivered.push(*id);
            }
        }
        watcher::mark_delivered(&self.ctl.client, &delivered).await?;
        if !dry_run {
            if let Some(url) = self
                .cfg
                .envs
                .get(&self.env)
                .and_then(|e| e.healthchecks_ping.clone())
            {
                let _ = self.http.get(url).send().await;
            }
        }
        Ok(out)
    }
}

/// Fill as a share of the sellable capacity: raw usage over `total * k / (k + m) * FILL_TARGET`.
pub fn fill_ratio(used: i64, total: i64, k: u32, m: u32) -> f64 {
    if total <= 0 {
        return 0.0;
    }
    let sellable = total as f64 * k as f64 / (k + m) as f64 * FILL_TARGET;
    (used as f64 * k as f64 / (k + m) as f64) / sellable
}
