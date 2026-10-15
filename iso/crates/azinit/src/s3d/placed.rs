//! Placed storage on this node: the cluster map decides where shards go, the metadata group
//! commits objects with their shards' receipts.
//!
//! - [`meta_paths`]: where the metadata group keeps its files (the SSD, a mirror of the Raft log).
//! - [`map_voters`]: the metadata group's voters are the map's `meta_voters`.
//! - [`MapCache`]: the newest verified map, prepared for placing and checking receipts; the shard
//!   RPCs check puts against it.
//! - [`try_open`]: once the map names this server's disks, their shard store opens and the node
//!   serves the shard RPCs and writes and reads placed chunks.
//! - [`write_body`], [`read_part`]: the S3 front's body write and placed read.
//! - [`check_proof`]: the leader's check of a placed commit's receipts before it is logged.
//! - [`care_loop`]: the hourly snapshot, quick check and index copies.
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented
    )
)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use azlin_proto::ingest::{bucket_id, AckRefusal};
use azlin_proto::node_toml::MetaToml;
use azlin_proto::placement::liveness::OutSet;
use azlin_proto::placement::map::{ClusterMap, DiskState};
use azlin_proto::raft::{
    ChunkRef, ObjectMeta, PartMeta, Proof, RaftRequest, RaftResponse, SESSION_SECS,
};
use azlin_proto::receipt::Receipt;
use bytes::Bytes;
use openraft::BasicNode;
use serde_json::json;

use super::cluster::shards::{MapView, ShardService};
use super::control::Control;
use super::ingest::{self, Placed, StoreShards};
use super::map::MapState;
use super::raft::ProposeError;
use super::store::shard::{BurnInGate, DiskSpec, ShardConfig, ShardStore};
use super::{Node, NodeError};
use crate::util::now;

/// How often the metadata group snapshots and checks itself, and the disks' indexes are copied.
const CARE_EVERY: Duration = Duration::from_secs(3600);
/// How often a node without its shard store looks at the map again.
const OPEN_EVERY: Duration = Duration::from_secs(10);
/// At most one out-of-cycle map fetch per this many seconds when a request names a newer epoch.
const FETCH_SPACING_SECS: i64 = 5;
/// The volume size of process-mode disks: directories on a developer's machine.
const PROCESS_VOLUME_BYTES: u64 = 64 << 20;

/// Where the metadata group's files are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetaPaths {
    /// raft.db, meta.db and the snapshots.
    pub dir: PathBuf,
    /// The Raft log's second copy, on another device; none without an SSD.
    pub mirror: Option<PathBuf>,
    /// Where the data disks' indexes go: the SSD; none for each index on its own disk.
    pub indexes: Option<PathBuf>,
}

/// The metadata group's files for node.toml's `[meta]`: on the SSD with the log mirrored on a data
/// disk, or all on the first data disk when there is no SSD.
pub fn meta_paths(meta: &MetaToml, first_data: &Path) -> MetaPaths {
    match meta.dir.as_deref().filter(|d| !d.trim().is_empty()) {
        Some(ssd) => {
            let ssd = Path::new(ssd);
            let mirror_root = meta
                .mirror
                .as_deref()
                .map(PathBuf::from)
                .unwrap_or_else(|| first_data.to_path_buf());
            MetaPaths {
                dir: ssd.join("meta"),
                mirror: Some(mirror_root.join("meta-mirror")),
                indexes: Some(ssd.join("index")),
            }
        }
        None => MetaPaths {
            dir: first_data.join("meta"),
            mirror: meta
                .mirror
                .as_deref()
                .map(|m| Path::new(m).join("meta-mirror")),
            indexes: None,
        },
    }
}

/// The metadata group's voters as the map names them, at their servers' cluster addresses. None
/// when the map names no voters (the block's rows decide then) or a voter it does not list: a
/// voter set with a member nobody can reach would never elect a leader.
pub fn map_voters(map: &ClusterMap) -> Option<BTreeMap<u64, BasicNode>> {
    if map.meta_voters.is_empty() {
        return None;
    }
    let mut out = BTreeMap::new();
    for v in &map.meta_voters {
        let s = map.server(*v)?;
        out.insert(
            u64::from(s.id),
            BasicNode {
                addr: s.cluster_addr.clone(),
            },
        );
    }
    Some(out)
}

