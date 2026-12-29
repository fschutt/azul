//! The shard RPCs between servers: an ingest server, a repairing disk or a reader puts, gets and
//! checks shards on another server's disks over the cluster's links. The paths and bodies are
//! in [`azlin_proto::shard`]; [`handle`] answers them for this server's disks, and the calls on
//! [`Client`] send them. The repair's survey asks for many digests at once and peeks at keys
//! before it rebuilds or deletes anything.
//!
//! Every request names its sender, which must be the node that the link proved, so a server can
//! only ever speak for itself (a refusal is a `cluster_identity` event). A put is also checked
//! against the map: it must come under the server's current epoch, name its chunk's own placement
//! group, and go to a disk that may hold that position now. Reads are not checked against the map:
//! a disk serves what it holds, wherever the map has moved its placement group since.

use std::io;
use std::sync::Arc;
use std::time::Duration;

use azlin_proto::placement::names::MapHash;
use azlin_proto::receipt::Receipt;
use azlin_proto::rpc;
use azlin_proto::shard::{
    self, DigestMany, DigestPg, DigestsReply, GetReply, GetShard, HasShard, ListPg, ListReply,
    Peek, PeekReply, PgDigest, PutReply, PutShard, ShardInfo, MAX_DIGESTS, MAX_PEEK,
};
use bytes::Bytes;
use http::{Method, StatusCode};

use super::caller::{admit, Refusals};
use super::{Client, ClusterError, Wrote};
use crate::s3d::store::shard::{GetError, PutError, ShardStore};

/// How long a put may take: a 4 MiB shard over a slow link, a full write queue, one batch.
const PUT_SECS: u64 = 30;
/// How long a get may take: a 4 MiB shard behind a queue of reads on an HDD.
const GET_SECS: u64 = 30;
/// How long has, list and digest may take: index lookups.
const SMALL_SECS: u64 = 5;

/// What the shard RPCs need to know about the cluster map. The node implements it over its newest
/// verified map; the tests over a fixed one.
pub trait MapView: Send + Sync {
    /// The newest map epoch this server accepted, and the hash of that map's text; none before
    /// the first map.
    fn current(&self) -> Option<(u64, MapHash)>;
    /// The chunk's placement group under the current map.
    fn pg_of(&self, chunk: &[u8; 16]) -> u32;
    /// Whether this server's disk `disk` may take shard `pos` of placement group `pg` now: it is
    /// the position's home, or the substitute the placement names while the home is down.
    fn may_hold(&self, disk: u32, pg: u32, pos: u8) -> bool;
    /// A request came under a newer epoch than [`MapView::current`]: fetch that map.
    fn saw_newer(&self, epoch: u64) {
        let _ = epoch;
    }
}

/// The server's shard disks and its view of the map: what [`handle`] answers with.
pub struct ShardService {
    /// This server's shard disks.
    pub store: Arc<ShardStore>,
    /// Where shards may go now.
    pub map: Arc<dyn MapView>,
}

type RpcResult = Result<Bytes, (StatusCode, String)>;

fn bad(e: impl std::fmt::Display) -> (StatusCode, String) {
    (StatusCode::BAD_REQUEST, e.to_string())
}

/// A failed lookup: 404 for a disk this server does not have, 503 for anything else (the caller
/// tries another server or later).
fn unavailable(e: io::Error) -> (StatusCode, String) {
    if e.kind() == io::ErrorKind::NotFound {
        (StatusCode::NOT_FOUND, e.to_string())
    } else {
        (StatusCode::SERVICE_UNAVAILABLE, e.to_string())
    }
}

