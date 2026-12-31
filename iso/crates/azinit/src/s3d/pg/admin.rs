//! The orders about pieces, as they come in at the admin port ([`super::orders`] carries them out).
//!
//! | method and path | body | answer |
//! |---|---|---|
//! | `GET /admin/pg/status` | - | [`PgHealth`](azlin_proto::pghealth::PgHealth) |
//! | `POST /admin/pg/check` | [`CheckRequest`] | [`NodeCheck`](azlin_proto::pghealth::NodeCheck) |
//! | `POST /admin/pg/repair` | `{"action": "now" \| "pause" \| "resume", "disk"?, "pg"?, "for_secs"?}` | `{"ok": true}` |
//! | `POST /admin/pg/scrub` | `{"disk": D, "deep": bool}` | `{"ok": true}` |
//! | `POST /admin/pg/locate` | `{"chunk": "<32 hex>"}` | where each shard of the chunk lies: the map's home per position and the disk that holds a live copy (`ok`, `substitute`, `missing`, `unreachable`) |
//! | `POST /admin/pg/disk` | `{"disk": D, "limit": 200, "after_pg": P, "after_chunk": C, "after_pos": N}` | the live shards the disk holds, a page at a time, with the totals; `next_pg` (with `next_chunk` and `next_pos` when the page ended inside a group) is what the next call sends back |
//! | `POST /admin/pg/object` | `{"bucket": B, "key": K}` | the object's newest version and its chunks (id, group, length, epoch) |
//! | `POST /admin/pg/compact` | `{"disk": D, "action": "start" \| "check" \| "abort"}` | the compaction's progress (`check`: whether it may start, else 409 with why) |
//! | `POST /admin/pg/index` | `{"disk": D}` | `{"disk", "rows", "blake3"}`: the disk's index in short (409 for a failed disk) |
//!
//! AzCtl gives these orders with a signature, over the connection that the apps use. This door is for the tests that still ask here.

use std::sync::Arc;

use azlin_proto::admin_doc::{parse_object, AdminRefusal, OkAnswer};
use azlin_proto::placement::DiskId;
use azlin_proto::units::Secs;
use http::StatusCode;
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};

use super::check::{CheckRequest, DEFAULT_SAMPLE};
use super::orders;
use crate::contract::orders::pieces::{
    Chunks, First, Groups, Pause, PiecesDone, PiecesOrder, Reads,
};
use crate::contract::orders::StoreNo;
use crate::s3d::Node;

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

#[derive(Debug, Deserialize)]
struct CompactBody {
    disk: DiskId,
    action: String,
}

/// `POST /admin/pg/locate`'s body.
#[derive(Debug, Deserialize)]
struct LocateBody {
    /// The chunk id, 32 hex digits.
    chunk: String,
}

/// Answers one `/admin/pg/` request.
pub async fn handle(
    node: &Arc<Node>,
    method: &str,
    path: &str,
    body: &[u8],
) -> (StatusCode, String) {
    let done = match order(method, path, body) {
        Ok(order) => orders::carry_out(node, order).await,
        Err(no) => Err(no),
    };
    match done.and_then(|done| answer(&done)) {
        Ok(answer) => (StatusCode::OK, answer.to_string()),
        Err(no) => {
            let status = match no {
                StoreNo::Wrong { .. } => StatusCode::BAD_REQUEST,
                StoreNo::NotThere { .. } => StatusCode::NOT_FOUND,
                StoreNo::NotNow { .. } => StatusCode::CONFLICT,
                StoreNo::Failed { .. } => StatusCode::INTERNAL_SERVER_ERROR,
            };
            let error = no.to_string();
            (status, json!(AdminRefusal { error }).to_string())
        }
    }
}

fn wrong(why: impl ToString) -> StoreNo {
    let why = why.to_string();
    StoreNo::Wrong { why }
}

fn read<T: DeserializeOwned>(body: &[u8]) -> Result<T, StoreNo> {
    parse_object(body).map_err(wrong)
}