/// The newest verified map, prepared once per epoch for placing shards and checking receipts.
pub struct MapCache {
    /// The node's map state (the poll installs new epochs there).
    state: Arc<MapState>,
    /// The control plane, for an out-of-cycle poll when a peer names a newer epoch; none in tests.
    control: Option<Arc<Control>>,
    /// The prepared map of the newest epoch seen.
    view: Mutex<Option<Arc<Placed>>>,
    /// When the last out-of-cycle poll was asked for (unix seconds).
    asked: AtomicI64,
}

impl MapCache {
    pub fn new(state: Arc<MapState>, control: Option<Arc<Control>>) -> MapCache {
        MapCache {
            state,
            control,
            view: Mutex::new(None),
            asked: AtomicI64::new(0),
        }
    }

    /// The current map, prepared; rebuilt when the epoch moved. The liveness overlay's out set
    /// joins here once it exists.
    pub fn view(&self) -> Option<Arc<Placed>> {
        let cur = self.state.current()?;
        let mut v = self.view.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(p) = v.as_ref().filter(|p| p.epoch() == cur.map.epoch) {
            return Some(p.clone());
        }
        let p = Arc::new(Placed::new(cur.map.clone(), &OutSet::default()));
        *v = Some(p.clone());
        Some(p)
    }
}

impl MapView for MapCache {
    fn current(&self) -> Option<(u64, [u8; 32])> {
        let cur = self.state.current()?;
        let hash = azlin_proto::hex_decode(&cur.memory.hash)
            .and_then(|b| <[u8; 32]>::try_from(b.as_slice()).ok())?;
        Some((cur.map.epoch, hash))
    }

    fn pg_of(&self, chunk: &[u8; 16]) -> u32 {
        azlin_proto::placement::pg_of(chunk)
    }

    fn may_hold(&self, disk: u32, pg: u32, pos: u8) -> bool {
        self.view().is_some_and(|v| v.check.may_hold(pg, pos, disk))
    }

    fn saw_newer(&self, epoch: u64) {
        let t = now();
        let last = self.asked.load(Ordering::Relaxed);
        if t.saturating_sub(last) < FETCH_SPACING_SECS {
            return;
        }
        self.asked.store(t, Ordering::Relaxed);
        log::info!(target: "azlin::map", "a peer named map epoch {epoch}: polling Turso now");
        if let Some(c) = self.control.clone() {
            tokio::spawn(async move { c.refresh_now().await });
        }
    }
}

/// The node's placed storage once its disks are open.
pub struct PlacedCtx {
    /// The shards: this server's store, the cluster client for the others.
    pub shards: Arc<StoreShards>,
}

/// A body the S3 front wrote, ready for its commit: placed (with its session and receipts) or
/// through the block path.
#[derive(Debug)]
pub struct BodyWritten {
    /// The chunks in body order.
    pub chunks: Vec<ChunkRef>,
    /// MD5 of the body, hex.
    pub md5: String,
    /// SHA-256 of the body, hex.
    pub sha256: String,
    /// Bytes in the body.
    pub size: u64,
    /// The upload session of a placed write; none for a block write.
    pub session: Option<[u8; 16]>,
    /// The shards' receipts of a placed write.
    pub receipts: Vec<Receipt>,
}

impl BodyWritten {
    fn proof(&self) -> Option<Proof> {
        self.session.map(|session| Proof {
            session,
            object: 0,
            receipts: self.receipts.clone(),
            missing: Vec::new(),
            checked: false,
        })
    }

    /// The Raft entry that commits this body as object `key`.
    pub fn put_request(
        &self,
        bucket: String,
        key: String,
        meta: ObjectMeta,
        if_match: Option<String>,
        if_none_match_any: bool,
    ) -> RaftRequest {
        match self.proof() {
            Some(proof) => RaftRequest::Commit {
                bucket,
                key,
                meta,
                if_match,
                if_none_match_any,
                quota_bytes: 0,
                proof,
            },
            None => RaftRequest::Put {
                bucket,
                key,
                meta,
                if_match,
                if_none_match_any,
                quota_bytes: 0,
            },
        }
    }