/// Answers one shard RPC. `caller` is the node the connection's handshake proved (none for a
/// connection that proves nothing).
pub async fn handle(
    svc: &ShardService,
    caller: Option<u64>,
    refusals: &Refusals,
    method: &str,
    path: &str,
    body: Bytes,
) -> RpcResult {
    if method != "POST" {
        return Err((StatusCode::METHOD_NOT_ALLOWED, "shard rpcs are POST".into()));
    }
    match path {
        shard::PUT => put(svc, caller, refusals, body).await,
        shard::GET => {
            let req: GetShard = rpc::decode(&body).map_err(bad)?;
            admit(refusals, "shard get", caller, Some(req.from))?;
            let (head, payload) =
                get_reply(svc.store.get(req.disk, &req.key, req.range).await).map_err(bad)?;
            Ok(Bytes::from(shard::frame(&head, &payload)))
        }
        shard::HAS => {
            let req: HasShard = rpc::decode(&body).map_err(bad)?;
            admit(refusals, "shard has", caller, Some(req.from))?;
            let receipt = svc
                .store
                .has(req.disk, &req.key)
                .await
                .map_err(unavailable)?;
            Ok(Bytes::from(rpc::encode(&receipt)))
        }
        shard::LIST => {
            let req: ListPg = rpc::decode(&body).map_err(bad)?;
            admit(refusals, "shard list", caller, Some(req.from))?;
            let page = svc
                .store
                .list_pg(req.disk, req.pg, req.after, req.limit)
                .await
                .map_err(unavailable)?;
            Ok(Bytes::from(rpc::encode(&page)))
        }
        shard::DIGEST => {
            let req: DigestPg = rpc::decode(&body).map_err(bad)?;
            admit(refusals, "shard digest", caller, Some(req.from))?;
            let digest = svc
                .store
                .digest(req.disk, req.pg)
                .await
                .map_err(unavailable)?;
            Ok(Bytes::from(rpc::encode(&digest)))
        }
        shard::DIGESTS => {
            let req: DigestMany = rpc::decode(&body).map_err(bad)?;
            admit(refusals, "shard digests", caller, Some(req.from))?;
            if req.pgs.len() > MAX_DIGESTS {
                return Err(bad(format!("more than {MAX_DIGESTS} placement groups")));
            }
            let digests = svc
                .store
                .digests(req.disk, req.pgs)
                .await
                .map_err(unavailable)?;
            Ok(Bytes::from(rpc::encode(&DigestsReply { digests })))
        }
        shard::PEEK => {
            let req: Peek = rpc::decode(&body).map_err(bad)?;
            admit(refusals, "shard peek", caller, Some(req.from))?;
            if req.keys.len() > MAX_PEEK {
                return Err(bad(format!("more than {MAX_PEEK} keys")));
            }
            let held = svc
                .store
                .peek(req.disk, req.keys)
                .await
                .map_err(unavailable)?;
            Ok(Bytes::from(rpc::encode(&PeekReply { held })))
        }
        _ => Err((StatusCode::NOT_FOUND, "no such shard rpc".into())),
    }
}

async fn put(
    svc: &ShardService,
    caller: Option<u64>,
    refusals: &Refusals,
    body: Bytes,
) -> RpcResult {
    let (head, at) = shard::unframe(&body).map_err(bad)?;
    let req: PutShard = rpc::decode(head).map_err(bad)?;
    admit(refusals, "shard put", caller, Some(req.from))?;
    // unframe found the head inside the body, so its end is within it
    if at > body.len() {
        return Err(bad("the shard's bytes are missing"));
    }
    let payload = body.slice(at..);
    let reply = place(svc, &req, payload).await?;
    Ok(Bytes::from(rpc::encode(&reply)))
}

/// The map's checks of a put, then the store.
async fn place(
    svc: &ShardService,
    req: &PutShard,
    payload: Bytes,
) -> Result<PutReply, (StatusCode, String)> {
    let Some((epoch, hash)) = svc.map.current() else {
        return Ok(PutReply::Busy("this server has no cluster map yet".into()));
    };
    if req.epoch < epoch {
        return Ok(PutReply::StaleMap { epoch, hash });
    }
    if req.epoch > epoch {
        svc.map.saw_newer(req.epoch);
        return Ok(PutReply::Busy(format!(
            "this server is fetching map epoch {}",
            req.epoch
        )));
    }
    if svc.map.pg_of(&req.key.chunk) != req.key.pg {
        return Err(bad("the placement group is not the chunk's"));
    }
    // the map's code is 4+2: a shard of another code, or of a position outside it, is no shard
    // of this cluster - the store alone takes any code its header holds together (TESTREVIEW27
    // shards_tests.rs:31)
    use azlin_proto::placement::{DATA_SHARDS, PARITY_SHARDS, SHARDS};
    if usize::from(req.k) != DATA_SHARDS
        || usize::from(req.m) != PARITY_SHARDS
        || usize::from(req.key.pos) >= SHARDS
    {
        return Err(bad(
            "the shard's code or position is not the map's (4+2, positions 0-5)",
        ));
    }
    if !svc.store.has_disk(req.disk) || !svc.map.may_hold(req.disk, req.key.pg, req.key.pos) {
        return Ok(PutReply::NotCandidate);
    }
    put_reply(svc.store.put(req, payload).await).map_err(bad)
}

