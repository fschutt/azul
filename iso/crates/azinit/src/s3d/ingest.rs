//! The write and read of placed storage, as an ingest server does them (mode b).
//!
//! A write cuts the body into 4 MiB chunks. Each chunk gets its id from the upload session's
//! nonce, is coded 4+2, and each of its six shards goes to the disk the cluster map places that
//! position on: this server's own disk directly, another server's over the shard RPCs. A disk
//! that does not take its shard (refused, full, busy twice, unreachable) is counted dead for the
//! chunk and the position goes to the placement's next substitute. A chunk is saved when five
//! receipts pass the same check the metadata group runs at the commit; a sixth that is still on
//! its way is waited for briefly and then left to finish on its own (the commit records the
//! position as missing, and the repair first asks whether it arrived after all).
//!
//! A read asks for the four data shards and one parity shard at once and uses the first four
//! that arrive; a shard is asked of the servers of its position's candidates in order, each
//! looking on all of its disks, so a shard on a substitute is found too. When four do not come this
//! way, all other servers are asked for the ones that are missing. The result is checked
//! against the chunk's BLAKE3; a mismatch tries the other shards before it gives up. A small
//! range is read from the data shards that hold it, without decoding.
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

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use azlin_proto::ingest::{bucket_id, chunk_id, AckCheck, ACK_RECEIPTS};
use azlin_proto::placement::liveness::OutSet;
use azlin_proto::placement::map::{ClusterMap, DiskState, ServerId, ServerState};
use azlin_proto::placement::sign::Dispute;
use azlin_proto::placement::{
    pg_of, DiskId, Placement, Placer, DATA_SHARDS, PARITY_SHARDS, SHARDS,
};
use azlin_proto::raft::{ChunkRef, CHUNK_SIZE};
use azlin_proto::receipt::Receipt;
use azlin_proto::shard::{data_ranges, GetReply, GetShard, PutShard, ShardKey};
use bytes::Bytes;
use futures::stream::{FuturesUnordered, StreamExt};

use super::cluster::shards::{get_reply, put_reply};
use super::cluster::wrote::Again;
use super::cluster::{Client as ClusterClient, NotStored, Wrote};
use super::ec::{self, Layout};
use super::store::faults::Faults;
use super::store::shard::ShardStore;
use super::NodeError;

/// Disks one position tries before the chunk counts it lost: its home and three substitutes.
const TARGETS_PER_POSITION: usize = 4;
/// Puts one disk gets before it counts as dead for the chunk (a busy disk gets a second one).
const TRIES_PER_DISK: usize = 2;
/// The pause before a busy disk's second try.
const RETRY_PAUSE: Duration = Duration::from_millis(100);
/// How long a write waits for the sixth shard once five are saved.
const SIXTH_GRACE: Duration = Duration::from_millis(250);
/// How long a straggling shard may go on after its chunk was saved. The PG engine relies on it:
/// a shard whose seat failed later than this after its chunk's write was on that disk.
pub const STRAGGLER: Duration = Duration::from_secs(60);
/// Servers asked for one shard on a read: those of the position's first candidates.
const READ_CANDIDATES: usize = 4;
/// Questions to the other servers that run at once when the first ones do not have enough shards ([`gather`]). When
/// nothing comes for [`HEDGE_AFTER`], as many again: a few servers that hang must not hold up the ones that answer.
const ELSEWHERE_AT_ONCE: usize = 12;
/// A whole-chunk read still short of 4 shards this long after its last answer asks one more
/// position: a server that is powered off or black-holed (no reset) answers only at the cluster
/// client's timeouts (5 s to connect, 30 s for a shard), long before the overlay says it is down.
const HEDGE_AFTER: Duration = Duration::from_millis(500);
/// How long a range read from the data shards that hold it may take before it reads the whole
/// chunk instead (any 4 of 6): one slow or hung disk must not hold every ranged GET of its bytes.
const RANGE_FAST: Duration = Duration::from_secs(1);
/// The most a read of this server's own disk may take, as a shard read from another server may
/// (the cluster client's bound on a shard GET): a hung disk fails the position instead.
const LOCAL_GET: Duration = Duration::from_secs(30);
/// How long a write whose chunk met a peer with a newer map waits for this server's map cache to
/// fetch that map before the chunk counts as failed.
const NEWER_MAP_WAIT: Duration = Duration::from_secs(10);

/// Where a write takes its map from, chunk by chunk: the node's map cache, so a body that spans a
/// new epoch writes its later chunks under it, and a chunk that met a peer with a newer map is
/// written again under that one. A fixed view (tests, a single repair) never changes.
pub trait Views: Send + Sync + 'static {
    /// The newest prepared map; none before the first.
    fn view(&self) -> Option<Arc<Placed>>;
    /// A peer holds map epoch `epoch`, newer than the view's: fetch it now. False where nothing
    /// fetches (a fixed view): the write then does not wait for it.
    fn saw_newer(&self, epoch: u64) -> bool;
    /// The two maps of one number that this server knows of and that wait for the owner's word. A
    /// chunk is not written meanwhile: where its shards belong is not known.
    fn dispute(&self) -> Option<Dispute>;
}

/// What a writer hears during a dispute. It is an error and never an answer that something was saved.
pub fn writes_wait(dispute: &Dispute) -> String {
    format!("nothing is written now, try again later: {dispute}")
}

impl Views for Arc<Placed> {
    fn view(&self) -> Option<Arc<Placed>> {
        Some(self.clone())
    }

    fn saw_newer(&self, _epoch: u64) -> bool {
        false
    }

    fn dispute(&self) -> Option<Dispute> {
        None
    }
}

