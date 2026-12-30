//! The garbage collection's delete queues (M31, OD10; planning/architecture.md §2.16).
//!
//! The metadata group knows exactly which chunks nobody references any more. A purge, a part
//! sent again or an aborted upload drops a placed chunk's last reference and queues it in
//! `deletes`; a session that ended without a commit is queued in `orphans` with the nonce its
//! chunk ids come from. Every server reads both queues from its own meta.db (applied entries
//! only, so a chunk something still references is never in them: a placed chunk enters meta.db
//! only through its commit and never comes back once its last reference went), drops the shards
//! of those chunks from all its disks (a tombstone each, synced; a group of them per fdatasync),
//! and compaction later gives the space back. The leader ends the queues' rows a day after they
//! were queued ([`RaftRequest::GcDone`]), held back by the sweeps the servers finished: a server
//! reports the leader time at which its last clean sweep of the queues began (`GET /rpc/gc`),
//! and no row that a server has not swept ends, until [`GC_HOLD_MAX`] (a server gone for good must
//! not pin the rows for ever; REVIEW28 B3-3 step 2).
//!
//! Not here: the weekly Bloom sweep for shards a server missed (it was down all that day), and
//! the client's reconcile of its own leaked objects.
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

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use azlin_proto::ingest::chunk_id;
use azlin_proto::outcome::Read;
use azlin_proto::placement::{pg_of, SHARDS};
use azlin_proto::raft::RaftRequest;
use azlin_proto::shard::{Held, ShardKey, MAX_PEEK};
use azlin_proto::units::{Secs, UnixSecs};

use super::map::MayDelete;
use super::meta::db::{MetaDb, MetaError};
use super::placed::Trash;
use super::store::shard::ShardStore;
use super::{Node, NodeError};

/// How often a server reads the queues.
pub const GC_EVERY: Duration = Duration::from_secs(300);
/// How long a queued row stays: every running server drops its shards within minutes, and the
/// leader ends the rows after this.
pub const GC_GRACE_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(86_400);
/// The longest the rows of the delete queues are held for a server that has not finished a clean
/// sweep since: then the clock rule ends them all.
pub const GC_HOLD_MAX: azlin_proto::units::Secs = azlin_proto::units::Secs::new(30 * 86_400);
/// The margin taken off a sweep's start time: rows queued within it may not have been in the
/// first page's snapshot of a lagging server.
const SWEEP_MARGIN: i64 = 60;
/// The most chunk ids one ended session can have used: a PUT or a part is at most 5 GiB, 1280
/// chunks of 4 MiB, and one Raft entry takes no more than this.
const ORPHAN_IDS_MAX: u32 = super::raft::MAX_CHUNKS_PER_ENTRY as u32;
/// Rows read from `deletes` per page.
const PAGE: usize = 1000;
/// Sessions read from `orphans` per page.
const ORPHANS_PAGE: usize = 64;
/// The chunk ids one pass reads from the queues, give or take one session's (K7-4: a pass read
/// both queues whole, GBs after a big purge, under the apply's mutex). A pass resumes where the
/// last one stopped ([`QueueCursor`]).
pub const PASS_CHUNKS: usize = 65_536;
/// How soon the next pass runs while a sweep of the queues has pages left.
const PAGE_EVERY: Duration = Duration::from_secs(5);
/// The problems of one pass kept as text; the rest are counted (K7-10, as `pg::ERRORS_SHOWN`).
const ERRORS_SHOWN: usize = 5;
/// The chunks one sweep of the queues names at most, kept for the end of the sweep
/// ([`Dropped::keep_only`]); past it the sweep forgets nothing (looking again finds nothing to
/// drop).
const DONE_MAX: usize = 1 << 20;
/// The (chunk, disk) records a server remembers, so a pass does not look again at what it dropped
/// already; past it the memory starts over (looking again finds nothing to drop). Counted in
/// records, not chunks: a chunk is one record per disk, and a 12-disk server held twelve times the
/// chunks' worth in memory, in the copy the save made and in the file (REVIEW28 B3-7). 2^21
/// records are a 40 MB file. The memory starts over at the END of the pass that passes it, so a
/// save never writes more than this and [`load_done`] reads back every file a save wrote (it
/// started over at the start of the next pass, and a save in between wrote up to 58 MB against
/// a 42 MB cap: the next start refused its own file; X-DELTA-NODE-DATA-12).
const DONE_RECORDS_MAX: usize = 1 << 21;
/// The dropped chunks and the disks they were dropped from, kept in the node's state home
/// ([`crate::s3d::state::StateFile::GcDone`]): 20 bytes per (chunk id, disk), the disk as a
/// little-endian u32. A restart no longer looks at every queued chunk again (DURABLE27 round 2:
/// the set lived in memory).
pub const DONE_FILE: &str = "gc-done.bin";
/// The file is written at most this often (the set changes every pass; losing a pass's part of it
/// costs only a second look).
const DONE_SAVE_SECS: i64 = 900;
/// One (chunk id, disk) of [`DONE_FILE`].
const DONE_RECORD: usize = 20;
const _: () = assert!(
    DONE_RECORDS_MAX * DONE_RECORD <= 64 << 20,
    "the file stays a few tens of MB"
);
/// Deletes in flight per disk: one writer batch, one fdatasync (REVIEW28 B3-3). The writer takes
/// the jobs that arrive inside its 5 ms commit window as one batch and syncs once; one delete at
/// a time paid the window and a sync each (40 to 70 deletes a second for a whole server). Below
/// the writer's job queue (1024) with room for puts.
const DROP_PARALLEL: usize = 128;

/// What [`DONE_FILE`] at `path` holds. None there: nothing. One that does not read is said (the
/// chunks are looked at again, which drops nothing twice).
pub fn load_done(path: &std::path::Path) -> Dropped {
    load_done_within(path, DONE_RECORDS_MAX)
}

/// [`load_done`] for a memory that starts over past `max_records` records: the file it reads is at
/// most that many, the most a save of such a memory writes ([`Dropped::pass`] ends there).
fn load_done_within(path: &std::path::Path, max_records: usize) -> Dropped {
    let cap = (max_records as u64) * (DONE_RECORD as u64);
    let bytes = match crate::util::safe_fs::read_regular(path, cap) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Dropped::within(max_records),
        Err(e) => {
            crate::event!(
                log::Level::Warn,
                "gc",
                "{}: {e}; the dropped chunks are looked at again",
                path.display()
            );
            return Dropped::within(max_records);
        }
    };
    if bytes.len() % DONE_RECORD != 0 {
        crate::event!(
            log::Level::Warn,
            "gc",
            "{}: {} bytes, not whole records; the dropped chunks are looked at again",
            path.display(),
            bytes.len()
        );
        return Dropped::within(max_records);
    }
    let mut done = Dropped::within(max_records);
    for r in bytes.as_chunks::<DONE_RECORD>().0 {
        let (Ok(chunk), Ok(disk)) = (
            <[u8; 16]>::try_from(&r[..16]),
            <[u8; 4]>::try_from(&r[16..]),
        ) else {
            continue;
        };
        done.mark(chunk, u32::from_le_bytes(disk));
    }
    done
}

/// Writes `done` to [`DONE_FILE`] at `path` (sorted, so the same set writes the same bytes).
pub fn save_done(path: &std::path::Path, done: &Dropped) -> std::io::Result<()> {
    let mut records: Vec<([u8; 16], u32)> = done
        .chunks
        .iter()
        .flat_map(|(c, disks)| disks.iter().map(move |d| (*c, *d)))
        .collect();
    records.sort_unstable();
    let mut body = Vec::with_capacity(records.len() * DONE_RECORD);
    for (c, d) in records {
        body.extend_from_slice(&c);
        body.extend_from_slice(&d.to_le_bytes());
    }
    crate::util::durable::DurableFile::new(path).replace(&body)
}

/// The garbage collection's last pass on this server, and the wake for a pass now
/// (`/admin/gc-now`); `/admin/status` shows it (`store_v1.gc`).
#[derive(Default)]
pub struct GcState {
    /// A pass now instead of at the next [`GC_EVERY`].
    pub wake: tokio::sync::Notify,
    last: std::sync::Mutex<Option<Pass>>,
    /// The leader time (less [`SWEEP_MARGIN`]) at which the last clean sweep began; 0 = none.
    swept_from: std::sync::atomic::AtomicI64,
}

/// One pass over the queues: the admin document's type.
pub use azlin_proto::admin_doc::GcPass as Pass;

impl GcState {
    fn record(&self, pass: Pass) {
        *self.last.lock().unwrap_or_else(|p| p.into_inner()) = Some(pass);
    }

    /// Rows queued before this had been seen by this server's last clean sweep; none before the
    /// first one. The answer of `GET /rpc/gc`.
    pub fn swept_from(&self) -> Option<i64> {
        match self.swept_from.load(Ordering::Relaxed) {
            0 => None,
            t => Some(t),
        }
    }

    fn set_swept_from(&self, t: i64) {
        self.swept_from.store(t.max(1), Ordering::Relaxed);
    }

    /// The last pass, for `/admin/status` `store_v1.gc`.
    pub fn status(&self) -> azlin_proto::admin_doc::GcStatus {
        azlin_proto::admin_doc::GcStatus {
            every_secs: Secs::new(GC_EVERY.as_secs()),
            last: *self.last.lock().unwrap_or_else(|p| p.into_inner()),
        }
    }
}

