//! `azctl connections`: who is connected, from what exists. Turso knows the drives, their members
//! and their devices (one refresh-token family per signed-in device, `last_used_at` at every
//! credential refresh); every node counts its open S3 connections (`/admin/status`
//! `s3_connections`); the dev environment's load balancer counts the connections it proxies
//! (`/status`), while Cloudflare's DNS-only balancer in front of the real blocks keeps no count.

use std::collections::BTreeMap;
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;

use super::dev;
use super::ops::Ops;
use azinit::util::now;

#[derive(Debug, Clone, Serialize)]
pub struct ConnectionsDoc {
    pub control_url: String,
    pub drives: Drives,
    pub members: Members,
    pub devices: Devices,
    pub nodes: Vec<NodeConnections>,
    pub lb: Lb,
    /// The open S3 connections over every node that reported its count.
    pub s3_connections: Option<i64>,
    /// The drive pool (D37): drives made ahead of any purchase, per tier; a tier at 0 cannot
    /// take a paid signup until the token server's upkeep makes more.
    pub pool: Vec<PoolTier>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct PoolTier {
    pub tier: String,
    pub slots: i64,
    /// The oldest slot's day (unix seconds; slots retire after 7 days).
    pub oldest_at: Option<azlin_proto::units::UnixSecs<azlin_proto::units::DbClock>>,
}

/// The tiers of `select tier, count(*) as slots, min(day) as oldest from drive_pool group by
/// tier` (`day`: unix days).
pub fn pool_of(rows: &azlin_proto::hrana::Rows) -> Vec<PoolTier> {
    rows.iter()
        .map(|r| PoolTier {
            tier: r.str("tier"),
            slots: r.i64("slots"),
            oldest_at: r
                .opt_i64("oldest")
                .map(|d| azlin_proto::units::UnixSecs::new(d.saturating_mul(86_400))),
        })
        .collect()
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Drives {
    pub total: i64,
    pub active: i64,
    pub read_only: i64,
    pub cancelled: i64,
    pub locked_down: i64,
    pub signups_24h: i64,
    pub cancellations_24h: i64,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Members {
    pub total: i64,
}

/// Signed-in devices: refresh-token families, by when they last refreshed.
#[derive(Debug, Clone, Serialize, Default)]
pub struct Devices {
    pub total: i64,
    pub active_1h: i64,
    pub active_24h: i64,
    pub active_30d: i64,
    pub revoked: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct NodeConnections {
    pub name: String,
    pub block: String,
    pub reachable: bool,
    /// `None`: the node runs a release without the counter.
    pub s3_connections: Option<i64>,
    pub requests: Option<i64>,
    pub errors: Option<i64>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Lb {
    /// `dev-lb` | `cloudflare` | `none`.
    pub source: String,
    pub connections: Option<i64>,
    pub backends: Option<i64>,
    pub healthy: Option<i64>,
    pub note: Option<String>,
}

/// The sum of the counts that were reported; `None` when nobody reported one.
pub fn sum_reported(values: &[Option<i64>]) -> Option<i64> {
    if values.iter().all(|v| v.is_none()) {
        None
    } else {
        Some(values.iter().flatten().sum())
    }
}

fn num(r: Option<&BTreeMap<String, String>>, c: &str) -> i64 {
    r.and_then(|r| r.get(c))
        .and_then(|x| x.parse().ok())
        .unwrap_or(0)
}

pub async fn report(ops: &Ops) -> anyhow::Result<ConnectionsDoc> {
    let ctl = &ops.ctl;
    let t = now();
    // Times on the drive and payment side are day starts (D37), so "24 h" is "since yesterday
    // 00:00 UTC" and "1 h" is "today"; signups are paid checkouts; the drives of the pool (not
    // handed out) and the ones it retired are no customers (azlin-token pool.rs).
    let today = azlin_proto::time::day_start(t);
    let d = ctl
        .rows(
            "select sum(case when status not in ('pool', 'retired') then 1 else 0 end) as total, \
             sum(case when status = 'active' and deleted_at is null then 1 else 0 end) as active, \
             sum(case when status = 'read_only' then 1 else 0 end) as read_only, \
             sum(case when status = 'cancelled' or (deleted_at is not null and status != 'retired') then 1 else 0 end) as cancelled, \
             sum(case when lockdown_at is not null then 1 else 0 end) as locked_down, \
             (select count(*) from checkouts where status in ('approved', 'reversed') and approved_at >= ?) as signups, \
             sum(case when deleted_at >= ? and status != 'retired' then 1 else 0 end) as cancellations \
             from drives",
            azlin_proto::args![today - 86_400, today - 86_400],
        )
        .await?;
    let d = d.first();
    let drives = Drives {
        total: num(d, "total"),
        active: num(d, "active"),
        read_only: num(d, "read_only"),
        cancelled: num(d, "cancelled"),
        locked_down: num(d, "locked_down"),
        signups_24h: num(d, "signups"),
        cancellations_24h: num(d, "cancellations"),
    };
    let m = ctl
        .rows(
            "select count(*) as n from drive_members m join drives d on d.id = m.drive \
             where m.removed_at is null and d.status not in ('pool', 'retired')",
            vec![],
        )
        .await?;
    let members = Members {
        total: num(m.first(), "n"),
    };
    let f = ctl
        .rows(
            "select \
             sum(case when f.revoked_at is null then 1 else 0 end) as total, \
             sum(case when f.revoked_at is null and f.last_used_at >= ? then 1 else 0 end) as h1, \
             sum(case when f.revoked_at is null and f.last_used_at >= ? then 1 else 0 end) as d1, \
             sum(case when f.revoked_at is null and f.last_used_at >= ? then 1 else 0 end) as d30, \
             sum(case when f.revoked_at is not null then 1 else 0 end) as revoked \
             from drive_tokens f join drives d on d.id = f.drive \
             where d.status not in ('pool', 'retired')",
            azlin_proto::args![today, today - 86_400, today - 30 * 86_400],
        )
        .await?;
    let f = f.first();
    let devices = Devices {
        total: num(f, "total"),
        active_1h: num(f, "h1"),
        active_24h: num(f, "d1"),
        active_30d: num(f, "d30"),
        revoked: num(f, "revoked"),
    };
    let blocks = ctl.blocks().await?;
    let mut nodes = Vec::new();
    for n in ctl.nodes(None).await? {
        let block = blocks
            .iter()
            .find(|b| b.id == n.block_id)
            .map(|b| b.name.clone())
            .unwrap_or_default();
        // a node whose status does not read is reported with why, never as zero connections
        nodes.push(match ops.node_status(&n).await {
            Ok(v) => NodeConnections {
                name: n.name.clone(),
                block,
                reachable: true,
                s3_connections: i64::try_from(v.s3_connections).ok(),
                requests: i64::try_from(v.requests).ok(),
                errors: i64::try_from(v.errors).ok(),
                error: None,
            },
            Err(e) => NodeConnections {
                name: n.name.clone(),
                block,
                reachable: false,
                s3_connections: None,
                requests: None,
                errors: None,
                error: Some(format!("{e:#}")),
            },
        });
    }
    let lb = if super::env::Env::of(&ops.env).is_dev() {
        dev_lb(&ops.http).await
    } else {
        Lb {
            source: "cloudflare".into(),
            connections: None,
            backends: None,
            healthy: None,
            note: Some(
                "Cloudflare's DNS-only load balancer keeps no connection count: the nodes' own counts are the figure"
                    .into(),
            ),
        }
    };
    let counts: Vec<Option<i64>> = nodes.iter().map(|n| n.s3_connections).collect();
    // a database from before the pool shows none
    let pool = ctl
        .client
        .query(
            "select tier, count(*) as slots, min(day) as oldest from drive_pool group by tier order by tier",
            vec![],
        )
        .await
        .unwrap_or_default();
    Ok(ConnectionsDoc {
        control_url: ctl.url.clone(),
        drives,
        members,
        devices,
        s3_connections: sum_reported(&counts),
        nodes,
        lb,
        pool: pool_of(&pool),
    })
}

/// The dev load balancer's own count (`azctl lb`'s admin `/status`).
async fn dev_lb(http: &reqwest::Client) -> Lb {
    let url = format!("http://127.0.0.1:{}/status", dev::port(dev::LB_ADMIN_PORT));
    let answer = http.get(&url).timeout(Duration::from_secs(3)).send().await;
    match answer {
        Ok(r) if r.status().is_success() => {
            let v: Value = azinit::util::http::json_capped(r, azinit::util::http::ANSWER_MAX)
                .await
                .unwrap_or_default();
            Lb {
                source: "dev-lb".into(),
                connections: v["connections"].as_i64(),
                backends: v["backends"].as_array().map(|a| a.len() as i64),
                healthy: v["healthy"].as_array().map(|a| a.len() as i64),
                note: None,
            }
        }
        Ok(r) => Lb {
            source: "none".into(),
            connections: None,
            backends: None,
            healthy: None,
            note: Some(format!("{url}: {}", r.status())),
        },
        Err(e) => Lb {
            source: "none".into(),
            connections: None,
            backends: None,
            healthy: None,
            note: Some(format!("{url}: {e}")),
        },
    }
}

pub fn text(d: &ConnectionsDoc) -> String {
    let opt = |v: Option<i64>| v.map(|x| x.to_string()).unwrap_or_else(|| "-".into());
    let mut out = format!(
        "drives: {} ({} active, {} read-only, {} cancelled, {} locked down; {} signups and {} cancellations in 24 h)\n",
        d.drives.total,
        d.drives.active,
        d.drives.read_only,
        d.drives.cancelled,
        d.drives.locked_down,
        d.drives.signups_24h,
        d.drives.cancellations_24h
    );
    out.push_str(&format!("members: {}\n", d.members.total));
    out.push_str(&format!(
        "devices: {} signed in ({} in the last hour, {} in 24 h, {} in 30 days), {} revoked\n",
        d.devices.total,
        d.devices.active_1h,
        d.devices.active_24h,
        d.devices.active_30d,
        d.devices.revoked
    ));
    for n in &d.nodes {
        out.push_str(&format!(
            "  {:<6} {:<4} s3 connections {:<5} requests {:<8} errors {:<6}{}\n",
            n.name,
            n.block,
            opt(n.s3_connections),
            opt(n.requests),
            opt(n.errors),
            n.error
                .as_ref()
                .map(|e| format!("  unreachable: {e}"))
                .unwrap_or_default()
        ));
    }
    out.push_str(&format!(
        "load balancer ({}): {} connections{}\n",
        d.lb.source,
        opt(d.lb.connections),
        d.lb.note
            .as_ref()
            .map(|n| format!("  ({n})"))
            .unwrap_or_default()
    ));
    out.push_str(&format!(
        "open S3 connections over the nodes: {}\n",
        opt(d.s3_connections)
    ));
    for p in &d.pool {
        out.push_str(&format!(
            "drive pool {}: {} ready{}\n",
            p.tier,
            p.slots,
            p.oldest_at
                .map(|t| format!(", the oldest made {}", azlin_proto::time::ymd(t.get())))
                .unwrap_or_default()
        ));
    }
    out
}
