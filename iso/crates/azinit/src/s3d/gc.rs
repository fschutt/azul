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

use std::collections::HashSet;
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

/// The queues from `db`.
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
    for o in db.orphans(ORPHANS_MAX)? {
        older(o.at);
        chunks.extend((0..o.chunk_limit.min(ORPHAN_IDS_MAX)).map(|i| chunk_id(&o.nonce, 0, i)));
    }
    q.chunks = chunks;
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
    let keys = shard_keys(chunks);
    let mut dropped = 0u64;
    let mut errors = Vec::new();
    for disk in store.serving_ids() {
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
    }
    (dropped, errors)
}

/// The garbage collection on this server: every [`GC_EVERY`] (or at once when woken,
/// [`GcState::wake`]), the queued chunks' shards leave its disks; on the leader, the rows older
/// than [`GC_GRACE_SECS`] end, at most once an hour.
pub async fn gc_loop(node: Arc<Node>) {
    let mut done: HashSet<[u8; 16]> = HashSet::new();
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
        // what left the queues is forgotten; what was dropped and is still queued needs nothing
        let still: HashSet<[u8; 16]> = q.chunks.iter().copied().collect();
        done.retain(|c| still.contains(c));
        if done.len() > DONE_MAX {
            done.clear();
        }
        let todo: Vec<[u8; 16]> = q
            .chunks
            .iter()
            .copied()
            .filter(|c| !done.contains(c))
            .collect();
        let mut pass = Pass {
            at: crate::util::now(),
            queued: q.chunks.len() as u64,
            ..Pass::default()
        };
        if !todo.is_empty() {
            let (dropped, errors) = drop_chunks(&svc.store, &todo).await;
            pass.dropped = dropped;
            pass.errors = errors.len() as u64;
            if dropped > 0 {
                log::info!(
                    target: "azlin::gc",
                    "{dropped} shards of {} chunks nobody references dropped",
                    todo.len()
                );
            }
            if errors.is_empty() {
                done.extend(todo);
            } else {
                // tried again next pass; a disk that stays failed is out of service anyway
                log::warn!(
                    target: "azlin::gc",
                    "dropping the shards of deleted chunks: {} errors, the first: {}",
                    errors.len(),
                    errors.first().map(String::as_str).unwrap_or_default()
                );
            }
        }
        node.gc.record(pass);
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
    use crate::s3d::store::faults::Faults;
    use crate::s3d::store::shard::{BurnInGate, DiskSpec, ShardConfig};
    use azlin_proto::shard::PutShard;
    use bytes::Bytes;

    fn store(root: &std::path::Path) -> ShardStore {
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
        let spec = DiskSpec {
            id: 1,
            dir: root.join("azlin-data1"),
            index: None,
            tag: String::new(),
        };
        ShardStore::open(
            vec![spec],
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
        let bytes = vec![pos; 1000];
        let req = PutShard {
            from: 9,
            disk: 1,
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
}