/// What the queues hold, as this server's meta.db has them: one page of them, from a
/// [`QueueCursor`] on.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Queues {
    /// Every chunk id to drop: each `deletes` row's, and every id an `orphans` session could
    /// have used (object 0, up to its chunk limit, at most [`ORPHAN_IDS_MAX`]).
    pub chunks: Vec<[u8; 16]>,
    /// When the oldest row of the page was queued; none when it has no rows.
    pub oldest: Option<i64>,
    /// Where the next page starts; [`QueueCursor::Start`] once this page ended a sweep.
    pub next: QueueCursor,
}

/// Where a read of the queues resumes: `deletes` in (pg, chunk) order, then `orphans` in
/// (time, session) order, then a new sweep from the start.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum QueueCursor {
    #[default]
    Start,
    /// After this `deletes` row.
    Deletes(u32, [u8; 16]),
    /// After this `orphans` session (none: the first).
    Orphans(Option<(i64, [u8; 16])>),
}

/// The queues from `db`. A queue row is a claim that nobody references a chunk, and the GC never
/// takes a claim over what meta.db holds (K2-2): an ended session whose nonce a session row still
/// holds names another write's chunks (a peer opened and aborted a session under a nonce it read
/// from the log), so none of its ids is named; and no id with a `chunks` row is named, whichever
/// queue says so.
#[cfg(test)]
pub fn queued(db: &MetaDb) -> Result<Queues, MetaError> {
    queued_page(db, QueueCursor::Start, usize::MAX)
}

/// [`queued`], one page: from `from` on, until about `max` chunk ids (one more session's at
/// most), so a pass never holds the queues whole (K7-4).
pub fn queued_page(db: &MetaDb, from: QueueCursor, max: usize) -> Result<Queues, MetaError> {
    let mut q = Queues::default();
    let mut older = |at: i64| {
        q.oldest = Some(q.oldest.map_or(at, |o| o.min(at)));
    };
    let mut chunks = Vec::new();
    let mut next = from;
    let mut after = match from {
        QueueCursor::Start => None,
        QueueCursor::Deletes(pg, chunk) => Some((pg, chunk)),
        QueueCursor::Orphans(_) => None,
    };
    if !matches!(from, QueueCursor::Orphans(_)) {
        next = QueueCursor::Orphans(None);
        loop {
            let room = max.saturating_sub(chunks.len()).min(PAGE);
            if room == 0 {
                if let Some((pg, chunk)) = after {
                    next = QueueCursor::Deletes(pg, chunk);
                }
                break;
            }
            let page = db.deletes(after, room)?;
            let full = page.len() >= room;
            for r in &page {
                older(r.at);
                chunks.push(r.chunk);
            }
            if let Some(last) = page.last() {
                after = Some((last.pg, last.chunk));
            }
            if !full {
                break;
            }
        }
    }
    let mut foreign = 0u64;
    if let QueueCursor::Orphans(mut at) = next {
        next = QueueCursor::Start;
        'pages: loop {
            let page = db.orphans_after(at, ORPHANS_PAGE)?;
            let full = page.len() >= ORPHANS_PAGE;
            for o in page {
                if chunks.len() >= max {
                    next = QueueCursor::Orphans(at);
                    break 'pages;
                }
                at = Some((o.at, o.session));
                older(o.at);
                if !db.orphan_droppable(&o)? {
                    foreign += 1;
                    continue;
                }
                chunks.extend(
                    (0..o.chunk_limit.min(ORPHAN_IDS_MAX)).map(|i| chunk_id(&o.nonce, 0, i)),
                );
            }
            if !full {
                break;
            }
        }
    }
    q.next = next;
    if foreign > 0 {
        crate::event!(
            log::Level::Error,
            "cluster_identity",
            "{foreign} ended upload session(s) name the nonce of a session that is open or committed: their chunk ids are another write's and are not dropped (a server of the block opened them under a nonce it did not draw)"
        );
    }
    q.chunks = db.unreferenced(chunks)?;
    Ok(q)
}

/// The keys of every shard of `chunks`.
fn shard_keys(chunks: &[[u8; 16]]) -> Vec<ShardKey> {
    chunks
        .iter()
        .flat_map(|c| {
            let pg = pg_of(c);
            (0..SHARDS).map(move |pos| ShardKey {
                pg,
                chunk: *c,
                pos: u8::try_from(pos).unwrap_or(u8::MAX),
            })
        })
        .collect()
}

/// What went wrong in a pass: every problem counted, the first [`ERRORS_SHOWN`] kept as text
/// (K7-10: one String per shard grew with the queue).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Errors {
    count: u64,
    shown: Vec<String>,
}

impl Errors {
    fn push(&mut self, e: impl FnOnce() -> String) {
        self.count += 1;
        if self.shown.len() < ERRORS_SHOWN {
            self.shown.push(e());
        }
    }

    fn extend(&mut self, other: Errors) {
        self.count += other.count;
        let room = ERRORS_SHOWN.saturating_sub(self.shown.len());
        self.shown.extend(other.shown.into_iter().take(room));
    }

    /// How many problems there were.
    pub fn len(&self) -> u64 {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// The first ones, as text.
    pub fn first(&self) -> Option<&str> {
        self.shown.first().map(String::as_str)
    }
}

/// Drops the shards of `chunks` from every disk of this server that serves: whatever a disk's
/// index holds live under their keys is deleted (a tombstone, synced); nothing else is written.
/// The shards dropped, and what went wrong on the way.
pub async fn drop_chunks(store: &ShardStore, chunks: &[[u8; 16]]) -> (u64, Errors) {
    let mut dropped = 0u64;
    let mut errors = Errors::default();
    for disk in store.serving_ids() {
        let (n, e) = drop_on_disk(store, disk, chunks).await;
        dropped += n;
        errors.extend(e);
    }
    (dropped, errors)
}

/// [`drop_chunks`] on map disk `disk` alone.
async fn drop_on_disk(store: &ShardStore, disk: u32, chunks: &[[u8; 16]]) -> (u64, Errors) {
    let keys = shard_keys(chunks);
    let mut dropped = 0u64;
    let mut errors = Errors::default();
    for batch in keys.chunks(MAX_PEEK) {
        let held = match store.peek(disk, batch.to_vec()).await {
            Ok(h) => h,
            Err(e) => {
                errors.push(|| format!("disk {disk}: {e}"));
                break;
            }
        };
        // a group of deletes at a time, so the disk's writer syncs once for the group: the
        // writer answers a delete only after its batch's fdatasync, which is unchanged
        let live: Vec<&ShardKey> = batch
            .iter()
            .zip(held)
            .filter(|(_, h)| matches!(h, Held::Live { .. }))
            .map(|(key, _)| key)
            .collect();
        for group in live.chunks(DROP_PARALLEL) {
            let answers =
                futures::future::join_all(group.iter().map(|key| store.delete(disk, key))).await;
            for (key, answer) in group.iter().zip(answers) {
                match answer {
                    Ok(true) => dropped += 1,
                    Ok(false) => {}
                    // a full queue answers per job: an error here, tried again next pass
                    Err(e) => errors.push(|| {
                        format!(
                            "disk {disk}, chunk {} shard {}: {e}",
                            azlin_proto::hex(&key.chunk),
                            key.pos
                        )
                    }),
                }
            }
        }
    }
    (dropped, errors)
}

/// What the passes remember between them: for each queued chunk, the disks its shards were
/// dropped from. A disk that was out of service during a pass (failed, or detached for a
/// moment) gets the chunk's shards dropped once it serves again; before, the chunk counted as
/// done after the other disks, and its shards stayed on that disk for good (TESTREVIEW27
/// gc.rs:182).
#[derive(Debug, Clone)]
pub struct Dropped {
    chunks: HashMap<[u8; 16], BTreeSet<u32>>,
    /// (chunk, disk) pairs in `chunks`.
    records: usize,
    /// Bumped by every change, so the loop tells a changed set from a saved one by comparing two
    /// integers, not two copies of the set (REVIEW28 B3-7).
    generation: u64,
    /// The records it holds at most between two passes: past it, the end of a pass starts it over
    /// ([`DONE_RECORDS_MAX`]).
    max_records: usize,
}

impl Default for Dropped {
    fn default() -> Self {
        Dropped::within(DONE_RECORDS_MAX)
    }
}

/// Two sets are equal when they name the same (chunk, disk) pairs; the counters are bookkeeping.
impl PartialEq for Dropped {
    fn eq(&self, other: &Self) -> bool {
        self.chunks == other.chunks
    }
}

impl Eq for Dropped {}

/// One pass's work: the shards dropped, the errors, and the chunks some disk still needed.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct PassWork {
    pub dropped: u64,
    pub errors: Errors,
    pub chunks: usize,
}

impl Dropped {
    /// An empty memory that starts over past `max_records` records (the node's is
    /// [`DONE_RECORDS_MAX`]; [`Dropped::default`]).
    fn within(max_records: usize) -> Dropped {
        Dropped {
            chunks: HashMap::new(),
            records: 0,
            generation: 0,
            max_records,
        }
    }

    /// Remembers that `chunk`'s shards were dropped from `disk`.
    fn mark(&mut self, chunk: [u8; 16], disk: u32) {
        if self.chunks.entry(chunk).or_default().insert(disk) {
            self.records += 1;
            self.generation += 1;
        }
    }

    /// How many (chunk, disk) pairs it holds.
    pub fn records(&self) -> usize {
        self.records
    }