fn order(method: &str, path: &str, body: &[u8]) -> Result<PiecesOrder, StoreNo> {
    Ok(match (method, path) {
        ("GET", "/admin/pg/status") => PiecesOrder::Health,
        ("POST", "/admin/pg/check") => {
            let asked: CheckRequest = if body.is_empty() {
                CheckRequest::default()
            } else {
                read(body)?
            };
            let some = Groups::ByChance(asked.sample.unwrap_or(DEFAULT_SAMPLE));
            PiecesOrder::Check {
                groups: asked.pg.map_or(some, Groups::This),
                chunks: if asked.deep {
                    Chunks::All
                } else {
                    Chunks::OneOfEach
                },
            }
        }
        ("POST", "/admin/pg/locate") => {
            let LocateBody { chunk } = read(body)?;
            PiecesOrder::Where { chunk }
        }
        ("POST", "/admin/pg/disk") => PiecesOrder::OnDisk(read(body)?),
        ("POST", "/admin/pg/object") => PiecesOrder::OfObject(read(body)?),
        ("POST", "/admin/pg/repair") => {
            let asked: RepairBody = read(body)?;
            match asked.action.as_str() {
                "now" => PiecesOrder::Repair(match (asked.disk, asked.pg) {
                    (Some(disk), _) => First::Disk(disk),
                    (None, Some(group)) => First::Group(group),
                    (None, None) => First::TheWorst,
                }),
                "pause" => PiecesOrder::Pause {
                    how_long: match asked.for_secs {
                        None => Pause::AsUsual,
                        Some(secs) => Pause::For(Secs::from_i64(secs).unwrap_or(Secs::ZERO)),
                    },
                },
                "resume" => PiecesOrder::Resume,
                other => return Err(unknown(other, "now, pause or resume")),
            }
        }
        ("POST", "/admin/pg/scrub") => {
            let ScrubBody { disk, deep } = read(body)?;
            let reads = if deep {
                Reads::Everything
            } else {
                Reads::Heads
            };
            PiecesOrder::Scrub { disk, reads }
        }
        ("POST", "/admin/pg/compact") => {
            let CompactBody { disk, action } = read(body)?;
            match action.as_str() {
                "abort" => PiecesOrder::StopCompacting { disk },
                "start" => PiecesOrder::Compact { disk },
                "check" => PiecesOrder::MayCompact { disk },
                other => return Err(unknown(other, "start, check or abort")),
            }
        }
        ("POST", "/admin/pg/index") => {
            let ScrubBody { disk, .. } = read(body)?;
            PiecesOrder::Index { disk }
        }
        _ => {
            let why = "no such pg endpoint".to_string();
            return Err(StoreNo::NotThere { why });
        }
    })
}

fn unknown(action: &str, known: &str) -> StoreNo {
    wrong(format!("unknown action {action:?}: {known}"))
}

/// The document that this door answers with.
fn answer(done: &PiecesDone) -> Result<Value, StoreNo> {
    let document = match done {
        PiecesDone::Health(health) => serde_json::to_value(health),
        PiecesDone::Checked(check) => serde_json::to_value(check),
        PiecesDone::At(places) => serde_json::to_value(places),
        PiecesDone::OnDisk(list) => serde_json::to_value(list),
        PiecesDone::OfObject(object) => serde_json::to_value(object),
        PiecesDone::Index(index) => serde_json::to_value(index),
        PiecesDone::Repairs
        | PiecesDone::Pauses { .. }
        | PiecesDone::CopiesAgain
        | PiecesDone::Scrubs => serde_json::to_value(OkAnswer { ok: true }),
        PiecesDone::MayCompact => Ok(json!({ "may_start": true })),
        PiecesDone::Compacts(progress) => Ok(json!({ "started": true, "progress": progress })),
        PiecesDone::StopsCompacting(progress) => Ok(json!({ "progress": progress })),
    };
    document.map_err(|why| StoreNo::Failed {
        why: why.to_string(),
    })
}
