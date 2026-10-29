//! The disks a placement group's work touches, wherever they are: this server's disks go
//! straight to the shard store, other servers' disks over the shard RPCs. The engine never needs
//! to know which is which, and a stage-0 server (every disk local) needs no network at all.

use std::collections::HashMap;
use std::sync::Arc;

use azlin_proto::placement::{ClusterMap, DiskId, ServerId};
use azlin_proto::receipt::Receipt;
use azlin_proto::shard::{
    DigestMany, GetReply, GetShard, Held, ListPg, ListReply, Peek, PgDigest, PutReply, PutShard,
    ShardInfo, ShardKey,
};
use bytes::Bytes;

use crate::s3d::cluster::Client;
use crate::s3d::store::shard::{GetError, PutError, ShardStore};

/// Why a shard could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadFail {
    /// The disk does not hold it.
    Missing,
    /// The disk holds it, but its bytes fail their hash: as good as missing.
    Corrupt,
    /// The disk or its server cannot answer now.
    Unavailable(String),
    /// This server's disk holds it but cannot read it (an I/O error).
    Unreadable(String),
}

/// Why a put did not store its shard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PutFail {
    pub why: String,
    /// The disk takes no shard now, whichever it is (full, not a candidate, not open, a newer
    /// map on its server): asking it again within the same pass would fail the same way.
    pub refuses: bool,
}

/// Reaches the disks of the map.
pub struct Members {
    /// This server's shard disks.
    pub store: Arc<ShardStore>,
    /// The shard RPCs to other servers; none on a single server and in the tests.
    pub cluster: Option<Arc<Client>>,
    /// Which server each disk of the map is on.
    owner: HashMap<DiskId, ServerId>,
    /// This server's id in the map.
    pub me: ServerId,
}

/// Where a disk is, as the engine reaches it.
enum At {
    /// One of this server's open disks.
    Here,
    /// Another server's disk.
    There(u64),
}

impl Members {
    pub fn new(
        store: Arc<ShardStore>,
        cluster: Option<Arc<Client>>,
        map: &ClusterMap,
        me: ServerId,
    ) -> Members {
        let owner = map.disks.iter().map(|d| (d.id, d.server)).collect();
        Members {
            store,
            cluster,
            owner,
            me,
        }
    }

    /// Whether `disk` is one of this server's disks in the map (open or not).
    pub fn is_mine(&self, disk: DiskId) -> bool {
        self.owner.get(&disk) == Some(&self.me)
    }

    fn at(&self, disk: DiskId) -> Result<At, String> {
        match self.owner.get(&disk) {
            Some(s) if *s == self.me => {
                if self.store.has_disk(disk) {
                    Ok(At::Here)
                } else {
                    Err(format!("disk {disk} is not open on this server"))
                }
            }
            Some(s) => Ok(At::There(u64::from(*s))),
            None => Err(format!("disk {disk} is not in the map")),
        }
    }

    fn client(&self) -> Result<&Client, String> {
        self.cluster
            .as_deref()
            .ok_or_else(|| "no shard RPCs to other servers here".to_string())
    }

    /// The digests of `pgs` on `disk`, in the order asked.
    pub async fn digests(&self, disk: DiskId, pgs: Vec<u32>) -> Result<Vec<PgDigest>, String> {
        match self.at(disk)? {
            At::Here => self
                .store
                .digests(disk, pgs)
                .await
                .map_err(|e| format!("disk {disk}: {e}")),
            At::There(node) => {
                let req = DigestMany { from: 0, disk, pgs };
                let r = self.client()?.pg_digests(node, req).await;
                r.map(|r| r.digests)
                    .map_err(|e| format!("disk {disk} on node {node}: {e}"))
            }
        }
    }

    /// A page of `pg`'s live shards on `disk`, after `after`.
    pub async fn list(
        &self,
        disk: DiskId,
        pg: u32,
        after: Option<([u8; 16], u8)>,
        limit: u32,
    ) -> Result<ListReply, String> {
        match self.at(disk)? {
            At::Here => self
                .store
                .list_pg(disk, pg, after, limit)
                .await
                .map_err(|e| format!("disk {disk}: {e}")),
            At::There(node) => {
                let req = ListPg {
                    from: 0,
                    disk,
                    pg,
                    after,
                    limit,
                };
                self.client()?
                    .list_pg(node, req)
                    .await
                    .map_err(|e| format!("disk {disk} on node {node}: {e}"))
            }
        }
    }

    /// What `disk` holds under `keys`, in the order asked.
    pub async fn peek(&self, disk: DiskId, keys: Vec<ShardKey>) -> Result<Vec<Held>, String> {
        match self.at(disk)? {
            At::Here => self
                .store
                .peek(disk, keys)
                .await
                .map_err(|e| format!("disk {disk}: {e}")),
            At::There(node) => {
                let req = Peek {
                    from: 0,
                    disk,
                    keys,
                };
                let r = self.client()?.peek(node, req).await;
                r.map(|r| r.held)
                    .map_err(|e| format!("disk {disk} on node {node}: {e}"))
            }
        }
    }

