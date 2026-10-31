//! The garbage collection's delete queues (M31, OD10; monetization5 §8.6).
//!
//! The metadata group knows exactly which chunks nobody references any more. A purge, a part
//! sent again or an aborted upload drops a placed chunk's last reference and queues it in
//! `deletes`; a session that ended without a commit is queued in `orphans` with the nonce its
//! chunk ids come from. Every server reads both queues from its own meta.db (applied entries
//! only, so a chunk something still references is never in them: a placed chunk enters meta.db
//! only through its commit and never comes back once its last reference went), drops the shards
//! of those chunks from all its disks (a tombstone each, synced), and compaction later gives the
//! space back. The leader ends the queues' rows a day after they were queued
//! ([`RaftRequest::GcDone`]), when every running server has long dropped them.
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
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use azlin_proto::ingest::chunk_id;
use azlin_proto::placement::{pg_of, SHARDS};
use azlin_proto::raft::RaftRequest;
use azlin_proto::shard::{Held, ShardKey, MAX_PEEK};

use super::meta::db::{MetaDb, MetaError};
use super::store::shard::ShardStore;
use super::Node;

/// How often a server reads the queues.
pub const GC_EVERY: Duration = Duration::from_secs(300);
/// How long a queued row stays: every running server drops its shards within minutes, and the
/// leader ends the rows after this.
pub const GC_GRACE_SECS: i64 = 86_400;
/// The most chunk ids one ended session can have used: a PUT or a part is at most 5 GiB, 1280
/// chunks of 4 MiB, and one Raft entry takes no more than this.
const ORPHAN_IDS_MAX: u32 = super::raft::MAX_CHUNKS_PER_ENTRY as u32;
/// Rows read from `deletes` per page.
const PAGE: usize = 1000;
/// Sessions read from `orphans` per pass.
const ORPHANS_MAX: usize = 10_000;
/// The dropped chunks a server remembers, so a pass does not look again at what it dropped
/// already; past it the memory starts over (looking again finds nothing to drop).
const DONE_MAX: usize = 1 << 20;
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
/// The disks of one server [`DONE_FILE`]'s size cap allows for.
const DONE_DISKS_MAX: u64 = 64;

/// What [`DONE_FILE`] at `path` holds. None there: nothing. One that does not read is said (the
/// chunks are looked at again, which drops nothing twice).
pub fn load_done(path: &std::path::Path) -> Dropped {
    let cap = (DONE_MAX as u64) * (DONE_RECORD as u64) * DONE_DISKS_MAX;
    let bytes = match crate::util::safe_fs::read_regular(path, cap) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Dropped::default(),
        Err(e) => {
            crate::event!(
                log::Level::Warn,
                "gc",
                "{}: {e}; the dropped chunks are looked at again",
                path.display()
            );
            return Dropped::default();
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
        return Dropped::default();
    }
    let mut done = Dropped::default();
    for r in bytes.chunks_exact(DONE_RECORD) {
        let (Ok(chunk), Ok(disk)) = (
            <[u8; 16]>::try_from(&r[..16]),
            <[u8; 4]>::try_from(&r[16..]),
        ) else {
            continue;
        };
        done.0
            .entry(chunk)
            .or_default()
            .insert(u32::from_le_bytes(disk));
    }
    done
}

/// Writes `done` to [`DONE_FILE`] at `path` (sorted, so the same set writes the same bytes).
pub fn save_done(path: &std::path::Path, done: &Dropped) -> std::io::Result<()> {
    let mut records: Vec<([u8; 16], u32)> = done
        .0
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
}

/// One pass over the queues.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct Pass {
    pub at: i64,
    /// Chunk ids the queues named.
    pub queued: u64,
    /// Shards dropped from this server's disks.
    pub dropped: u64,
    /// What went wrong on the way (each tried again next pass).
    pub errors: u64,
}

impl GcState {
    fn record(&self, pass: Pass) {
        *self.last.lock().unwrap_or_else(|p| p.into_inner()) = Some(pass);
    }

