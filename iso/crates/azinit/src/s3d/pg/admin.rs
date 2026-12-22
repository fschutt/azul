//! The engine's admin endpoints, behind the admin token like every `/admin/` path:
//!
//! | method and path | body | answer |
//! |---|---|---|
//! | `GET /admin/pg/status` | - | [`PgHealth`] |
//! | `POST /admin/pg/check` | [`CheckRequest`] | [`NodeCheck`] |
//! | `POST /admin/pg/repair` | `{"action": "now" \| "pause" \| "resume", "disk"?, "pg"?, "for_secs"?}` | `{"ok": true}` |
//! | `POST /admin/pg/scrub` | `{"disk": D, "deep": bool}` | `{"ok": true}` |
//! | `POST /admin/pg/locate` | `{"chunk": "<32 hex>"}` | where each shard of the chunk lies: the map's home per position and the disk that holds a live copy (`ok`, `substitute`, `missing`, `unreachable`) |
//! | `POST /admin/pg/disk` | `{"disk": D, "limit": 200, "after_pg": P, "after_chunk": C, "after_pos": N}` | the live shards the disk holds, a page at a time, with the totals; `next_pg` (with `next_chunk` and `next_pos` when the page ended inside a group) is what the next call sends back |
//! | `POST /admin/pg/object` | `{"bucket": B, "key": K}` | the object's newest version and its chunks (id, group, length, epoch) |
//! | `POST /admin/pg/compact` | `{"disk": D, "action": "start" \| "check" \| "abort"}` | the compaction's progress (`check`: whether it may start, else 409 with why) |
//! | `POST /admin/pg/index` | `{"disk": D}` | `{"disk", "rows", "blake3"}`: the disk's index in short (409 for a failed disk) |
//!
//! `azctl check`, `azctl repair`, `azctl scrub` and `azctl disk compact` call them, and AzCtl's
//! Health page through azctl.

use std::sync::Arc;

use azlin_proto::admin_doc::{
    AdminRefusal, OkAnswer, PgDiskEntry, PgDiskList, PgDiskRequest, PgIndexDoc, PgObjectChunk,
    PgObjectDoc,
};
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
use azlin_proto::units::UnixSecs;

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

