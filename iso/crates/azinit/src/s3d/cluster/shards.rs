//! The shard RPCs between servers.

use std::sync::Arc;
use std::time::Duration;

use azlin_proto::receipt::Receipt;
use azlin_proto::rpc;
use azlin_proto::shard::{
    self, DigestPg, GetReply, GetShard, HasShard, ListPg, ListReply, PgDigest, PutReply, PutShard,
};
use bytes::Bytes;
use http::StatusCode;

use super::caller::Refusals;
use super::{Client, ClusterError};
use crate::s3d::store::shard::ShardStore;

/// What the shard RPCs need to know about the cluster map.
pub trait MapView: Send + Sync {
    fn current(&self) -> Option<(u64, [u8; 32])>;
    fn pg_of(&self, chunk: &[u8; 16]) -> u32;
    fn may_hold(&self, disk: u32, pg: u32, pos: u8) -> bool;
    fn saw_newer(&self, epoch: u64) {
        let _ = epoch;
    }
}

/// The server's shard disks and its view of the map.
pub struct ShardService {
    pub store: Arc<ShardStore>,
    pub map: Arc<dyn MapView>,
}

pub async fn handle(
    _svc: &ShardService,
    _caller: Option<u64>,
    _refusals: &Refusals,
    _method: &str,
    _path: &str,
    _body: Bytes,
) -> Result<Bytes, (StatusCode, String)> {
    Err((StatusCode::NOT_IMPLEMENTED, "not built yet".into()))
}

impl Client {
    pub async fn put_shard(
        &self,
        _node: u64,
        _req: PutShard,
        _payload: &[u8],
    ) -> Result<PutReply, ClusterError> {
        let _ = Duration::from_secs(1);
        Err(ClusterError::Unreachable("not built yet".into()))
    }

    pub async fn get_shard(
        &self,
        _node: u64,
        _req: GetShard,
    ) -> Result<(GetReply, Bytes), ClusterError> {
        Err(ClusterError::Unreachable("not built yet".into()))
    }

    pub async fn has_shard(
        &self,
        _node: u64,
        _req: HasShard,
    ) -> Result<Option<Receipt>, ClusterError> {
        Err(ClusterError::Unreachable("not built yet".into()))
    }

    pub async fn list_pg(&self, _node: u64, _req: ListPg) -> Result<ListReply, ClusterError> {
        let _ = rpc::encode(&());
        Err(ClusterError::Unreachable("not built yet".into()))
    }

    pub async fn pg_digest(&self, _node: u64, _req: DigestPg) -> Result<PgDigest, ClusterError> {
        let _ = shard::PREFIX;
        Err(ClusterError::Unreachable("not built yet".into()))
    }
}

#[cfg(test)]
#[path = "shards_tests.rs"]
mod tests;