    /// The Raft entry that commits this body as part of a multipart upload.
    pub fn part_request(&self, bucket: String, upload_id: String, part: PartMeta) -> RaftRequest {
        match self.proof() {
            Some(proof) => RaftRequest::PartCommit {
                bucket,
                upload_id,
                part,
                proof,
            },
            None => RaftRequest::PartPut {
                bucket,
                upload_id,
                part,
            },
        }
    }

    /// Gives up a body whose commit never happened: a block write's pieces become garbage, a
    /// placed write's session ends and its chunk ids go to the garbage collection.
    pub async fn abort(&self, node: &Node) {
        match self.session {
            None => super::datapath::abort_chunks(node, &self.chunks, Default::default()).await,
            Some(s) => abort_session(node, s).await,
        }
    }
}

async fn abort_session(node: &Node, session: [u8; 16]) {
    let req = RaftRequest::SessionAbort { session, at: 0 };
    match node.propose(req).await {
        Ok(RaftResponse::Ok) | Ok(RaftResponse::NoSuchSession) => {}
        Ok(other) => {
            log::warn!(target: "azlin::ingest", "session {} abort: {other:?}", azlin_proto::hex(&session))
        }
        // the session then ends when it expires; its chunk ids reach the garbage collection then
        Err(e) => crate::event!(
            log::Level::Warn,
            "ingest",
            "session {} not aborted ({e}); it expires in {} days",
            azlin_proto::hex(&session),
            SESSION_SECS / 86_400
        ),
    }
}

/// Writes a request body: placed when this server runs placed storage, else through the block
/// path. A placed write opens its session first (holding `declared` bytes against the quota),
/// and aborts it when the body or too many shards fail.
pub async fn write_body<S>(
    node: &Node,
    bucket: &str,
    declared: u64,
    body: S,
    max_size: u64,
) -> Result<BodyWritten, NodeError>
where
    S: futures::Stream<Item = Result<Bytes, NodeError>> + Unpin,
{
    let Some(ctx) = node.placed.get() else {
        let (chunks, md5, sha256, size) = super::datapath::write_body(node, body, max_size).await?;
        return Ok(BodyWritten {
            chunks,
            md5,
            sha256,
            size,
            session: None,
            receipts: Vec::new(),
        });
    };
    let view = node
        .maps
        .view()
        .ok_or_else(|| NodeError::Unavailable("this server has no cluster map yet".into()))?;
    let mut session = [0u8; 16];
    azlin_proto::random_bytes(&mut session);
    let mut nonce = [0u8; 32];
    azlin_proto::random_bytes(&mut nonce);
    // a body of unknown length may use as many chunk ids as the largest object
    let limit = ingest::chunk_limit(if declared > 0 { declared } else { max_size });
    let open = RaftRequest::SessionOpen {
        bucket: bucket.to_string(),
        session,
        nonce,
        reserved: declared,
        chunk_limit: limit,
        ttl_secs: SESSION_SECS,
        at: 0,
        quota_bytes: 0,
    };
    match node.propose(open).await? {
        RaftResponse::Ok => {}
        RaftResponse::QuotaExceeded => return Err(NodeError::QuotaExceeded),
        other => {
            return Err(NodeError::Internal(format!(
                "opening an upload session: {other:?}"
            )))
        }
    }
    match ingest::write_body(
        ctx.shards.clone(),
        view,
        bucket,
        nonce,
        limit,
        body,
        max_size,
    )
    .await
    {
        Ok(w) => Ok(BodyWritten {
            chunks: w.chunks,
            md5: w.md5,
            sha256: w.sha256,
            size: w.size,
            session: Some(session),
            receipts: w.receipts,
        }),
        Err(e) => {
            abort_session(node, session).await;
            Err(e)
        }
    }
}

/// Bytes `from .. from + len` of a placed chunk.
pub async fn read_part(
    node: &Node,
    chunk: &ChunkRef,
    from: usize,
    len: usize,
) -> Result<Bytes, NodeError> {
    let ctx = node.placed.get().ok_or_else(|| {
        NodeError::Unavailable("a placed chunk, and this server runs no placed storage yet".into())
    })?;
    let view = node
        .maps
        .view()
        .ok_or_else(|| NodeError::Unavailable("this server has no cluster map yet".into()))?;
    ingest::read_part(&ctx.shards, &view, chunk, from, len).await
}