    /// Changes whenever the set does ([`Dropped::generation`] compared with the value at the last
    /// save).
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// The memory starts over once it holds more than its `max_records` ([`DONE_RECORDS_MAX`] on
    /// the node; looking again finds nothing to drop). Whether it did.
    fn forget_if_over(&mut self) -> bool {
        self.forget_if_over_cap(self.max_records)
    }

    fn forget_if_over_cap(&mut self, cap: usize) -> bool {
        if self.records <= cap {
            return false;
        }
        self.chunks.clear();
        self.records = 0;
        self.generation += 1;
        true
    }

    /// One pass over the `queued` chunks (a page of the queues): each one's shards dropped from
    /// every serving disk that has not had them dropped yet.
    pub async fn pass(&mut self, store: &ShardStore, queued: &[[u8; 16]]) -> PassWork {
        let mut work = PassWork::default();
        let mut touched: HashSet<[u8; 16]> = HashSet::new();
        for disk in store.serving_ids() {
            let todo: Vec<[u8; 16]> = queued
                .iter()
                .copied()
                .filter(|c| !self.chunks.get(c).is_some_and(|d| d.contains(&disk)))
                .collect();
            if todo.is_empty() {
                continue;
            }
            let (n, errors) = drop_on_disk(store, disk, &todo).await;
            work.dropped += n;
            if errors.is_empty() {
                for c in &todo {
                    self.mark(*c, disk);
                }
            }
            work.errors.extend(errors);
            touched.extend(todo);
        }
        work.chunks = touched.len();
        // past its bound the memory starts over HERE, not at the start of the next pass: the loop
        // saves between the two, and a save of what a pass added to a full memory (a 12-disk
        // server: up to 58 MB against a 42 MB file cap) was a file the next start refused
        // (X-DELTA-NODE-DATA-12)
        self.forget_if_over();
        work
    }

    /// At the end of a sweep of the queues: what it did not name left them, and is forgotten.
    pub fn keep_only(&mut self, swept: &HashSet<[u8; 16]>) {
        let before = self.records;
        self.chunks.retain(|c, _| swept.contains(c));
        self.records = self.chunks.values().map(BTreeSet::len).sum();
        if self.records != before {
            self.generation += 1;
        }
    }
}

/// One sweep of the queues, page by page: the chunks it named (for [`Dropped::keep_only`]; past
/// [`DONE_MAX`] none are kept and nothing is forgotten), and its oldest row.
#[derive(Debug, Default)]
struct Sweep {
    named: HashSet<[u8; 16]>,
    over: bool,
    oldest: Option<i64>,
    /// The group's leader time when the sweep's first page was read.
    began: Option<i64>,
    /// A pass of the sweep had an error, or a disk was away: the sweep is not a whole one.
    dirty: bool,
}

impl Sweep {
    fn add(&mut self, q: &Queues) {
        if let Some(at) = q.oldest {
            self.oldest = Some(self.oldest.map_or(at, |o| o.min(at)));
        }
        if self.over {
            return;
        }
        self.named.extend(q.chunks.iter().copied());
        if self.named.len() > DONE_MAX {
            self.over = true;
            self.named = HashSet::new();
        }
    }
}

/// What [`gc_loop`] has of its node, so that a test can run the loop itself.
pub(crate) trait GcHost: Send + Sync + 'static {
    /// The file that keeps what was dropped ([`Dropped`]).
    fn done_file(&self) -> PathBuf;
    /// The last pass, the last clean sweep and the wake.
    fn gc(&self) -> &GcState;
    /// The wait before the next pass: `base`, or less when somebody wakes the loop.
    async fn wait(&self, base: Duration);
    /// The node drains (an upgrade, a shutdown).
    fn draining(&self) -> bool;
    /// The shard disks, once the node has them.
    fn store(&self) -> Option<Arc<ShardStore>>;
    /// A page of the queues, and the leader time when it starts a sweep.
    async fn page(&self, from: QueueCursor) -> Result<(Queues, Option<i64>), MetaError>;
    /// A disk that the map has on this server does not serve now.
    fn disk_away(&self, store: &ShardStore) -> bool;
    fn time_sync_failed(&self) -> bool;
    async fn is_leader(&self) -> bool;
    /// From when the time of the rows counts, after a dispute.
    fn trash(&self) -> Trash;
    /// What each server says it has swept.
    async fn reports(&self) -> Vec<Read<i64>>;
    /// Ends the rows older than `before` in the whole group.
    async fn end_rows(&self, before: i64) -> Result<(), NodeError>;
}

impl GcHost for Node {
    fn done_file(&self) -> PathBuf {
        self.home.file(crate::s3d::state::StateFile::GcDone)
    }

    fn gc(&self) -> &GcState {
        &self.gc
    }

    async fn wait(&self, base: Duration) {
        tokio::select! {
            () = tokio::time::sleep(base) => {}
            () = self.gc.wake.notified() => {}
        }
    }

    fn draining(&self) -> bool {
        self.draining.load(Ordering::Relaxed)
    }

    fn store(&self) -> Option<Arc<ShardStore>> {
        self.shards.get().map(|svc| svc.store.clone())
    }

    async fn page(&self, from: QueueCursor) -> Result<(Queues, Option<i64>), MetaError> {
        self.sm.read(move |db| page_of(db, from, PASS_CHUNKS)).await
    }

    fn disk_away(&self, store: &ShardStore) -> bool {
        !store
            .not_serving(super::disks::placed_here(self).as_deref())
            .is_empty()
    }

    fn time_sync_failed(&self) -> bool {
        super::netops::time_sync_failed_since(super::netops::status().as_ref()).is_some()
    }

    async fn is_leader(&self) -> bool {
        self.raft.is_leader().await
    }

    fn trash(&self) -> Trash {
        self.maps.trash()
    }

    async fn reports(&self) -> Vec<Read<i64>> {
        sweep_reports(self).await
    }

    async fn end_rows(&self, before: i64) -> Result<(), NodeError> {
        self.propose(RaftRequest::GcDone { before })
            .await
            .map(|_| ())
    }
}

/// [`queued_page`] from `from` on, with the leader time when it is the first page of a sweep.
fn page_of(db: &MetaDb, from: QueueCursor, max: usize) -> Result<(Queues, Option<i64>), MetaError> {
    let began = if from == QueueCursor::Start {
        Some(db.leader_time()?)
    } else {
        None
    };
    Ok((queued_page(db, from, max)?, began))
}

/// The garbage collection on this server: every [`GC_EVERY`] (or at once when woken,
/// [`GcState::wake`]), the queued chunks' shards leave its disks; on the leader, the rows older
/// than [`GC_GRACE_SECS`] end, at most once an hour.
pub(crate) async fn gc_loop<H: GcHost>(node: Arc<H>) {
    let done_file = node.done_file();
    // the file can be 40 MB: read off the runtime's workers
    let mut done = {
        let path = done_file.clone();
        match tokio::task::spawn_blocking(move || load_done(&path)).await {
            Ok(done) => done,
            // the read panicked: looking at every queued chunk again drops nothing twice, but the
            // operator's log says it happened
            Err(e) => {
                log::warn!(
                    target: "azlin::gc",
                    "the file of dropped chunks could not be read ({e}): every queued chunk is looked at again"
                );
                Dropped::default()
            }
        }
    };
    let mut saved_generation = done.generation();
    let mut saved_at = 0i64;
    let mut ended_at = 0i64;
    let mut asked_at = 0i64;
    let mut cursor = QueueCursor::Start;
    let mut sweep = Sweep::default();
    // the oldest row of the last whole sweep
    let mut swept_oldest: Option<i64> = None;
    loop {
        let wait = if cursor == QueueCursor::Start {
            GC_EVERY
        } else {
            PAGE_EVERY
        };
        node.wait(wait).await;
        if node.draining() {
            continue;
        }
        let Some(store) = node.store() else {
            continue;
        };
        // While two maps are in dispute the queues stay as they are. The disks' writers would refuse
        // each shard anyway, but the leader must not end the rows either: after `GC_HOLD_MAX` it does
        // so whatever the servers say, and the shards would then stay on the disks for good.
        match store.may_delete() {
            MayDelete::Yes => {}
            MayDelete::No(dispute) => {
                log::warn!(target: "azlin::gc", "the garbage collection waits: {dispute}");
                cursor = QueueCursor::Start;
                continue;
            }
        }
        let from = cursor;
        let (q, began) = match node.page(from).await {
            Ok(qb) => qb,
            Err(e) => {
                log::warn!(target: "azlin::gc", "the delete queues do not read: {e}");
                continue;
            }
        };
        if from == QueueCursor::Start {
            sweep = Sweep::default();
            sweep.began = began;
        }
        sweep.add(&q);
        // a disk away that the map still has here makes the sweep a partial one; one the map took
        // out (a replaced disk has a new id) does not (X-DELTA-NODE-DATA-7)
        if node.disk_away(&store) {
            sweep.dirty = true;
        }
        let mut pass = Pass {
            at: UnixSecs::new(crate::util::now()),
            queued: q.chunks.len() as u64,
            ..Pass::default()
        };
        let work = done.pass(&store, &q.chunks).await;
        pass.dropped = work.dropped;
        pass.errors = work.errors.len();
        if !work.errors.is_empty() {
            sweep.dirty = true;
        }
        if work.dropped > 0 {
            log::info!(
                target: "azlin::gc",
                "{} shards of {} chunks nobody references dropped",
                work.dropped,
                work.chunks
            );
        }
        if !work.errors.is_empty() {
            // tried again next pass; a disk that stays failed is out of service anyway
            log::warn!(
                target: "azlin::gc",
                "dropping the shards of deleted chunks: {} errors, the first: {}",
                work.errors.len(),
                work.errors.first().unwrap_or_default()
            );
        }
        node.gc().record(pass);
        cursor = q.next;
        if cursor == QueueCursor::Start {
            if !sweep.over {
                done.keep_only(&sweep.named);
            }
            swept_oldest = sweep.oldest;
            if let (false, Some(began)) = (sweep.dirty, sweep.began) {
                node.gc().set_swept_from(began.saturating_sub(SWEEP_MARGIN));
            }
            sweep = Sweep::default();
        }
        let t_now = crate::util::now();
        if done.generation() != saved_generation && t_now.saturating_sub(saved_at) >= DONE_SAVE_SECS
        {
            // the sort and the write of a big set run on a blocking thread, with the set moved
            // there and back: no worker of the runtime is held for seconds, and no copy is made
            let owned = std::mem::take(&mut done);
            let generation = owned.generation();
            let path = done_file.clone();
            match tokio::task::spawn_blocking(move || {
                let saved = save_done(&path, &owned);
                (owned, saved)
            })
            .await
            {
                Ok((back, saved)) => {
                    done = back;
                    match saved {
                        Ok(()) => {
                            saved_generation = generation;
                            saved_at = t_now;
                        }
                        Err(e) => log::warn!(target: "azlin::gc", "{}: {e}", done_file.display()),
                    }
                }
                // the task panicked and took the set with it: it is rebuilt by looking again,
                // which drops nothing twice (the file on disk is left as it is)
                Err(e) => {
                    log::warn!(target: "azlin::gc", "saving the dropped chunks: {e}");
                    saved_generation = done.generation();
                }
            }
        }
        // the leader ends what every running server had a day to drop
        let t = crate::util::now();
        let oldest = match (sweep.oldest, swept_oldest) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        if gc_ends_before(t, oldest, ended_at, node.time_sync_failed()).is_some()
            && t.saturating_sub(asked_at) >= GC_EVERY.as_secs() as i64
            && node.is_leader().await
        {
            asked_at = t;
            let reports = node.reports().await;
            // no server swept anything during a dispute, so they all get the whole hold again after it
            let held_to = node.trash().over_before(t, GC_HOLD_MAX.to_i64());
            let before = gc_end_before(t, GC_GRACE_SECS, held_to, &reports);
            // the rows older than what every server swept
            if oldest.is_some_and(|o| o < before) {
                match node.end_rows(before).await {
                    Ok(()) => ended_at = t,
                    Err(e) => log::info!(
                        target: "azlin::gc",
                        "ending the delete queues' old rows: {e} (tried again within the hour)"
                    ),
                }
            }
        }
    }
}