fn answer<T: serde::Serialize>(status: StatusCode, v: &T) -> (StatusCode, String) {
    match serde_json::to_string(v) {
        Ok(s) => (status, s),
        Err(e) => refuse(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

fn refuse(status: StatusCode, why: impl Into<String>) -> (StatusCode, String) {
    let body = AdminRefusal { error: why.into() };
    (status, json!(body).to_string())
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
    b: &PgDiskRequest,
) -> (StatusCode, String) {
    let limit = b.limit.unwrap_or(200).clamp(1, 2000) as usize;
    // where the first group resumes: after the shard the last page ended on
    let resume = match (&b.after_chunk, b.after_pos, b.after_pg) {
        (None, None, _) => None,
        (Some(chunk), Some(pos), Some(pg)) => {
            let Some(chunk) =
                azlin_proto::hex_decode(chunk).and_then(|v| <[u8; 16]>::try_from(v).ok())
            else {
                return refuse(StatusCode::BAD_REQUEST, "after_chunk is 32 hex digits");
            };
            Some((pg, chunk, pos))
        }
        _ => {
            return refuse(
                StatusCode::BAD_REQUEST,
                "after_chunk, after_pos and after_pg go together",
            )
        }
    };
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
    let mut next_chunk = None;
    let mut next_pos = None;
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
        // only the group the page resumes in starts after a shard; the others from their first
        let after = resume
            .filter(|(p, _, _)| *p == pg)
            .map(|(_, chunk, pos)| (chunk, pos));
        match members
            .list(b.disk, pg, after, u32::try_from(room).unwrap_or(u32::MAX))
            .await
        {
            Ok(r) => {
                let last = r
                    .entries
                    .last()
                    .map(|e| (azlin_proto::hex(&e.chunk), e.pos));
                for e in r.entries {
                    entries.push(PgDiskEntry {
                        pg,
                        chunk: azlin_proto::hex(&e.chunk),
                        pos: e.pos,
                        len: e.len,
                        epoch: e.epoch,
                        bucket: e.bucket,
                    });
                }
                if r.more {
                    more = true;
                    next_pg = Some(pg);
                    // the page ends inside the group: the next starts after its last shard
                    if let Some((chunk, pos)) = last {
                        next_chunk = Some(chunk);
                        next_pos = Some(pos);
                    }
                    break;
                }
            }
            Err(e) => errors.push(format!("group {pg}: {e}")),
        }
    }
    answer(
        StatusCode::OK,
        &PgDiskList {
            disk: b.disk,
            epoch: map.epoch,
            total_shards: total,
            groups: groups as u64,
            shown: entries.len() as u64,
            more,
            next_pg,
            next_chunk,
            next_pos,
            entries,
            errors,
        },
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
            answer(StatusCode::OK, &h)
        }
        ("POST", "/admin/pg/check") => {
            let req: CheckRequest = if body.is_empty() {
                CheckRequest::default()
            } else {
                match azlin_proto::admin_doc::parse_object(body) {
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
            answer(StatusCode::OK, &doc)
        }
        ("POST", "/admin/pg/locate") => {
            let b: LocateBody = match azlin_proto::admin_doc::parse_object(body) {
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
            answer(StatusCode::OK, &doc)
        }
        ("POST", "/admin/pg/disk") => {
            let b: PgDiskRequest = match azlin_proto::admin_doc::parse_object(body) {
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
            let b: ObjectBody = match azlin_proto::admin_doc::parse_object(body) {
                Ok(b) => b,
                Err(e) => return refuse(StatusCode::BAD_REQUEST, e.to_string()),
            };
            let (bucket, key) = (b.bucket.clone(), b.key.clone());
            let meta = match node.sm.read(move |db| db.object(&bucket, &key, true)).await {
                Ok(Some(m)) => m,
                Ok(None) => return refuse(StatusCode::NOT_FOUND, "no such object"),
                Err(e) => return refuse(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
            };
            let chunks = meta
                .chunks
                .iter()
                .map(|c| PgObjectChunk {
                    chunk: azlin_proto::hex(&c.id),
                    pg: azlin_proto::placement::pg_of(&c.id),
                    len: c.len,
                    epoch: c.epoch,
                    placed: c.is_placed(),
                })
                .collect();
            answer(
                StatusCode::OK,
                &PgObjectDoc {
                    bucket: b.bucket,
                    key: b.key,
                    version: meta.version,
                    size: meta.size,
                    created_at: UnixSecs::new(meta.created_at),
                    deleted_at: meta.deleted_at.map(UnixSecs::new),
                    chunks,
                },
            )
        }
        ("POST", "/admin/pg/repair") => {
            let b: RepairBody = match azlin_proto::admin_doc::parse_object(body) {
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
                        .unwrap_or(DEFAULT_PAUSE_SECS.to_i64())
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
            answer(StatusCode::OK, &OkAnswer { ok: true })
        }
        ("POST", "/admin/pg/scrub") => {
            let b: ScrubBody = match azlin_proto::admin_doc::parse_object(body) {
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
            answer(StatusCode::OK, &OkAnswer { ok: true })
        }
        ("POST", "/admin/pg/compact") => super::compact::admin(node, body).await,
        ("POST", "/admin/pg/index") => {
            let b: ScrubBody = match azlin_proto::admin_doc::parse_object(body) {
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
                    &PgIndexDoc {
                        disk: b.disk,
                        rows,
                        blake3,
                    },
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
        let b = PgDiskRequest {
            disk: 4,
            limit: None,
            after_pg: None,
            after_chunk: None,
            after_pos: None,
        };
        let (status, body) = disk_shards(&s.members(), &s.map, &b).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let v: PgDiskList = serde_json::from_str(&body).unwrap();
        assert_eq!(v.total_shards, 1);
        assert_eq!(
            v.entries.first().map(|e| e.chunk.clone()),
            Some(azlin_proto::hex(&c.id))
        );
    }

    /// One shard of a disk's listing, in the listing's sort order: group, chunk (hex), position.
    #[derive(Debug, Clone, PartialEq, Eq)]
    struct Row {
        pg: u32,
        chunk: String,
        pos: u8,
    }

    impl azlin_proto::page::Keyed for Row {
        type Key = (u32, String, u8);
        fn key(&self) -> Self::Key {
            (self.pg, self.chunk.clone(), self.pos)
        }
    }

    /// REVIEW28 B6-9 (ARCH28 RF30 4e, page conformance): the disk listing paged by group only. A group
    /// with more shards on the disk than the page restarted from its first shard on every call, so
    /// `--after-pg N` repeated the same entries for ever and `azctl locate disk` could not list past
    /// the first group of a full disk, whatever `--limit`. The answer carries the last shard's chunk
    /// and position when the page ends inside a group; pages of EVERY size from 1 to one past the
    /// list add up to the whole list, each shard once, in order. The disk has five chunks of one
    /// group (one with a second position too) beside two groups of one shard each. RED by reasoning:
    /// on the old code a page that ends inside the five-chunk group is continued from the group's
    /// first shard, and the pager does not end.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn b6_9_every_page_size_lists_a_disks_shards_once_each_even_inside_one_group() {
        use azlin_proto::page::{assert_pages_cover, Cursor, Page};
        use std::cell::RefCell;
        use std::collections::HashMap;
        let s = Stage0::new();
        let disk = 7;
        let base = chunk(100);
        let mut group: Vec<_> = vec![chunk(100)];
        for n in 101..105 {
            group.push(crate::s3d::pg::tests::Chunk {
                pg: base.pg,
                ..chunk(n)
            });
        }
        let (other, third) = (chunk(200), chunk(300));
        assert!(other.pg != base.pg && third.pg != base.pg && other.pg != third.pg);
        for c in group.iter().chain([&other, &third]) {
            put_on(&s, c, 0, disk, &c.shards[0]).await;
        }
        put_on(&s, &group[1], 3, disk, &group[1].shards[3]).await;
        let members = s.members();
        let map = s.map.clone();
        let handle = tokio::runtime::Handle::current();
        let ask = |b: PgDiskRequest| -> PgDiskList {
            let (status, body) =
                tokio::task::block_in_place(|| handle.block_on(disk_shards(&members, &map, &b)));
            assert_eq!(status, StatusCode::OK, "{body}");
            serde_json::from_str(&body).unwrap()
        };
        let rows = |l: &PgDiskList| -> Vec<Row> {
            l.entries
                .iter()
                .map(|e| Row {
                    pg: e.pg,
                    chunk: e.chunk.clone(),
                    pos: e.pos,
                })
                .collect()
        };
        let whole = ask(PgDiskRequest {
            disk,
            limit: Some(2000),
            after_pg: None,
            after_chunk: None,
            after_pos: None,
        });
        assert!(!whole.more);
        let all = rows(&whole);
        assert_eq!(all.len(), 8, "{all:?}");
        // the tokens the node handed back, by page size and the last shard of the page
        type Token = (Option<u32>, Option<String>, Option<u8>);
        let tokens: RefCell<HashMap<(usize, (u32, String, u8)), Token>> =
            RefCell::new(HashMap::new());
        let lister = |after: Option<Cursor<(u32, String, u8)>>, size: usize| {
            let (after_pg, after_chunk, after_pos) = match &after {
                None => (None, None, None),
                Some(c) => tokens.borrow()[&(size, c.key().clone())].clone(),
            };
            let list = ask(PgDiskRequest {
                disk,
                limit: Some(u32::try_from(size).unwrap()),
                after_pg,
                after_chunk,
                after_pos,
            });
            let items = rows(&list);
            let next = match (list.more, items.last()) {
                (true, Some(last)) => {
                    let token = (list.next_pg, list.next_chunk.clone(), list.next_pos);
                    tokens.borrow_mut().insert((size, last.key_of()), token);
                    Some(Cursor::after(last))
                }
                _ => None,
            };
            Page { items, next }
        };
        assert_pages_cover(lister, &all).unwrap_or_else(|e| panic!("{e}"));
    }

    impl Row {
        fn key_of(&self) -> (u32, String, u8) {
            azlin_proto::page::Keyed::key(self)
        }
    }

    /// A cursor that names a chunk without the rest is a bad request, not a listing from the start.
    #[tokio::test]
    async fn b6_9_a_half_a_cursor_is_refused() {
        let s = Stage0::new();
        for (chunk, pos, pg) in [
            (Some("00".repeat(16)), None, Some(1)),
            (None, Some(2), Some(1)),
            (Some("00".repeat(16)), Some(2), None),
            (Some("not hex".to_string()), Some(2), Some(1)),
        ] {
            let b = PgDiskRequest {
                disk: 4,
                limit: None,
                after_pg: pg,
                after_chunk: chunk,
                after_pos: pos,
            };
            let (status, body) = disk_shards(&s.members(), &s.map, &b).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        }
    }
}