    /// The last pass, for `/admin/status`.
    pub fn status_json(&self) -> serde_json::Value {
        let last = *self.last.lock().unwrap_or_else(|p| p.into_inner());
        serde_json::json!({ "every_secs": GC_EVERY.as_secs(), "last": last })
    }
}

/// What the queues hold, as this server's meta.db has them.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Queues {
    /// Every chunk id to drop: each `deletes` row's, and every id an `orphans` session could
    /// have used (object 0, up to its chunk limit, at most [`ORPHAN_IDS_MAX`]).
    pub chunks: Vec<[u8; 16]>,
    /// When the oldest row was queued; none when both queues are empty.
    pub oldest: Option<i64>,
}

/// The queues from `db`. A queue row is a claim that nobody references a chunk, and the GC never
/// takes a claim over what meta.db holds (K2-2): an ended session whose nonce a session row still
/// holds names another write's chunks (a peer opened and aborted a session under a nonce it read
/// from the log), so none of its ids is named; and no id with a `chunks` row is named, whichever
/// queue says so.
pub fn queued(db: &MetaDb) -> Result<Queues, MetaError> {
    let mut q = Queues::default();
    let mut older = |at: i64| {
        q.oldest = Some(q.oldest.map_or(at, |o| o.min(at)));
    };
    let mut chunks = Vec::new();
    let mut after = None;
    loop {
        let page = db.deletes(after, PAGE)?;
        let full = page.len() >= PAGE;
        for r in &page {
            older(r.at);
            chunks.push(r.chunk);
        }
        match page.last() {
            Some(last) if full => after = Some((last.pg, last.chunk)),
            _ => break,
        }
    }
    let mut foreign = 0u64;
    for o in db.orphans(ORPHANS_MAX)? {
        older(o.at);
        if !db.orphan_droppable(&o)? {
            foreign += 1;
            continue;
        }
        chunks.extend((0..o.chunk_limit.min(ORPHAN_IDS_MAX)).map(|i| chunk_id(&o.nonce, 0, i)));
    }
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

/// Drops the shards of `chunks` from every disk of this server that serves: whatever a disk's
/// index holds live under their keys is deleted (a tombstone, synced); nothing else is written.
/// The shards dropped, and what went wrong on the way (one line per disk or shard).
pub async fn drop_chunks(store: &ShardStore, chunks: &[[u8; 16]]) -> (u64, Vec<String>) {
    let mut dropped = 0u64;
    let mut errors = Vec::new();
    for disk in store.serving_ids() {
        let (n, e) = drop_on_disk(store, disk, chunks).await;
        dropped += n;
        errors.extend(e);
    }
    (dropped, errors)
}

/// [`drop_chunks`] on map disk `disk` alone.
async fn drop_on_disk(store: &ShardStore, disk: u32, chunks: &[[u8; 16]]) -> (u64, Vec<String>) {
    let keys = shard_keys(chunks);
    let mut dropped = 0u64;
    let mut errors = Vec::new();
    for batch in keys.chunks(MAX_PEEK) {
        let held = match store.peek(disk, batch.to_vec()).await {
            Ok(h) => h,
            Err(e) => {
                errors.push(format!("disk {disk}: {e}"));
                break;
            }
        };
        for (key, h) in batch.iter().zip(held) {
            if !matches!(h, Held::Live { .. }) {
                continue;
            }
            match store.delete(disk, key).await {
                Ok(true) => dropped += 1,
                Ok(false) => {}
                Err(e) => errors.push(format!(
                    "disk {disk}, chunk {} shard {}: {e}",
                    azlin_proto::hex(&key.chunk),
                    key.pos
                )),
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
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Dropped(HashMap<[u8; 16], BTreeSet<u32>>);

/// One pass's work: the shards dropped, the errors, and the chunks some disk still needed.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct PassWork {
    pub dropped: u64,
    pub errors: Vec<String>,
    pub chunks: usize,
}

impl Dropped {
    /// One pass over the `queued` chunks: each one's shards dropped from every serving disk that
    /// has not had them dropped yet; what left the queues is forgotten.
    pub async fn pass(&mut self, store: &ShardStore, queued: &[[u8; 16]]) -> PassWork {
        let still: HashSet<[u8; 16]> = queued.iter().copied().collect();
        self.0.retain(|c, _| still.contains(c));
        if self.0.len() > DONE_MAX {
            self.0.clear();
        }
        let mut work = PassWork::default();
        let mut touched: HashSet<[u8; 16]> = HashSet::new();
        for disk in store.serving_ids() {
            let todo: Vec<[u8; 16]> = queued
                .iter()
                .copied()
                .filter(|c| !self.0.get(c).is_some_and(|d| d.contains(&disk)))
                .collect();
            if todo.is_empty() {
                continue;
            }
            let (n, errors) = drop_on_disk(store, disk, &todo).await;
            work.dropped += n;
            if errors.is_empty() {
                for c in &todo {
                    self.0.entry(*c).or_default().insert(disk);
                }
            }
            work.errors.extend(errors);
            touched.extend(todo);
        }
        work.chunks = touched.len();
        work
    }
}

/// The garbage collection on this server: every [`GC_EVERY`] (or at once when woken,
/// [`GcState::wake`]), the queued chunks' shards leave its disks; on the leader, the rows older
/// than [`GC_GRACE_SECS`] end, at most once an hour.
pub async fn gc_loop(node: Arc<Node>) {
    let done_file = node.home.file(crate::s3d::state::StateFile::GcDone);
    let mut done = load_done(&done_file);
    let mut saved = done.clone();
    let mut saved_at = 0i64;
    let mut ended_at = 0i64;
    loop {
        tokio::select! {
            () = tokio::time::sleep(GC_EVERY) => {}
            () = node.gc.wake.notified() => {}
        }
        if node.draining.load(Ordering::Relaxed) {
            continue;
        }
        let Some(svc) = node.shards.get().cloned() else {
            continue;
        };
        let sm = node.sm.clone();
        let q = match tokio::task::spawn_blocking(move || queued(&sm.lock())).await {
            Ok(Ok(q)) => q,
            Ok(Err(e)) => {
                log::warn!(target: "azlin::gc", "the delete queues do not read: {e}");
                continue;
            }
            Err(e) => {
                log::warn!(target: "azlin::gc", "reading the delete queues: {e}");
                continue;
            }
        };
        let mut pass = Pass {
            at: crate::util::now(),
            queued: q.chunks.len() as u64,
            ..Pass::default()
        };
        let work = done.pass(&svc.store, &q.chunks).await;
        pass.dropped = work.dropped;
        pass.errors = work.errors.len() as u64;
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
                work.errors.first().map(String::as_str).unwrap_or_default()
            );
        }
        node.gc.record(pass);
        let t_now = crate::util::now();
        if done != saved && t_now.saturating_sub(saved_at) >= DONE_SAVE_SECS {
            match save_done(&done_file, &done) {
                Ok(()) => {
                    saved = done.clone();
                    saved_at = t_now;
                }
                Err(e) => log::warn!(target: "azlin::gc", "{}: {e}", done_file.display()),
            }
        }
        // the leader ends what every running server had a day to drop
        let t = crate::util::now();
        let due = q.oldest.is_some_and(|o| o < t - GC_GRACE_SECS);
        if due && t - ended_at >= 3600 && node.raft.is_leader().await {
            match node
                .propose(RaftRequest::GcDone {
                    before: t - GC_GRACE_SECS,
                })
                .await
            {
                Ok(_) => ended_at = t,
                Err(e) => log::info!(
                    target: "azlin::gc",
                    "ending the delete queues' old rows: {e} (tried again within the hour)"
                ),
            }
        }
    }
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
        done.0.entry([1u8; 16]).or_default().extend([1, 2]);
        done.0.entry([9u8; 16]).or_default().insert(300);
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
    use crate::s3d::store::shard::{BurnInGate, DiskSpec, ShardConfig};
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
        ShardStore::open(
            ids.iter().map(|id| spec(root, *id)).collect(),
            ed25519_dalek::SigningKey::from_bytes(&[7; 32]),
            Arc::new(Faults::default()),
            cfg,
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
        // out of the queues: forgotten
        done.pass(&s, &[]).await;
        assert!(done.0.is_empty());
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
                size: u64::from(n) * 100,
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
}