/// Where the leader ends the delete queues: the clock rule, held back by any server that has not
/// completed a clean sweep since ([`Read::Absent`]: it said it has none yet) or could not be asked
/// ([`Read::Failed`]: it is not counted as swept), but never further back than `held_to`, the
/// time [`GC_HOLD_MAX`] ago (a server gone for good must not pin the rows for ever). After a dispute `held_to` is 0 until that
/// time has passed again ([`Trash::over_before`]).
pub fn gc_end_before(t: i64, grace: Secs, held_to: i64, swept: &[Read<i64>]) -> i64 {
    let by_clock = t.saturating_sub(grace.to_i64());
    let progress = swept
        .iter()
        .map(|s| match s {
            Read::Found(from) => *from,
            Read::Absent | Read::Failed(_) => i64::MIN,
        })
        .min()
        .unwrap_or(by_clock);
    by_clock.min(progress).max(held_to)
}

/// What each server of the map says it has swept, one [`Read`] each: this one's own, and the
/// others' over `GET /rpc/gc` ([`ask_sweeps`]). A server that answers "none yet" is `Absent`; one
/// that could not be asked - an old release answers 404, an unreachable one nothing - is `Failed`,
/// said in the log, and holds the rows until [`GC_HOLD_MAX`] as an absent one does: a failed ask is
/// not a sweep (it was `.ok().flatten()`, the same `None` as "none yet", and nothing said which).
/// Without a map nothing is known and the rows are held.
async fn sweep_reports(node: &Node) -> Vec<Read<i64>> {
    let mut reports = vec![match node.gc.swept_from() {
        Some(from) => Read::Found(from),
        None => Read::Absent,
    }];
    let Some(current) = node.control.map().and_then(|m| m.current()) else {
        reports.push(Read::Failed(
            "no map: the servers are not known".to_string(),
        ));
        return reports;
    };
    let peers: Vec<u64> = current
        .map
        .members()
        .map(|s| u64::from(s.id))
        .filter(|id| *id != node.node_id)
        .collect();
    reports.extend(ask_sweeps(&node.cluster, &peers).await);
    reports
}

/// What each of `peers` says over `GET /rpc/gc`, in order: the leader time before which its last
/// clean sweep had seen every row (`Found`), that it has none yet (`Absent`), or why it could not be
/// asked (`Failed`, said here: the server and the reason).
async fn ask_sweeps(cluster: &super::cluster::Client, peers: &[u64]) -> Vec<Read<i64>> {
    let mut out = Vec::with_capacity(peers.len());
    for server in peers {
        let said = Read::lookup(cluster.gc_swept(*server).await);
        if let Some(why) = said.failure() {
            log::info!(
                target: "azlin::gc",
                "server {server}: its sweep of the delete queues could not be read ({why}); the rows are held for it, at most until the cap"
            );
        }
        out.push(said);
    }
    out
}