/// At the leader, before a placed commit is logged: its receipts must save every chunk under the
/// newest map this server has. The receipts are then dropped from the entry, the positions
/// without one recorded, and the proof marked checked. Whatever a forwarding server set is
/// ignored: the check always runs here.
pub fn check_proof(node: &Node, req: &mut RaftRequest) -> Result<(), ProposeError> {
    let Some((bucket, chunks, proof)) = req.proof_mut() else {
        return Ok(());
    };
    proof.checked = false;
    proof.missing.clear();
    let Some(view) = node.maps.view() else {
        return Err(ProposeError::Throttled(
            "the leader has no cluster map yet".into(),
        ));
    };
    match view
        .check
        .commit(bucket_id(bucket), chunks, &proof.receipts)
    {
        Ok(missing) => {
            proof.missing = missing;
            proof.receipts = Vec::new();
            proof.checked = true;
            Ok(())
        }
        Err(AckRefusal::NewerEpoch { receipt, .. }) => {
            node.maps.saw_newer(receipt);
            Err(ProposeError::Throttled(format!(
                "receipts of map epoch {receipt}: fetching it"
            )))
        }
        Err(e) => {
            crate::event!(
                log::Level::Warn,
                "receipt_refused",
                "a commit to {bucket} was refused: {e}"
            );
            Err(ProposeError::Throttled(e.to_string()))
        }
    }
}

/// Opens the shard store once the map names this server's disks and they are mounted here:
/// each map disk is matched to a local data disk by its tag. Sets the shard RPCs' service and
/// the node's placed storage. True once open.
pub fn try_open(node: &Node) -> Result<bool, String> {
    if node.placed.get().is_some() {
        return Ok(true);
    }
    let Some(cur) = node.control.map().and_then(|m| m.current()) else {
        return Ok(false);
    };
    let me = u32::try_from(node.node_id).map_err(|_| "a node id above u32".to_string())?;
    let mine: Vec<_> = cur
        .map
        .disks
        .iter()
        .filter(|d| d.server == me && d.state != DiskState::Out)
        .collect();
    if mine.is_empty() {
        return Ok(false);
    }
    let process_mode = super::upgrade::image_target().is_none();
    let local: Vec<(String, PathBuf)> = node
        .store
        .disks()
        .iter()
        .filter_map(|d| {
            super::inventory::data_disk_tag(&node.cfg.seed, &d.dir, process_mode)
                .map(|t| (t, d.dir.clone()))
        })
        .collect();
    let mut specs = Vec::new();
    let mut unmatched = Vec::new();
    for d in mine {
        match local.iter().find(|(t, _)| *t == d.tag) {
            Some((_, dir)) => {
                let index = node
                    .meta_paths
                    .indexes
                    .as_ref()
                    .map(|i| i.join(format!("disk-{}.db", d.id)));
                if let Some(ix) = &index {
                    forget_stale_index(dir, ix);
                }
                specs.push(DiskSpec {
                    id: d.id,
                    dir: dir.clone(),
                    index,
                    tag: d.tag.clone(),
                });
            }
            None => unmatched.push(d.id),
        }
    }
    if !unmatched.is_empty() {
        crate::event!(
            log::Level::Warn,
            "shard_disk",
            "map disks {unmatched:?} of this server are not mounted here"
        );
    }
    if specs.is_empty() {
        return Err(format!(
            "the map names {} disks of this server and none of them is mounted here",
            unmatched.len()
        ));
    }
    let cfg = ShardConfig {
        volume_bytes: if process_mode {
            PROCESS_VOLUME_BYTES
        } else {
            ShardConfig::default().volume_bytes
        },
        // sparse files would make a directory's usage look full
        preallocate: !process_mode,
        // a disk takes shards only with this node's passed burn-in marker for its tag
        burnin: BurnInGate::Node(node.node_id),
        ..ShardConfig::default()
    };
    let store = Arc::new(
        ShardStore::open(
            specs,
            node.cfg.seed.identity(),
            node.store.faults.clone(),
            cfg,
        )
        .map_err(|e| e.to_string())?,
    );
    let svc = Arc::new(ShardService {
        store: store.clone(),
        map: node.maps.clone(),
    });
    // both are set once, here; a second caller finds them set and stops above
    let _ = node.shards.set(svc);
    let ctx = Arc::new(PlacedCtx {
        shards: Arc::new(StoreShards {
            me,
            store,
            cluster: Some(node.cluster.clone()),
        }),
    });
    let _ = node.placed.set(ctx);
    crate::event!(
        log::Level::Warn,
        "placed",
        "placed storage on: map epoch {}, {} disks",
        cur.map.epoch,
        node.placed
            .get()
            .map_or(0, |p| p.shards.store.disk_ids().len())
    );
    Ok(true)
}

