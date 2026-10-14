//! The shard store: the shards the cluster map places on this server's disks. Each disk keeps its
//! shards as needles in append-only, preallocated volume files ([`volume`]), an index of them
//! ([`index`]), one writer thread that syncs every batch before its receipts go out, and a read
//! queue in disk order ([`reader`]).

pub mod index;
pub mod reader;
pub mod volume;

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use azlin_proto::receipt::Receipt;
use azlin_proto::shard::{ListEntry, ListReply, PgDigest, PutShard, ShardInfo, ShardKey};
use bytes::Bytes;
use ed25519_dalek::SigningKey;

use self::index::IndexConfig;
use self::reader::{ReadConfig, ReadStats};
use crate::s3d::store::faults::Faults;

/// One data disk as the map knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskSpec {
    /// The map's id of the disk.
    pub id: u32,
    /// The disk's mount point.
    pub dir: PathBuf,
    /// Where the disk's index lives.
    pub index: Option<PathBuf>,
}

/// How the shard store keeps its disks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShardConfig {
    pub volume_bytes: u64,
    pub preallocate: bool,
    pub queue_bytes: u64,
    pub queue_wait: Duration,
    pub read: ReadConfig,
    pub index: IndexConfig,
}

/// Why a put was not stored.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PutError {
    #[error("no such disk on this server")]
    UnknownDisk,
    #[error("bad shard: {0}")]
    Bad(String),
    #[error("busy: {0}")]
    Busy(String),
    #[error("the disk is full")]
    Full,
    #[error("the disk holds other bytes under this chunk and position")]
    Conflict([u8; 32]),
}

/// Why a get found no shard.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GetError {
    #[error("missing")]
    Missing,
    #[error("corrupt")]
    Corrupt,
    #[error("busy: {0}")]
    Busy(String),
}

/// What one disk did and how it is.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct DiskStats {
    pub disk: u32,
    pub label: String,
    pub failed: bool,
    pub full: bool,
    pub queued_bytes: u64,
    pub read: ReadStats,
}

/// The node's shard disks.
pub struct ShardStore {
    faults: Arc<Faults>,
}

impl ShardStore {
    pub fn open(
        _specs: Vec<DiskSpec>,
        _key: SigningKey,
        faults: Arc<Faults>,
        _cfg: ShardConfig,
    ) -> io::Result<ShardStore> {
        Ok(ShardStore { faults })
    }

    pub fn faults(&self) -> &Arc<Faults> {
        &self.faults
    }

    pub fn disk_ids(&self) -> Vec<u32> {
        Vec::new()
    }

    pub async fn put(&self, _req: &PutShard, _payload: Bytes) -> Result<Receipt, PutError> {
        Err(PutError::Busy("not built yet".into()))
    }

    pub async fn get(
        &self,
        _disk: Option<u32>,
        _key: &ShardKey,
        _range: Option<(u32, u32)>,
    ) -> Result<(ShardInfo, Bytes), GetError> {
        Err(GetError::Busy("not built yet".into()))
    }

    pub async fn has(&self, _disk: Option<u32>, _key: &ShardKey) -> io::Result<Option<Receipt>> {
        Err(io::Error::other("not built yet"))
    }

    pub async fn list_pg(
        &self,
        _disk: u32,
        _pg: u32,
        _after: Option<([u8; 16], u8)>,
        _limit: u32,
    ) -> io::Result<ListReply> {
        let _: Vec<ListEntry> = Vec::new();
        Err(io::Error::other("not built yet"))
    }

    pub async fn digest(&self, _disk: u32, _pg: u32) -> io::Result<PgDigest> {
        Err(io::Error::other("not built yet"))
    }

    pub async fn delete(&self, _disk: u32, _key: &ShardKey) -> io::Result<bool> {
        Err(io::Error::other("not built yet"))
    }

    pub fn stats(&self) -> Vec<DiskStats> {
        Vec::new()
    }

    pub async fn index_dump(&self, _disk: u32) -> io::Result<Vec<u8>> {
        Err(io::Error::other("not built yet"))
    }

    #[cfg(test)]
    pub async fn locate(&self, _disk: u32, _key: &ShardKey) -> io::Result<(PathBuf, u64, u32)> {
        let _ = Path::new("");
        Err(io::Error::other("not built yet"))
    }
}

#[cfg(test)]
mod tests;