/// Where the leader ends the delete queues' rows now: a day before `t`, when some row is older
/// than that and an hour has passed since it last did. None while this node's clock sync fails: a
/// clock that ran ahead would end rows the servers have not dropped yet (the retention tick has
/// the same rule, REVIEW28 B3-3).
fn gc_ends_before(
    t: i64,
    oldest: Option<i64>,
    ended_at: i64,
    time_sync_failed: bool,
) -> Option<i64> {
    let before = t.saturating_sub(GC_GRACE_SECS.to_i64());
    (!time_sync_failed && oldest.is_some_and(|o| o < before) && t.saturating_sub(ended_at) >= 3600)
        .then_some(before)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// DURABLE27 round 2 (a K4 pattern): the chunks a server dropped lived in memory; a restart
    /// looked at every queued chunk again. They are kept in the state home; a damaged file is a
    /// warning and an empty set (looking again drops nothing twice).
    #[test]
    fn round2_the_dropped_chunks_survive_a_restart() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join(DONE_FILE);
        assert_eq!(load_done(&p), Dropped::default());
        let mut done = Dropped::default();
        for (chunk, disk) in [([1u8; 16], 1), ([1u8; 16], 2), ([9u8; 16], 300)] {
            done.mark(chunk, disk);
        }
        save_done(&p, &done).unwrap();
        assert_eq!(load_done(&p), done, "the restart forgot the dropped chunks");
        assert_eq!(std::fs::read(&p).unwrap().len(), 3 * DONE_RECORD);
        std::fs::write(&p, [7u8; 21]).unwrap();
        assert_eq!(
            load_done(&p),
            Dropped::default(),
            "a torn file read as records"
        );
    }
    use crate::s3d::store::faults::Faults;
    use crate::s3d::store::shard::{AskDelete, BurnInGate, DiskSpec, ShardConfig, Switch};
    use azlin_proto::raft::{ChunkRef, ObjectMeta, Proof, QuotaCheck, RaftResponse, StoredBytes};
    use azlin_proto::shard::PutShard;
    use bytes::Bytes;

    fn store(root: &std::path::Path) -> ShardStore {
        store_of(root, &[1])
    }

    fn spec(root: &std::path::Path, id: u32) -> DiskSpec {
        DiskSpec {
            id,
            dir: root.join(format!("azlin-data{id}")),
            index: None,
            tag: String::new(),
        }
    }

    /// A store of map disks `ids` under `root`.
    fn store_of(root: &std::path::Path, ids: &[u32]) -> ShardStore {
        store_asking(root, ids, AskDelete::always())
    }

    fn store_asking(root: &std::path::Path, ids: &[u32], ask: AskDelete) -> ShardStore {
        let cfg = ShardConfig {
            volume_bytes: 256 * 1024,
            preallocate: true,
            queue_bytes: 16 << 20,
            queue_wait: Duration::from_secs(2),
            read: crate::s3d::store::shard::reader::ReadConfig {
                threads: 2,
                queue: 64,
                direct: false,
                ..Default::default()
            },
            index: crate::s3d::store::shard::index::IndexConfig { cache_kib: 1024 },
            burnin: BurnInGate::Off,
        };
        ShardStore::open_asking(
            ids.iter().map(|id| spec(root, *id)).collect(),
            ed25519_dalek::SigningKey::from_bytes(&[7; 32]),
            Arc::new(Faults::default()),
            cfg,
            ask,
        )
        .unwrap()
    }

    fn key(chunk: [u8; 16], pos: u8) -> ShardKey {
        ShardKey {
            pg: pg_of(&chunk),
            chunk,
            pos,
        }
    }

    async fn put(store: &ShardStore, chunk: [u8; 16], pos: u8) {
        put_on(store, 1, chunk, pos).await;
    }

    async fn put_on(store: &ShardStore, disk: u32, chunk: [u8; 16], pos: u8) {
        let bytes = vec![pos; 1000];
        let req = PutShard {
            from: 9,
            disk,
            key: key(chunk, pos),
            bucket: 4,
            epoch: 21,
            k: 4,
            m: 2,
            blake3: *blake3::hash(&bytes).as_bytes(),
            chunk_len: 4000,
            chunk_blake3: [3; 32],
        };
        store.put(&req, Bytes::from(bytes)).await.unwrap();
    }

    /// M31: the shards of a chunk nobody references leave the disk; a live chunk's stay.
    #[tokio::test]
    async fn the_shards_of_a_deleted_chunk_are_dropped_and_no_other() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(dir.path());
        let (dead, live) = ([1u8; 16], [2u8; 16]);
        for pos in 0..2 {
            put(&s, dead, pos).await;
            put(&s, live, pos).await;
        }
        let (dropped, errors) = drop_chunks(&s, &[dead]).await;
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(dropped, 2);
        let held = s
            .peek(
                1,
                vec![key(dead, 0), key(dead, 1), key(live, 0), key(live, 1)],
            )
            .await
            .unwrap();
        assert!(!matches!(held[0], Held::Live { .. }), "{held:?}");
        assert!(!matches!(held[1], Held::Live { .. }), "{held:?}");
        assert!(matches!(held[2], Held::Live { .. }), "{held:?}");
        assert!(matches!(held[3], Held::Live { .. }), "{held:?}");
        // a second pass finds nothing more to drop
        assert_eq!(drop_chunks(&s, &[dead]).await.0, 0);
    }

    /// Somebody deletes a file during a dispute. Its shards stay, and they go once it is settled. RED when they go at
    /// once, and RED when the refused pass counts them as dropped: they would then stay on the disk for good.
    #[tokio::test]
    async fn the_shards_of_a_deleted_file_go_after_the_dispute_and_not_during_it() {
        let dir = tempfile::tempdir().unwrap();
        let switch = Switch::default();
        let s = store_asking(dir.path(), &[1], switch.ask());
        let dead = [1u8; 16];
        put(&s, dead, 0).await;
        let there = || async { s.peek(1, vec![key(dead, 0)]).await.unwrap()[0] };
        let mut done = Dropped::default();
        switch.begin();
        let work = done.pass(&s, &[dead]).await;
        assert_eq!((work.dropped, work.errors.len()), (0, 1), "{work:?}");
        assert!(matches!(there().await, Held::Live { .. }));
        switch.settle();
        let work = done.pass(&s, &[dead]).await;
        assert_eq!((work.dropped, work.errors.len()), (1, 0), "{work:?}");
        assert!(!matches!(there().await, Held::Live { .. }));
    }

    /// A server that leads and has a file's rows older than [`GC_HOLD_MAX`], and what its loop did.
    struct Leader {
        dir: tempfile::TempDir,
        store: Arc<ShardStore>,
        db: std::sync::Mutex<MetaDb>,
        gc: GcState,
        turns: crate::s3d::turns_test::Turns,
        ended: std::sync::Mutex<Vec<i64>>,
        anew_from: Option<i64>,
    }

    impl GcHost for Leader {
        fn done_file(&self) -> PathBuf {
            self.dir.path().join(DONE_FILE)
        }

        fn gc(&self) -> &GcState {
            &self.gc
        }

        async fn wait(&self, _base: Duration) {
            self.turns.wait().await;
        }

        fn draining(&self) -> bool {
            false
        }

        fn store(&self) -> Option<Arc<ShardStore>> {
            Some(self.store.clone())
        }

        async fn page(&self, from: QueueCursor) -> Result<(Queues, Option<i64>), MetaError> {
            page_of(&self.db.lock().unwrap(), from, PASS_CHUNKS)
        }

        fn disk_away(&self, _store: &ShardStore) -> bool {
            false
        }

        fn time_sync_failed(&self) -> bool {
            false
        }

        async fn is_leader(&self) -> bool {
            true
        }

        fn trash(&self) -> Trash {
            Trash {
                may_delete: self.store.may_delete(),
                anew_from: self.anew_from,
            }
        }

        /// Another server says that it has not swept: only the clock ends the rows.
        async fn reports(&self) -> Vec<Read<i64>> {
            vec![Read::Absent]
        }

        async fn end_rows(&self, before: i64) -> Result<(), NodeError> {
            self.ended.lock().unwrap().push(before);
            Ok(())
        }
    }

    /// The loop of a server that leads, during a dispute and after it. RED when the loop does not ask: the disks refuse each
    /// shard, but the leader ends the rows because they are older than [`GC_HOLD_MAX`], and nobody drops the shards after that.
    /// iso/mutants/S1112-gc-loop.patch takes the question out. RED too when the rows go right after the dispute: the other server
    /// had no time to drop its shards.
    #[tokio::test]
    async fn the_loop_drops_nothing_and_ends_no_row_during_a_dispute() {
        let now = crate::util::now();
        // settled just now, and settled so long ago that the hold is over
        for (settled, ends) in [(now, 0), (now - GC_HOLD_MAX.to_i64(), 1)] {
            let dir = tempfile::tempdir().unwrap();
            let switch = Switch::default();
            let store = Arc::new(store_asking(dir.path(), &[1], switch.ask()));
            let nonce = [9u8; 32];
            let dead = chunk_id(&nonce, 0, 0);
            put(&store, dead, 0).await;
            let mut db = MetaDb::open_memory().unwrap();
            assert_eq!(apply(&mut db, 1, open(3, nonce)), RaftResponse::Ok);
            assert_eq!(apply(&mut db, 2, abort(3, 13)), RaftResponse::Ok);
            let leader = Arc::new(Leader {
                dir,
                store,
                db: std::sync::Mutex::new(db),
                gc: GcState::default(),
                turns: Default::default(),
                ended: Default::default(),
                anew_from: Some(settled),
            });
            let there = || async {
                let held = leader.store.peek(1, vec![key(dead, 0)]).await.unwrap();
                matches!(held[0], Held::Live { .. })
            };
            let running = tokio::spawn(gc_loop(leader.clone()));
            switch.begin();
            for _ in 0..2 {
                leader.turns.one().await;
                assert_eq!(*leader.ended.lock().unwrap(), [0i64; 0]);
                assert!(leader.gc.status().last.is_none(), "no pass was made");
                assert!(there().await);
            }
            switch.settle();
            leader.turns.one().await;
            assert!(!there().await, "this server drops its shard at once");
            assert_eq!(leader.ended.lock().unwrap().len(), ends, "{settled}");
            running.abort();
        }
    }

    /// TESTREVIEW27 (gc.rs:182): a disk out of service during a pass is not skipped for good.
    /// Its chunk's shards are dropped from the serving disk, and from it once it serves again
    /// while the chunk is still queued; a disk that had them dropped is not asked again.
    #[tokio::test]
    async fn a_disk_that_returns_while_its_chunk_is_queued_gets_its_shards_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let s = store_of(dir.path(), &[1, 2]);
        let (dead, live) = ([1u8; 16], [2u8; 16]);
        for disk in [1, 2] {
            put_on(&s, disk, dead, disk as u8).await;
            put_on(&s, disk, live, disk as u8).await;
        }
        let live_on = |disk: u32, chunk: [u8; 16]| {
            let s = &s;
            async move {
                let held = s.peek(disk, vec![key(chunk, disk as u8)]).await.unwrap();
                matches!(held[0], Held::Live { .. })
            }
        };
        let mut done = Dropped::default();
        // disk 2 is out of service for this pass
        let out = s.detach(2).expect("disk 2 open");
        drop(out);
        let work = done.pass(&s, &[dead]).await;
        assert_eq!((work.dropped, work.errors.len(), work.chunks), (1, 0, 1));
        assert!(!live_on(1, dead).await);
        // back while the chunk is still queued: the next pass drops its shard there
        for _ in 0..100 {
            if !s.closing(2) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        s.attach(&spec(dir.path(), 2)).unwrap();
        assert!(
            live_on(2, dead).await,
            "the shard is still on the returning disk"
        );
        let work = done.pass(&s, &[dead]).await;
        assert_eq!(
            (work.dropped, work.errors.len(), work.chunks),
            (1, 0, 1),
            "{work:?}"
        );
        assert!(!live_on(2, dead).await, "left on the disk that came back");
        assert!(
            live_on(1, live).await && live_on(2, live).await,
            "a live chunk stays"
        );
        // every disk has had it dropped: the next pass asks none
        let work = done.pass(&s, &[dead]).await;
        assert_eq!(work, PassWork::default());
        // out of the queues at the end of a sweep: forgotten
        done.keep_only(&HashSet::new());
        assert!(done.chunks.is_empty());
        assert_eq!(done.records(), 0);
    }

    /// M31: the queues name every `deletes` row's chunk and every id an ended session could have
    /// used, and `GcDone` ends the rows queued before its time.
    #[test]
    fn the_queues_name_dead_chunks_and_an_ended_session_s_ids() {
        let mut db = MetaDb::open_memory().unwrap();
        let dead = [5u8; 16];
        db.conn
            .execute(
                "insert into deletes(pg, chunk, bucket, at) values(?1, ?2, 'b', 100)",
                rusqlite::params![pg_of(&dead), &dead[..]],
            )
            .unwrap();
        let nonce = [9u8; 32];
        db.conn
            .execute(
                "insert into orphans(session, bucket, nonce, chunk_limit, at) values(?1, 'b', ?2, 3, 50)",
                rusqlite::params![&[1u8; 16][..], &nonce[..]],
            )
            .unwrap();
        let q = queued(&db).unwrap();
        assert_eq!(q.oldest, Some(50));
        assert_eq!(q.chunks.len(), 4);
        assert!(q.chunks.contains(&dead));
        for i in 0..3 {
            assert!(q.chunks.contains(&chunk_id(&nonce, 0, i)));
        }
        // a session that may have used millions of ids (an unknown length) is held to one entry's
        db.conn
            .execute(
                "insert into orphans(session, bucket, nonce, chunk_limit, at) values(?1, 'b', ?2, 1192093, 60)",
                rusqlite::params![&[2u8; 16][..], &[8u8; 32][..]],
            )
            .unwrap();
        assert_eq!(
            queued(&db).unwrap().chunks.len(),
            4 + ORPHAN_IDS_MAX as usize
        );
        let tx = db.conn.transaction().unwrap();
        let r = MetaDb::apply(&tx, 9, &RaftRequest::GcDone { before: 60 }).unwrap();
        tx.commit().unwrap();
        assert_eq!(r, azlin_proto::raft::RaftResponse::Ok);
        let q = queued(&db).unwrap();
        assert_eq!(q.oldest, Some(60), "the rows before 60 went");
        // the deletes row of 100 and the session of 60 stay
        assert_eq!(q.chunks.len(), 1 + ORPHAN_IDS_MAX as usize);
    }

    /// K7-4: a pass read both queues whole into memory, under the apply's mutex (GBs after a big
    /// purge). It reads a page of about `max` ids from a cursor; the pages of one sweep name
    /// every id the whole read names, each once, and the sweep then starts over.
    #[test]
    fn k7_4_the_queues_are_read_a_page_at_a_time() {
        let db = MetaDb::open_memory().unwrap();
        for i in 0..7u8 {
            let c = [i + 1; 16];
            db.conn
                .execute(
                    "insert into deletes(pg, chunk, bucket, at) values(?1, ?2, 'b', ?3)",
                    rusqlite::params![pg_of(&c), &c[..], 100 + i64::from(i)],
                )
                .unwrap();
        }
        for n in 0..3u8 {
            db.conn
                .execute(
                    "insert into orphans(session, bucket, nonce, chunk_limit, at) values(?1, 'b', ?2, 2, ?3)",
                    rusqlite::params![&[n + 1; 16][..], &[n + 1; 32][..], 50 + i64::from(n)],
                )
                .unwrap();
        }
        let whole = queued(&db).unwrap();
        assert_eq!(whole.chunks.len(), 7 + 3 * 2);
        assert_eq!(whole.next, QueueCursor::Start);
        let mut paged = Vec::new();
        let mut from = QueueCursor::Start;
        let mut pages = 0;
        loop {
            let q = queued_page(&db, from, 3).unwrap();
            assert!(
                q.chunks.len() <= 3 + 2,
                "a page past its size: {}",
                q.chunks.len()
            );
            paged.extend(q.chunks);
            pages += 1;
            from = q.next;
            if from == QueueCursor::Start {
                break;
            }
            assert!(pages < 20, "the sweep never ended");
        }
        assert!(pages >= 4, "read whole, not in pages: {pages}");
        let mut a = whole.chunks.clone();
        a.sort_unstable();
        let mut b = paged.clone();
        b.sort_unstable();
        assert_eq!(a, b, "the pages named other ids than the whole read");
        assert_eq!(
            queued_page(&db, QueueCursor::Start, 3).unwrap().chunks,
            queued_page(&db, QueueCursor::Start, 3).unwrap().chunks,
            "a new sweep starts at the beginning again"
        );
    }

    /// K7-10: a pass kept one String per shard that did not drop; it counts every problem and
    /// keeps the first [`ERRORS_SHOWN`] as text.
    #[test]
    fn k7_10_a_pass_keeps_a_few_errors_and_counts_the_rest() {
        let mut e = Errors::default();
        for i in 0..10_000 {
            e.push(|| format!("shard {i}"));
        }
        let mut more = Errors::default();
        for i in 0..3 {
            more.push(|| format!("disk {i}"));
        }
        e.extend(more);
        assert_eq!(e.len(), 10_003);
        assert_eq!(e.shown.len(), ERRORS_SHOWN);
        assert_eq!(e.first(), Some("shard 0"));
    }

    fn apply(db: &mut MetaDb, index: u64, req: RaftRequest) -> RaftResponse {
        let tx = db.conn.transaction().unwrap();
        let r = MetaDb::apply(&tx, index, &req).unwrap();
        tx.commit().unwrap();
        r
    }

    const ROOMY: QuotaCheck = QuotaCheck::Enforce(StoredBytes(u64::MAX));

    fn open(session: u8, nonce: [u8; 32]) -> RaftRequest {
        RaftRequest::SessionOpen {
            bucket: "b".into(),
            session: [session; 16],
            nonce,
            reserved: 100,
            chunk_limit: 3,
            ttl_secs: 3600,
            at: 10,
            quota: ROOMY,
            replaces: None,
        }
    }

    fn abort(session: u8, at: i64) -> RaftRequest {
        RaftRequest::SessionAbort {
            session: [session; 16],
            at,
        }
    }

    /// A commit of `n` chunks from `nonce` in session `session`, the proof checked.
    fn commit(session: u8, nonce: [u8; 32], n: u32) -> RaftRequest {
        RaftRequest::Commit {
            bucket: "b".into(),
            key: "k".into(),
            meta: ObjectMeta {
                size: azlin_proto::units::ByteSize::new(u64::from(n) * 100),
                etag: "e".into(),
                created_at: 11,
                chunks: (0..n)
                    .map(|i| ChunkRef::placed(chunk_id(&nonce, 0, i), 100, [1; 32], 7))
                    .collect(),
                ..Default::default()
            },
            if_match: None,
            if_none_match_any: false,
            quota: ROOMY,
            proof: Proof {
                session: [session; 16],
                object: 0,
                receipts: Vec::new(),
                missing: Vec::new(),
                shards: Vec::new(),
                checked: true,
            },
        }
    }

    /// K2-2: a server of the block reads a committed write's nonce from the log, opens a session
    /// of its own under it and aborts that. The ended session's possible chunk ids are the
    /// committed object's, and before the fix every server's GC dropped its shards: reads failed
    /// and repair had no source. They are never named now, neither while the write's session row
    /// holds the nonce nor after it expired (the chunks are referenced); a session that really
    /// ended still has its ids named.
    #[test]
    fn k2_2_an_aborted_session_under_a_committed_write_s_nonce_drops_none_of_its_chunks() {
        let mut db = MetaDb::open_memory().unwrap();
        let victim = [7u8; 32];
        assert_eq!(apply(&mut db, 1, open(1, victim)), RaftResponse::Ok);
        let r = apply(&mut db, 2, commit(1, victim, 2));
        assert!(matches!(r, RaftResponse::Written { .. }), "{r:?}");
        // the peer's session under the committed write's nonce, and its abort
        assert_eq!(apply(&mut db, 3, open(2, victim)), RaftResponse::Ok);
        assert_eq!(apply(&mut db, 4, abort(2, 12)), RaftResponse::Ok);
        // a session that really ended
        let ended = [9u8; 32];
        assert_eq!(apply(&mut db, 5, open(3, ended)), RaftResponse::Ok);
        assert_eq!(apply(&mut db, 6, abort(3, 13)), RaftResponse::Ok);
        let live = [chunk_id(&victim, 0, 0), chunk_id(&victim, 0, 1)];
        let q = queued(&db).unwrap();
        for c in &live {
            assert!(
                !q.chunks.contains(c),
                "K2-2: a committed object's chunk is queued for every server's GC: {q:?}"
            );
        }
        for i in 0..3 {
            assert!(
                q.chunks.contains(&chunk_id(&ended, 0, i)),
                "an ended session's chunk {i} is still dropped: {q:?}"
            );
        }
        assert_eq!(q.chunks.len(), 3, "{q:?}");
        // the committed session's row ends with its time; the chunks stay referenced
        let tick = RaftRequest::Retention {
            at: 5000,
            uploads_before: 0,
            cold_before: 0,
            purge: Vec::new(),
        };
        apply(&mut db, 7, tick);
        assert!(
            db.session(&[1; 16]).unwrap().is_none(),
            "the session expired"
        );
        let q = queued(&db).unwrap();
        for c in &live {
            assert!(
                !q.chunks.contains(c),
                "K2-2: a referenced chunk is queued once its session expired: {q:?}"
            );
        }
        assert!(
            q.chunks.contains(&chunk_id(&ended, 0, 0)),
            "the ended session's ids are still named: {q:?}"
        );
    }

    /// K2-2: the same against a write still in flight (its session open, its shards being
    /// written): the peer's ended session under its nonce names nothing, and the write commits
    /// with its shards in place.
    #[test]
    fn k2_2_an_aborted_session_under_an_open_write_s_nonce_drops_nothing() {
        let mut db = MetaDb::open_memory().unwrap();
        let victim = [7u8; 32];
        assert_eq!(apply(&mut db, 1, open(1, victim)), RaftResponse::Ok);
        assert_eq!(apply(&mut db, 2, open(2, victim)), RaftResponse::Ok);
        assert_eq!(apply(&mut db, 3, abort(2, 12)), RaftResponse::Ok);
        let q = queued(&db).unwrap();
        assert!(
            q.chunks.is_empty(),
            "K2-2: an open write's chunk ids are queued for the GC: {q:?}"
        );
        assert!(q.oldest.is_some(), "the orphan row is there, only not used");
    }

    /// K2-2 (TESTREVIEW27): the whole way to the disks. A committed version's chunk, whose nonce
    /// a peer's opened-and-aborted session carries into `orphans`, keeps its shards: the queues
    /// do not name it, and a GC pass over what they name leaves them live, while an ended
    /// session's own shard goes.
    #[tokio::test]
    async fn gc_never_drops_a_chunk_a_committed_version_references() {
        let mut db = MetaDb::open_memory().unwrap();
        let n = [7u8; 32];
        assert_eq!(apply(&mut db, 1, open(1, n)), RaftResponse::Ok);
        let r = apply(&mut db, 2, commit(1, n, 1));
        assert!(matches!(r, RaftResponse::Written { .. }), "{r:?}");
        assert_eq!(apply(&mut db, 3, open(2, n)), RaftResponse::Ok);
        assert_eq!(apply(&mut db, 4, abort(2, 12)), RaftResponse::Ok);
        let ended = [9u8; 32];
        assert_eq!(apply(&mut db, 5, open(3, ended)), RaftResponse::Ok);
        assert_eq!(apply(&mut db, 6, abort(3, 13)), RaftResponse::Ok);
        let live = chunk_id(&n, 0, 0);
        let dead = chunk_id(&ended, 0, 0);
        let q = queued(&db).unwrap();
        assert!(
            !q.chunks.contains(&live),
            "K2-2: the committed chunk is queued: {q:?}"
        );
        let dir = tempfile::tempdir().unwrap();
        let s = store(dir.path());
        for pos in 0..2 {
            put(&s, live, pos).await;
            put(&s, dead, pos).await;
        }
        let (dropped, errors) = drop_chunks(&s, &q.chunks).await;
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(dropped, 2, "the ended session's two shards");
        let held = s
            .peek(
                1,
                vec![key(live, 0), key(live, 1), key(dead, 0), key(dead, 1)],
            )
            .await
            .unwrap();
        assert!(
            matches!(held[0], Held::Live { .. }) && matches!(held[1], Held::Live { .. }),
            "K2-2: the committed version's shards were dropped: {held:?}"
        );
        assert!(!matches!(held[2], Held::Live { .. }), "{held:?}");
        assert!(!matches!(held[3], Held::Live { .. }), "{held:?}");
    }

    /// TESTREVIEW27 (K2-2): an ambiguous commit is followed by the writer's abort, which applies
    /// after the commit. It changes nothing: the answer is Ok, nothing is orphaned, and the
    /// committed chunk is never queued for the GC.
    #[test]
    fn a_late_abort_after_the_commit_orphans_nothing() {
        let mut db = MetaDb::open_memory().unwrap();
        let n = [7u8; 32];
        assert_eq!(apply(&mut db, 1, open(1, n)), RaftResponse::Ok);
        let r = apply(&mut db, 2, commit(1, n, 2));
        assert!(matches!(r, RaftResponse::Written { .. }), "{r:?}");
        assert_eq!(apply(&mut db, 3, abort(1, 12)), RaftResponse::Ok);
        assert!(db.orphans(10).unwrap().is_empty(), "nothing orphaned");
        let q = queued(&db).unwrap();
        assert!(q.chunks.is_empty(), "{q:?}");
        assert!(q.oldest.is_none());
        assert!(matches!(
            db.chunk(&chunk_id(&n, 0, 0)),
            azlin_proto::outcome::Read::Found(_)
        ));
        assert!(
            db.object("b", "k", false).unwrap().is_some(),
            "the write stays"
        );
    }

    /// K2-2 at the leader: a session under a nonce that another session, an ended one or a
    /// committed chunk holds is in use; the same session asking again (a forward retried, R10)
    /// and a fresh nonce are not.
    #[test]
    fn k2_2_the_leader_tells_a_nonce_another_write_holds() {
        let mut db = MetaDb::open_memory().unwrap();
        let victim = [7u8; 32];
        assert!(!db.nonce_in_use(&victim, &[1; 16]).unwrap());
        assert_eq!(apply(&mut db, 1, open(1, victim)), RaftResponse::Ok);
        assert!(
            db.nonce_in_use(&victim, &[2; 16]).unwrap(),
            "an open session's"
        );
        assert!(
            !db.nonce_in_use(&victim, &[1; 16]).unwrap(),
            "its own session again (R10)"
        );
        assert!(!db.nonce_in_use(&[8; 32], &[2; 16]).unwrap(), "a fresh one");
        let r = apply(&mut db, 2, commit(1, victim, 1));
        assert!(matches!(r, RaftResponse::Written { .. }), "{r:?}");
        let tick = RaftRequest::Retention {
            at: 5000,
            uploads_before: 0,
            cold_before: 0,
            purge: Vec::new(),
        };
        apply(&mut db, 3, tick);
        assert!(
            db.nonce_in_use(&victim, &[2; 16]).unwrap(),
            "a committed chunk's, after its session expired"
        );
        assert_eq!(apply(&mut db, 4, open(5, [6; 32])), RaftResponse::Ok);
        assert_eq!(apply(&mut db, 5, abort(5, 5001)), RaftResponse::Ok);
        assert!(
            db.nonce_in_use(&[6; 32], &[2; 16]).unwrap(),
            "an ended one's"
        );
    }

    /// REVIEW28 B3-3: `drop_on_disk` deleted one shard at a time, and each delete cost the
    /// writer's 5 ms commit window and one fdatasync (40 to 70 deletes a second for a whole
    /// server): a purge of a few TiB took days, and the leader ended the queue's rows after one
    /// (`GcDone`), stranding the rest on the disks for good. The deletes of a group go to the
    /// writer together and share its syncs.
    #[tokio::test]
    async fn b3_3_a_drop_of_many_shards_takes_few_synced_batches() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(dir.path());
        let chunks: Vec<[u8; 16]> = (0..200u32)
            .map(|i| {
                let mut c = [0xA5u8; 16];
                c[..4].copy_from_slice(&i.to_le_bytes());
                c
            })
            .collect();
        for c in &chunks {
            put(&s, *c, 0).await;
        }
        let batches = |s: &ShardStore| s.stats().iter().find(|d| d.disk == 1).unwrap().batches;
        let before = batches(&s);
        let (dropped, errors) = drop_chunks(&s, &chunks).await;
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(dropped, 200);
        let used = batches(&s) - before;
        assert!(
            used <= 200 / 8,
            "200 deletes took {used} synced batches, one each"
        );
        // and every one of them is gone
        let held = s
            .peek(1, chunks.iter().map(|c| key(*c, 0)).collect())
            .await
            .unwrap();
        assert!(held.iter().all(|h| !matches!(h, Held::Live { .. })));
    }

    /// REVIEW28 B3-3: the retention tick ends nothing while the clock sync fails, and the GC
    /// ended every row older than a day by a clock that may have run ahead.
    #[test]
    fn b3_3_the_leader_ends_no_rows_while_its_clock_sync_fails() {
        let t = 10 * 86_400;
        let day = GC_GRACE_SECS.to_i64();
        let old = Some(t - day - 1);
        assert_eq!(gc_ends_before(t, old, 0, false), Some(t - day));
        assert_eq!(
            gc_ends_before(t, old, 0, true),
            None,
            "a clock that may run ahead ends nothing"
        );
        assert_eq!(
            gc_ends_before(t, Some(t - 100), 0, false),
            None,
            "no row is a day old"
        );
        assert_eq!(
            gc_ends_before(t, Some(t - day), 0, false),
            None,
            "a row of exactly a day"
        );
        assert_eq!(gc_ends_before(t, None, 0, false), None, "no rows");
        assert_eq!(
            gc_ends_before(t, old, t - 3599, false),
            None,
            "once an hour"
        );
        assert_eq!(gc_ends_before(t, old, t - 3600, false), Some(t - day));
    }

    /// REVIEW28 B3-3 step 2: the queues end at the sweep every server finished, not at the clock.
    #[test]
    fn b3_3_the_queues_end_at_the_sweep_every_server_finished_not_at_the_clock() {
        let t = 100 * 86_400;
        let g = GC_GRACE_SECS;
        let h = t - GC_HOLD_MAX.to_i64();
        let day = g.to_i64();
        assert_eq!(
            gc_end_before(t, g, h, &[Read::Found(t - 3600), Read::Found(t - 10)]),
            t - day,
            "all swept after the clock rule"
        );
        assert_eq!(
            gc_end_before(
                t,
                g,
                h,
                &[Read::Found(t - 3600), Read::Found(t - 30 * 3600)]
            ),
            t - 30 * 3600,
            "one server is 30 h behind"
        );
        assert_eq!(
            gc_end_before(t, g, h, &[Read::Found(t - 10), Read::Absent]),
            h,
            "a server that has no clean sweep yet holds the rows to the cap"
        );
        assert_eq!(
            gc_end_before(t, g, h, &[Read::Found(t - 10), Read::Failed("no answer".into())]),
            h,
            "a server that could not be asked is not counted as swept: the rows are held to the cap"
        );
        assert_eq!(
            gc_end_before(t, g, h, &[Read::Found(t - 40 * 86_400)]),
            h,
            "never further back than the cap"
        );
        assert_eq!(gc_end_before(t, g, h, &[]), t - day, "no reports");
    }

    /// X-DELTA-OPS-CMD-11 (gc.rs, `sweep_reports`): the ask of a server's last clean sweep was
    /// `.await.ok().flatten()`, so "it could not be asked" (an old release's 404, a body that does not
    /// decode, nothing listening) and "it has no clean sweep yet" were the same `None`, and nothing
    /// said which. Each ask is a `Read` now - found, absent (it answered: none yet) or failed with
    /// its reason - and the leader holds the rows for a failed ask as for an absent one: a server
    /// that could not be asked is never counted as swept. Asked of real cluster peers (the client and
    /// the server the nodes use, on loopback): one that swept, one with none yet, an old release, a
    /// body that is no report, and a port nothing listens on. RED on the old code: it returned
    /// `Option`s (a mutant that collapses the failure again, `.ok().flatten()` in `ask_sweeps`, fails
    /// the three `Failed` answers; counting a failed ask as swept in `gc_end_before` fails the rows
    /// held for it).
    #[tokio::test]
    async fn x_delta_ops_cmd_11_a_peer_whose_sweep_cannot_be_read_is_failed_not_swept() {
        use crate::s3d::cluster::{self, Peer, RpcHandler};
        use hyper::StatusCode;
        use std::future::Future;
        use std::pin::Pin;

        /// A peer that answers every `GET /rpc/gc` with `answer`.
        struct GcPeer((StatusCode, Bytes));
        impl RpcHandler for GcPeer {
            fn handle(
                &self,
                _: Peer,
                _: String,
                path: String,
                _: http::HeaderMap,
                _: Bytes,
            ) -> Pin<Box<dyn Future<Output = (StatusCode, Bytes)> + Send + '_>> {
                let answer = if path == "/rpc/gc" {
                    self.0.clone()
                } else {
                    (StatusCode::IM_A_TEAPOT, Bytes::new())
                };
                Box::pin(async move { answer })
            }
        }
        async fn peer(answer: (StatusCode, Bytes)) -> String {
            let listener = cluster::bind("127.0.0.1:0".parse().unwrap()).await.unwrap();
            let addr = listener.local_addr().unwrap().to_string();
            tokio::spawn(cluster::serve(listener, None, Arc::new(GcPeer(answer))));
            addr
        }

        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let control = crate::s3d::control::Control::new(
            1,
            None,
            None,
            azlin_proto::keys::BoxKey::generate(),
            Duration::from_secs(10),
            86_400,
        );
        let client = cluster::Client::new(Arc::new(control), None);
        let t = 100 * 86_400;
        let ok = |body: Bytes| (StatusCode::OK, body);
        let answers = [
            (
                2u64,
                peer(ok(Bytes::from(azlin_proto::rpc::encode(&Some(t - 3600))))).await,
            ),
            (
                3,
                peer(ok(Bytes::from(azlin_proto::rpc::encode(&None::<i64>)))).await,
            ),
            (
                4,
                peer((StatusCode::NOT_FOUND, Bytes::from_static(b"no such route"))).await,
            ),
            (5, peer(ok(Bytes::from_static(&[0xff; 3]))).await),
            // a port below the ephemeral range: nothing listens on it
            (6, "127.0.0.1:1".to_string()),
        ];
        for (id, addr) in &answers {
            client
                .addr_override
                .write()
                .unwrap()
                .insert(*id, addr.clone());
        }
        let peers: Vec<u64> = answers.iter().map(|(id, _)| *id).collect();
        let reports = ask_sweeps(&client, &peers).await;
        assert_eq!(reports.len(), 5, "{reports:?}");
        assert_eq!(reports[0], Read::Found(t - 3600), "it swept");
        assert_eq!(reports[1], Read::Absent, "it answered: none yet");
        for (i, why) in [(2, "404"), (3, "decode"), (4, "not sent")] {
            match &reports[i] {
                Read::Failed(said) => assert!(said.contains(why), "{i}: {said}"),
                other => panic!("peer {} could not be asked and is {other:?}", answers[i].0),
            }
        }
        // a failed ask is not a sweep, whatever else the leader knows: the rows are held to the cap
        let (g, h) = (GC_GRACE_SECS, t - GC_HOLD_MAX.to_i64());
        assert_eq!(
            gc_end_before(t, g, h, &reports[..1]),
            t - g.to_i64(),
            "the one server that swept holds nothing back"
        );
        for failed in &reports[2..] {
            let both = [Read::Found(t - 10), failed.clone()];
            assert_eq!(
                gc_end_before(t, g, h, &both),
                h,
                "{failed:?} counted as swept"
            );
        }
    }

    /// REVIEW28 B3-7: the dropped-chunks memory was capped in chunks, and a chunk is one record
    /// per disk: a 12-disk server held twelve times the cap in memory, in the copy the save
    /// made and in the file. The cap counts records, and the memory starts over past it.
    #[test]
    fn b3_7_the_done_set_is_bounded_in_records_not_in_chunks() {
        let mut done = Dropped::default();
        // 9 chunks on 12 disks: 108 records, 9 chunks
        for i in 0..9u8 {
            for disk in 1..=12 {
                done.mark([i; 16], disk);
            }
        }
        assert_eq!((done.chunks.len(), done.records()), (9, 108));
        assert!(!done.forget_if_over_cap(108), "at the cap it stays");
        assert_eq!(done.records(), 108);
        let before = done.generation();
        assert!(
            done.forget_if_over_cap(100),
            "over the cap in records, though only 9 chunks"
        );
        assert_eq!((done.chunks.len(), done.records()), (0, 0));
        assert_ne!(done.generation(), before, "a reset is a change");
        // a chunk marked for a disk twice is one record
        let mut once = Dropped::default();
        once.mark([1; 16], 1);
        once.mark([1; 16], 1);
        assert_eq!(once.records(), 1);
    }

    /// REVIEW28 B3-7: the loop compared the whole set with a copy of it (`done != saved`, an
    /// O(n) compare, and the copy held a second set); it compares two integers now: the
    /// generation moves with every change and with no other thing.
    #[test]
    fn b3_7_an_unchanged_set_keeps_its_generation_and_a_change_moves_it() {
        let mut d = Dropped::default();
        let g0 = d.generation();
        d.mark([1; 16], 1);
        let g1 = d.generation();
        assert_ne!(g0, g1);
        d.mark([1; 16], 1);
        assert_eq!(d.generation(), g1, "the same record again");
        let keep: HashSet<[u8; 16]> = [[1u8; 16]].into_iter().collect();
        d.keep_only(&keep);
        assert_eq!(d.generation(), g1, "nothing left the set");
        d.keep_only(&HashSet::new());
        assert_ne!(d.generation(), g1, "a chunk left it");
        assert_eq!(d.records(), 0);
        // loaded from its file: the set equals the saved one, whatever the counters say
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join(DONE_FILE);
        let mut set = Dropped::default();
        set.mark([3; 16], 7);
        set.mark([3; 16], 8);
        save_done(&p, &set).unwrap();
        let loaded = load_done(&p);
        assert_eq!(loaded, set);
        assert_eq!(loaded.records(), 2);
    }

    /// X-DELTA-NODE-DATA-12: the memory started over at the START of the next pass, so a save
    /// after a pass that took it past its bound wrote up to 58 MB (the node's bound, 2^21 records,
    /// plus one pass over 12 disks) while the next start read 42 MB at most: it refused its own
    /// file ("more than cap bytes"), started empty and looked at the whole queue on every disk
    /// again. The bound here is 5 records; three disks and four queued chunks are 12 after one
    /// pass. RED by reasoning: on the old code the pass keeps its 12 records, the save writes 240
    /// bytes against the load's 100, `read_regular` refuses the file and the load answers the
    /// empty memory: the first assertion fails ("kept 12 records past a bound of 5").
    #[tokio::test]
    async fn x_delta_node_data_12_a_save_after_a_pass_over_the_bound_is_a_file_the_next_start_reads(
    ) {
        let dir = tempfile::tempdir().unwrap();
        let s = store_of(dir.path(), &[1, 2, 3]);
        let queued: Vec<[u8; 16]> = (1..=4u8).map(|i| [i; 16]).collect();
        let path = dir.path().join(DONE_FILE);

        let mut done = Dropped::within(5);
        let work = done.pass(&s, &queued).await;
        assert_eq!((work.errors.len(), work.chunks), (0, 4), "{work:?}");
        assert!(
            done.records() <= 5,
            "the pass kept {} records past a bound of 5: the save after it is a file the next \
             start refuses",
            done.records()
        );
        save_done(&path, &done).unwrap();
        assert_eq!(
            load_done_within(&path, 5),
            done,
            "the next start did not read the file the save wrote"
        );
        let on_disk = std::fs::metadata(&path).unwrap().len();
        assert!(on_disk <= 5 * DONE_RECORD as u64, "{on_disk} bytes");

        // the negative control at the same size: a pass that stays within its bound loses nothing
        let mut kept = Dropped::within(12);
        kept.pass(&s, &queued).await;
        assert_eq!(
            kept.records(),
            12,
            "within the bound the pass forgets nothing"
        );
        save_done(&path, &kept).unwrap();
        let back = load_done_within(&path, 12);
        assert_eq!(back, kept);
        assert_eq!(back.records(), 12);
    }
}
