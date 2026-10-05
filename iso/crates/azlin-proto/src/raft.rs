//! What goes through the block's Raft log: metadata only, never file bytes (§4.4).
//!
//! The leader stamps `created_at` / `at` into every entry before appending it, so every node applies the
//! same `LastModified` (§10.2). Conditional writes are checked at apply time, in log order. Anything the
//! apply step depends on (quota, retention windows) travels inside the entry, so applying is
//! deterministic on every node.

use serde::{Deserialize, Serialize};

/// Where one piece lives: `(disk label, volume, offset, length, BLAKE3)` (§4.5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Locator {
    pub disk: String,
    pub volume: u32,
    pub offset: u64,
    pub len: u32,
    pub blake3: [u8; 32],
}

/// One 4 MiB chunk: `pieces[slot]` is the locator on the node in that slot (None = missing). Piece `j`
/// sits in slot `(j + rot) mod n`, so `rot` makes the chunk self-describing for repair.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChunkRef {
    pub id: [u8; 16],
    /// Bytes of object data in this chunk (the last chunk may be shorter).
    pub len: u32,
    /// Bytes per piece (the padded shard size).
    pub piece_len: u32,
    pub rot: u8,
    pub pieces: Vec<Option<Locator>>,
}

impl ChunkRef {
    pub fn missing_slots(&self) -> impl Iterator<Item = usize> + '_ {
        self.pieces
            .iter()
            .enumerate()
            .filter(|(_, p)| p.is_none())
            .map(|(i, _)| i)
    }
    pub fn present(&self) -> usize {
        self.pieces.iter().filter(|p| p.is_some()).count()
    }
    pub fn piece_for_slot(&self, slot: usize) -> usize {
        let n = self.pieces.len();
        (slot + n - (self.rot as usize % n)) % n
    }
    pub fn slot_for_piece(&self, piece: usize) -> usize {
        (piece + self.rot as usize) % self.pieces.len()
    }
}

