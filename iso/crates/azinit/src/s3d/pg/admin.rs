//! The engine's admin endpoints, behind the admin token like every `/admin/` path:
//!
//! | method and path | body | answer |
//! |---|---|---|
//! | `GET /admin/pg/status` | - | [`PgHealth`] |
//! | `POST /admin/pg/check` | [`CheckRequest`] | [`NodeCheck`] |
//! | `POST /admin/pg/repair` | `{"action": "now" \| "pause" \| "resume", "disk"?, "pg"?, "for_secs"?}` | `{"ok": true}` |
//! | `POST /admin/pg/scrub` | `{"disk": D, "deep": bool}` | `{"ok": true}` |
//! | `POST /admin/pg/locate` | `{"chunk": "<32 hex>"}` | where each shard of the chunk lies: the map's home per position and the disk that holds a live copy (`ok`, `substitute`, `missing`, `unreachable`) |
//! | `POST /admin/pg/disk` | `{"disk": D, "limit": 200, "after_pg": P}` | the live shards the disk holds, a page at a time, with the totals |
//! | `POST /admin/pg/object` | `{"bucket": B, "key": K}` | the object's newest version and its chunks (id, group, length, epoch) |
//! | `POST /admin/pg/compact` | `{"disk": D, "action": "start" \| "check" \| "abort"}` | the compaction's progress (`check`: whether it may start, else 409 with why) |
//! | `POST /admin/pg/index` | `{"disk": D}` | `{"disk", "rows", "blake3"}`: the disk's index in short (409 for a failed disk) |
//!
//! `azctl check`, `azctl repair`, `azctl scrub` and `azctl disk compact` call them, and AzCtl's
//! Health page through azctl.

use std::sync::Arc;

use azlin_proto::pghealth::{NodeCheck, PgHealth};
use azlin_proto::placement::{ClusterMap, DiskId, PG_COUNT};
use azlin_proto::shard::MAX_DIGESTS;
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

/// This server's reach into the map's disks and the current map, for the routes that say where
/// shards lie.
fn members_of(node: &Arc<Node>) -> Result<(Members, Arc<ClusterMap>), (StatusCode, String)> {
    let Some(svc) = node.shards.get() else {
        return Err(refuse(
            StatusCode::SERVICE_UNAVAILABLE,
            "this server has no shard disks yet",
        ));
    };
    let Some(current) = node.control.map().and_then(|m| m.current()) else {
        return Err(refuse(
            StatusCode::SERVICE_UNAVAILABLE,
            "this server has no map yet",
        ));
    };
    let Some(me) = my_server(node) else {
        return Err(refuse(
            StatusCode::INTERNAL_SERVER_ERROR,
            "the node id is no map id",
        ));
    };
    let map = node.pg.map_arc(&current.map);
    let members = Members::new(svc.store.clone(), Some(node.cluster.clone()), &map, me);
    Ok((members, map))
}

/// `POST /admin/pg/locate`'s body.
#[derive(Debug, Deserialize)]
struct LocateBody {
    /// The chunk id, 32 hex digits.
    chunk: String,
}

/// `POST /admin/pg/disk`'s body.
#[derive(Debug, Deserialize)]
struct DiskListBody {
    disk: DiskId,
    #[serde(default)]
    limit: Option<u32>,
    /// Continue from this group (the last answer's `next_pg`).
    #[serde(default)]
    after_pg: Option<u32>,
}

/// `POST /admin/pg/object`'s body.
#[derive(Debug, Deserialize)]
struct ObjectBody {
    bucket: String,
    key: String,
}

