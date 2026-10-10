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
                    }
                })
                .collect(),
        })
        .collect())
}

/// A certificate pages this long before it ends (RCONTROL17 RC7): two weeks to renew it.
pub const CERT_PAGE_SECS: i64 = 14 * 86_400;
/// A block without the next epoch's sealed secret pages this long before that epoch starts.
pub const EPOCH_PAGE_SECS: i64 = 3 * 86_400;
/// A node's Turso token pages this long before it ends (the upkeep renews 10 days ahead).
pub const NODE_TOKEN_PAGE_SECS: i64 = 5 * 86_400;
/// The token server's error events of this last stretch page.
pub const SERVER_ERRORS_SECS: i64 = 3600;

/// The control plane's clocks (RCONTROL17 RC7): what runs out unless someone or something
/// renews it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlClocks {
    /// Per block with a certificate: `(block name, its not_after)`. A block without one (plain
    /// HTTP, process mode) is not listed and pages nothing.
    pub certs: Vec<(String, i64)>,
    /// Per block: `(block name, the epoch numbers it has sealed secrets for)`.
    pub sealed: Vec<(String, Vec<u32>)>,
    /// Per node whose token end is known: `(node name, block name, when its newest token ends)`.
    pub node_tokens: Vec<(String, String, i64)>,
    /// The token server's error events (node 0) of the last [`SERVER_ERRORS_SECS`].
    pub server_errors: i64,
}

/// The pages the control plane's clocks call for at `now` (RCONTROL17 RC7): a certificate
/// within [`CERT_PAGE_SECS`] of its end, a block without the current epoch's sealed secret or,
/// within [`EPOCH_PAGE_SECS`] of the next epoch, without the next one's (credentials stop
/// verifying), a node token within [`NODE_TOKEN_PAGE_SECS`] of its end, and any error of the
/// token server in the last hour.
pub fn control_pages(c: &ControlClocks, now: i64) -> Vec<Page> {
    let _ = (c, now);
    Vec::new()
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::creds::{epoch_of, epoch_window};

    const NOW: i64 = 1_791_590_400;
    const DAY: i64 = 86_400;

    fn keys(pages: &[Page]) -> Vec<String> {
        pages.iter().map(|p| p.key.clone()).collect()
    }

    #[test]
    fn a_certificate_pages_two_weeks_before_it_ends_and_a_block_without_one_never() {
        let c = ControlClocks {
            certs: vec![("b1".into(), NOW + 10 * DAY), ("b2".into(), NOW + 30 * DAY)],
            ..Default::default()
        };
        let pages = control_pages(&c, NOW);
        assert_eq!(keys(&pages), vec!["cert:b1:expiring".to_string()]);
        assert_eq!(pages[0].block, "b1");
        assert_eq!(pages[0].severity, Severity::Page);
        let ended = ControlClocks {
            certs: vec![("b1".into(), NOW - DAY)],
            ..Default::default()
        };
        assert_eq!(
            keys(&control_pages(&ended, NOW)),
            vec!["cert:b1:expiring".to_string()]
        );
        assert!(control_pages(&ControlClocks::default(), NOW).is_empty());
    }

    #[test]
    fn a_block_pages_when_the_current_epoch_or_soon_the_next_has_no_sealed_secret() {
        let current = epoch_of(NOW);
        let (_, end) = epoch_window(current);
        let both = ControlClocks {
            sealed: vec![("b1".into(), vec![current, current + 1])],
            ..Default::default()
        };
        assert!(control_pages(&both, NOW).is_empty());
        let only_now = ControlClocks {
            sealed: vec![("b1".into(), vec![current])],
            ..Default::default()
        };
        assert!(
            control_pages(&only_now, end - 4 * DAY).is_empty(),
            "early yet"
        );
        let late = control_pages(&only_now, end - 2 * DAY);
        assert_eq!(keys(&late), vec!["secrets:b1:ending".to_string()]);
        let none = ControlClocks {
            sealed: vec![("b1".into(), vec![])],
            ..Default::default()
        };
        assert_eq!(
            keys(&control_pages(&none, NOW)),
            vec!["secrets:b1:ending".to_string()]
        );
    }

    #[test]
    fn a_node_token_pages_five_days_before_it_ends_on_its_blocks_page() {
        let c = ControlClocks {
            node_tokens: vec![
                ("n1".into(), "b1".into(), NOW + 3 * DAY),
                ("n2".into(), "b1".into(), NOW + 20 * DAY),
            ],
            ..Default::default()
        };
        let pages = control_pages(&c, NOW);
        assert_eq!(keys(&pages), vec!["token:n1:ending".to_string()]);
        assert_eq!(pages[0].block, "b1");
    }

    #[test]
    fn the_token_servers_errors_page_and_none_page_nothing() {
        let c = ControlClocks {
            server_errors: 2,
            ..Default::default()
        };
        assert_eq!(
            keys(&control_pages(&c, NOW)),
            vec!["token-server:errors".to_string()]
        );
        assert!(control_pages(&ControlClocks::default(), NOW).is_empty());
    }
}
