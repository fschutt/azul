//! `azctl test sim --seeds N` (§16.4, D44): the deterministic simulation. A block's replication protocol
//! (one leader appending to a log, followers applying in order and catching up from the log, a write
//! acknowledged at a majority) and its data path (k+m pieces with `required = k+m-1` durable before the
//! acknowledgement, reads rebuilt from any k, scrub and repair) run on turmoil's simulated network and
//! clock with the real state machine (`MetaDb`) and the real Reed-Solomon code. Each seed is one schedule
//! of latencies, message loss, partitions, holds, follower crashes (with or without their `meta.db`) and
//! corrupted pieces; a failing seed reproduces exactly.
//!
//! Leader election is openraft's job and is covered by its own test suite, so the leader here is fixed;
//! everything above the consensus core (the ordering of conditional writes, catch-up, repair, the read
//! path under missing and corrupt pieces) is what the simulation exercises.
//!
//! What a device sees while the leader changes is in [`names`]: there the questions of `azlin/1` go to the handlers of
//! several servers ([`site`]), and the servers choose new leaders ([`group`]). What a customer gets while another one asks for more
//! than the servers can do is in [`share`].

mod group;
mod names;
mod share;
mod site;

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use azlin_proto::raft::{ChunkRef, Locator, ObjectMeta, RaftRequest, RaftResponse};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use turmoil::net::{TcpListener, TcpStream};

use super::linearizability::{self, Event, Op, Outcome};
use super::Suite;
use azinit::s3d::ec::{self, Layout};
use azinit::s3d::meta::db::MetaDb;

const PORT: u16 = 7000;
const BUCKET: &str = "sim";
const RPC_TIMEOUT: Duration = Duration::from_millis(800);

#[derive(Debug, Clone)]
pub struct SimOpts {
    pub seeds: u64,
    pub start_seed: u64,
    pub ops: usize,
    pub clients: usize,
    pub k: u32,
    pub m: u32,
    pub verbose: bool,
}