/// The live shards `disk` holds, a page at a time over its non-empty groups, with the totals
/// from the disk's digests.
async fn disk_shards(
    members: &Members,
    map: &ClusterMap,
    b: &DiskListBody,
) -> (StatusCode, String) {
    let limit = b.limit.unwrap_or(200).clamp(1, 2000) as usize;
    // the store answers at most MAX_DIGESTS groups a request
    let all: Vec<u32> = (0..PG_COUNT).collect();
    let mut digests = Vec::with_capacity(all.len());
    for part in all.chunks(MAX_DIGESTS) {
        match members.digests(b.disk, part.to_vec()).await {
            Ok(d) => digests.extend(d),
            Err(e) => return refuse(StatusCode::BAD_GATEWAY, e),
        }
    }
    let total: u64 = digests.iter().map(|d| d.shards).sum();
    let groups = digests.iter().filter(|d| d.shards > 0).count();
    let mut entries = Vec::new();
    let mut errors = Vec::new();
    let mut more = false;
    let mut next_pg = None;
    let start = b.after_pg.map_or(0, |p| p as usize);
    for (i, d) in digests.iter().enumerate().skip(start) {
        if d.shards == 0 {
            continue;
        }
        let pg = u32::try_from(i).unwrap_or(u32::MAX);
        let room = limit.saturating_sub(entries.len());
        if room == 0 {
            more = true;
            next_pg = Some(pg);
            break;
        }
        match members
            .list(b.disk, pg, None, u32::try_from(room).unwrap_or(u32::MAX))
            .await
        {
            Ok(r) => {
                for e in r.entries {
                    entries.push(json!({
                        "pg": pg,
                        "chunk": azlin_proto::hex(&e.chunk),
                        "pos": e.pos,
                        "len": e.len,
                        "epoch": e.epoch,
                        "bucket": e.bucket,
                    }));
                }
                if r.more {
                    more = true;
                    next_pg = Some(pg);
                    break;
                }
            }
            Err(e) => errors.push(format!("group {pg}: {e}")),
        }
    }
    answer(
        StatusCode::OK,
        json!({
            "disk": b.disk,
            "epoch": map.epoch,
            "total_shards": total,
            "groups": groups,
            "shown": entries.len(),
            "more": more,
            "next_pg": next_pg,
            "entries": entries,
            "errors": errors,
        }),
    )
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
        ("POST", "/admin/pg/locate") => {
            let b: LocateBody = match serde_json::from_slice(body) {
                Ok(b) => b,
                Err(e) => return refuse(StatusCode::BAD_REQUEST, e.to_string()),
            };
            let Some(chunk) =
                azlin_proto::hex_decode(b.chunk.trim()).and_then(|v| <[u8; 16]>::try_from(v).ok())
            else {
                return refuse(StatusCode::BAD_REQUEST, "chunk: 32 hex digits");
            };
            let (members, map) = match members_of(node) {
                Ok(x) => x,
                Err(r) => return r,
            };
            let doc = engine.locate(&members, map, now(), chunk).await;
            match serde_json::to_value(&doc) {
                Ok(v) => answer(StatusCode::OK, v),
                Err(e) => refuse(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
            }
        }
        ("POST", "/admin/pg/disk") => {
            let b: DiskListBody = match serde_json::from_slice(body) {
                Ok(b) => b,
                Err(e) => return refuse(StatusCode::BAD_REQUEST, e.to_string()),
            };
            let (members, map) = match members_of(node) {
                Ok(x) => x,
                Err(r) => return r,
            };
            disk_shards(&members, &map, &b).await
        }
        ("POST", "/admin/pg/object") => {
            let b: ObjectBody = match serde_json::from_slice(body) {
                Ok(b) => b,
                Err(e) => return refuse(StatusCode::BAD_REQUEST, e.to_string()),
            };
            let meta = match node.sm.lock().object(&b.bucket, &b.key, true) {
                Ok(Some(m)) => m,
                Ok(None) => return refuse(StatusCode::NOT_FOUND, "no such object"),
                Err(e) => return refuse(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
            };
            let chunks: Vec<serde_json::Value> = meta
                .chunks
                .iter()
                .map(|c| {
                    json!({
                        "chunk": azlin_proto::hex(&c.id),
                        "pg": azlin_proto::placement::pg_of(&c.id),
                        "len": c.len,
                        "epoch": c.epoch,
                        "placed": c.is_placed(),
                    })
                })
                .collect();
            answer(
                StatusCode::OK,
                json!({
                    "bucket": b.bucket,
                    "key": b.key,
                    "version": meta.version,
                    "size": meta.size,
                    "created_at": meta.created_at,
                    "deleted_at": meta.deleted_at,
                    "chunks": chunks,
                }),
            )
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::s3d::pg::tests::{chunk, put_on, Stage0};

    /// `azctl locate --disk` lists a disk over every placement group: the digests go to the
    /// store in parts it takes, not all 16,384 groups in one request it refuses.
    #[tokio::test]
    async fn a_disk_s_shards_are_listed_over_every_group() {
        let s = Stage0::new();
        let c = chunk(3);
        put_on(&s, &c, 0, 4, &c.shards[0]).await;
        let b = DiskListBody {
            disk: 4,
            limit: None,
            after_pg: None,
        };
        let (status, body) = disk_shards(&s.members(), &s.map, &b).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["total_shards"], 1);
        assert_eq!(v["entries"][0]["chunk"], azlin_proto::hex(&c.id));
    }
}
