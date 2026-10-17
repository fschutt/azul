//! The engine's admin endpoints, behind the admin token like every `/admin/` path:
//!
//! | method and path | body | answer |
//! |---|---|---|
//! | `GET /admin/pg/status` | - | [`PgHealth`] |
//! | `POST /admin/pg/check` | [`CheckRequest`] | [`NodeCheck`] |
//! | `POST /admin/pg/repair` | `{"action": "now" \| "pause" \| "resume", "disk"?, "pg"?, "for_secs"?}` | `{"ok": true}` |
//! | `POST /admin/pg/scrub` | `{"disk": D, "deep": bool}` | `{"ok": true}` |
//! | `POST /admin/pg/compact` | `{"disk": D, "action": "start" \| "check" \| "abort"}` | the compaction's progress (`check`: whether it may start, else 409 with why) |
//! | `POST /admin/pg/index` | `{"disk": D}` | `{"disk", "rows", "blake3"}`: the disk's index in short (409 for a failed disk) |
//!
//! `azctl check`, `azctl repair`, `azctl scrub` and `azctl disk compact` call them, and AzCtl's
//! Health page through azctl.

use std::sync::Arc;

use azlin_proto::pghealth::{NodeCheck, PgHealth};
use azlin_proto::placement::DiskId;
use http::StatusCode;
use serde::Deserialize;
use serde_json::json;

use super::check::CheckRequest;
use super::members::Members;
use super::{my_server, Focus, DEFAULT_PAUSE_SECS};
use crate::s3d::Node;
use crate::util::now;

#[derive(Debug, Deserialize)]
struct RepairBody {
    action: String,
    #[serde(default)]
    disk: Option<DiskId>,
    #[serde(default)]
    pg: Option<u32>,
    /// How long a pause lasts; it ends by itself.
    #[serde(default)]
    for_secs: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct ScrubBody {
    disk: DiskId,
    #[serde(default)]
    deep: bool,
}

fn answer(status: StatusCode, v: serde_json::Value) -> (StatusCode, String) {
    (status, v.to_string())
}

fn refuse(status: StatusCode, why: impl Into<String>) -> (StatusCode, String) {
    answer(status, json!({ "error": why.into() }))
}

/// Answers one `/admin/pg/` request.
pub async fn handle(
    node: &Arc<Node>,
    method: &str,
    path: &str,
    body: &[u8],
) -> (StatusCode, String) {
    let engine = &node.pg;
    match (method, path) {
        ("GET", "/admin/pg/status") => {
            let h: PgHealth = engine.health();
            match serde_json::to_string(&h) {
                Ok(s) => (StatusCode::OK, s),
                Err(e) => refuse(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
            }
        }
        ("POST", "/admin/pg/check") => {
            let req: CheckRequest = if body.is_empty() {
                CheckRequest::default()
            } else {
                match serde_json::from_slice(body) {
                    Ok(r) => r,
                    Err(e) => return refuse(StatusCode::BAD_REQUEST, e.to_string()),
                }
            };
            let Some(svc) = node.shards.get() else {
                return refuse(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "this server has no shard disks yet",
                );
            };
            let Some(current) = node.control.map().and_then(|m| m.current()) else {
                return refuse(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "this server has no map yet",
                );
            };
            let Some(me) = my_server(node) else {
                return refuse(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "the node id is no map id",
                );
            };
            let map = engine.map_arc(&current.map);
            let members = Members::new(svc.store.clone(), Some(node.cluster.clone()), &map, me);
            let epoch = Some(map.epoch);
            let catalog = crate::s3d::placed::MetaCatalog::new(node);
            let (chunks, errors) = engine
                .check(&members, map, now(), &req, Some(&catalog))
                .await;
            let doc = NodeCheck {
                node: node.node_id,
                name: node.name.clone(),
                epoch,
                chunks,
                health: engine.health(),
                errors,
            };
            match serde_json::to_string(&doc) {
                Ok(s) => (StatusCode::OK, s),
                Err(e) => refuse(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
            }
        }
        ("POST", "/admin/pg/repair") => {
            let b: RepairBody = match serde_json::from_slice(body) {
                Ok(b) => b,
                Err(e) => return refuse(StatusCode::BAD_REQUEST, e.to_string()),
            };
            match b.action.as_str() {
                "now" => {
                    let focus = match (b.disk, b.pg) {
                        (Some(d), _) => Some(Focus::Disk(d)),
                        (None, Some(p)) => Some(Focus::Pg(p)),
                        (None, None) => None,
                    };
                    engine.repair_now(focus);
                }
                "pause" => {
                    let secs = b
                        .for_secs
                        .unwrap_or(DEFAULT_PAUSE_SECS)
                        .clamp(60, 7 * 86_400);
                    engine.pause(now().saturating_add(secs));
                }
                "resume" => engine.resume(),
                other => {
                    return refuse(
                        StatusCode::BAD_REQUEST,
                        format!("unknown action {other:?}: now, pause or resume"),
                    )
                }
            }
            answer(StatusCode::OK, json!({ "ok": true }))
        }
        ("POST", "/admin/pg/scrub") => {
            let b: ScrubBody = match serde_json::from_slice(body) {
                Ok(b) => b,
                Err(e) => return refuse(StatusCode::BAD_REQUEST, e.to_string()),
            };
            let Some(svc) = node.shards.get() else {
                return refuse(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "this server has no shard disks yet",
                );
            };
            if !svc.store.has_disk(b.disk) {
                return refuse(
                    StatusCode::NOT_FOUND,
                    format!("disk {} is not open on this server", b.disk),
                );
            }
            engine.scrub.request(b.disk, b.deep);
            answer(StatusCode::OK, json!({ "ok": true }))
        }
        ("POST", "/admin/pg/compact") => super::compact::admin(node, body).await,
        ("POST", "/admin/pg/index") => {
            let b: ScrubBody = match serde_json::from_slice(body) {
                Ok(b) => b,
                Err(e) => return refuse(StatusCode::BAD_REQUEST, e.to_string()),
            };
            let Some(svc) = node.shards.get() else {
                return refuse(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "this server has no shard disks yet",
                );
            };
            if !svc.store.has_disk(b.disk) {
                return refuse(
                    StatusCode::NOT_FOUND,
                    format!("disk {} is not open on this server", b.disk),
                );
            }
            match svc.store.index_digest(b.disk).await {
                Ok((rows, blake3)) => answer(
                    StatusCode::OK,
                    json!({ "disk": b.disk, "rows": rows, "blake3": blake3 }),
                ),
                Err(e) => refuse(StatusCode::CONFLICT, format!("disk {}: {e}", b.disk)),
            }
        }
        _ => refuse(StatusCode::NOT_FOUND, "no such pg endpoint"),
    }
}