/// Where shards go and come from. The node's [`StoreShards`] puts on its own disks directly and
/// on other servers over the shard RPCs; tests wrap it to inject failures.
pub trait Shards: Send + Sync + 'static {
    /// Puts one shard on server `server`'s disk `req.disk`.
    fn put(
        &self,
        server: ServerId,
        req: PutShard,
        payload: Bytes,
    ) -> impl Future<Output = Wrote<Receipt>> + Send;
    /// Reads one shard (or a range of it) from server `server`.
    fn get(
        &self,
        server: ServerId,
        req: GetShard,
    ) -> impl Future<Output = Result<(GetReply, Bytes), String>> + Send;
    /// The node's fault layer, where a test can make the writer code a wrong parity shard; none
    /// where there is none.
    fn faults(&self) -> Option<&Faults> {
        None
    }
}

/// The node's shards: its own store, and the cluster client for the other servers.
pub struct StoreShards {
    /// This server's id in the map.
    pub me: ServerId,
    /// This server's shard disks.
    pub store: Arc<ShardStore>,
    /// The shard RPCs to the other servers; none where there are none (stage 0, tests).
    pub cluster: Option<Arc<ClusterClient>>,
}

impl Shards for StoreShards {
    async fn put(&self, server: ServerId, req: PutShard, payload: Bytes) -> Wrote<Receipt> {
        if server == self.me {
            return Wrote::here(put_reply(self.store.put(&req, payload).await));
        }
        match &self.cluster {
            Some(c) => c.put_shard(u64::from(server), req, &payload).await,
            None => {
                let why = format!("no cluster client for server {server}");
                Wrote::NotStored(NotStored::NotSent(why))
            }
        }
    }

    async fn get(&self, server: ServerId, req: GetShard) -> Result<(GetReply, Bytes), String> {
        if server == self.me {
            let read = self.store.get(req.disk, &req.key, req.range);
            return match tokio::time::timeout(LOCAL_GET, read).await {
                Ok(r) => get_reply(r),
                Err(_) => Err(format!(
                    "no answer from this server's disk in {} s",
                    LOCAL_GET.as_secs()
                )),
            };
        }
        let c = self
            .cluster
            .as_ref()
            .ok_or_else(|| format!("no cluster client for server {server}"))?;
        c.get_shard(u64::from(server), req)
            .await
            .map_err(|e| e.to_string())
    }

    fn faults(&self) -> Option<&Faults> {
        Some(self.store.faults().as_ref())
    }
}

/// A map prepared for writing and reading: the placement and the receipt check, built once per
/// epoch (and per change of the liveness overlay's out set).
pub struct Placed {
    /// The map's epoch: every put names it.
    epoch: u64,
    /// The receipt check, holding the placer writers and readers use.
    pub check: AckCheck,
    /// Disks, servers and datacenters writers go around from the start (down, or in maintenance
    /// for a compaction): their positions take substitutes. The placement itself is unchanged by
    /// them; only what is counted out (`out`) moves positions.
    skip: OutSet,
    /// The disks the map has draining, and the placement they still hold shards under (the map
    /// with them in): a reader asks the positions on them last. None when no disk drains.
    draining: Option<(Placer, BTreeSet<DiskId>)>,
    /// The members of the map, each with its datacenter.
    members: Vec<(ServerId, u32)>,
}

impl Placed {
    pub fn new(map: ClusterMap, out: &OutSet) -> Placed {
        Placed::with_skip(map, out, OutSet::default())
    }

    /// The map with `out` counted out of the placement and `skip` gone around by writers.
    pub fn with_skip(map: ClusterMap, out: &OutSet, skip: OutSet) -> Placed {
        let leaving: BTreeSet<DiskId> = map
            .disks
            .iter()
            .filter(|d| d.state == DiskState::Draining)
            .map(|d| d.id)
            .collect();
        let draining = (!leaving.is_empty()).then(|| {
            let mut held = map.clone();
            for d in held.disks.iter_mut() {
                if leaving.contains(&d.id) {
                    d.state = DiskState::In;
                }
            }
            (Placer::new(&held), leaving)
        });
        let members = map
            .servers
            .iter()
            .filter(|s| s.state == ServerState::Member);
        Placed {
            members: members.map(|s| (s.id, s.dc)).collect(),
            epoch: map.epoch,
            check: AckCheck::with_skip(&map, out, skip.clone()),
            skip,
            draining,
        }
    }

    /// The positions of group `pg` in the order a whole-chunk read asks them: those whose home
    /// the overlay skips (the disk, its server or its datacenter is down or in maintenance)
    /// last, and before them those whose shard still lies on a draining disk, so a down server
    /// or a slow disk the monitor drains is read only when another position fails.
    fn read_order(&self, pg: u32) -> Vec<u8> {
        let marks = self.position_marks(pg);
        let mut order: Vec<u8> = (0..SHARDS as u8).collect();
        order.sort_by_key(|pos| marks.get(usize::from(*pos)).copied().unwrap_or_default());
        order
    }

    /// For each position of group `pg`: whether the overlay skips its home, and whether its
    /// shard still lies on a draining disk. A read asks such a position only when another fails.
    fn position_marks(&self, pg: u32) -> Vec<(bool, bool)> {
        let homes = self.check.placer().place(pg).ok();
        let held = self
            .draining
            .as_ref()
            .and_then(|(held, leaving)| Some((held.place(pg).ok()?, leaving)));
        (0..SHARDS)
            .map(|pos| {
                let skipped = homes
                    .as_ref()
                    .and_then(|p| p.disks.get(pos))
                    .is_some_and(|d| self.skips(*d));
                let draining = held.as_ref().is_some_and(|(p, leaving)| {
                    p.disks.get(pos).is_some_and(|d| leaving.contains(d))
                });
                (skipped, draining)
            })
            .collect()
    }