/// An index on the SSD outlives its disk: a disk wiped by a burn-in (or a new disk under a
/// reused file name) has no shard directory id any more, and its old index would name shards
/// that are gone. Such an index is removed before the disk opens, so the store builds a new one
/// from what the disk holds.
fn forget_stale_index(dir: &Path, index: &Path) {
    let id_file =
        super::store::shard::volume::shard_dir(dir).join(super::store::shard::DISK_ID_FILE);
    if id_file.exists() || !index.exists() {
        return;
    }
    match super::store::shard::index::remove(index) {
        Ok(()) => crate::event!(
            log::Level::Warn,
            "shard_index",
            "{} names no disk id any more (wiped or new): its old index {} was removed",
            dir.display(),
            index.display()
        ),
        Err(e) => crate::event!(
            log::Level::Error,
            "shard_index",
            "the stale index {} of {} could not be removed: {e}",
            index.display(),
            dir.display()
        ),
    }
}

/// Opens placed storage as soon as the map allows it.
pub async fn placed_loop(node: Arc<Node>) {
    let mut said = String::new();
    loop {
        match try_open(&node) {
            Ok(true) => return,
            Ok(false) => {}
            Err(e) => {
                if e != said {
                    crate::event!(log::Level::Error, "shard_disk", "placed storage: {e}");
                    said = e;
                }
            }
        }
        tokio::time::sleep(OPEN_EVERY).await;
    }
}

/// Every hour: a Raft snapshot (verified, so the off-site copy has a fresh one), SQLite's quick
/// check of meta.db (a problem marks it for restoring at the next start), and a copy of every
/// disk's index onto its own disk.
pub async fn care_loop(node: Arc<Node>) {
    loop {
        tokio::time::sleep(CARE_EVERY).await;
        if node.draining.load(Ordering::Relaxed) {
            continue;
        }
        if matches!(node.raft.is_initialized().await, Ok(true)) {
            if let Err(e) = node.raft.trigger_snapshot().await {
                crate::event!(
                    log::Level::Error,
                    "meta_corrupt",
                    "the hourly snapshot failed: {e}"
                );
            }
        }
        let sm = node.sm.clone();
        let checked = tokio::task::spawn_blocking(move || sm.quick_check()).await;
        match checked {
            Ok(Ok(problems)) if problems.is_empty() => {}
            Ok(Ok(problems)) => {
                let marker = node.meta_paths.dir.join(super::meta::sm::RECOVER_FILE);
                let marked = std::fs::write(&marker, b"quick check\n");
                crate::event!(
                    log::Level::Error,
                    "meta_corrupt",
                    "meta.db fails its quick check ({}); the next start restores it from the newest verified snapshot ({})",
                    problems.join("; "),
                    match marked {
                        Ok(()) => "marked".to_string(),
                        Err(e) => format!("the mark could not be written: {e}"),
                    }
                );
            }
            Ok(Err(e)) => log::warn!(target: "azlin::meta", "quick check: {e}"),
            Err(e) => log::warn!(target: "azlin::meta", "quick check: {e}"),
        }
        if let Some(p) = node.placed.get() {
            p.shards.store.copy_indexes().await;
        }
    }
}

/// `/admin/status` `store_v1`: the map epoch, the shard disks, the metadata group's files.
pub fn status_json(node: &Node) -> serde_json::Value {
    json!({
        "map_epoch": node.maps.current().map(|(e, _)| e),
        "placed": node.placed.get().is_some(),
        "disks": node.placed.get().map(|p| p.shards.store.stats()),
        "meta": {
            "primary": node.meta_paths.dir,
            "mirror": node.meta_paths.mirror,
            "copies": node.meta_log.status().get("copies").cloned(),
            "snapshots": node.sm.snapshots_json(),
        },
        "offsite": super::offsite::status_json(node),
    })
}

#[cfg(test)]
#[path = "placed_tests.rs"]
mod tests;