/// The store's answer to a put as the RPC gives it: the same for a put that arrives over the
/// network and for an ingest server's put on its own disks. A request that does not hold together
/// is an error.
pub fn put_reply(res: Result<Receipt, PutError>) -> Result<PutReply, String> {
    Ok(match res {
        Ok(receipt) => PutReply::Stored(receipt),
        Err(PutError::UnknownDisk) => PutReply::NotCandidate,
        // a disk this node never burned in is no candidate, whatever the caller's map says
        Err(PutError::NotBurnedIn(why)) => {
            log::debug!(target: "azlin::shards", "a shard refused: {why}");
            PutReply::NotCandidate
        }
        Err(PutError::Full) => PutReply::Full,
        Err(PutError::Busy(why)) => PutReply::Busy(why),
        Err(PutError::Conflict(blake3)) => PutReply::Conflict { blake3 },
        Err(PutError::Bad(why)) => return Err(why),
    })
}

/// The store's answer to a get as the RPC gives it, with the shard's bytes when found.
pub fn get_reply(res: Result<(ShardInfo, Bytes), GetError>) -> Result<(GetReply, Bytes), String> {
    Ok(match res {
        Ok((info, bytes)) => (GetReply::Found(info), bytes),
        Err(GetError::Missing) => (GetReply::Missing, Bytes::new()),
        Err(GetError::Corrupt) => (GetReply::Corrupt, Bytes::new()),
        Err(GetError::Busy(why)) | Err(GetError::Unreadable(why)) => {
            (GetReply::Busy(why), Bytes::new())
        }
        Err(GetError::Bad(why)) => return Err(why),
    })
}

impl Client {
    /// This node's id, as its shard requests name their sender.
    fn me(&self) -> u64 {
        u64::try_from(self.control.node_id).unwrap_or(0)
    }

    /// Puts a shard on `node`'s disk `req.disk`: its receipt when it is stored. `from` is filled in with
    /// this node's id.
    pub async fn put_shard(&self, node: u64, mut req: PutShard, payload: &[u8]) -> Wrote<Receipt> {
        req.from = self.me();
        let body = Bytes::from(shard::frame(&req, payload));
        let wait = Duration::from_secs(PUT_SECS);
        let answer = self
            .send(node, Method::POST, shard::PUT, &[], body, wait)
            .await;
        match answer.and_then(|body| rpc::decode(&body).map_err(ClusterError::Decode)) {
            Ok(reply) => Wrote::answered(reply),
            Err(error) => Wrote::failed(error),
        }
    }

    /// Reads a shard (or a range of it) from `node`: the answer's head, and the bytes when found.
    pub async fn get_shard(
        &self,
        node: u64,
        mut req: GetShard,
    ) -> Result<(GetReply, Bytes), ClusterError> {
        req.from = self.me();
        let body = Bytes::from(rpc::encode(&req));
        let wait = Duration::from_secs(GET_SECS);
        let answer = self
            .send(node, Method::POST, shard::GET, &[], body, wait)
            .await?;
        let (head, at) = shard::unframe(&answer).map_err(ClusterError::Decode)?;
        let reply: GetReply = rpc::decode(head).map_err(ClusterError::Decode)?;
        if at > answer.len() {
            return Err(ClusterError::Decode("the shard's bytes are missing".into()));
        }
        Ok((reply, answer.slice(at..)))
    }

    /// A fresh receipt if `node` holds the shard.
    pub async fn has_shard(
        &self,
        node: u64,
        mut req: HasShard,
    ) -> Result<Option<Receipt>, ClusterError> {
        req.from = self.me();
        let wait = Duration::from_secs(SMALL_SECS);
        self.post(node, shard::HAS, &req, wait).await
    }

    /// A page of a placement group's live shards on one of `node`'s disks.
    pub async fn list_pg(&self, node: u64, mut req: ListPg) -> Result<ListReply, ClusterError> {
        req.from = self.me();
        let wait = Duration::from_secs(SMALL_SECS);
        self.post(node, shard::LIST, &req, wait).await
    }

    /// A placement group's digest on one of `node`'s disks.
    pub async fn pg_digest(&self, node: u64, mut req: DigestPg) -> Result<PgDigest, ClusterError> {
        req.from = self.me();
        let wait = Duration::from_secs(SMALL_SECS);
        self.post(node, shard::DIGEST, &req, wait).await
    }

    /// Many placement groups' digests on one of `node`'s disks, in the order asked.
    pub async fn pg_digests(
        &self,
        node: u64,
        mut req: DigestMany,
    ) -> Result<DigestsReply, ClusterError> {
        req.from = self.me();
        let wait = Duration::from_secs(SMALL_SECS);
        self.post(node, shard::DIGESTS, &req, wait).await
    }

    /// What one of `node`'s disks holds under some keys, in the order asked.
    pub async fn peek(&self, node: u64, mut req: Peek) -> Result<PeekReply, ClusterError> {
        req.from = self.me();
        let wait = Duration::from_secs(SMALL_SECS);
        self.post(node, shard::PEEK, &req, wait).await
    }
}

#[cfg(test)]
#[path = "shards_tests.rs"]
mod tests;