    /// Whether the overlay skips `disk`: the disk itself, its server or its datacenter.
    fn skips(&self, disk: DiskId) -> bool {
        if self.skip.disks.contains(&disk) {
            return true;
        }
        self.check
            .placer()
            .location(disk)
            .is_some_and(|(server, dc)| self.skips_server(server, dc))
    }

    /// Whether the overlay skips server `server` (in datacenter `dc`) as a whole.
    fn skips_server(&self, server: ServerId, dc: u32) -> bool {
        self.skip.servers.contains(&server) || self.skip.dcs.contains(&dc)
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    /// What writers go around.
    pub fn skip(&self) -> &OutSet {
        &self.skip
    }

    fn server_of(&self, disk: u32) -> Option<ServerId> {
        self.check.placer().location(disk).map(|(s, _)| s)
    }

    /// The servers that a read asks first for position `pos` of group `pg`: those of the first candidates, and of
    /// these the ones that are down last.
    fn first_servers(&self, pg: u32, placement: &Placement, pos: u8) -> Vec<ServerId> {
        let placer = self.check.placer();
        let mut servers: Vec<(ServerId, bool)> = Vec::new();
        for d in placer.candidates(pg, placement, pos, READ_CANDIDATES) {
            if let Some((s, dc)) = placer.location(d) {
                if !servers.iter().any(|(x, _)| *x == s) {
                    servers.push((s, self.skips_server(s, dc)));
                }
            }
        }
        servers.sort_by_key(|(_, skipped)| *skipped);
        servers.into_iter().map(|(s, _)| s).collect()
    }

    /// The members that are not among [`Placed::first_servers`], each with whether it is down.
    fn other_servers(&self, pg: u32, placement: &Placement, pos: u8) -> Vec<(bool, ServerId)> {
        let first = self.first_servers(pg, placement, pos);
        let others = self.members.iter().filter(|(s, _)| !first.contains(s));
        others
            .map(|(s, dc)| (self.skips_server(*s, *dc), *s))
            .collect()
    }

    fn placement(&self, chunk: &[u8; 16]) -> Result<(u32, Placement), NodeError> {
        let pg = pg_of(chunk);
        let p =
            self.check.placer().place(pg).map_err(|e| {
                NodeError::Unavailable(format!("the map cannot place a chunk: {e}"))
            })?;
        Ok((pg, p))
    }
}

/// A body written in placed storage, ready for its commit.
#[derive(Debug)]
pub struct Written {
    /// The chunks in body order, placed (no locators).
    pub chunks: Vec<ChunkRef>,
    /// The receipts of their shards, for the commit's proof.
    pub receipts: Vec<Receipt>,
    /// MD5 of the body, hex (the ETag of a single PUT).
    pub md5: String,
    /// SHA-256 of the body, hex.
    pub sha256: String,
    /// Bytes in the body.
    pub size: azlin_proto::units::ByteSize,
}

/// The chunk ids a session needs for a body of `declared` bytes: one per started 4 MiB, at least
/// one. A body longer than declared runs out of ids and is refused.
pub fn chunk_limit(declared: u64) -> u32 {
    let n = declared.div_ceil(CHUNK_SIZE.to_usize() as u64).max(1);
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// Writes a body under a session: chunk i gets `chunk_id(nonce, 0, i)`, at most `limit` of them.
/// Each chunk takes the newest map `views` has; a chunk refused by a peer for an older map is
/// written once more under the newer one, once this server has it.
pub async fn write_body<T, S, V>(
    t: Arc<T>,
    views: V,
    bucket: &str,
    nonce: [u8; 32],
    limit: u32,
    body: S,
    max_size: azlin_proto::units::ByteSize,
) -> Result<Written, NodeError>
where
    T: Shards,
    S: futures::Stream<Item = Result<Bytes, NodeError>> + Unpin,
    V: Views + Clone,
{
    let bucket = bucket_id(bucket);
    let spawn = |i: usize, data: Bytes| {
        let (t, views) = (t.clone(), views.clone());
        tokio::spawn(async move {
            let index = u32::try_from(i)
                .ok()
                .filter(|i| *i < limit)
                .ok_or_else(|| {
                    NodeError::Body("the body is longer than its declared length".into())
                })?;
            let id = chunk_id(&nonce, 0, index);
            // asked for each chunk: a dispute can come up in the middle of a long upload
            if let Some(dispute) = views.dispute() {
                return Err(NodeError::Unavailable(writes_wait(&dispute)));
            }
            let view = views.view().ok_or_else(|| {
                NodeError::Unavailable("this server has no cluster map yet".into())
            })?;
            match write_chunk_once(&t, &view, bucket, id, data.clone()).await {
                Ok(done) => Ok(done),
                Err((e, None)) => Err(e),
                Err((e, Some(epoch))) => match newer_view(&views, epoch).await {
                    // the same chunk id and bytes: shards already on a disk of the new
                    // placement answer with their receipt again
                    Some(fresh) => write_chunk(&t, &fresh, bucket, id, data).await,
                    None => Err(e),
                },
            }
        })
    };
    // the shards of a body that broke off are found again from the session's nonce: the
    // session's abort hands them to the garbage collection
    let done = super::datapath::chunked(body, max_size, spawn)
        .await
        .map_err(|(e, _)| e)?;
    let mut chunks = Vec::with_capacity(done.chunks.len());
    let mut receipts = Vec::new();
    for (c, rs) in done.chunks {
        chunks.push(c);
        receipts.extend(rs);
    }
    Ok(Written {
        chunks,
        receipts,
        md5: done.md5,
        sha256: done.sha256,
        size: done.size,
    })
}

/// The newest map of `views` once it reaches `epoch` (asked for now), within
/// [`NEWER_MAP_WAIT`]; none when it does not, or when nothing fetches maps.
async fn newer_view<V: Views>(views: &V, epoch: u64) -> Option<Arc<Placed>> {
    if !views.saw_newer(epoch) {
        return None;
    }
    let until = tokio::time::Instant::now() + NEWER_MAP_WAIT;
    loop {
        if let Some(v) = views.view().filter(|v| v.epoch() >= epoch) {
            return Some(v);
        }
        if tokio::time::Instant::now() >= until {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// What became of one position of a chunk.
#[derive(Debug)]
enum Position {
    Saved(Receipt),
    /// No disk has it: each that was asked refused it, or none was left to ask.
    NotSaved(String),
    /// No receipt came, and a disk that did not say may hold it. It never counts.
    NotKnown(String),
}

/// Codes one chunk 4+2 and puts its shards; returns the chunk and the receipts saved by the time
/// it counted as saved.
pub async fn write_chunk<T: Shards>(
    t: &Arc<T>,
    view: &Arc<Placed>,
    bucket: u64,
    id: [u8; 16],
    data: Bytes,
) -> Result<(ChunkRef, Vec<Receipt>), NodeError> {
    write_chunk_once(t, view, bucket, id, data)
        .await
        .map_err(|(e, _)| e)
}

/// [`write_chunk`]; a chunk that was not saved says, besides why, the newest map epoch a peer
/// named when it refused a shard for this view's older one (none when no peer did).
async fn write_chunk_once<T: Shards>(
    t: &Arc<T>,
    view: &Arc<Placed>,
    bucket: u64,
    id: [u8; 16],
    data: Bytes,
) -> Result<(ChunkRef, Vec<Receipt>), (NodeError, Option<u64>)> {
    let len = u32::try_from(data.len())
        .ok()
        .filter(|l| *l as usize <= CHUNK_SIZE.to_usize())
        .ok_or_else(|| {
            (
                NodeError::Internal("a chunk longer than 4 MiB".into()),
                None,
            )
        })?;
    // a test's buggy writer: one parity shard comes out wrong and is hashed as it is, so only
    // the chunk's hash after a decode through it shows the error
    let corrupt = t.faults().is_some_and(|f| f.take_corrupt_parity());
    // coding and hashing take milliseconds of CPU: off the async runtime
    let (shards, hashes, chunk_hash) = tokio::task::spawn_blocking(move || {
        let mut shards = ec::encode(Layout::new(DATA_SHARDS as u32, PARITY_SHARDS as u32), &data)
            .map_err(|e| NodeError::Internal(e.to_string()))?;
        if corrupt {
            if let Some(b) = shards.get_mut(DATA_SHARDS).and_then(|s| s.first_mut()) {
                *b ^= 0x5a;
            }
        }
        let hashes: Vec<[u8; 32]> = shards.iter().map(|s| *blake3::hash(s).as_bytes()).collect();
        Ok::<_, NodeError>((shards, hashes, *blake3::hash(&data).as_bytes()))
    })
    .await
    .map_err(|e| (NodeError::Internal(e.to_string()), None))?
    .map_err(|e| (e, None))?;
    let chunk = ChunkRef::placed(id, len, chunk_hash, view.epoch());
    let (pg, placement) = view.placement(&id).map_err(|e| (e, None))?;
    let dead = Arc::new(Mutex::new(view.skip.clone()));
    // the substitutes the positions took, by position: the one place a position that goes around
    // a dead disk looks before it chooses, and where what it took stays ([`choose_substitute`])
    let claimed: Arc<Mutex<BTreeMap<u8, DiskId>>> = Arc::new(Mutex::new(BTreeMap::new()));
    // the newest map epoch a peer named when it refused a shard for this view's older one
    let newer = Arc::new(AtomicU64::new(0));
    let mut tasks = FuturesUnordered::new();
    for (pos, (shard, hash)) in shards.into_iter().zip(hashes).enumerate() {
        let pos = u8::try_from(pos).unwrap_or(u8::MAX);
        let req = PutShard {
            from: 0,
            disk: 0,
            key: ShardKey { pg, chunk: id, pos },
            bucket,
            epoch: view.epoch(),
            k: DATA_SHARDS as u8,
            m: PARITY_SHARDS as u8,
            blake3: hash,
            chunk_len: len,
            chunk_blake3: chunk_hash,
        };
        let job = put_position(
            t.clone(),
            view.clone(),
            placement,
            req,
            Bytes::from(shard),
            dead.clone(),
            claimed.clone(),
            newer.clone(),
        );
        tasks.push(tokio::spawn(async move {
            match tokio::time::timeout(STRAGGLER, job).await {
                Ok(position) => position,
                Err(_) => Position::NotKnown(format!("position {pos}: no disk answered in time")),
            }
        }));
    }
    let mut receipts: Vec<Receipt> = Vec::with_capacity(SHARDS);
    let (mut refused, mut not_known): (Vec<String>, Vec<String>) = Default::default();
    let mut saved = false;
    while let Some(position) = next_position(&mut tasks, saved).await {
        match position {
            Position::Saved(receipt) => receipts.push(receipt),
            Position::NotSaved(why) => refused.push(why),
            Position::NotKnown(why) => not_known.push(why),
        }
        if !saved && receipts.len() >= ACK_RECEIPTS {
            match view.check.chunk(bucket, &chunk, &receipts) {
                Ok(_) => saved = true,
                Err(e) if receipts.len() >= SHARDS => {
                    return Err((NodeError::Unavailable(e.to_string()), None));
                }
                Err(_) => {}
            }
        }
    }
    if !saved {
        if let Err(e) = view.check.chunk(bucket, &chunk, &receipts) {
            let short = format!(
                "only {} of {SHARDS} shards saved, {} refused, {} not known: {}",
                receipts.len(),
                refused.len(),
                not_known.len(),
                [refused, not_known].concat().join("; ")
            );
            log::warn!(target: "azlin::ingest", "chunk {} not saved: {e} ({short})", azlin_proto::hex(&id));
            let newer = newer.load(Ordering::Relaxed);
            return Err((
                NodeError::Unavailable(short),
                (newer > view.epoch()).then_some(newer),
            ));
        }
    }
    // whatever is still in flight goes on by itself (bounded by STRAGGLER) and is not waited for
    Ok((chunk, receipts))
}

/// The next position to end; once the chunk is saved, only within [`SIXTH_GRACE`]. None when
/// every position ended or the grace ran out (the rest go on detached).
async fn next_position(
    tasks: &mut FuturesUnordered<tokio::task::JoinHandle<Position>>,
    saved: bool,
) -> Option<Position> {
    let next = async {
        let ended = tasks.next().await?;
        // one whose task broke may have sent its shard before
        Some(ended.unwrap_or_else(|e| Position::NotKnown(format!("a position broke off: {e}"))))
    };
    if saved {
        tokio::time::timeout(SIXTH_GRACE, next).await.ok().flatten()
    } else {
        next.await
    }
}

/// Puts one position: on its home disk, then on the placement's substitutes while disks fail.
/// A disk whose server holds a newer map answers StaleMap: its epoch goes to `newer` and the
/// position fails at once, not counting the disk dead (the chunk is written again under the new
/// map when it is not saved).
///
/// A substitute is chosen under the chunk's `claimed` lock, and what the other positions took
/// stands where it was taken. The positions run at once and each computes its substitute from the
/// disks dead when it fails; two that failed in the other order than their numbers each chose the
/// first free disk of their own order and, when that was the same disk, put two shards of the chunk
/// on it, of which the commit counts one ("the disk holds another position"): a write that had room
/// on another disk lost a receipt, and a refused one left a shard the garbage collection had to find.
/// The disks the others took are not left to the dead set either - a disk nobody may take that no
/// limit counts: the positions that went around a skipped datacenter or two dead disks then ended on
/// one server (the metadata group checks datacenters only) or over-filled a datacenter, a chunk
/// refused that could be saved. They are the others' occupants, counted by the server and datacenter
/// limits like a live home (X-DELTA-TESTFIX-2).
#[allow(clippy::too_many_arguments)]
async fn put_position<T: Shards>(
    t: Arc<T>,
    view: Arc<Placed>,
    placement: Placement,
    mut req: PutShard,
    payload: Bytes,
    dead: Arc<Mutex<OutSet>>,
    claimed: Arc<Mutex<BTreeMap<u8, DiskId>>>,
    newer: Arc<AtomicU64>,
) -> Position {
    let pos = req.key.pos;
    let mut why = Vec::new();
    // a disk that did not say may hold the shard, whatever the ones after it answer
    let mut may_lie = false;
    let ended = |why: Vec<String>, may_lie: bool| {
        let why = format!("position {pos}: {}", why.join("; "));
        if may_lie {
            Position::NotKnown(why)
        } else {
            Position::NotSaved(why)
        }
    };
    for round in 0..TARGETS_PER_POSITION {
        let home = placement.disks.get(usize::from(pos)).copied();
        let skipped = home.is_some_and(|d| is_dead(&dead, &view, d));
        let target = if round == 0 && !skipped {
            home
        } else {
            choose_substitute(
                view.check.placer(),
                req.key.pg,
                &placement,
                &dead,
                &claimed,
                pos,
            )
        };
        let Some(disk) = target else {
            why.push("no disk left for the position".to_string());
            break;
        };
        let Some(server) = view.server_of(disk) else {
            why.push(format!("disk {disk} is not in the map"));
            mark_dead(&dead, disk);
            continue;
        };
        req.disk = disk;
        let mut last = String::new();
        for attempt in 0..TRIES_PER_DISK {
            if attempt > 0 {
                tokio::time::sleep(RETRY_PAUSE).await;
            }
            match t.put(server, req.clone(), payload.clone()).await {
                Wrote::Stored(r) if r.disk == disk && r.pos == pos && r.chunk == req.key.chunk => {
                    return Position::Saved(r);
                }
                Wrote::Stored(_) => {
                    may_lie = true;
                    last = format!("disk {disk} answered with a receipt for another shard");
                    break;
                }
                Wrote::NotStored(refusal) => {
                    if let NotStored::StaleMap { epoch, .. } = refusal {
                        newer.fetch_max(epoch, Ordering::Relaxed);
                    }
                    last = format!("disk {disk}: {refusal}");
                    match refusal.again() {
                        Again::SameDisk => {}
                        Again::OtherDisk => break,
                        // the disk is fine and the substitutes were placed under the same old map:
                        // the position fails at once, and the chunk is written again under the new one
                        Again::NewerMap => {
                            why.push(last);
                            return ended(why, may_lie);
                        }
                    }
                }
                // it may lie on the disk: the same shard once more finds it there and has its receipt.
                // Without one the position goes to another disk, and this one is never counted.
                Wrote::NotKnown(how) => {
                    may_lie = true;
                    last = format!("disk {disk}: {how}");
                }
            }
        }
        why.push(last);
        mark_dead(&dead, disk);
    }
    ended(why, may_lie)
}

/// The disk position `pos` goes to now that its own is dead, and the claim of it: the placement's
/// substitute under the disks dead now, with the disks the other positions claimed standing where
/// they were taken ([`Placer::substitutes_given`]: no one else's, and counted by the server and
/// datacenter limits), the choice and the claim under one lock so that two positions that fail at
/// once never choose one disk. The position's own earlier claim (the disk it has found dead since)
/// is replaced, or dropped when no disk is left.
fn choose_substitute(
    placer: &Placer,
    pg: u32,
    placement: &Placement,
    dead: &Mutex<OutSet>,
    claimed: &Mutex<BTreeMap<u8, DiskId>>,
    pos: u8,
) -> Option<u32> {
    let mut taken = claimed.lock().unwrap_or_else(|p| p.into_inner());
    let out = dead.lock().unwrap_or_else(|p| p.into_inner()).clone();
    let others: Vec<(u8, DiskId)> = taken
        .iter()
        .filter(|(at, _)| **at != pos)
        .map(|(at, disk)| (*at, *disk))
        .collect();
    let chosen = placer
        .substitutes_given(pg, placement, &out, &others)
        .get(usize::from(pos))
        .copied()
        .flatten();
    match chosen {
        Some(disk) => {
            taken.insert(pos, disk);
        }
        None => {
            taken.remove(&pos);
        }
    }
    chosen
}

/// Whether writers go around `disk` for this chunk: it failed here, or the overlay skips it, its
/// server or its datacenter.
fn is_dead(dead: &Mutex<OutSet>, view: &Placed, disk: u32) -> bool {
    let d = dead.lock().unwrap_or_else(|p| p.into_inner());
    if d.disks.contains(&disk) {
        return true;
    }
    match view.check.placer().location(disk) {
        Some((server, dc)) => d.servers.contains(&server) || d.dcs.contains(&dc),
        None => true,
    }
}

fn mark_dead(dead: &Mutex<OutSet>, disk: u32) {
    dead.lock()
        .unwrap_or_else(|p| p.into_inner())
        .disks
        .insert(disk);
}

/// One shard, or `range` of it, from any disk of `server`.
async fn ask<T: Shards>(
    t: &T,
    server: ServerId,
    key: ShardKey,
    range: Option<(u32, u32)>,
) -> Result<Bytes, String> {
    let req = GetShard {
        from: 0,
        disk: None,
        key,
        range,
    };
    match t.get(server, req).await {
        Ok((GetReply::Found(_), bytes)) => Ok(bytes),
        Ok((GetReply::Missing, _)) => Err(format!("server {server}: missing")),
        Ok((GetReply::Corrupt, _)) => Err(format!("server {server}: corrupt")),
        Ok((GetReply::Busy(b), _)) => Err(format!("server {server}: busy ({b})")),
        Err(e) => Err(format!("server {server}: {e}")),
    }
}

/// One shard (or a range of it) from the first server of its position's candidates that has
/// it intact. A server that is silent for [`HEDGE_AFTER`] does not hold up the next one.
async fn get_position<T: Shards>(
    t: &T,
    view: &Placed,
    pg: u32,
    placement: &Placement,
    chunk: &[u8; 16],
    pos: u8,
    range: Option<(u32, u32)>,
) -> (u8, Result<Bytes, String>) {
    let key = ShardKey {
        pg,
        chunk: *chunk,
        pos,
    };
    let start = |server| ask(t, server, key, range);
    let mut servers = view.first_servers(pg, placement, pos).into_iter();
    let mut inflight = FuturesUnordered::new();
    inflight.extend(servers.next().map(start));
    let mut why = Vec::new();
    loop {
        let answered = if servers.len() == 0 {
            inflight.next().await
        } else {
            match tokio::time::timeout(HEDGE_AFTER, inflight.next()).await {
                Ok(answered) => answered,
                Err(_) => {
                    inflight.extend(servers.next().map(start));
                    continue;
                }
            }
        };
        match answered {
            Some(Ok(bytes)) => return (pos, Ok(bytes)),
            Some(Err(e)) => {
                why.push(e);
                inflight.extend(servers.next().map(start));
            }
            None => return (pos, Err(why.join("; "))),
        }
    }
}

/// Whom [`gather`] asks for a position.
#[derive(Debug, Clone, Copy)]
enum Whom {
    /// The servers of its first candidates ([`get_position`]).
    First,
    /// One of the others.
    Other(ServerId),
}

async fn ask_whom<T: Shards>(
    t: &T,
    view: &Placed,
    pg: u32,
    placement: &Placement,
    chunk: &[u8; 16],
    pos: u8,
    whom: Whom,
) -> (Whom, u8, Result<Bytes, String>) {
    let answer = match whom {
        Whom::First => {
            get_position(t, view, pg, placement, chunk, pos, None)
                .await
                .1
        }
        Whom::Other(server) => {
            let key = ShardKey {
                pg,
                chunk: *chunk,
                pos,
            };
            ask(t, server, key, None).await
        }
    };
    (whom, pos, answer)
}

/// What [`gather`] found.
#[derive(Debug, Default)]
struct Gathered {
    /// The shards with their positions, each position once.
    have: Vec<(usize, Vec<u8>)>,
    /// Why a position's first servers did not give it.
    failed: Vec<String>,
    /// How many questions went to other servers.
    elsewhere: usize,
}

impl Gathered {
    fn has(&self, pos: u8) -> bool {
        self.have.iter().any(|(p, _)| *p == usize::from(pos))
    }
}

/// Shards of a chunk, until there are `enough`. One position more than that is asked at once at its first servers, and
/// another one for each that fails. When this cannot give enough any more, all other members of the map are asked for the
/// positions that failed, and when nothing comes for a while, also for those that are still open. Each server is asked
/// once for a position.
///
/// One example with three datacenters: one was dark, and a chunk was written with its two shards in the other two. It
/// serves again, and before the repair has brought them home a disk elsewhere fails. Then three shards are at home. The
/// other two can be read, but the first candidates of their positions are all in the datacenter that was dark.
async fn gather<T: Shards>(
    t: &T,
    view: &Placed,
    pg: u32,
    placement: &Placement,
    chunk: &[u8; 16],
    enough: usize,
) -> Gathered {
    let start = |pos, whom| ask_whom(t, view, pg, placement, chunk, pos, whom);
    let mut next = view.read_order(pg).into_iter();
    let mut inflight = FuturesUnordered::new();
    for pos in next.by_ref().take(enough.saturating_add(1)) {
        inflight.push(start(pos, Whom::First));
    }
    // positions whose first servers have not answered yet
    let mut open = inflight.len();
    // the questions to other servers that wait, and those to servers that are down after all the rest
    let mut others: BTreeSet<(bool, u8, ServerId)> = BTreeSet::new();
    let to_others = |pos: u8| {
        let servers = view.other_servers(pg, placement, pos).into_iter();
        servers.map(move |(down, server)| (down, pos, server))
    };
    // the positions whose questions were put there
    let mut widened: BTreeSet<u8> = BTreeSet::new();
    let mut running = 0usize;
    // how many of them may run at once; none as long as the first servers can give enough
    let mut most = 0usize;
    let mut out = Gathered::default();
    while out.have.len() < enough {
        if next.len() == 0 && out.have.len().saturating_add(open) < enough {
            most = most.max(ELSEWHERE_AT_ONCE);
        }
        while running < most {
            let Some((_, pos, server)) = others.pop_first() else {
                break;
            };
            if !out.has(pos) {
                inflight.push(start(pos, Whom::Other(server)));
                running = running.saturating_add(1);
                out.elsewhere = out.elsewhere.saturating_add(1);
            }
        }
        let more = next.len() > 0 || most == 0 || !others.is_empty();
        let answered = if more {
            match tokio::time::timeout(HEDGE_AFTER, inflight.next()).await {
                Ok(answered) => answered,
                // the ones asked are slow
                Err(_) => {
                    match next.next() {
                        Some(pos) => {
                            inflight.push(start(pos, Whom::First));
                            open = open.saturating_add(1);
                        }
                        None => {
                            most = most.saturating_add(ELSEWHERE_AT_ONCE);
                            for pos in (0..SHARDS as u8).filter(|pos| !out.has(*pos)) {
                                if widened.insert(pos) {
                                    others.extend(to_others(pos));
                                }
                            }
                        }
                    }
                    continue;
                }
            }
        } else {
            inflight.next().await
        };
        let Some((whom, pos, answer)) = answered else {
            break;
        };
        match whom {
            Whom::First => open = open.saturating_sub(1),
            Whom::Other(_) => running = running.saturating_sub(1),
        }
        match (answer, whom) {
            (Ok(bytes), _) => {
                if !out.has(pos) {
                    out.have.push((usize::from(pos), bytes.to_vec()));
                }
            }
            (Err(why), Whom::First) => {
                out.failed.push(format!("shard {pos}: {why}"));
                if widened.insert(pos) {
                    others.extend(to_others(pos));
                }
                if let Some(pos) = next.next() {
                    inflight.push(start(pos, Whom::First));
                    open = open.saturating_add(1);
                }
            }
            (Err(_), Whom::Other(_)) => {}
        }
    }
    out
}

/// Reads a whole chunk: any four of its shards ([`gather`]), checked against the chunk's BLAKE3.
pub async fn read_chunk<T: Shards>(
    t: &Arc<T>,
    view: &Placed,
    chunk: &ChunkRef,
) -> Result<Bytes, NodeError> {
    let (pg, placement) = view.placement(&chunk.id)?;
    let layout = Layout::new(DATA_SHARDS as u32, PARITY_SHARDS as u32);
    let len = chunk.len as usize;
    let found = gather(&**t, view, pg, &placement, &chunk.id, DATA_SHARDS).await;
    if found.have.len() < DATA_SHARDS {
        return Err(NodeError::Unavailable(format!(
            "chunk {}: {} of {SHARDS} shards readable ({}; {} questions to other servers)",
            azlin_proto::hex(&chunk.id),
            found.have.len(),
            found.failed.join("; "),
            found.elsewhere
        )));
    }
    if found.elsewhere > 0 {
        log::info!(target: "azlin::ingest", "chunk {}: read with the help of other servers, since its shards are not all at home", azlin_proto::hex(&chunk.id));
    }
    let have = found.have;
    if let Some(data) = decode_checked(layout, len, chunk, &have)? {
        return Ok(Bytes::from(data));
    }
    // the four did not give the chunk back: one of them is wrong although it matched its own
    // hash (a bad writer's parity). Ask for every shard and try each four of them.
    let all = gather(&**t, view, pg, &placement, &chunk.id, SHARDS).await;
    let mut all = all.have;
    all.sort_by_key(|(p, _)| *p);
    for skip in subsets(all.len()) {
        let pick: Vec<(usize, Vec<u8>)> = all
            .iter()
            .enumerate()
            .filter(|(i, _)| !skip.contains(i))
            .map(|(_, s)| s.clone())
            .collect();
        if pick.len() < DATA_SHARDS {
            continue;
        }
        if let Some(data) = decode_checked(layout, len, chunk, &pick)? {
            crate::event!(
                log::Level::Error,
                "chunk_mismatch",
                "chunk {}: a shard matched its own hash but not the chunk; read around it",
                azlin_proto::hex(&chunk.id)
            );
            return Ok(Bytes::from(data));
        }
    }
    crate::event!(
        log::Level::Error,
        "chunk_mismatch",
        "chunk {}: no four shards give the chunk its BLAKE3 back",
        azlin_proto::hex(&chunk.id)
    );
    Err(NodeError::Integrity)
}

/// The ways to leave out shards from `n` so that four or more remain: none, then each one, then
/// each pair.
fn subsets(n: usize) -> Vec<Vec<usize>> {
    let mut out = vec![Vec::new()];
    for a in 0..n {
        out.push(vec![a]);
    }
    for a in 0..n {
        for b in a + 1..n {
            out.push(vec![a, b]);
        }
    }
    out
}

/// Decodes `have` (data shards first) and checks the result against the chunk's BLAKE3; None
/// when it does not match.
fn decode_checked(
    layout: Layout,
    len: usize,
    chunk: &ChunkRef,
    have: &[(usize, Vec<u8>)],
) -> Result<Option<Vec<u8>>, NodeError> {
    let mut sorted = have.to_vec();
    sorted.sort_by_key(|(p, _)| *p);
    // the first four positions are enough: data shards first means no decoding when they are
    // all there
    sorted.truncate(DATA_SHARDS);
    let data = match ec::decode(layout, len, &sorted) {
        Ok(d) => d,
        Err(e) => {
            log::warn!(target: "azlin::ingest", "chunk {}: decode: {e}", azlin_proto::hex(&chunk.id));
            return Ok(None);
        }
    };
    if chunk.blake3 != [0; 32] && blake3::hash(&data).as_bytes() != &chunk.blake3 {
        return Ok(None);
    }
    Ok(Some(data))
}

/// Bytes `from .. from + len` of a chunk. A range inside the data shards is read from them alone,
/// each 64 KiB block checked by its disk; anything else, or a failure, reads the whole chunk.
pub async fn read_part<T: Shards>(
    t: &Arc<T>,
    view: &Placed,
    chunk: &ChunkRef,
    from: usize,
    len: usize,
) -> Result<Bytes, NodeError> {
    let whole = chunk.len as usize;
    let end = from
        .checked_add(len)
        .filter(|e| *e <= whole)
        .ok_or(NodeError::Integrity)?;
    if from == 0 && end == whole {
        return read_chunk(t, view, chunk).await;
    }
    let (Ok(off), Ok(n)) = (u32::try_from(from), u32::try_from(len)) else {
        return Err(NodeError::Integrity);
    };
    let (pg, placement) = view.placement(&chunk.id)?;
    let ranges = data_ranges(chunk.len, DATA_SHARDS as u8, off, n);
    // a range on a position that is down or drains (a slow disk) is read from the other shards
    let marks = view.position_marks(pg);
    if ranges
        .iter()
        .any(|r| marks.get(usize::from(r.pos)).is_some_and(|(s, d)| *s || *d))
    {
        return whole_then_slice(t, view, chunk, from, end).await;
    }
    let mut parts = FuturesUnordered::new();
    for (i, r) in ranges.iter().enumerate() {
        let get = get_position(
            &**t,
            view,
            pg,
            &placement,
            &chunk.id,
            r.pos,
            Some((r.offset, r.len)),
        );
        parts.push(async move { (i, get.await) });
    }
    let mut got: Vec<Option<Bytes>> = vec![None; ranges.len()];
    let mut ok = true;
    let until = tokio::time::Instant::now() + RANGE_FAST;
    loop {
        let answered = match tokio::time::timeout_at(until, parts.next()).await {
            Ok(a) => a,
            // a disk that holds the range is slow or hung: any 4 shards instead
            Err(_) => {
                ok = false;
                break;
            }
        };
        let Some((i, (_, res))) = answered else {
            break;
        };
        match (res, got.get_mut(i)) {
            (Ok(b), Some(slot)) if Some(b.len()) == ranges.get(i).map(|r| r.len as usize) => {
                *slot = Some(b)
            }
            _ => {
                ok = false;
                break;
            }
        }
    }
    drop(parts);
    if ok && got.iter().all(Option::is_some) {
        let mut out = Vec::with_capacity(len);
        for b in got.into_iter().flatten() {
            out.extend_from_slice(&b);
        }
        return Ok(Bytes::from(out));
    }
    whole_then_slice(t, view, chunk, from, end).await
}

/// Bytes `from .. end` of a chunk read whole (any 4 of its 6 shards).
async fn whole_then_slice<T: Shards>(
    t: &Arc<T>,
    view: &Placed,
    chunk: &ChunkRef,
    from: usize,
    end: usize,
) -> Result<Bytes, NodeError> {
    let all = read_chunk(t, view, chunk).await?;
    if end > all.len() {
        return Err(NodeError::Integrity);
    }
    Ok(all.slice(from..end))
}

#[cfg(test)]
#[path = "ingest_tests.rs"]
pub(crate) mod tests;

#[cfg(test)]
#[path = "ingest_elsewhere_test.rs"]
mod elsewhere;

#[cfg(test)]
#[path = "review27/ingest.rs"]
mod review27;