    /// Reads a whole shard from `disk`; its bytes were checked against their hash by the disk
    /// that holds them, and the answer carries the header's chunk length and hash.
    pub async fn get(&self, disk: DiskId, key: &ShardKey) -> Result<(ShardInfo, Bytes), ReadFail> {
        let at = self.at(disk).map_err(ReadFail::Unavailable)?;
        match at {
            At::Here => match self.store.get(Some(disk), key, None).await {
                Ok(r) => Ok(r),
                Err(GetError::Missing) => Err(ReadFail::Missing),
                Err(GetError::Corrupt) => Err(ReadFail::Corrupt),
                Err(GetError::Unreadable(why)) => Err(ReadFail::Unreadable(why)),
                Err(GetError::Busy(why)) | Err(GetError::Bad(why)) => {
                    Err(ReadFail::Unavailable(why))
                }
            },
            At::There(node) => {
                let client = self.client().map_err(ReadFail::Unavailable)?;
                let req = GetShard {
                    from: 0,
                    disk: Some(disk),
                    key: *key,
                    range: None,
                };
                match client.get_shard(node, req).await {
                    Ok((GetReply::Found(info), bytes)) => Ok((info, bytes)),
                    Ok((GetReply::Missing, _)) => Err(ReadFail::Missing),
                    Ok((GetReply::Corrupt, _)) => Err(ReadFail::Corrupt),
                    Ok((GetReply::Busy(why), _)) => Err(ReadFail::Unavailable(why)),
                    Err(e) => Err(ReadFail::Unavailable(format!("node {node}: {e}"))),
                }
            }
        }
    }

    /// Writes a shard to the disk `req.disk` names and returns its receipt.
    pub async fn put(&self, req: PutShard, payload: Bytes) -> Result<Receipt, String> {
        self.put_to(req, payload).await.map_err(|f| f.why)
    }

    /// [`Members::put`], saying with a failure whether the disk refuses any shard now
    /// ([`PutFail::refuses`]).
    pub async fn put_to(&self, req: PutShard, payload: Bytes) -> Result<Receipt, PutFail> {
        let disk = req.disk;
        let fail = |why: String, refuses: bool| PutFail { why, refuses };
        let at = self.at(disk).map_err(|e| fail(e, true))?;
        match at {
            At::Here => self.store.put(&req, payload).await.map_err(|e| match e {
                PutError::Conflict(_) => fail(
                    format!("disk {disk} holds other bytes for the shard"),
                    false,
                ),
                PutError::Full | PutError::UnknownDisk | PutError::NotBurnedIn(_) => {
                    fail(format!("disk {disk}: {e}"), true)
                }
                other => fail(format!("disk {disk}: {other}"), false),
            }),
            At::There(node) => {
                let client = self.client().map_err(|e| fail(e, true))?;
                match client.put_shard(node, req, &payload).await {
                    Ok(PutReply::Stored(receipt)) => Ok(receipt),
                    Ok(PutReply::StaleMap { epoch, .. }) => Err(fail(
                        format!("node {node} holds map epoch {epoch}, newer than this pass's"),
                        true,
                    )),
                    Ok(other) => Err(fail(
                        format!("disk {disk} on node {node} answered {}", other.status()),
                        matches!(other, PutReply::Full | PutReply::NotCandidate),
                    )),
                    Err(e) => Err(fail(format!("disk {disk} on node {node}: {e}"), false)),
                }
            }
        }
    }

    /// Takes a shard on this server's `disk` out (its needle void, its row gone): a bad one, so
    /// it reads as absent and is rebuilt, or a stray copy its home holds. Not a deletion: no
    /// tombstone says the chunk is gone. With `blake3`, only a shard with those bytes.
    pub async fn forget_local(
        &self,
        disk: DiskId,
        key: &ShardKey,
        blake3: Option<[u8; 32]>,
    ) -> Result<bool, String> {
        match self.at(disk)? {
            At::Here => self
                .store
                .forget(disk, key, blake3)
                .await
                .map_err(|e| format!("disk {disk}: {e}")),
            At::There(_) => Err(format!("disk {disk} is not this server's")),
        }
    }

    /// Takes a stray copy on this server's `disk` out once its home holds the same bytes
    /// (`blake3`): the end of a move, not a bad shard ([`ShardStore::drop_moved`]).
    pub async fn drop_moved_local(
        &self,
        disk: DiskId,
        key: &ShardKey,
        blake3: [u8; 32],
    ) -> Result<bool, String> {
        match self.at(disk)? {
            At::Here => self
                .store
                .drop_moved(disk, key, blake3)
                .await
                .map_err(|e| format!("disk {disk}: {e}")),
            At::There(_) => Err(format!("disk {disk} is not this server's")),
        }
    }
}
