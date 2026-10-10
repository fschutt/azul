//! Internal RPC between the nodes of a block (§4.1 `cluster`), over mTLS HTTP/1.1 + h2 with pinned keys.
//!
//! Paths (bodies are postcard unless noted):
//! - `PUT  /rpc/piece`        headers `x-chunk`, `x-slot`, `x-blake3`; raw body -> `Locator`
//! - `POST /rpc/piece/get`    `Locator` -> raw piece bytes (verified against the locator's BLAKE3)
//! - `POST /rpc/propose`      `RaftRequest` -> `ProposeReply` (the leader applies it)
//! - `POST /rpc/meta/get`     `MetaGet` -> `Option<ObjectMeta>` (linearizable, at the leader)
//! - `POST /rpc/meta/list`    `MetaList` -> `ListPage`
//! - `POST /rpc/meta/upload`  `UploadGet` -> `Option<UploadMeta>`
//! - `POST /raft/append`, `/raft/vote`, `/raft/snapshot`: openraft messages
//! - `GET  /rpc/ping`         -> `Ping`

use serde::{Deserialize, Serialize};

use crate::raft::{ListPage, ObjectMeta, PartMeta, RaftRequest, RaftResponse};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MetaGet {
    pub bucket: String,
    pub key: String,
    /// Include tombstoned versions (restore, repair).
    pub include_deleted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MetaList {
    pub bucket: String,
    pub prefix: String,
    pub delimiter: Option<String>,
    pub start_after: Option<String>,
    pub max_keys: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UploadGet {
    pub bucket: String,
    pub upload_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UploadMeta {
    pub key: String,
    pub content_type: Option<String>,
    pub user_meta: Vec<(String, String)>,
    pub created_at: i64,
    pub parts: Vec<PartMeta>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ProposeReply {
    Applied(RaftResponse),
    /// Not the leader: retry there (`None` while an election is running).
    NotLeader {
        leader: Option<u64>,
    },
    /// Refused for now (the delete throttle, D42): the client sees 503 SlowDown.
    Unavailable(String),
    Error(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Propose {
    pub request: RaftRequest,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MetaReply {
    pub meta: Option<ObjectMeta>,
    pub deleted_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Ping {
    pub node_id: u64,
    pub release: String,
    pub leader: Option<u64>,
    pub term: u64,
    pub applied: u64,
    pub ready: bool,
    pub draining: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListReply {
    pub page: ListPage,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RpcError {
    pub message: String,
}

/// postcard of `v`. The RPC types derive `Serialize`, which into a `Vec` fails only without
/// memory; changing the signature would move every caller in azinit, so the one invariant stays.
#[allow(clippy::expect_used)]
pub fn encode<T: Serialize>(v: &T) -> Vec<u8> {
    postcard::to_allocvec(v).expect("postcard encodes")
}

pub fn decode<'a, T: Deserialize<'a>>(b: &'a [u8]) -> Result<T, String> {
    postcard::from_bytes(b).map_err(|e| format!("decode: {e}"))
}