impl Default for SimOpts {
    fn default() -> Self {
        SimOpts {
            seeds: 20,
            start_seed: 1,
            ops: 60,
            clients: 3,
            k: 2,
            m: 1,
            verbose: false,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
enum Msg {
    Put {
        key: String,
        body: Vec<u8>,
        if_match: Option<String>,
        if_none_match: bool,
    },
    Get {
        key: String,
    },
    Delete {
        key: String,
    },
    Written {
        etag: String,
    },
    PreconditionFailed,
    NotFound,
    Body(Vec<u8>),
    Deleted,
    Unavailable(String),
    /// The leader's state machine answered the commit with something other than its result
    /// (`RaftResponse::Error`, a wrong variant): a fault of the code under test, never an outage.
    ApplyError(String),
    Append {
        entries: Vec<(u64, RaftRequest)>,
    },
    Ack {
        applied: u64,
    },
    PutPiece {
        chunk: [u8; 16],
        piece: usize,
        data: Vec<u8>,
    },
    GetPiece {
        chunk: [u8; 16],
    },
    Piece(Option<(usize, Vec<u8>)>),
    Catchup {
        from: u64,
    },
    Entries(Vec<(u64, RaftRequest)>),
    /// The leader's snapshot of its `meta.db` at `index`: what a follower that needs entries the
    /// leader compacted away installs before it catches up from the log.
    Snapshot {
        index: u64,
        db: Vec<u8>,
    },
    Repair,
    Status,
    Applied {
        applied: u64,
        missing: i64,
        objects: Vec<(String, String, u64)>,
    },
    Ok,
}

struct Host {
    slot: usize,
    layout: Layout,
    pieces: Mutex<HashMap<[u8; 16], (usize, Vec<u8>)>>,
    db: Mutex<Option<MetaDb>>,
    applied: AtomicU64,
    /// The leader's log after its last compaction (the leader is fixed): entries above
    /// `purged`, the ones before are in `snapshot`.
    log: Mutex<Vec<(u64, RaftRequest)>>,
    /// The last index the leader's log no longer holds.
    purged: AtomicU64,
    /// The leader's snapshot of `meta.db` (its index, the file's bytes), as a node keeps one
    /// when it compacts its log: a follower that lost its `meta.db` starts from it.
    snapshot: Mutex<Option<(u64, Vec<u8>)>>,
    /// The file this host's `meta.db` lives in once it installed a snapshot.
    db_file: Mutex<Option<std::path::PathBuf>>,
    chunk_seq: AtomicU64,
    /// Set by the nemesis: the next restart loses `meta.db`.
    lose_meta: AtomicBool,
}

impl Host {
    fn new(slot: usize, layout: Layout) -> Host {
        Host {
            slot,
            layout,
            pieces: Mutex::new(HashMap::new()),
            db: Mutex::new(Some(MetaDb::open_memory().expect("memory db"))),
            applied: AtomicU64::new(0),
            log: Mutex::new(Vec::new()),
            purged: AtomicU64::new(0),
            snapshot: Mutex::new(None),
            db_file: Mutex::new(None),
            chunk_seq: AtomicU64::new(0),
            lose_meta: AtomicBool::new(false),
        }
    }

    fn is_leader(&self) -> bool {
        self.slot == 0
    }

    fn with_db<T>(&self, f: impl FnOnce(&mut MetaDb) -> T) -> T {
        let mut g = self.db.lock().expect("lock");
        let db = g.get_or_insert_with(|| MetaDb::open_memory().expect("memory db"));
        f(db)
    }

    fn apply(&self, index: u64, req: &RaftRequest) -> RaftResponse {
        let r = self.with_db(|db| {
            let tx = db.conn.transaction().expect("tx");
            let r = MetaDb::apply_logged(&tx, index, None, req, &db.checker)
                .unwrap_or_else(|e| RaftResponse::Error(e.to_string()));
            tx.commit().expect("commit");
            r
        });
        self.applied.store(index, Ordering::SeqCst);
        r
    }

    fn apply_in_order(&self, entries: Vec<(u64, RaftRequest)>) -> Option<u64> {
        for (i, req) in entries {
            let applied = self.applied.load(Ordering::SeqCst);
            if i <= applied {
                continue;
            }
            if i != applied + 1 {
                return Some(applied + 1);
            }
            self.apply(i, &req);
        }
        None
    }

    fn restart(&self) {
        if self.lose_meta.swap(false, Ordering::SeqCst) {
            *self.db.lock().expect("lock") = None;
            self.applied.store(0, Ordering::SeqCst);
        }
    }

    /// A file of its own under the system's temporary directory.
    fn temp_file(&self, what: &str) -> std::path::PathBuf {
        let mut id = [0u8; 8];
        azlin_proto::random_bytes(&mut id);
        std::env::temp_dir().join(format!(
            "azlin-sim-{}-{what}-{}.db",
            self.slot,
            azlin_proto::hex(&id)
        ))
    }

    /// The leader compacts its log as a node does: a snapshot of `meta.db` at `index` (applied
    /// here), and the log keeps only the last [`LOG_KEEP`] entries.
    fn compact(&self, log: &mut Vec<(u64, RaftRequest)>, index: u64) {
        let file = self.temp_file("snap");
        let bytes = self
            .with_db(|db| db.vacuum_into(&file))
            .ok()
            .and_then(|()| std::fs::read(&file).ok());
        let _ = std::fs::remove_file(&file);
        let Some(bytes) = bytes else { return };
        *self.snapshot.lock().expect("lock") = Some((index, bytes));
        let purged = index.saturating_sub(LOG_KEEP);
        log.retain(|(i, _)| *i > purged);
        self.purged.store(purged, Ordering::SeqCst);
    }

    /// Installs the leader's snapshot at `index`: this host's `meta.db` is it from now on.
    fn install(&self, index: u64, bytes: &[u8]) -> std::io::Result<()> {
        let file = self.temp_file("meta");
        std::fs::write(&file, bytes)?;
        let db = MetaDb::open(&file).map_err(std::io::Error::other)?;
        *self.db.lock().expect("lock") = Some(db);
        self.applied.store(index, Ordering::SeqCst);
        if let Some(old) = self.db_file.lock().expect("lock").replace(file) {
            let _ = std::fs::remove_file(old);
        }
        Ok(())
    }

    /// The answer to a follower that catches up from `from`: the log's entries from it, or the
    /// snapshot when the log no longer holds `from`.
    fn catchup_answer(&self, from: u64) -> Msg {
        if from <= self.purged.load(Ordering::SeqCst) {
            if let Some((index, db)) = self.snapshot.lock().expect("lock").clone() {
                return Msg::Snapshot { index, db };
            }
        }
        let log = self.log.lock().expect("lock");
        Msg::Entries(
            log.iter()
                .filter(|(i, _)| *i >= from)
                .take(256)
                .cloned()
                .collect(),
        )
    }

    /// Takes a catch-up answer: a snapshot installs, entries apply in order.
    fn take_catchup(&self, m: Msg) {
        match m {
            Msg::Snapshot { index, db } => {
                if index > self.applied.load(Ordering::SeqCst) {
                    let _ = self.install(index, &db);
                }
            }
            Msg::Entries(es) => {
                self.apply_in_order(es);
            }
            _ => {}
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        if let Some(f) = self.db_file.lock().expect("lock").take() {
            let _ = std::fs::remove_file(f);
        }
    }
}

/// The entries the leader's log keeps past its snapshot, as a node keeps a window of its log.
const LOG_KEEP: u64 = 32;
/// The leader compacts once its log holds this many entries.
const COMPACT_AT: usize = 64;

fn name(slot: usize) -> String {
    format!("n{}", slot + 1)
}

async fn write_frame(s: &mut TcpStream, m: &Msg) -> std::io::Result<()> {
    let b = postcard::to_allocvec(m).map_err(std::io::Error::other)?;
    s.write_all(&(b.len() as u32).to_be_bytes()).await?;
    s.write_all(&b).await
}

async fn read_frame(s: &mut TcpStream) -> std::io::Result<Msg> {
    let mut len = [0u8; 4];
    s.read_exact(&mut len).await?;
    let mut b = vec![0u8; u32::from_be_bytes(len) as usize];
    s.read_exact(&mut b).await?;
    postcard::from_bytes(&b).map_err(std::io::Error::other)
}

async fn call(host: &str, m: &Msg) -> std::io::Result<Msg> {
    call_with(host, m, RPC_TIMEOUT).await
}

async fn call_with(host: &str, m: &Msg, timeout: Duration) -> std::io::Result<Msg> {
    tokio::time::timeout(timeout, async {
        let mut s = TcpStream::connect((host, PORT)).await?;
        write_frame(&mut s, m).await?;
        read_frame(&mut s).await
    })
    .await
    .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "rpc timeout"))?
}

fn locator(data: &[u8]) -> Locator {
    Locator {
        disk: "sim".into(),
        volume: 0,
        offset: 0,
        len: data.len() as u32,
        blake3: *blake3::hash(data).as_bytes(),
    }
}

async fn serve(h: Arc<Host>) -> turmoil::Result {
    h.restart();
    let listener = TcpListener::bind(("0.0.0.0", PORT)).await?;
    let h2 = h.clone();
    if h.is_leader() {
        tokio::spawn(async move { repair_loop(h2).await });
    } else {
        tokio::spawn(async move { catchup_loop(h2).await });
    }
    loop {
        let (mut stream, _) = listener.accept().await?;
        let h = h.clone();
        tokio::spawn(async move {
            if let Ok(m) = read_frame(&mut stream).await {
                let reply = handle(&h, m).await;
                let _ = write_frame(&mut stream, &reply).await;
            }
        });
    }
}

/// The leader repairs continuously, as the real repair worker does (a stripe acknowledged with k+m-1
/// pieces stays degraded only until the missing piece is rebuilt).
async fn repair_loop(h: Arc<Host>) {
    loop {
        tokio::time::sleep(Duration::from_millis(400)).await;
        let _ = repair_pass(&h).await;
    }
}

/// Followers pull what they missed from the leader's log (the simulation's AppendEntries retry).
async fn catchup_loop(h: Arc<Host>) {
    loop {
        tokio::time::sleep(Duration::from_millis(300)).await;
        let from = h.applied.load(Ordering::SeqCst) + 1;
        if let Ok(m) = call(&name(0), &Msg::Catchup { from }).await {
            h.take_catchup(m);
        }
    }
}

async fn handle(h: &Arc<Host>, m: Msg) -> Msg {
    match m {
        Msg::Put {
            key,
            body,
            if_match,
            if_none_match,
        } => {
            if !h.is_leader() {
                return Msg::Unavailable("not leader".into());
            }
            leader_put(h, key, body, if_match, if_none_match).await
        }
        Msg::Delete { key } => {
            if !h.is_leader() {
                return Msg::Unavailable("not leader".into());
            }
            let at = turmoil::elapsed().as_secs() as i64;
            match leader_commit(
                h,
                RaftRequest::Delete {
                    bucket: BUCKET.into(),
                    key,
                    at,
                    if_match: None,
                },
            )
            .await
            {
                Ok(RaftResponse::Deleted { .. }) => Msg::Deleted,
                Ok(RaftResponse::PreconditionFailed) => Msg::PreconditionFailed,
                Ok(r) => Msg::ApplyError(format!("{r:?}")),
                Err(e) => Msg::Unavailable(e),
            }
        }
        Msg::Get { key } => get(h, &key).await,
        Msg::Append { entries } => {
            let gap = h.apply_in_order(entries);
            if let Some(from) = gap {
                if let Ok(m) = call(&name(0), &Msg::Catchup { from }).await {
                    h.take_catchup(m);
                }
            }
            Msg::Ack {
                applied: h.applied.load(Ordering::SeqCst),
            }
        }
        Msg::PutPiece { chunk, piece, data } => {
            h.pieces.lock().expect("lock").insert(chunk, (piece, data));
            Msg::Ok
        }
        Msg::GetPiece { chunk } => Msg::Piece(h.pieces.lock().expect("lock").get(&chunk).cloned()),
        Msg::Catchup { from } => h.catchup_answer(from),
        Msg::Repair => {
            if !h.is_leader() {
                return Msg::Unavailable("not leader".into());
            }
            match repair_pass(h).await {
                Ok(()) => Msg::Ok,
                Err(e) => Msg::Unavailable(e),
            }
        }
        Msg::Status => {
            let (missing, objects) = h.with_db(|db| {
                let missing = match db.missing_count(None) {
                    azlin_proto::outcome::Read::Found(n) => n,
                    // unread: unknown, as the node reports it (K5-2)
                    azlin_proto::outcome::Read::Absent | azlin_proto::outcome::Read::Failed(_) => {
                        azlin_proto::control::MISSING_UNKNOWN
                    }
                };
                // a listing that failed is no answer (it was an empty one, which every node's
                // agreed with)
                let objects = db.list(BUCKET, "", None, None, 1000).map(|l| {
                    l.entries
                        .into_iter()
                        .map(|e| (e.key, e.etag, e.size.get()))
                        .collect::<Vec<_>>()
                });
                (missing, objects)
            });
            match objects {
                Ok(objects) => Msg::Applied {
                    applied: h.applied.load(Ordering::SeqCst),
                    missing,
                    objects,
                },
                Err(e) => Msg::Unavailable(format!("the listing: {e}")),
            }
        }
        _ => Msg::Unavailable("bad request".into()),
    }
}

/// The leader appends, applies and replicates; the write is acknowledged at a majority (the leader counts).
/// The leader's own half of a commit: `req` goes in its log at the next index and is applied,
/// and the log is compacted behind a snapshot once it holds [`COMPACT_AT`] entries, as a node's
/// is. The index and the answer.
fn leader_append(h: &Host, req: &RaftRequest) -> (u64, RaftResponse) {
    let mut log = h.log.lock().expect("lock");
    let index = log
        .last()
        .map_or(h.purged.load(Ordering::SeqCst), |(i, _)| *i)
        + 1;
    log.push((index, req.clone()));
    let resp = h.apply(index, req);
    if log.len() >= COMPACT_AT {
        h.compact(&mut log, index);
    }
    (index, resp)
}

async fn leader_commit(h: &Arc<Host>, req: RaftRequest) -> Result<RaftResponse, String> {
    let (index, resp) = leader_append(h, &req);
    let n = h.layout.n();
    let majority = n / 2 + 1;
    let mut acks = 1;
    let mut futs = Vec::new();
    for slot in 1..n {
        let req = req.clone();
        futs.push(async move {
            matches!(
                call(
                    &name(slot),
                    &Msg::Append {
                        entries: vec![(index, req)]
                    }
                )
                .await,
                Ok(Msg::Ack { .. })
            )
        });
    }
    for ok in futures::future::join_all(futs).await {
        if ok {
            acks += 1;
        }
    }
    if acks < majority {
        return Err(format!("no majority ({acks} of {n})"));
    }
    Ok(resp)
}

async fn leader_put(
    h: &Arc<Host>,
    key: String,
    body: Vec<u8>,
    if_match: Option<String>,
    if_none_match: bool,
) -> Msg {
    let layout = h.layout;
    let seq = h.chunk_seq.fetch_add(1, Ordering::SeqCst);
    let mut id = [0u8; 16];
    id.copy_from_slice(&blake3::hash(&seq.to_be_bytes()).as_bytes()[..16]);
    let rot = (seq % layout.n() as u64) as u8;
    let pieces = match ec::encode(layout, &body) {
        Ok(p) => p,
        Err(e) => return Msg::Unavailable(e.to_string()),
    };
    let piece_len = pieces[0].len() as u32;
    let mut locs: Vec<Option<Locator>> = vec![None; layout.n()];
    let mut futs = Vec::new();
    for (j, data) in pieces.into_iter().enumerate() {
        let slot = (j + rot as usize) % layout.n();
        let loc = locator(&data);
        if slot == h.slot {
            h.pieces.lock().expect("lock").insert(id, (j, data));
            locs[slot] = Some(loc);
            continue;
        }
        futs.push(async move {
            (
                slot,
                loc,
                matches!(
                    call(
                        &name(slot),
                        &Msg::PutPiece {
                            chunk: id,
                            piece: j,
                            data
                        }
                    )
                    .await,
                    Ok(Msg::Ok)
                ),
            )
        });
    }
    for (slot, loc, ok) in futures::future::join_all(futs).await {
        if ok {
            locs[slot] = Some(loc);
        }
    }
    let present = locs.iter().filter(|l| l.is_some()).count();
    if present < layout.required() {
        return Msg::Unavailable(format!("only {present} of {} pieces written", layout.n()));
    }
    let meta = ObjectMeta {
        size: azlin_proto::units::ByteSize::new(body.len() as u64),
        etag: azinit::util::md5_hex(&body),
        created_at: turmoil::elapsed().as_secs() as i64,
        chunks: vec![ChunkRef {
            id,
            len: body.len() as u32,
            piece_len,
            rot,
            pieces: locs,
            blake3: [0; 32],
            epoch: 0,
        }],
        ..Default::default()
    };
    match leader_commit(
        h,
        RaftRequest::Put {
            bucket: BUCKET.into(),
            key,
            meta,
            if_match,
            if_none_match_any: if_none_match,
            // the simulated bucket has room for everything the simulation writes
            quota: azlin_proto::raft::QuotaCheck::Enforce(azlin_proto::raft::StoredBytes(u64::MAX)),
        },
    )
    .await
    {
        Ok(RaftResponse::Written { etag, .. }) => Msg::Written { etag },
        Ok(RaftResponse::PreconditionFailed) => Msg::PreconditionFailed,
        Ok(r) => Msg::ApplyError(format!("{r:?}")),
        Err(e) => Msg::Unavailable(e),
    }
}

/// Fetches the pieces of a chunk from every slot that has one, verifying each against its locator.
async fn fetch_pieces(h: &Arc<Host>, chunk: &ChunkRef) -> Vec<(usize, Vec<u8>)> {
    let mut futs = Vec::new();
    for (slot, loc) in chunk.pieces.iter().enumerate() {
        let Some(loc) = loc.clone() else { continue };
        let id = chunk.id;
        let want = chunk.piece_for_slot(slot);
        let local = if slot == h.slot {
            h.pieces.lock().expect("lock").get(&id).cloned()
        } else {
            None
        };
        futs.push(async move {
            let got = match local {
                Some(p) => Some(p),
                None => match call(&name(slot), &Msg::GetPiece { chunk: id }).await {
                    Ok(Msg::Piece(p)) => p,
                    _ => None,
                },
            };
            let (idx, data) = got?;
            (idx == want && blake3::hash(&data).as_bytes() == &loc.blake3).then_some((idx, data))
        });
    }
    futures::future::join_all(futs)
        .await
        .into_iter()
        .flatten()
        .collect()
}

async fn get(h: &Arc<Host>, key: &str) -> Msg {
    let meta = match h.with_db(|db| db.object(BUCKET, key, false)) {
        Ok(Some(m)) => m,
        Ok(None) => return Msg::NotFound,
        Err(e) => return Msg::Unavailable(e.to_string()),
    };
    let mut out = Vec::with_capacity(meta.size.to_usize());
    for chunk in &meta.chunks {
        let have = fetch_pieces(h, chunk).await;
        match ec::decode(h.layout, chunk.len as usize, &have) {
            Ok(b) => out.extend_from_slice(&b),
            Err(e) => return Msg::Unavailable(format!("integrity: {e}")),
        }
    }
    Msg::Body(out)
}

/// The leader's scrub and repair: every chunk's pieces are fetched and verified; missing or corrupt ones
/// are rebuilt from any k, written to their slot and recorded through the log (`PieceRelocated`).
async fn repair_pass(h: &Arc<Host>) -> Result<(), String> {
    let mut after: Option<[u8; 16]> = None;
    loop {
        let chunks = h
            .with_db(|db| db.all_chunks(64, after.as_ref()))
            .map_err(|e| e.to_string())?;
        let Some(last) = chunks.last() else {
            return Ok(());
        };
        after = Some(last.id);
        for chunk in chunks {
            let have = fetch_pieces(h, &chunk).await;
            let good: Vec<usize> = have.iter().map(|(i, _)| chunk.slot_for_piece(*i)).collect();
            let bad: Vec<usize> = (0..chunk.pieces.len())
                .filter(|s| !good.contains(s))
                .collect();
            if bad.is_empty() {
                continue;
            }
            if have.len() < h.layout.k {
                return Err(format!(
                    "chunk {} unrecoverable: {} of {} pieces",
                    azlin_proto::hex(&chunk.id),
                    have.len(),
                    chunk.pieces.len()
                ));
            }
            for slot in bad {
                let want = chunk.piece_for_slot(slot);
                let data = ec::rebuild_piece(h.layout, chunk.len as usize, &have, want)
                    .map_err(|e| e.to_string())?;
                let loc = locator(&data);
                let stored = if slot == h.slot {
                    h.pieces
                        .lock()
                        .expect("lock")
                        .insert(chunk.id, (want, data));
                    true
                } else {
                    matches!(
                        call(
                            &name(slot),
                            &Msg::PutPiece {
                                chunk: chunk.id,
                                piece: want,
                                data
                            }
                        )
                        .await,
                        Ok(Msg::Ok)
                    )
                };
                if !stored {
                    return Err(format!("slot {slot} unreachable during repair"));
                }
                leader_commit(
                    h,
                    RaftRequest::PieceRelocated {
                        chunk_id: chunk.id,
                        slot: slot as u32,
                        locator: Some(loc),
                    },
                )
                .await?;
            }
        }
    }
}

// ---- the workload and the nemesis -----------------------------------------------------------------------

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
}

#[derive(Default)]
struct Ledger {
    acked: Mutex<BTreeMap<String, Vec<u8>>>,
    /// The CAS history per hot key (the checker models one register at a time).
    history: Mutex<HashMap<String, Vec<Event>>>,
    ops: AtomicU64,
    unknown: AtomicU64,
    wrong_bytes: AtomicU64,
    /// Commits the state machine answered with an error ([`Msg::ApplyError`]): counted as
    /// unknown before, so a seed whose every write failed to apply passed.
    apply_errors: Mutex<Vec<String>>,
}

impl Ledger {
    /// Notes an answer that is a fault of the code under test.
    fn apply_error<E>(&self, m: &Result<Msg, E>) {
        if let Ok(Msg::ApplyError(e)) = m {
            self.apply_errors.lock().expect("lock").push(e.clone());
        }
    }
}

async fn worker(w: usize, nodes: usize, seed: u64, ops: usize, ledger: Arc<Ledger>) {
    let mut rng = Rng(seed ^ (0x9E37_79B9_7F4A_7C15u64.wrapping_mul(w as u64 + 1)));
    let leader = name(0);
    let mut mine: Vec<String> = Vec::new();
    for n in 0..ops {
        let roll = rng.below(100);
        if roll < 45 || mine.is_empty() {
            let key = format!("w{w}/{n:04}");
            let size = 1 + rng.below(6000) as usize;
            let body: Vec<u8> = (0..size)
                .map(|i| (i as u64 ^ rng.0 ^ n as u64) as u8)
                .collect();
            let put = call(
                &leader,
                &Msg::Put {
                    key: key.clone(),
                    body: body.clone(),
                    if_match: None,
                    if_none_match: false,
                },
            )
            .await;
            ledger.apply_error(&put);
            match put {
                Ok(Msg::Written { .. }) => {
                    ledger.acked.lock().expect("lock").insert(key.clone(), body);
                    mine.push(key);
                }
                _ => {
                    ledger.unknown.fetch_add(1, Ordering::Relaxed);
                }
            }
        } else if roll < 70 {
            let key = mine[rng.below(mine.len() as u64) as usize].clone();
            let slot = rng.below(nodes as u64) as usize; // reads go to any node
            match call(&name(slot), &Msg::Get { key: key.clone() }).await {
                Ok(Msg::Body(b)) => {
                    let want = ledger.acked.lock().expect("lock").get(&key).cloned();
                    if let Some(want) = want {
                        if want != b {
                            ledger.wrong_bytes.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                }
                _ => {
                    ledger.unknown.fetch_add(1, Ordering::Relaxed);
                }
            }
        } else if roll < 80 {
            // a delete whose answer was lost may still have applied (or apply later): the key leaves the
            // ledger either way, so I1 only covers writes whose fate the client knows
            let key = mine[rng.below(mine.len() as u64) as usize].clone();
            let del = call(&leader, &Msg::Delete { key: key.clone() }).await;
            ledger.apply_error(&del);
            if !matches!(del, Ok(Msg::Deleted)) {
                ledger.unknown.fetch_add(1, Ordering::Relaxed);
            }
            ledger.acked.lock().expect("lock").remove(&key);
            mine.retain(|k| k != &key);
        } else {
            // CAS on a hot key: read the ETag, then a conditional PUT; the history goes to the checker
            let hot = format!("hot/{}", rng.below(2));
            let t0 = turmoil::elapsed().as_nanos();
            let expect = match call(&leader, &Msg::Get { key: hot.clone() }).await {
                Ok(Msg::Body(b)) => Some(azinit::util::md5_hex(&b)),
                Ok(Msg::NotFound) => None,
                _ => continue,
            };
            let t1 = turmoil::elapsed().as_nanos();
            ledger
                .history
                .lock()
                .expect("lock")
                .entry(hot.clone())
                .or_default()
                .push(Event {
                    client: w,
                    op: Op::Read,
                    start: t0,
                    end: t1,
                    outcome: Outcome::Ok(expect.clone()),
                    etag: None,
                });
            let value = format!("w{w}-n{n}");
            let t2 = turmoil::elapsed().as_nanos();
            let r = call(
                &leader,
                &Msg::Put {
                    key: hot.clone(),
                    body: value.clone().into_bytes(),
                    if_match: expect.clone(),
                    if_none_match: expect.is_none(),
                },
            )
            .await;
            let t3 = turmoil::elapsed().as_nanos();
            ledger.apply_error(&r);
            // the ETag is the body's MD5, so even an unanswered CAS has a known ETag if it applied
            let (outcome, etag) = match r {
                Ok(Msg::Written { etag }) => (Outcome::Ok(Some(etag.clone())), Some(etag)),
                Ok(Msg::PreconditionFailed) => (Outcome::Failed, None),
                _ => (
                    Outcome::Unknown,
                    Some(azinit::util::md5_hex(value.as_bytes())),
                ),
            };
            ledger
                .history
                .lock()
                .expect("lock")
                .entry(hot)
                .or_default()
                .push(Event {
                    client: w,
                    op: Op::Cas { expect, value },
                    start: t2,
                    end: t3,
                    outcome,
                    etag,
                });
        }
        ledger.ops.fetch_add(1, Ordering::Relaxed);
        tokio::time::sleep(Duration::from_millis(5 + rng.below(40))).await;
    }
}

#[derive(Debug, Clone)]
enum Fault {
    ClientCut(u64),
    FollowerCut(usize, u64),
    Hold(usize, u64),
    Bounce(usize, bool),
    Corrupt(usize),
    Loss(f64, u64),
}

fn schedule(seed: u64, n: usize, total_ms: u64) -> Vec<(u64, Fault)> {
    let mut rng = Rng(seed.wrapping_mul(0x2545_F491_4F6C_DD1D) | 1);
    let mut out = Vec::new();
    let mut t = 200 + rng.below(400);
    while t < total_ms {
        let follower = 1 + rng.below(n as u64 - 1) as usize;
        let f = match rng.below(6) {
            0 => Fault::ClientCut(200 + rng.below(800)),
            1 => Fault::FollowerCut(follower, 300 + rng.below(2000)),
            2 => Fault::Hold(follower, 100 + rng.below(600)),
            3 => Fault::Bounce(follower, rng.below(2) == 0),
            4 => Fault::Corrupt(follower),
            _ => Fault::Loss(0.02 + rng.below(8) as f64 / 100.0, 500 + rng.below(1500)),
        };
        out.push((t, f));
        t += 300 + rng.below(1200);
    }
    out
}

#[derive(Debug, Default, Serialize)]
pub struct SeedReport {
    pub seed: u64,
    pub ops: u64,
    pub acked: usize,
    pub unknown: u64,
    pub faults: usize,
    pub ok: bool,
    pub problems: Vec<String>,
}

/// Runs one seed to completion and checks the invariants.
pub fn run_seed(seed: u64, o: &SimOpts) -> SeedReport {
    let layout = Layout::new(o.k, o.m);
    let n = layout.n();
    let mut sim = turmoil::Builder::new()
        .simulation_duration(Duration::from_secs(600))
        .min_message_latency(Duration::from_millis(1))
        .max_message_latency(Duration::from_millis(15))
        .rng_seed(seed)
        .build();
    let hosts: Vec<Arc<Host>> = (0..n).map(|s| Arc::new(Host::new(s, layout))).collect();
    for h in &hosts {
        let h = h.clone();
        sim.host(name(h.slot), move || serve(h.clone()));
    }
    let ledger = Arc::new(Ledger::default());
    let workload_done = Arc::new(AtomicBool::new(false));
    let healed = Arc::new(AtomicBool::new(false));
    let result: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    {
        let ledger = ledger.clone();
        let workload_done = workload_done.clone();
        let healed = healed.clone();
        let result = result.clone();
        let (ops, clients) = (o.ops, o.clients);
        sim.client("c1", async move {
            let mut hs = Vec::new();
            for w in 0..clients {
                hs.push(tokio::spawn(worker(w, n, seed, ops, ledger.clone())));
            }
            for h in hs {
                let _ = h.await;
            }
            workload_done.store(true, Ordering::SeqCst);
            while !healed.load(Ordering::SeqCst) {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            let mut problems = Vec::new();
            // repair (the leader scrubs every chunk and rebuilds what is missing or corrupt)
            let mut repaired = false;
            for _ in 0..20 {
                match call_with(&name(0), &Msg::Repair, Duration::from_secs(60)).await {
                    Ok(Msg::Ok) => {
                        repaired = true;
                        break;
                    }
                    other => {
                        problems.push(format!("repair: {other:?}"));
                        tokio::time::sleep(Duration::from_millis(200)).await;
                    }
                }
            }
            if repaired {
                problems.clear();
            }
            // every node catches up (I5)
            let mut statuses = Vec::new();
            for _ in 0..100 {
                statuses.clear();
                for s in 0..n {
                    if let Ok(Msg::Applied {
                        applied,
                        missing,
                        objects,
                    }) = call(&name(s), &Msg::Status).await
                    {
                        statuses.push((applied, missing, objects));
                    }
                }
                let leader_applied = statuses.first().map(|s| s.0).unwrap_or(0);
                if statuses.len() == n && statuses.iter().all(|s| s.0 == leader_applied && s.1 == 0)
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            if statuses.len() != n {
                problems.push(format!("only {} of {n} nodes answered", statuses.len()));
            }
            if let Some(first) = statuses.first() {
                for (i, s) in statuses.iter().enumerate() {
                    if s.0 != first.0 {
                        problems.push(format!(
                            "n{}: applied {} vs leader {} (I5)",
                            i + 1,
                            s.0,
                            first.0
                        ));
                    }
                    if s.1 != 0 {
                        problems.push(format!(
                            "n{}: {} missing pieces after repair (I5)",
                            i + 1,
                            s.1
                        ));
                    }
                    if s.2 != first.2 {
                        problems.push(format!("n{}: listing differs from the leader (I4)", i + 1));
                    }
                }
            }
            // every acknowledged write reads back with the same bytes from every node (I1, I2)
            let acked: Vec<(String, Vec<u8>)> = ledger
                .acked
                .lock()
                .expect("lock")
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            for (key, body) in &acked {
                for s in 0..n {
                    match call(&name(s), &Msg::Get { key: key.clone() }).await {
                        Ok(Msg::Body(b)) if &b == body => {}
                        Ok(Msg::Body(_)) => {
                            problems.push(format!("n{}: {key}: wrong bytes (I2)", s + 1))
                        }
                        other => problems.push(format!("n{}: {key}: {other:?} (I1)", s + 1)),
                    }
                }
            }
            if ledger.wrong_bytes.load(Ordering::Relaxed) > 0 {
                problems.push(format!(
                    "{} reads returned wrong bytes during the run (I2)",
                    ledger.wrong_bytes.load(Ordering::Relaxed)
                ));
            }
            // single-key linearizability of the hot keys (I3)
            let history = ledger.history.lock().expect("lock").clone();
            for (hot, h) in &history {
                if let Err(e) = linearizability::check(h, None) {
                    problems.push(format!("{hot}: linearizability: {e} (I3)"));
                }
            }
            problems.extend(seed_problems(
                acked.len(),
                &history,
                &ledger.apply_errors.lock().expect("lock"),
            ));
            *result.lock().expect("lock") = problems;
            Ok(())
        });
    }
    let faults = schedule(seed, n, 20_000);
    let mut fi = 0;
    let mut pending_release: Vec<(Duration, Fault)> = Vec::new();
    let mut nemesis_done = false;
    loop {
        match sim.step() {
            Ok(true) => break,
            Ok(false) => {}
            Err(e) => {
                return SeedReport {
                    seed,
                    ok: false,
                    problems: vec![format!("simulation error: {e}")],
                    ..Default::default()
                };
            }
        }
        let now = sim.elapsed();
        if workload_done.load(Ordering::SeqCst) && !nemesis_done {
            for (_, f) in pending_release.drain(..) {
                undo(&mut sim, &f, n);
            }
            sim.set_fail_rate(0.0);
            nemesis_done = true;
            // give the followers a moment to catch up before the client checks
            healed.store(true, Ordering::SeqCst);
            continue;
        }
        if nemesis_done {
            continue;
        }
        let mut still = Vec::new();
        for (at, f) in pending_release.drain(..) {
            if now >= at {
                undo(&mut sim, &f, n);
            } else {
                still.push((at, f));
            }
        }
        pending_release = still;
        while fi < faults.len() && now >= Duration::from_millis(faults[fi].0) {
            let f = faults[fi].1.clone();
            fi += 1;
            match &f {
                Fault::ClientCut(ms) => {
                    sim.partition("c1", name(0));
                    pending_release.push((now + Duration::from_millis(*ms), f));
                }
                Fault::FollowerCut(s, ms) => {
                    sim.partition(name(0), name(*s));
                    pending_release.push((now + Duration::from_millis(*ms), f));
                }
                Fault::Hold(s, ms) => {
                    sim.hold(name(0), name(*s));
                    pending_release.push((now + Duration::from_millis(*ms), f));
                }
                Fault::Bounce(s, lose_meta) => {
                    hosts[*s].lose_meta.store(*lose_meta, Ordering::SeqCst);
                    sim.bounce(name(*s));
                }
                Fault::Corrupt(s) => {
                    // a bit flip on a healthy stripe (a corrupt piece on an already degraded stripe is the
                    // double fault of §16.4: an integrity error is the right answer there, so it is not
                    // what this fault injects)
                    let healthy: Vec<[u8; 16]> = {
                        let p = hosts[*s].pieces.lock().expect("lock");
                        let ids: Vec<[u8; 16]> = p.keys().copied().collect();
                        hosts[0].with_db(|db| {
                            ids.into_iter()
                                .filter(|id| {
                                    matches!(
                                        db.chunk(id),
                                        azlin_proto::outcome::Read::Found(c) if c.present() == n
                                    )
                                })
                                .collect()
                        })
                    };
                    if let Some(id) = healthy.first() {
                        let mut p = hosts[*s].pieces.lock().expect("lock");
                        if let Some((_, data)) = p.get_mut(id) {
                            if let Some(b) = data.first_mut() {
                                *b ^= 0x5a;
                            }
                        }
                    }
                }
                Fault::Loss(rate, ms) => {
                    sim.set_fail_rate(*rate);
                    pending_release.push((now + Duration::from_millis(*ms), f));
                }
            }
        }
    }
    let problems = result.lock().expect("lock").clone();
    let acked = ledger.acked.lock().expect("lock").len();
    SeedReport {
        seed,
        ops: ledger.ops.load(Ordering::Relaxed),
        acked,
        unknown: ledger.unknown.load(Ordering::Relaxed),
        faults: faults.len(),
        ok: problems.is_empty(),
        problems,
    }
}

/// What makes a seed fail besides the invariants: a commit the state machine answered with an
/// error, nothing acknowledged at all, or a hot key without one applied CAS (its history then
/// proves nothing) (TESTREVIEW27 a_seed_whose_applies_error_fails).
fn seed_problems(
    acked: usize,
    history: &HashMap<String, Vec<Event>>,
    apply_errors: &[String],
) -> Vec<String> {
    let mut out = Vec::new();
    if !apply_errors.is_empty() {
        out.push(format!(
            "{} commits the state machine answered with an error: {:?}",
            apply_errors.len(),
            apply_errors.iter().take(3).collect::<Vec<_>>()
        ));
    }
    if acked == 0 {
        out.push("nothing was acknowledged: the invariants judged nothing".into());
    }
    let hot: Vec<&String> = history.keys().collect();
    if hot.is_empty() {
        out.push("no CAS history: I3 judged nothing".into());
    }
    for (key, h) in history {
        let applied = h
            .iter()
            .any(|e| matches!(e.op, Op::Cas { .. }) && matches!(e.outcome, Outcome::Ok(_)));
        if !applied {
            out.push(format!("{key}: no CAS applied (I3 judged nothing)"));
        }
    }
    out
}

fn undo(sim: &mut turmoil::Sim<'_>, f: &Fault, _n: usize) {
    match f {
        Fault::ClientCut(_) => sim.repair("c1", name(0)),
        Fault::FollowerCut(s, _) => sim.repair(name(0), name(*s)),
        Fault::Hold(s, _) => sim.release(name(0), name(*s)),
        Fault::Loss(..) => sim.set_fail_rate(0.0),
        Fault::Bounce(..) | Fault::Corrupt(_) => {}
    }
}

/// `azctl test sim`: every seed in its own simulation; the suite has one check per seed.
pub fn run(o: &SimOpts) -> Suite {
    let mut suite = Suite::new("sim");
    for seed in o.start_seed..o.start_seed + o.seeds {
        let started = std::time::Instant::now();
        let o2 = o.clone();
        // the seed's thread works for this run: what it says goes to the run's writers
        let r = crate::ctx::spawn_thread(
            std::thread::Builder::new().stack_size(16 * 1024 * 1024),
            move || run_seed(seed, &o2),
        )
        .expect("thread")
        .join()
        .unwrap_or_else(|_| SeedReport {
            seed,
            ok: false,
            problems: vec!["panicked".into()],
            ..Default::default()
        });
        let detail = format!(
            "{} ops, {} acked, {} unknown, {} faults{}",
            r.ops,
            r.acked,
            r.unknown,
            r.faults,
            if r.problems.is_empty() {
                String::new()
            } else {
                format!(": {}", r.problems.join("; "))
            }
        );
        if o.verbose {
            say!("seed {seed}: {detail}");
        }
        suite.add(
            &format!("seed {seed}"),
            started,
            if r.ok { Ok(detail) } else { Err(detail) },
        );
        devices_of(seed, o.verbose, &mut suite);
    }
    suite
}

/// One seed in so many also runs the course with ninety connections. It is much longer than the others.
const SHARE_EVERY: u64 = 10;

/// What devices see while the leader changes, with the same seed, and now and then two customers on full servers.
fn devices_of(seed: u64, verbose: bool, suite: &mut Suite) {
    let started = std::time::Instant::now();
    let course = crate::ctx::spawn_thread(std::thread::Builder::new(), move || {
        let mut reports = names::run(seed);
        if seed % SHARE_EVERY == 1 {
            reports.extend(share::run(seed));
        }
        reports
    });
    let reports = match course.expect("thread").join() {
        Ok(reports) => reports,
        Err(_) => {
            let name = format!("seed {seed}, devices");
            suite.add(&name, started, Err("panicked".to_string()));
            return;
        }
    };
    for (what, report) in reports {
        if verbose {
            say!("seed {seed}, {what}:\n{}", report.story.join("\n"));
        }
        let result = if report.problems.is_empty() {
            Ok(report.to_string())
        } else {
            Err(format!("{report}: {}", report.problems.join("; ")))
        };
        suite.add(&format!("seed {seed}, {what}"), started, result);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use azlin_proto::raft::{QuotaCheck, StoredBytes};

    fn put(key: &str, at: i64) -> RaftRequest {
        RaftRequest::Put {
            bucket: "b".into(),
            key: key.into(),
            meta: ObjectMeta {
                size: azlin_proto::units::ByteSize::new(1),
                etag: format!("e-{key}"),
                created_at: at,
                ..Default::default()
            },
            if_match: None,
            if_none_match_any: false,
            quota: QuotaCheck::Enforce(StoredBytes(u64::MAX)),
        }
    }

    fn objects(h: &Host) -> usize {
        h.with_db(|db| {
            (1..=100)
                .filter(|i| db.object("b", &format!("k{i}"), false).unwrap().is_some())
                .count()
        })
    }

    /// TESTREVIEW27 (sim.rs:171): a follower that lost its meta.db caught up by replaying the
    /// leader's whole log from index 1, which no node does (it compacts its log behind a
    /// snapshot), so I5 under a lost meta.db tested the harness's own model. The leader now
    /// compacts its log as a node does, and such a follower installs the leader's snapshot first,
    /// then the entries after it.
    #[test]
    fn lost_meta_recovers_from_a_snapshot() {
        let layout = Layout::new(2, 1);
        let (leader, follower) = (Host::new(0, layout), Host::new(1, layout));
        // through the leader's own append, the first half of leader_commit (TESTREVIEW27
        // report 5: the test ran its own copy of the compaction)
        for i in 1..=100u64 {
            let (index, _) = leader_append(&leader, &put(&format!("k{i}"), i as i64));
            assert_eq!(index, i);
        }
        let purged = leader.purged.load(Ordering::SeqCst);
        assert!(purged > 0, "the leader compacted its log");
        assert!(
            leader
                .log
                .lock()
                .unwrap()
                .first()
                .is_some_and(|(i, _)| *i > 1),
            "entry 1 is no longer in the log"
        );
        assert!(
            matches!(leader.catchup_answer(1), Msg::Snapshot { .. }),
            "a follower from index 1 gets the snapshot"
        );
        // the follower applied the first 10, then lost its meta.db at a restart
        for i in 1..=10u64 {
            follower.apply(i, &put(&format!("k{i}"), i as i64));
        }
        follower.lose_meta.store(true, Ordering::SeqCst);
        follower.restart();
        assert_eq!(follower.applied.load(Ordering::SeqCst), 0);
        let mut rounds = 0;
        while follower.applied.load(Ordering::SeqCst) < 100 {
            let from = follower.applied.load(Ordering::SeqCst) + 1;
            follower.take_catchup(leader.catchup_answer(from));
            rounds += 1;
            assert!(rounds < 10, "caught up in a few rounds");
        }
        assert!(
            follower.db_file.lock().unwrap().is_some(),
            "it started from the snapshot, not from entry 1"
        );
        assert_eq!(objects(&follower), 100, "every write the leader holds");
        assert_eq!(objects(&leader), 100);
    }
}

#[cfg(test)]
mod seed_tests {
    use super::*;

    fn cas(outcome: Outcome) -> Event {
        Event {
            client: 0,
            op: Op::Cas {
                expect: None,
                value: "v".into(),
            },
            start: 0,
            end: 1,
            outcome,
            etag: None,
        }
    }

    /// TESTREVIEW27 sim.rs:474: an apply that answered `RaftResponse::Error` counted as unknown,
    /// so a seed whose every write failed to apply had nothing acknowledged and passed.
    #[test]
    fn a_seed_whose_applies_error_fails() {
        let mut history = HashMap::new();
        history.insert(
            "hot/0".to_string(),
            vec![cas(Outcome::Ok(Some("e".into())))],
        );
        assert!(seed_problems(5, &history, &[]).is_empty());
        let errors = vec!["Error(\"no such column\")".to_string()];
        assert_eq!(seed_problems(5, &history, &errors).len(), 1);
        assert!(
            !seed_problems(0, &history, &[]).is_empty(),
            "nothing acknowledged"
        );
        assert!(
            !seed_problems(5, &HashMap::new(), &[]).is_empty(),
            "no CAS history"
        );
        let mut refused = HashMap::new();
        refused.insert(
            "hot/1".to_string(),
            vec![cas(Outcome::Failed), cas(Outcome::Unknown)],
        );
        assert!(
            !seed_problems(5, &refused, &[]).is_empty(),
            "a hot key without an applied CAS"
        );
    }
}
