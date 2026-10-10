//! The watcher (§7.8 "who watches the watchers"): reads the heartbeats from the control database,
//! runs the paging rules of [`crate::paging`], keeps one open page per block and condition in the
//! `pages` table, and builds `status.json`. The Cloudflare Worker runs it every 5 minutes; `azctl watch`
//! runs the same code natively (once, or in a loop) and the chaos suite checks it (I8).
//!
//! Delivery (the Discord webhook, the healthchecks.io ping) is the host's job: `run_once` returns what
//! to send, the host sends it and calls [`mark_delivered`].

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::args;
use crate::control::rows::{row_block, row_node, row_status};
use crate::control::{Block, Node, NodeStatus};
use crate::hrana::{Client, HranaError, HttpPost, Row, Stmt};
use crate::paging::{self, BlockHealth, NodeHealth, Page, HEARTBEAT_DOWN_SECS};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Outcome {
    /// Pages opened by this run (to deliver), with their row ids.
    pub opened: Vec<(i64, Page)>,
    /// Page keys whose condition ended (an "all clear" is sent for each).
    pub resolved: Vec<(i64, String)>,
    /// Pages still open from earlier runs.
    pub open: Vec<String>,
    pub status: Value,
}

/// The block health view from the control tables.
pub async fn health<H: HttpPost>(db: &Client<H>, now: i64) -> Result<Vec<BlockHealth>, HranaError> {
    let blocks: Vec<Block> = db
        .query("select * from blocks order by id", vec![])
        .await?
        .iter()
        .map(row_block)
        .collect();
    let nodes: Vec<Node> = db
        .query("select * from nodes order by block_id, slot", vec![])
        .await?
        .iter()
        .map(row_node)
        .collect();
    let statuses: Vec<NodeStatus> = db
        .query("select * from node_status", vec![])
        .await?
        .iter()
        .map(row_status)
        .collect();
    // SMART warnings: pending or reallocated sectors growing over the last two hourly samples
    let smart = db
        .query(
            "select node_id, disk, pending, reallocated from disk_health where at > ? order by at",
            args![now - 3 * 3600],
        )
        .await?;
    let mut warn: std::collections::HashMap<(i64, String), (i64, i64, u32)> =
        std::collections::HashMap::new();
    for r in smart.iter() {
        let r: Row<'_> = r;
        let key = (r.i64("node_id"), r.str("disk"));
        let (p, re) = (
            r.opt_i64("pending").unwrap_or(0),
            r.opt_i64("reallocated").unwrap_or(0),
        );
        let e = warn.entry(key).or_insert((p, re, 0));
        if p > e.0 || re > e.1 || p > 0 {
            e.2 = 1;
        }
        e.0 = p;
        e.1 = re;
    }
    // nodes serving an expired certificate: their hourly `tls_expired` event (AZINITREVIEW gap 8)
    let expired: Vec<i64> = db
        .query(
            "select distinct node_id from node_events where kind = 'tls_expired' and at > ?",
            args![now - 2 * 3600],
        )
        .await?
        .iter()
        .map(|r: Row<'_>| r.i64("node_id"))
        .collect();
    Ok(blocks
        .iter()
        .map(|b| BlockHealth {
            block_id: b.id,
            name: b.name.clone(),
            k: b.k,
            m: b.m,
            nodes: nodes
                .iter()
                .filter(|n| n.block_id == b.id)
                .map(|n| {
                    let st = statuses.iter().find(|s| s.node_id == n.id);
                    NodeHealth {
                        node_id: n.id,
                        name: n.name.clone(),
                        heartbeat_age: st.and_then(|s| s.reported_at).map(|t| now - t),
                        ready: st.map(|s| s.ready).unwrap_or(false),
                        missing_pieces: st.and_then(|s| s.missing_pieces).unwrap_or(0),
                        failed_disks: st
                            .and_then(|s| s.failed_disks.clone())
                            .map(|f| f.split(',').filter(|x| !x.is_empty()).count() as u32)
                            .unwrap_or(0),
                        smart_warning_disks: warn
                            .iter()
                            .filter(|((nid, _), v)| *nid == n.id && v.2 > 0)
                            .count() as u32,
                        cert_expired: expired.contains(&n.id),
                    }
                })
                .collect(),
        })
        .collect())
}

/// `status.json` for the status page: per block, can it serve and is it degraded; per node, up or down.
pub fn status_json(health: &[BlockHealth], now: i64, down_secs: i64) -> Value {
    let blocks: Vec<Value> = health
        .iter()
        .map(|b| {
            let v = paging::assess_with(b, down_secs);
            json!({
                "block": b.name,
                "layout": format!("{}+{}", b.k, b.m),
                "can_serve": v.can_serve,
                "degraded": v.degraded,
                "failures": v.failures,
                "nodes": b.nodes.iter().map(|n| json!({
                    "name": n.name,
                    "up": !n.is_down_after(down_secs),
                    "ready": n.ready,
                    "heartbeat_age": n.heartbeat_age,
                    "missing_pieces": n.missing_pieces,
                    "failed_disks": n.failed_disks,
                    "cert_expired": n.cert_expired,
                })).collect::<Vec<_>>(),
            })
        })
        .collect();
    let all_ok = health
        .iter()
        .all(|b| paging::assess_with(b, down_secs).can_serve);
    json!({
        "updated_at": crate::time::rfc3339(now),
        "status": if all_ok { "ok" } else { "degraded" },
        "blocks": blocks,
    })
}

/// One watcher run: evaluate, open new pages, resolve ended ones, return what to deliver.
pub async fn run_once<H: HttpPost>(
    db: &Client<H>,
    now: i64,
    down_secs: Option<i64>,
) -> Result<Outcome, HranaError> {
    let down_secs = down_secs.unwrap_or(HEARTBEAT_DOWN_SECS);
    let health = health(db, now).await?;
    let wanted: Vec<Page> = paging::pages_with(&health, down_secs);
    let open_rows = db
        .query(
            "select id, block_id, kind, message from pages where resolved_at is null",
            vec![],
        )
        .await?;
    let open: Vec<(i64, i64, String)> = open_rows
        .iter()
        .map(|r: Row<'_>| (r.i64("id"), r.i64("block_id"), r.str("kind")))
        .collect();
    let block_id = |name: &str| {
        health
            .iter()
            .find(|b| b.name == name)
            .map(|b| b.block_id)
            .unwrap_or(0)
    };
    let mut out = Outcome::default();
    let mut stmts = Vec::new();
    for p in &wanted {
        let bid = block_id(&p.block);
        if open.iter().any(|(_, b, k)| *b == bid && *k == p.key) {
            out.open.push(p.key.clone());
            continue;
        }
        // one row per (block, kind): the insert's rowid comes back as the page id
        let r = db
            .query(
                "insert into pages(block_id, kind, message, sent_at) values(?,?,?,?) returning id",
                args![bid, p.key.clone(), p.message.clone(), now],
            )
            .await?;
        let id = r.first().map(|r| r.i64("id")).unwrap_or(0);
        out.opened.push((id, p.clone()));
    }
    for (id, bid, kind) in &open {
        let still = wanted
            .iter()
            .any(|p| block_id(&p.block) == *bid && p.key == *kind);
        if !still {
            stmts.push(Stmt::new(
                "update pages set resolved_at = ? where id = ?",
                args![now, *id],
            ));
            out.resolved.push((*id, kind.clone()));
        }
    }
    if !stmts.is_empty() {
        db.execute_many(&stmts).await?;
    }
    out.status = status_json(&health, now, down_secs);
    Ok(out)
}

pub async fn mark_delivered<H: HttpPost>(db: &Client<H>, ids: &[i64]) -> Result<(), HranaError> {
    let stmts: Vec<Stmt> = ids
        .iter()
        .map(|id| Stmt::new("update pages set delivered = 1 where id = ?", args![*id]))
        .collect();
    if stmts.is_empty() {
        return Ok(());
    }
    db.execute_many(&stmts).await.map(|_| ())
}

/// The Discord webhook body for a page or an all-clear (D55: one URL, no bot).
pub fn discord_body(page: &Page, cleared: bool) -> Value {
    let text = if cleared {
        format!("✅ cleared: {}", page.message)
    } else {
        format!("🚨 {}", page.message)
    };
    json!({"content": text, "username": "azlin watcher"})
}