/// Object metadata as stored in `meta.db` and returned to the S3 layer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ObjectMeta {
    /// Set by the state machine: the log index of the write (monotonic, unique per block).
    pub version: u64,
    pub size: u64,
    pub etag: String,
    pub content_type: Option<String>,
    pub user_meta: Vec<(String, String)>,
    /// Commit time (unix seconds), stamped by the leader: the S3 `LastModified`.
    pub created_at: i64,
    pub chunks: Vec<ChunkRef>,
    pub cache_control: Option<String>,
    pub content_disposition: Option<String>,
    pub content_encoding: Option<String>,
    /// The time this version was deleted or overwritten (tombstone, D38), `None` while current.
    pub deleted_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartMeta {
    pub number: u32,
    pub size: u64,
    pub etag: String,
    pub chunks: Vec<ChunkRef>,
    pub at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RaftRequest {
    Put {
        bucket: String,
        key: String,
        meta: ObjectMeta,
        if_match: Option<String>,
        if_none_match_any: bool,
        /// Hard ceiling on stored bytes (0 = unlimited), filled in by the leader from its control state.
        quota_bytes: u64,
    },
    Delete {
        bucket: String,
        key: String,
        at: i64,
        if_match: Option<String>,
    },
    MultipartCreate {
        bucket: String,
        key: String,
        upload_id: String,
        content_type: Option<String>,
        user_meta: Vec<(String, String)>,
        at: i64,
    },
    PartPut {
        bucket: String,
        upload_id: String,
        part: PartMeta,
    },
    MultipartComplete {
        bucket: String,
        key: String,
        upload_id: String,
        parts: Vec<(u32, String)>,
        at: i64,
        if_match: Option<String>,
        if_none_match_any: bool,
        quota_bytes: u64,
    },
    MultipartAbort {
        bucket: String,
        upload_id: String,
        at: i64,
    },
    /// A repaired or relocated piece (§5): the chunk's locator for `slot` changes.
    PieceRelocated {
        chunk_id: [u8; 16],
        slot: u32,
        locator: Option<Locator>,
    },
    BucketPurge {
        bucket: String,
        at: i64,
    },
    /// Restore deleted or overwritten versions (D38): the latest version of each key under `prefix`
    /// as of `as_of` becomes current again.
    Restore {
        bucket: String,
        prefix: String,
        as_of: i64,
        at: i64,
    },
    /// Retention tick proposed by the leader once a day (and in tests on demand): tombstones older
    /// than the bucket's window are purged, uploads older than `uploads_before` aborted, tombstones
    /// older than `cold_before` flagged cold. Never purges earlier than the window allows (D48).
    Retention {
        at: i64,
        uploads_before: i64,
        cold_before: i64,
        /// `(bucket, purge_before)`: tombstones with `deleted_at < purge_before` go.
        purge: Vec<(String, i64)>,
    },
    /// Pieces of cold chunks moved into cold volumes by the node in `slot`.
    ColdMoved {
        slot: u32,
        moves: Vec<([u8; 16], Locator)>,
    },
    /// No-op entry (leadership, linearizable reads in tests).
    Noop,
}

impl RaftRequest {
    pub fn bucket(&self) -> Option<&str> {
        match self {
            RaftRequest::Put { bucket, .. }
            | RaftRequest::Delete { bucket, .. }
            | RaftRequest::MultipartCreate { bucket, .. }
            | RaftRequest::PartPut { bucket, .. }
            | RaftRequest::MultipartComplete { bucket, .. }
            | RaftRequest::MultipartAbort { bucket, .. }
            | RaftRequest::BucketPurge { bucket, .. }
            | RaftRequest::Restore { bucket, .. } => Some(bucket),
            _ => None,
        }
    }

    /// Entries whose time the leader stamps before proposing.
    pub fn stamp(&mut self, now: i64) {
        match self {
            RaftRequest::Put { meta, .. } => meta.created_at = now,
            RaftRequest::Delete { at, .. }
            | RaftRequest::MultipartCreate { at, .. }
            | RaftRequest::MultipartComplete { at, .. }
            | RaftRequest::MultipartAbort { at, .. }
            | RaftRequest::BucketPurge { at, .. }
            | RaftRequest::Restore { at, .. } => *at = now,
            RaftRequest::PartPut { part, .. } => part.at = now,
            _ => {}
        }
    }

    /// Whether this entry writes user data (checked against read-only buckets and lockdowns).
    pub fn is_user_write(&self) -> bool {
        matches!(
            self,
            RaftRequest::Put { .. }
                | RaftRequest::Delete { .. }
                | RaftRequest::MultipartCreate { .. }
                | RaftRequest::PartPut { .. }
                | RaftRequest::MultipartComplete { .. }
                | RaftRequest::MultipartAbort { .. }
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RaftResponse {
    Ok,
    Written {
        version: u64,
        etag: String,
        last_modified: i64,
        size: u64,
    },
    Deleted {
        existed: bool,
    },
    PreconditionFailed,
    QuotaExceeded,
    NotFound,
    NoSuchUpload,
    InvalidPart,
    EntityTooSmall,
    Restored {
        objects: u64,
    },
    Purged {
        objects: u64,
        bytes: u64,
    },
    Error(String),
}

/// A row of `missing`: what a node still has to repair.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissingPiece {
    pub slot: u32,
    pub chunk_id: [u8; 16],
}

/// One entry of a listing page (§6, §10.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListEntry {
    pub key: String,
    pub size: u64,
    pub etag: String,
    pub last_modified: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ListPage {
    pub entries: Vec<ListEntry>,
    pub common_prefixes: Vec<String>,
    pub is_truncated: bool,
    pub next_token: Option<String>,
}

/// 4 MiB chunks (§1), split into k data pieces.
pub const CHUNK_SIZE: usize = 4 * 1024 * 1024;
/// S3's minimum part size except for the last part.
pub const MIN_PART_SIZE: u64 = 5 * 1024 * 1024;
pub const MAX_PARTS: u32 = 10_000;
/// 5 TB, the S3 maximum object size (§13.9 `object_too_large`).
pub const MAX_OBJECT_SIZE: u64 = 5 * 1024 * 1024 * 1024 * 1024;
/// Unfinished multipart uploads expire after 7 days (§6).
pub const UPLOAD_EXPIRY_SECS: i64 = 7 * 86_400;
/// Delete cool-off: flagged for 72 h, then cold (D48).
pub const DELETE_FLAG_SECS: i64 = 72 * 3600;
/// Buckets of cancelled drives are purged after 30 days (§18.1).
pub const CANCELLED_BUCKET_SECS: i64 = 30 * 86_400;
