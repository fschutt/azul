//! `meta.db`: the Raft state machine in SQLite (WAL mode). Every node applies the same entries in
//! the same order, so every query here must be deterministic given the log.
//!
//! Tables: `objects` (every version; a tombstone keeps `deleted_at`), `chunks` (shared by copies,
//! refcounted), `uploads` / `parts`, `missing` (slot, chunk) for repair, `garbage` per slot and volume,
//! `bucket_usage`, and `sm_meta` for openraft's applied state and membership.
//!
//! Placed writes add: `sessions` (an upload's nonce and the bytes it holds against the quota; a
//! committed one keeps its answer until it expires, so a repeated commit gets the same answer),
//! `orphans` (sessions that ended without a commit: the garbage collection derives their possible
//! chunk ids from the nonce), `deletes` (placed chunks nobody references, per placement group, for
//! the group's disks to drop), `degraded` (chunks saved with a position missing, for the repair),
//! `purges` (purged versions in order, for the off-site copy), `chunk_shards` (each placed chunk's
//! acknowledged shards, for the check) and `liveness` (the overlay the servers and the leader
//! report: what is up, down or in maintenance).
//!
//! `bucket_retained` is not state of the log: it is a counter DERIVED from `objects` (the bytes of
//! each bucket's deleted and overwritten versions), kept by the apply where a version becomes
//! retained or a retained one is purged, and checked against the rows at every open
//! ([`sync_retained`]). Nothing reads it but [`MetaDb::retained`], and no replica compares it with
//! another's, so it is no protocol (REVIEW28 B1-7).

use std::path::Path;
use std::sync::Arc;

use azlin_proto::ingest::chunk_id;
use azlin_proto::outcome::Read;
use azlin_proto::pghealth::AwayMark;
use azlin_proto::placement::liveness::{Liveness, Subject};
use azlin_proto::placement::pg_of;
use azlin_proto::raft::*;
use azlin_proto::restore_status::RestoreRan;
use azlin_proto::rpc::UploadMeta;
use azlin_regbase::LeaderTime;
use azlin_registry::dispatch::By;
use azlin_registry::restore::coming::Comes;
use rusqlite::{params, Connection, OptionalExtension, Transaction};

use super::registry::checks::Checker;
use super::registry::order::{self, Logged};
use super::registry::right;
use crate::s3d::restore;
pub use crate::s3d::store::volume::COLD_BASE;

/// The object metadata of this block, one SQLite database.
pub struct MetaDb {
    /// The connection. The state machine applies each entry in a transaction of its own on it.
    pub conn: Connection,
    /// What the orders of the registry are checked with.
    pub checker: Arc<Checker>,
}

/// One cold tombstone for the cold exporter.
#[derive(Debug, Clone)]
pub struct ColdTombstone {
    /// The bucket.
    pub bucket: String,
    /// The object key.
    pub key: String,
    /// The deleted version.
    pub version: u64,
    /// Unix seconds of the delete. The exporter's cursor is a delete time.
    pub deleted_at: i64,
    /// The chunks whose pieces go into the bundle.
    pub chunks: Vec<ChunkRef>,
}

const SCHEMA: &str = r#"
pragma journal_mode = wal;
pragma synchronous = normal;
create table if not exists sm_meta(key text primary key, value blob);
create table if not exists objects(
  bucket text not null, key text not null, version integer not null,
  size integer not null, etag text not null, content_type text, user_meta text not null default '[]',
  created_at integer not null, extra text, chunks blob not null,
  deleted_at integer, cold integer not null default 0, writer text,
  primary key(bucket, key, version));
create unique index if not exists objects_current on objects(bucket, key) where deleted_at is null;
create index if not exists objects_tomb on objects(deleted_at) where deleted_at is not null;
create index if not exists objects_hist on objects(bucket, key, created_at);
create index if not exists objects_retained on objects(bucket, size) where deleted_at is not null;
create index if not exists objects_version on objects(version, bucket, key);
create index if not exists objects_hidden on objects(bucket, key) where deleted_at is not null;
create table if not exists chunks(id blob primary key, len integer not null, piece_len integer not null,
  rot integer not null, pieces blob not null, refs integer not null, blake3 blob,
  epoch integer not null default 0);
create table if not exists uploads(bucket text not null, upload_id text not null, key text not null,
  content_type text, user_meta text not null default '[]', created_at integer not null,
  primary key(bucket, upload_id));
create index if not exists uploads_at on uploads(created_at);
create table if not exists parts(bucket text not null, upload_id text not null, part integer not null,
  size integer not null, etag text not null, chunks blob not null, at integer not null, writer text,
  primary key(bucket, upload_id, part));
create table if not exists missing(slot integer not null, chunk_id blob not null, primary key(slot, chunk_id));
create table if not exists garbage(slot integer not null, disk text not null, volume integer not null,
  bytes integer not null, primary key(slot, disk, volume));
create table if not exists bucket_usage(bucket text primary key, bytes integer not null, objects integer not null);
create table if not exists bucket_retained(bucket text primary key, bytes integer not null);
create table if not exists sessions(id blob primary key, bucket text not null, nonce blob not null,
  reserved integer not null, chunk_limit integer not null, created_at integer not null,
  expires_at integer not null, state integer not null default 0, result blob, writer text,
  opener integer);
create index if not exists sessions_open on sessions(bucket, expires_at) where state = 0;
create index if not exists sessions_exp on sessions(expires_at);
create index if not exists sessions_nonce on sessions(nonce);
create table if not exists orphans(session blob primary key, bucket text not null, nonce blob not null,
  chunk_limit integer not null, at integer not null);
create index if not exists orphans_at on orphans(at, session);
create index if not exists orphans_nonce on orphans(nonce);
create table if not exists deletes(pg integer not null, chunk blob not null, bucket text not null,
  at integer not null, primary key(pg, chunk));
create table if not exists degraded(pg integer not null, chunk blob not null, missing integer not null,
  at integer not null, primary key(pg, chunk));
create table if not exists purges(seq integer primary key autoincrement, bucket text not null,
  key text not null, version integer not null, at integer not null);
create index if not exists purges_at on purges(at);
create table if not exists liveness(kind integer not null, id integer not null, state blob not null,
  reporter integer not null, at integer not null, primary key(kind, id));
create table if not exists drain_advice(disk integer primary key, reporter integer not null,
  at integer not null);
create table if not exists chunk_shards(chunk blob primary key, shards blob not null);
create table if not exists share_usage(bucket text not null, share text not null, bytes integer not null,
  objects integer not null, primary key(bucket, share));
create table if not exists requests(id blob primary key, answer blob not null, at integer not null,
  fp blob);
create index if not exists requests_at on requests(at, id);
"#;

/// The off-site copier's work list (`versions_after`). It runs under the apply mutex every few
/// seconds on the leader, so `objects_version` serves it as a range seek; without that index it
/// was a scan of the whole table (K7-1).
const VERSIONS_AFTER: &str = "select bucket, key, version, size, created_at, deleted_at from objects where (version, bucket, key) > (?1, ?2, ?3) order by version, bucket, key limit ?4";

/// The columns placed chunks added to `chunks`, for a meta.db made before them.
const CHUNK_COLUMNS: [(&str, &str); 2] = [
    ("blake3", "alter table chunks add column blake3 blob"),
    (
        "epoch",
        "alter table chunks add column epoch integer not null default 0",
    ),
];

/// The `liveness` table's subject kinds.
const LIVE_DISK: i64 = 0;
const LIVE_SERVER: i64 = 1;
const LIVE_DC: i64 = 2;

fn live_key(s: &LiveSubject) -> (i64, i64) {
    match s {
        LiveSubject::Disk(d) => (LIVE_DISK, i64::from(*d)),
        LiveSubject::Server(v) => (LIVE_SERVER, i64::from(*v)),
        LiveSubject::Dc(d) => (LIVE_DC, i64::from(*d)),
    }
}

fn live_subject(kind: i64, id: i64) -> Option<LiveSubject> {
    let id = u32::try_from(id).ok()?;
    match kind {
        LIVE_DISK => Some(LiveSubject::Disk(id)),
        LIVE_SERVER => Some(LiveSubject::Server(id)),
        LIVE_DC => Some(LiveSubject::Dc(id)),
        _ => None,
    }
}

/// A session's state: open (holds quota), committed (keeps its answer until it expires).
const SESSION_OPEN: i64 = 0;
const SESSION_COMMITTED: i64 = 1;

/// The purge log keeps a purge this long: the off-site copy must have copied it by then (its lag
/// alert fires after an hour).
pub const PURGE_LOG_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(30 * 86_400);

#[derive(Debug, thiserror::Error)]
pub enum MetaError {
    /// SQLite failed.
    #[error("sqlite: {0}")]
    Sql(#[from] rusqlite::Error),
    /// A stored value did not decode.
    #[error("encoding: {0}")]
    Encoding(String),
    /// No reader connection could read meta.db (it did not open), so nothing was read.
    #[error("meta.db did not read: {0}")]
    Unread(String),
}

type Result<T> = std::result::Result<T, MetaError>;

/// postcard of `v`. An encoding failure is the entry's error (the state machine stops at it,
/// B02), never a panic on the apply path, where `panic = "abort"` would take the node down
/// (R38).
fn enc<T: serde::Serialize>(v: &T) -> Result<Vec<u8>> {
    postcard::to_allocvec(v).map_err(|e| MetaError::Encoding(e.to_string()))
}

fn dec<T: for<'a> serde::Deserialize<'a>>(b: &[u8]) -> Result<T> {
    postcard::from_bytes(b).map_err(|e| MetaError::Encoding(e.to_string()))
}

fn json_meta(v: &[(String, String)]) -> String {
    serde_json::to_string(v).unwrap_or_else(|_| "[]".into())
}

fn parse_meta(s: &str) -> Vec<(String, String)> {
    serde_json::from_str(s).unwrap_or_default()
}

/// The object headers kept as JSON in the `extra` column, and served back on GET and HEAD.
#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Extra {
    /// `Cache-Control`.
    cache_control: Option<String>,
    /// `Content-Disposition`.
    content_disposition: Option<String>,
    /// `Content-Encoding`.
    content_encoding: Option<String>,
}

/// The least string above every string that starts with `p`, or none when no string is (`p`
/// empty, or only U+10FFFF). Keys compare as UTF-8 bytes, which is code point order: `p` with its
/// last character one code point up, after dropping the trailing U+10FFFF characters, which have
/// none above them. `p + U+10FFFF` is no such bound: `a/` U+10FFFF `x` starts with `a/` and sorts
/// above `a/` U+10FFFF, so a listing that skipped a common prefix to there got the same row back
/// and looped for good under the state machine's lock, and a prefix range left the key out.
pub fn prefix_end(p: &str) -> Option<String> {
    let mut s = p.to_string();
    while let Some(c) = s.pop() {
        // the surrogates are no characters: U+D7FF's next is U+E000
        let next = match c {
            '\u{D7FF}' => Some('\u{E000}'),
            c => char::from_u32(u32::from(c) + 1),
        };
        if let Some(n) = next {
            s.push(n);
            return Some(s);
        }
    }
    None
}

/// The least key above `key` (byte order): `key` and a NUL.
fn key_after(key: &str) -> String {
    format!("{key}\0")
}

/// Adds the columns a meta.db from before placed chunks, and from before shares, lacks.
fn migrate(conn: &Connection) -> Result<()> {
    let columns = |table: &str| -> Result<Vec<String>> {
        let mut st = conn.prepare(&format!("pragma table_info({table})"))?;
        let rows = st.query_map([], |r| r.get::<_, String>(1))?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    };
    let have = columns("chunks")?;
    for (col, add) in CHUNK_COLUMNS {
        if !have.iter().any(|c| c == col) {
            conn.execute_batch(add)?;
        }
    }
    // the share a version's, a part's or a session's bytes are charged to (S14); null for the
    // bucket's owner
    for table in ["objects", "parts", "sessions"] {
        if !columns(table)?.iter().any(|c| c == "writer") {
            conn.execute_batch(&format!("alter table {table} add column writer text"))?;
        }
    }
    // the server that opened a session (RF4, K12-1): only it commits or aborts the session
    if !columns("sessions")?.iter().any(|c| c == "opener") {
        conn.execute_batch("alter table sessions add column opener integer")?;
    }
    // the fingerprint of the entry a request id answered (RF4): another entry under it is refused
    if !columns("requests")?.iter().any(|c| c == "fp") {
        conn.execute_batch("alter table requests add column fp blob")?;
    }
    // the purge log's numbers (the off-site copier's cursor) never start again: an
    // autoincrement key outlives the 30-day cleanup that empties the table, and VACUUM keeps it
    // (R13); a log from before it keeps its numbers
    if !columns("purges")?.iter().any(|c| c == "seq") {
        conn.execute_batch(
            "begin;
             create table purges_seq(seq integer primary key autoincrement, bucket text not null,
               key text not null, version integer not null, at integer not null);
             insert into purges_seq(seq, bucket, key, version, at)
               select rowid, bucket, key, version, at from purges order by rowid;
             drop table purges;
             alter table purges_seq rename to purges;
             create index if not exists purges_at on purges(at);
             commit;",
        )?;
    }
    Ok(())
}

/// Makes the retained-bytes counter equal what the rows say (the bytes of each bucket's deleted and
/// overwritten versions): the counter is derived and kept by the apply, and this is what repairs
/// it at open when something else changed `objects` in between (a release from before the
/// counter, a bug). It writes only when the two differ, so a start on a full disk still opens.
/// Whether the counter had to be rewritten.
fn sync_retained(conn: &Connection) -> Result<bool> {
    let by_bucket = |sql: &str| -> Result<std::collections::BTreeMap<String, i64>> {
        let mut st = conn.prepare(sql)?;
        let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        let mut out = std::collections::BTreeMap::new();
        for row in rows {
            let (bucket, bytes) = row?;
            // a bucket with nothing retained and one the counter holds at 0 are the same
            if bytes != 0 {
                out.insert(bucket, bytes);
            }
        }
        Ok(out)
    };
    let rows = by_bucket(
        "select bucket, coalesce(sum(size), 0) from objects where deleted_at is not null group by bucket",
    )?;
    let kept = by_bucket("select bucket, bytes from bucket_retained")?;
    if rows == kept {
        return Ok(false);
    }
    conn.execute_batch(
        "begin;
         delete from bucket_retained;
         insert into bucket_retained(bucket, bytes)
           select bucket, coalesce(sum(size), 0) from objects where deleted_at is not null group by bucket;
         commit;",
    )?;
    Ok(true)
}

/// What a bucket retains beyond its quota (OD28, n25): its deleted and overwritten versions
/// (trash, versions) do not count toward the quota during their retention, but only up to 1x
/// the quota; the bytes past that count, so a drive that writes and deletes over and over is
/// refused new writes instead of holding many times its quota. Nothing is purged early: the
/// versions a ransomware run replaced stay for their whole retention.
pub fn retained_over(quota_bytes: i64, retained: u64) -> u64 {
    retained.saturating_sub(u64::try_from(quota_bytes).unwrap_or(0))
}

/// A write charged to a share (S14, `RaftRequest::Charged`): its bytes count against the share
/// and must fit in its cap, never against the bucket owner's quota.
#[derive(Debug, Clone, Copy)]
struct Charge<'a> {
    share: &'a str,
    cap: u64,
}

/// The account a write is charged to (a share, or none for the bucket's owner) and the check
/// its bytes must pass there: the share's cap, else the owner's quota as the leader stamped it.
fn account_of(charge: Option<Charge<'_>>, quota: QuotaCheck) -> (Option<&str>, QuotaCheck) {
    match charge {
        Some(c) => (Some(c.share), QuotaCheck::Enforce(StoredBytes(c.cap))),
        None => (None, quota),
    }
}

/// One upload session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRow {
    /// The session id the commit names.
    pub id: [u8; 16],
    /// The bucket it writes to; a commit to another bucket does not find it.
    pub bucket: String,
    /// The nonce its chunk ids come from.
    pub nonce: [u8; 32],
    /// Bytes held against the quota while it is open.
    pub reserved: u64,
    /// The most chunk ids it may use.
    pub chunk_limit: u32,
    /// When it opened and when it ends, unix seconds (leader-stamped).
    pub created_at: i64,
    pub expires_at: i64,
    /// The commit's answer once committed; none while open.
    pub committed: Option<RaftResponse>,
}

/// A session that ended without a commit: the garbage collection lists its possible chunk ids
/// (`chunk_id(nonce, object, i)` for i below the limit) and has their shards dropped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrphanRow {
    pub session: [u8; 16],
    pub bucket: String,
    pub nonce: [u8; 32],
    pub chunk_limit: u32,
    /// When it ended.
    pub at: i64,
}

/// A placed chunk nobody references any more: its placement group's disks drop its shards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeleteRow {
    pub pg: u32,
    pub chunk: [u8; 16],
    pub bucket: String,
    /// When its last reference went.
    pub at: i64,
}

/// A chunk saved with a position missing (bit i = position i had no receipt at the ack).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DegradedRow {
    pub pg: u32,
    pub chunk: [u8; 16],
    pub missing: u8,
    pub at: i64,
}

/// Where the off-site copy stands in the object versions: the last one it copied. Versions are
/// log indexes; a restore gives several keys the same one, so the key breaks ties.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct VersionCursor {
    pub version: u64,
    pub bucket: String,
    pub key: String,
}

/// One object version that holds a chunk, and where in the object the chunk's bytes are. The
/// off-site copy keeps every version whole, so this is the range the repair fetches from it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkUse {
    pub bucket: String,
    pub key: String,
    pub version: u64,
    /// The chunk's first byte in the object.
    pub offset: u64,
    pub chunk: ChunkRef,
}

/// One object version, as the off-site copy lists them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionRow {
    pub bucket: String,
    pub key: String,
    pub version: u64,
    pub size: u64,
    pub created_at: i64,
    pub deleted_at: Option<i64>,
}

impl VersionRow {
    /// The cursor just past this version.
    pub fn cursor(&self) -> VersionCursor {
        VersionCursor {
            version: self.version,
            bucket: self.bucket.clone(),
            key: self.key.clone(),
        }
    }
}

/// One purged version, in purge order (`seq` is the row's place in the log).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PurgeRow {
    pub seq: i64,
    pub bucket: String,
    pub key: String,
    pub version: u64,
    pub at: i64,
}

fn id16(b: &[u8], what: &str) -> Result<[u8; 16]> {
    <[u8; 16]>::try_from(b).map_err(|_| MetaError::Encoding(format!("{what}: not 16 bytes")))
}

fn id32(b: &[u8], what: &str) -> Result<[u8; 32]> {
    <[u8; 32]>::try_from(b).map_err(|_| MetaError::Encoding(format!("{what}: not 32 bytes")))
}

/// A u64 as SQLite stores it; values past i64::MAX (never real sizes) are capped.
fn sql_u64(v: u64) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

impl MetaDb {
    fn on(conn: Connection) -> MetaDb {
        MetaDb {
            conn,
            checker: Arc::new(Checker::new()),
        }
    }

    pub fn open(path: &Path) -> Result<MetaDb> {
        if let Some(p) = path.parent() {
            let _ = std::fs::create_dir_all(p);
        }
        let conn = crate::util::sqlite::open(path)?;
        conn.busy_timeout(std::time::Duration::from_secs(30))?;
        conn.execute_batch(SCHEMA)?;
        conn.execute_batch(super::registry::SCHEMA)?;
        conn.execute_batch(crate::s3d::feed::rows::SCHEMA)?;
        migrate(&conn)?;
        sync_retained(&conn)?;
        Ok(MetaDb::on(conn))
    }

    /// A second connection to a meta.db another one writes (WAL): the snapshot builder reads a
    /// consistent copy through it without the state machine's mutex. No schema statements.
    pub fn open_reader(path: &Path) -> Result<MetaDb> {
        let conn = crate::util::sqlite::open(path)?;
        conn.busy_timeout(std::time::Duration::from_secs(30))?;
        Ok(MetaDb::on(conn))
    }

    /// A reader of the state machine's meta.db ([`super::sm::StateMachine::read`]): it never
    /// writes (`query_only`), and waits for a lock no longer than one read may take.
    pub fn open_query_only(path: &Path, budget: std::time::Duration) -> Result<MetaDb> {
        let conn = crate::util::sqlite::open(path)?;
        conn.busy_timeout(budget)?;
        conn.pragma_update(None, "query_only", true)?;
        Ok(MetaDb::on(conn))
    }

    /// A read transaction for a read of several statements, so it sees one state of meta.db;
    /// none inside a transaction already (an apply's, or a read's through
    /// [`MetaDb::read_within`]), whose state it sees then.
    fn read_tx(&self) -> Result<Option<Transaction<'_>>> {
        if self.conn.is_autocommit() {
            Ok(Some(self.conn.unchecked_transaction()?))
        } else {
            Ok(None)
        }
    }

    /// `f` over one consistent state of meta.db, stopped by SQLite once it ran `budget` (its
    /// statements then fail with "interrupted", which `f` answers as any failed read). The
    /// second value says whether the budget stopped it (K7, RF9). An error, `f` not run, when
    /// the budget cannot be set. The connection is held alone (`&mut`), because SQLite keeps one
    /// progress handler per connection: a second read on it would replace this one's budget.
    pub fn read_within<T>(
        &mut self,
        budget: std::time::Duration,
        f: impl FnOnce(&MetaDb) -> T,
    ) -> Result<(T, bool)> {
        use std::sync::atomic::{AtomicBool, Ordering};
        let stopped = Arc::new(AtomicBool::new(false));
        let deadline = std::time::Instant::now() + budget;
        let flag = stopped.clone();
        self.conn.progress_handler(
            1_000,
            Some(move || {
                let over = std::time::Instant::now() >= deadline;
                if over {
                    flag.store(true, Ordering::Relaxed);
                }
                over
            }),
        )?;
        // one state for every statement of `f`; a reader's transaction only reads, so it ends
        // in a rollback
        let out = {
            let db: &MetaDb = self;
            let tx = db.conn.unchecked_transaction();
            let out = f(db);
            if let Ok(tx) = tx {
                let _ = tx.rollback();
            }
            out
        };
        self.conn.progress_handler(0, None::<fn() -> bool>)?;
        Ok((out, stopped.load(Ordering::Relaxed)))
    }

    pub fn open_memory() -> Result<MetaDb> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(SCHEMA)?;
        conn.execute_batch(super::registry::SCHEMA)?;
        conn.execute_batch(crate::s3d::feed::rows::SCHEMA)?;
        Ok(MetaDb::on(conn))
    }

    // ---- openraft applied state -------------------------------------------------------------------

    pub fn meta_get(&self, key: &str) -> Result<Option<Vec<u8>>> {
        Ok(self
            .conn
            .query_row(
                "select value from sm_meta where key = ?1",
                params![key],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// The metadata group's id from its founding entry ([`RaftRequest::FoundGroup`]); absent for
    /// a group formed before the ids, whose off-site copy is the copy's root. Failed when meta.db
    /// does not read or the id does not decode (K5-5: read as absent, the copier opened the
    /// legacy root and uploaded this group's versions there).
    pub fn group_id(&self) -> Read<String> {
        Read::lookup(self.meta_get("group")).and_then(|b| match String::from_utf8(b) {
            Ok(s) if s.is_empty() => Read::Absent,
            Ok(s) => Read::Found(s),
            Err(e) => Read::Failed(format!("the group id: {e}")),
        })
    }

    /// Tests: applies one entry in its own transaction.
    #[cfg(test)]
    pub(crate) fn apply_for_test(&mut self, index: u64, req: &RaftRequest) -> RaftResponse {
        let tx = self.conn.transaction().expect("a transaction");
        let r = MetaDb::apply(&tx, index, req).expect("the entry applies");
        tx.commit().expect("the commit");
        r
    }

    /// Tests: drops `table`, so every read that needs it fails as on a broken meta.db.
    #[cfg(test)]
    pub(crate) fn break_table_for_test(&self, table: &str) {
        self.conn
            .execute_batch(&format!("drop table {table}"))
            .expect("drop the table");
    }

    pub fn meta_set(&self, key: &str, value: &[u8]) -> Result<()> {
        self.conn.execute(
            "insert or replace into sm_meta(key, value) values(?1, ?2)",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn vacuum_into(&self, path: &Path) -> Result<()> {
        let _ = std::fs::remove_file(path);
        self.conn.execute(
            "vacuum into ?1",
            params![path.to_string_lossy().to_string()],
        )?;
        Ok(())
    }

    // ---- apply --------------------------------------------------------------------------------------

    /// Applies one entry inside a transaction (the caller commits it together with `last_applied`).
    /// The entry's leader time, if later than the group's, becomes the group's (K8-8). The leader
    /// that logged it is not known here: [`MetaDb::apply_logged`] is the log's.
    #[cfg(test)]
    pub fn apply(tx: &Transaction<'_>, index: u64, req: &RaftRequest) -> Result<RaftResponse> {
        Self::apply_logged(tx, index, None, req, &Checker::new())
    }

    /// [`MetaDb::apply`] of an entry `leader` logged (the node of its log id): a
    /// [`RaftRequest::Proposed`] entry applies once per request id, and only as its authority
    /// row allows (an entry only the leader proposes must be the logging leader's own).
    pub fn apply_logged(
        tx: &Transaction<'_>,
        index: u64,
        leader: Option<u64>,
        req: &RaftRequest,
        checker: &Checker,
    ) -> Result<RaftResponse> {
        // The order itself asks for the time that the servers agree on, so that comes first.
        if let Some(t) = req.agreed_time() {
            note_time(tx, AGREED_TIME, t)?;
        }
        let resp = match req {
            RaftRequest::Proposed {
                id,
                from,
                at,
                inner,
            } => apply_proposed(tx, index, leader, id, *from, *at, inner, checker)?,
            other => Self::apply_any(tx, index, other, By::Cluster, checker)?,
        };
        if let Some(t) = req.time() {
            note_time(tx, LEADER_TIME, t)?;
        }
        Ok(resp)
    }

    /// The latest leader time an applied entry carried (K8-8): a leader stamps no earlier than
    /// it ([`RaftNode::stamp`](crate::s3d::raft::RaftNode::stamp)). 0 before any.
    pub fn leader_time(&self) -> Result<i64> {
        Self::leader_time_in(&self.conn)
    }

    /// [`MetaDb::leader_time`] as the transaction of an entry sees it.
    pub fn leader_time_in(conn: &Connection) -> Result<i64> {
        let mut time = conn.prepare_cached("select value from sm_meta where key=?1")?;
        let time: Option<Vec<u8>> = time.query_row([LEADER_TIME], |row| row.get(0)).optional()?;
        Ok(time
            .and_then(|b| <[u8; 8]>::try_from(b.as_slice()).ok())
            .map_or(0, i64::from_be_bytes))
    }

    /// The latest time on which the servers agreed ([`Sure::Agreed`](azlin_proto::raft::Sure::Agreed)). It stands in the entries of the
    /// registry. Before the first one it is 1970, so no wait has ended yet.
    pub fn agreed_time(&self) -> Result<LeaderTime> {
        agreed_time_of(Self::agreed_time_row(&self.conn)?)
    }

    /// [`MetaDb::agreed_time`] as it stands in the table. [`agreed_time_of`] reads it.
    pub(super) fn agreed_time_row(conn: &Connection) -> rusqlite::Result<Option<Vec<u8>>> {
        let mut time = conn.prepare_cached("select value from sm_meta where key=?1")?;
        time.query_row([AGREED_TIME], |row| row.get(0)).optional()
    }

    /// An order of the registry, a change that somebody asked for, or any other request. `by` says by which right an order comes. For an
    /// entry that names no right it is [`By::Cluster`]: then it can be an order of the leader, and never one of a person.
    pub(super) fn apply_any(
        tx: &Transaction<'_>,
        index: u64,
        req: &RaftRequest,
        by: By<'_>,
        checker: &Checker,
    ) -> Result<RaftResponse> {
        match req {
            RaftRequest::Registry {
                from,
                at,
                sure,
                order,
                objects,
            } => {
                let logged = Logged {
                    from: *from,
                    at: *at,
                    sure: *sure,
                    order,
                    objects: objects.as_deref(),
                };
                order::apply(tx, index, &logged, by, checker)
            }
            RaftRequest::Asked { by: whose, inner } => {
                right::apply(tx, index, whose, inner, checker)
            }
            other => Self::apply_objects(tx, index, other),
        }
    }

    /// A request that changes objects and asks the registry nothing.
    pub(super) fn apply_objects(
        tx: &Transaction<'_>,
        index: u64,
        req: &RaftRequest,
    ) -> Result<RaftResponse> {
        Self::apply_as(tx, index, req, None)
    }

    /// [`MetaDb::apply`], a write charged to `charge`'s share when it is one.
    fn apply_as(
        tx: &Transaction<'_>,
        index: u64,
        req: &RaftRequest,
        charge: Option<Charge<'_>>,
    ) -> Result<RaftResponse> {
        Ok(match req {
            RaftRequest::Noop => RaftResponse::Ok,
            // the leader puts an entry under its request id once, outermost
            RaftRequest::Proposed { .. } => {
                RaftResponse::Error("a proposed entry inside another entry".into())
            }
            // the state machine takes a batch apart before this
            RaftRequest::Batch { .. } => {
                RaftResponse::Error("a batch of entries inside another entry".into())
            }
            // these two stand outermost, or under a request id
            RaftRequest::Registry { .. } => {
                RaftResponse::Error("an order of the registry inside another entry".into())
            }
            RaftRequest::Asked { .. } => {
                RaftResponse::Error("a change that somebody asked for inside another entry".into())
            }
            RaftRequest::Charged {
                share,
                cap_bytes,
                inner,
            } => match inner.as_ref() {
                RaftRequest::Put { .. }
                | RaftRequest::Commit { .. }
                | RaftRequest::MultipartComplete { .. }
                | RaftRequest::SessionOpen { .. }
                | RaftRequest::PartPut { .. }
                | RaftRequest::PartCommit { .. }
                    if charge.is_none() =>
                {
                    let charge = Charge {
                        share: share.as_str(),
                        cap: *cap_bytes,
                    };
                    Self::apply_as(tx, index, inner, Some(charge))?
                }
                _ => RaftResponse::Error("only a write is charged to a share".into()),
            },
            RaftRequest::Put {
                bucket,
                key,
                meta,
                if_match,
                if_none_match_any,
                quota,
            } => {
                // a placed chunk enters meta.db only through a checked commit; a plain put may
                // name one only when it is there already (a copy shares its source's chunks)
                for c in meta.chunks.iter().filter(|c| c.is_placed()) {
                    if !chunk_exists(tx, &c.id)? {
                        return Ok(RaftResponse::Error(format!(
                            "placed chunk {} was never committed",
                            azlin_proto::hex(&c.id)
                        )));
                    }
                }
                put(
                    tx,
                    index,
                    bucket,
                    key,
                    meta,
                    if_match.as_deref(),
                    *if_none_match_any,
                    *quota,
                    Skip::Nothing,
                    meta.created_at,
                    charge,
                )?
            }
            RaftRequest::Delete {
                bucket,
                key,
                at,
                if_match,
            } => {
                let cur = current(tx, bucket, key)?;
                match cur {
                    None => RaftResponse::Deleted { existed: false },
                    Some(cur) => {
                        if let Some(m) = if_match {
                            if !etag_matches(m, &cur.etag) {
                                return Ok(RaftResponse::PreconditionFailed);
                            }
                        }
                        delete_current(tx, bucket, key, &cur, *at)?
                    }
                }
            }
            RaftRequest::PutIfMoved { inner } => {
                // a bucket move's late write (OD21): only over the mover's copy, checked here
                let target = match inner.uncharged() {
                    RaftRequest::Put { bucket, key, .. }
                    | RaftRequest::Commit { bucket, key, .. }
                    | RaftRequest::MultipartComplete { bucket, key, .. } => Some((bucket, key)),
                    _ => None,
                };
                let Some((bucket, key)) = target else {
                    return Ok(RaftResponse::Error(
                        "PutIfMoved carries a write of one key".into(),
                    ));
                };
                match current(tx, bucket, key)? {
                    Some(cur) if azlin_proto::raft::moved_copy(&cur.user_meta) => {
                        Self::apply_as(tx, index, inner, charge)?
                    }
                    _ => RaftResponse::PreconditionFailed,
                }
            }
            RaftRequest::PutIfAbsent { inner } => {
                // an off-site restore's write (ST-34): only while the key has no version at all,
                // a deleted one included, checked here in log order
                let target = match inner.uncharged() {
                    RaftRequest::Put { bucket, key, .. }
                    | RaftRequest::Commit { bucket, key, .. }
                    | RaftRequest::MultipartComplete { bucket, key, .. } => Some((bucket, key)),
                    _ => None,
                };
                let Some((bucket, key)) = target else {
                    return Ok(RaftResponse::Error(
                        "PutIfAbsent carries a write of one key".into(),
                    ));
                };
                // The registry knows which files of a copy were erased since, and which ones were deleted.
                let comes = restore::file::comes(tx, inner)?;
                if comes == Comes::Not || any_version(tx, bucket, key)? {
                    // a placed commit refused here ends its session, as a commit that ran does
                    if let RaftRequest::Commit { proof, meta, .. } = inner.uncharged() {
                        if let Some(s) = session_row(tx, &proof.session)? {
                            if s.committed.is_none() {
                                orphan(tx, &s, meta.created_at)?;
                            }
                        }
                    }
                    RaftResponse::PreconditionFailed
                } else {
                    let said = Self::apply_as(tx, index, inner, charge)?;
                    if let (Comes::Hidden { since }, RaftResponse::Written { .. }) = (comes, &said)
                    {
                        moves::hide(tx, bucket, key, restore::file::secs(since))?;
                    }
                    said
                }
            }
            RaftRequest::DeleteMoved { bucket, key, at } => {
                // a bucket move's sweep (OD21): only the mover's copy, known by its mark
                match current(tx, bucket, key)? {
                    None => RaftResponse::Deleted { existed: false },
                    Some(cur) if !azlin_proto::raft::moved_copy(&cur.user_meta) => {
                        RaftResponse::PreconditionFailed
                    }
                    Some(cur) => delete_current(tx, bucket, key, &cur, *at)?,
                }
            }
            RaftRequest::MultipartCreate {
                bucket,
                key,
                upload_id,
                content_type,
                user_meta,
                at,
            } => {
                tx.execute(
                    "insert or replace into uploads(bucket, upload_id, key, content_type, user_meta, created_at) values(?1,?2,?3,?4,?5,?6)",
                    params![bucket, upload_id, key, content_type, json_meta(user_meta), at],
                )?;
                RaftResponse::Ok
            }
            RaftRequest::PartPut {
                bucket,
                upload_id,
                part,
                quota,
            } => {
                for c in part.chunks.iter().filter(|c| c.is_placed()) {
                    if !chunk_exists(tx, &c.id)? {
                        return Ok(RaftResponse::Error(format!(
                            "placed chunk {} was never committed",
                            azlin_proto::hex(&c.id)
                        )));
                    }
                }
                part_put(tx, index, bucket, upload_id, part, *quota, charge)?
            }
            RaftRequest::MultipartComplete {
                bucket,
                key,
                upload_id,
                parts,
                at,
                if_match,
                if_none_match_any,
                quota,
            } => {
                let up = load_upload(tx, bucket, upload_id)?;
                let Some(up) = up else {
                    // the same Complete again (a forward retried after the leader applied it,
                    // R10): the object these parts made is there, so it gets the first answer,
                    // as S3 gives it; nothing changes
                    return Ok(
                        completed(tx, bucket, key, parts)?.unwrap_or(RaftResponse::NoSuchUpload)
                    );
                };
                // Parts must be ascending and each must exist with the given ETag.
                if parts.windows(2).any(|w| matches!(w, [a, b] if b.0 <= a.0)) {
                    return Ok(RaftResponse::InvalidPart);
                }
                let mut last = 0u32;
                let mut chunks = Vec::new();
                let mut size = 0u64;
                let mut md5s = Vec::new();
                for (i, (num, etag)) in parts.iter().enumerate() {
                    if *num <= last {
                        return Ok(RaftResponse::InvalidPart);
                    }
                    last = *num;
                    let Some(p) = up.parts.iter().find(|p| p.number == *num) else {
                        return Ok(RaftResponse::InvalidPart);
                    };
                    if !etag_matches(etag, &p.etag) {
                        return Ok(RaftResponse::InvalidPart);
                    }
                    if i + 1 < parts.len() && p.size < MIN_PART_SIZE {
                        return Ok(RaftResponse::EntityTooSmall);
                    }
                    size += p.size.get();
                    chunks.extend(p.chunks.iter().cloned());
                    md5s.extend(azlin_proto::hex_decode(&p.etag).unwrap_or_default());
                }
                if parts.is_empty() {
                    return Ok(RaftResponse::InvalidPart);
                }
                let etag = format!(
                    "{}-{}",
                    azlin_proto::hex(&azlin_proto::s3req::md5_digest(&md5s)),
                    parts.len()
                );
                let meta = ObjectMeta {
                    version: 0,
                    size: azlin_proto::units::ByteSize::new(size),
                    etag,
                    content_type: up.content_type.clone(),
                    user_meta: up.user_meta.clone(),
                    created_at: *at,
                    chunks,
                    ..Default::default()
                };
                let resp = put(
                    tx,
                    index,
                    bucket,
                    key,
                    &meta,
                    if_match.as_deref(),
                    *if_none_match_any,
                    *quota,
                    // the upload's parts become the object: they are not held twice
                    Skip::Upload(upload_id),
                    *at,
                    charge,
                )?;
                if matches!(resp, RaftResponse::Written { .. }) {
                    // The object now holds the chunks' references; drop the parts' ones and the upload.
                    for p in &up.parts {
                        let ids: Vec<[u8; 16]> = p.chunks.iter().map(|c| c.id).collect();
                        release_chunks(tx, &ids, bucket, *at)?;
                    }
                    tx.execute(
                        "delete from parts where bucket=?1 and upload_id=?2",
                        params![bucket, upload_id],
                    )?;
                    tx.execute(
                        "delete from uploads where bucket=?1 and upload_id=?2",
                        params![bucket, upload_id],
                    )?;
                }
                resp
            }
            RaftRequest::MultipartAbort {
                bucket,
                upload_id,
                at,
            } => {
                if abort_upload(tx, bucket, upload_id, *at)? {
                    RaftResponse::Ok
                } else {
                    RaftResponse::NoSuchUpload
                }
            }
            RaftRequest::PieceRelocated {
                chunk_id,
                slot,
                locator,
            } => relocate(tx, chunk_id, *slot, locator.as_ref(), None)?,
            RaftRequest::PieceMissing { chunk_id, slot, k } => {
                relocate(tx, chunk_id, *slot, None, Some(*k))?
            }
            RaftRequest::BucketPurge { bucket, at } => {
                let (objects, bytes) = purge_rows(
                    tx,
                    "select bucket, key, version, chunks, size from objects where bucket=?1 order by key, version",
                    params![bucket],
                    *at,
                )?;
                let uploads: Vec<String> = {
                    let mut st = tx.prepare("select upload_id from uploads where bucket=?1")?;
                    let rows = st.query_map(params![bucket], |r| r.get::<_, String>(0))?;
                    rows.collect::<std::result::Result<Vec<_>, _>>()?
                };
                for u in uploads {
                    abort_upload(tx, bucket, &u, *at)?;
                }
                tx.execute("delete from bucket_usage where bucket=?1", params![bucket])?;
                tx.execute("delete from share_usage where bucket=?1", params![bucket])?;
                tx.execute(
                    "delete from bucket_retained where bucket=?1",
                    params![bucket],
                )?;
                RaftResponse::Purged { objects, bytes }
            }
            RaftRequest::Restore {
                bucket,
                prefix,
                as_of,
                at,
            } => {
                // every key that starts with the prefix ([`prefix_end`])
                let keys: Vec<String> = match prefix_end(prefix) {
                    Some(end) => {
                        let mut st = tx.prepare("select distinct key from objects where bucket=?1 and key >= ?2 and key < ?3")?;
                        let rows =
                            st.query_map(params![bucket, prefix, end], |r| r.get::<_, String>(0))?;
                        rows.collect::<std::result::Result<Vec<_>, _>>()?
                    }
                    None => {
                        let mut st = tx.prepare(
                            "select distinct key from objects where bucket=?1 and key >= ?2",
                        )?;
                        let rows =
                            st.query_map(params![bucket, prefix], |r| r.get::<_, String>(0))?;
                        rows.collect::<std::result::Result<Vec<_>, _>>()?
                    }
                };
                let restored = restore_keys(tx, index, bucket, &keys, *as_of, *at)?;
                RaftResponse::Restored { objects: restored }
            }
            RaftRequest::RestorePage {
                bucket,
                prefix,
                as_of,
                at,
                after,
                limit,
            } => {
                // K7-2: at most `limit` keys that start with the prefix ([`prefix_end`; none: no
                // end), in key order, after the last page's last
                let limit = i64::from(*limit).max(1);
                let keys: Vec<String> = {
                    let mut st = tx.prepare("select distinct key from objects where bucket=?1 and key >= ?2 and (?3 is null or key < ?3) and (?4 is null or key > ?4) order by key limit ?5")?;
                    let rows = st.query_map(
                        params![bucket, prefix, prefix_end(prefix), after, limit],
                        |r| r.get::<_, String>(0),
                    )?;
                    rows.collect::<std::result::Result<Vec<_>, _>>()?
                };
                let restored = restore_keys(tx, index, bucket, &keys, *as_of, *at)?;
                let full = i64::try_from(keys.len()).unwrap_or(i64::MAX) >= limit;
                RaftResponse::RestoredPage {
                    objects: restored,
                    next: if full { keys.last().cloned() } else { None },
                }
            }
            RaftRequest::PurgeBucketPage { bucket, at, limit } => {
                // K7-2: at most `limit` versions, then (none left) the uploads within what is
                // left of it, then (none left) the counters
                let limit = u64::from(*limit).max(1);
                let (objects, bytes) = purge_rows(
                    tx,
                    "select bucket, key, version, chunks, size from objects where bucket=?1 order by key, version limit ?2",
                    params![bucket, sql_u64(limit)],
                    *at,
                )?;
                let mut left = limit.saturating_sub(objects);
                if left > 0 {
                    let uploads: Vec<String> = {
                        let mut st = tx.prepare(
                            "select upload_id from uploads where bucket=?1 order by upload_id limit ?2",
                        )?;
                        let rows = st
                            .query_map(params![bucket, sql_u64(left)], |r| r.get::<_, String>(0))?;
                        rows.collect::<std::result::Result<Vec<_>, _>>()?
                    };
                    for u in &uploads {
                        abort_upload(tx, bucket, u, *at)?;
                    }
                    left = left.saturating_sub(uploads.len() as u64);
                }
                if left > 0 {
                    tx.execute("delete from bucket_usage where bucket=?1", params![bucket])?;
                    tx.execute("delete from share_usage where bucket=?1", params![bucket])?;
                    tx.execute(
                        "delete from bucket_retained where bucket=?1",
                        params![bucket],
                    )?;
                }
                RaftResponse::PurgedPage {
                    objects,
                    bytes,
                    more: left == 0,
                }
            }
            RaftRequest::RetentionPage {
                at,
                uploads_before,
                cold_before,
                purge,
                limit,
            } => {
                // K7-2: what Retention does, at most `limit` rows of it all told, each part in a
                // fixed order so every replica takes the same rows
                let mut left = u64::from(*limit).max(1);
                let (mut objects, mut bytes) = (0u64, 0u64);
                for (bucket, before) in purge {
                    if left == 0 {
                        break;
                    }
                    let (o, b) = purge_rows(tx, "select bucket, key, version, chunks, size from objects where bucket=?1 and deleted_at is not null and deleted_at < ?2 order by deleted_at, key, version limit ?3", params![bucket, before, sql_u64(left)], *at)?;
                    objects += o;
                    bytes += b;
                    left = left.saturating_sub(o);
                }
                if left > 0 {
                    let n = tx.execute("update objects set cold=1 where rowid in (select rowid from objects where deleted_at is not null and deleted_at < ?1 and cold=0 order by deleted_at, bucket, key, version limit ?2)", params![cold_before, sql_u64(left)])?;
                    left = left.saturating_sub(n as u64);
                }
                if left > 0 {
                    let expired: Vec<(String, String)> = {
                        let mut st = tx.prepare("select bucket, upload_id from uploads where created_at < ?1 order by created_at, bucket, upload_id limit ?2")?;
                        let rows = st.query_map(params![uploads_before, sql_u64(left)], |r| {
                            Ok((r.get(0)?, r.get(1)?))
                        })?;
                        rows.collect::<std::result::Result<Vec<_>, _>>()?
                    };
                    for (b, u) in &expired {
                        abort_upload(tx, b, u, *at)?;
                    }
                    left = left.saturating_sub(expired.len() as u64);
                }
                if left > 0 {
                    let n = expire_sessions_some(tx, *at, left)?;
                    left = left.saturating_sub(n);
                }
                if left > 0 {
                    let n = tx.execute(
                        "delete from purges where seq in (select seq from purges where at < ?1 order by seq limit ?2)",
                        params![at.saturating_sub(PURGE_LOG_SECS.to_i64()), sql_u64(left)],
                    )?;
                    left = left.saturating_sub(n as u64);
                }
                RaftResponse::PurgedPage {
                    objects,
                    bytes,
                    more: left == 0,
                }
            }
            RaftRequest::Retention {
                at,
                uploads_before,
                cold_before,
                purge,
            } => {
                let mut objects = 0;
                let mut bytes = 0;
                for (bucket, before) in purge {
                    let (o, b) = purge_rows(tx, "select bucket, key, version, chunks, size from objects where bucket=?1 and deleted_at is not null and deleted_at < ?2 order by deleted_at, key, version", params![bucket, before], *at)?;
                    objects += o;
                    bytes += b;
                }
                tx.execute("update objects set cold=1 where deleted_at is not null and deleted_at < ?1 and cold=0", params![cold_before])?;
                let expired: Vec<(String, String)> = {
                    let mut st =
                        tx.prepare("select bucket, upload_id from uploads where created_at < ?1")?;
                    let rows =
                        st.query_map(params![uploads_before], |r| Ok((r.get(0)?, r.get(1)?)))?;
                    rows.collect::<std::result::Result<Vec<_>, _>>()?
                };
                for (b, u) in expired {
                    abort_upload(tx, &b, &u, *at)?;
                }
                expire_sessions(tx, *at)?;
                tx.execute(
                    "delete from purges where at < ?1",
                    params![at.saturating_sub(PURGE_LOG_SECS.to_i64())],
                )?;
                RaftResponse::Purged { objects, bytes }
            }
            RaftRequest::SessionOpen {
                bucket,
                session,
                nonce,
                reserved,
                chunk_limit,
                ttl_secs,
                at,
                quota,
                replaces,
            } => {
                // the same open again (a forward retried after the leader applied it, R10): the
                // first answer, nothing held twice; another write under this id is refused, and
                // so is one whose session ended (its chunk ids are queued for the GC, M31)
                if let Some(s) = session_row(tx, session)? {
                    return Ok(if s.bucket == *bucket && s.nonce == *nonce {
                        RaftResponse::Ok
                    } else {
                        RaftResponse::Error("the session exists already".into())
                    });
                }
                let ended: Option<i64> = tx
                    .query_row(
                        "select 1 from orphans where session=?1",
                        params![&session[..]],
                        |r| r.get(0),
                    )
                    .optional()?;
                if ended.is_some() {
                    return Ok(RaftResponse::Error("the session has ended".into()));
                }
                // a share's upload is held against its cap, the owner's against its quota
                let (account, check) = account_of(charge, *quota);
                // an overwrite holds only its growth: the version it replaces goes at its
                // commit, from the account it was charged to
                let freed = match replaces {
                    Some(key) => charged_size(tx, bucket, key, account)?,
                    None => 0,
                };
                let hold = reserved.saturating_sub(freed);
                // what the account holds, and what its other open sessions hold for their writes
                let held = held_tx(tx, bucket, account, Skip::Nothing)?
                    .saturating_add(reserved_tx(tx, bucket, account, *at)?);
                if check.refuses(held, hold, 0) {
                    return Ok(RaftResponse::QuotaExceeded);
                }
                let expires = at.saturating_add((*ttl_secs).max(0));
                let n = tx.execute(
                    "insert or ignore into sessions(id, bucket, nonce, reserved, chunk_limit, created_at, expires_at, state, writer) values(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                    params![&session[..], bucket, &nonce[..], sql_u64(hold), i64::from(*chunk_limit), at, expires, SESSION_OPEN, account],
                )?;
                if n == 0 {
                    RaftResponse::Error("the session exists already".into())
                } else {
                    RaftResponse::Ok
                }
            }
            RaftRequest::SessionAbort { session, at } => match session_row(tx, session)? {
                None => RaftResponse::NoSuchSession,
                // a late abort after the commit changes nothing
                Some(s) if s.committed.is_some() => RaftResponse::Ok,
                Some(s) => {
                    orphan(tx, &s, *at)?;
                    RaftResponse::Ok
                }
            },
            RaftRequest::FoundGroup { id } => {
                // the first founding entry names the group for good: a second founder's loses
                tx.execute(
                    "insert or ignore into sm_meta(key, value) values('group', ?1)",
                    params![id.as_bytes()],
                )?;
                RaftResponse::Ok
            }
            RaftRequest::Liveness {
                reporter,
                at,
                entries,
            } => {
                let before = away(tx)?;
                // a report replaces what its reporter said before, and its reporter is up
                tx.execute("delete from liveness where reporter=?1", params![reporter])?;
                tx.execute(
                    "delete from liveness where kind=?1 and id=?2",
                    params![LIVE_SERVER, reporter],
                )?;
                for f in entries {
                    let (kind, id) = live_key(&f.subject);
                    tx.execute(
                        "insert or replace into liveness(kind, id, state, reporter, at) values(?1,?2,?3,?4,?5)",
                        params![kind, id, enc(&f.state)?, reporter, at],
                    )?;
                }
                if away(tx)? != before {
                    tx.execute(
                        "insert or replace into sm_meta(key, value) values(?1, ?2)",
                        params![AWAY_MARK, &index.to_be_bytes()[..]],
                    )?;
                }
                RaftResponse::Ok
            }
            RaftRequest::Commit {
                bucket,
                key,
                meta,
                if_match,
                if_none_match_any,
                quota,
                proof,
            } => {
                let at = meta.created_at;
                let s = match open_for_commit(tx, proof, bucket, &meta.chunks, at)? {
                    Ok(s) => s,
                    Err(answer) => return Ok(answer),
                };
                let resp = put(
                    tx,
                    index,
                    bucket,
                    key,
                    meta,
                    if_match.as_deref(),
                    *if_none_match_any,
                    *quota,
                    Skip::Nothing,
                    at,
                    charge,
                )?;
                close_session(tx, &s, &resp, &proof.missing, &proof.shards, at)?;
                resp
            }
            RaftRequest::PartCommit {
                bucket,
                upload_id,
                part,
                quota,
                proof,
            } => {
                let s = match open_for_commit(tx, proof, bucket, &part.chunks, part.at)? {
                    Ok(s) => s,
                    Err(answer) => return Ok(answer),
                };
                let resp = part_put(tx, index, bucket, upload_id, part, *quota, charge)?;
                close_session(tx, &s, &resp, &proof.missing, &proof.shards, part.at)?;
                resp
            }
            RaftRequest::ColdMoved { slot, moves } => {
                for (id, loc) in moves {
                    let row: Option<Vec<u8>> = tx
                        .query_row(
                            "select pieces from chunks where id=?1",
                            params![&id[..]],
                            |r| r.get(0),
                        )
                        .optional()?;
                    let Some(row) = row else { continue };
                    let mut pieces: Vec<Option<Locator>> = dec(&row)?;
                    if let Some(piece) = pieces.get_mut(*slot as usize) {
                        if let Some(old) = piece.replace(loc.clone()) {
                            add_garbage(tx, *slot, &old)?;
                        }
                        tx.execute(
                            "update chunks set pieces=?1 where id=?2",
                            params![enc(&pieces)?, &id[..]],
                        )?;
                    }
                }
                RaftResponse::Ok
            }
            RaftRequest::GcDone { before } => {
                // every running server dropped these chunks' shards long ago (M31, s3d::gc)
                tx.execute("delete from deletes where at < ?1", params![before])?;
                tx.execute("delete from orphans where at < ?1", params![before])?;
                RaftResponse::Ok
            }
            RaftRequest::DrainAdvice {
                reporter,
                at,
                disks,
            } => {
                // a report replaces what its reporter advised before (R07)
                tx.execute(
                    "delete from drain_advice where reporter=?1",
                    params![reporter],
                )?;
                for d in disks {
                    tx.execute(
                        "insert or replace into drain_advice(disk, reporter, at) values(?1,?2,?3)",
                        params![d, reporter, at],
                    )?;
                }
                RaftResponse::Ok
            }
        })
    }

    // ---- reads --------------------------------------------------------------------------------------

    pub fn object(
        &self,
        bucket: &str,
        key: &str,
        include_deleted: bool,
    ) -> Result<Option<ObjectMeta>> {
        let tx = self.read_tx()?;
        let tx = tx.as_deref().unwrap_or(&self.conn);
        let r = if include_deleted {
            let v: Option<u64> = tx
                .query_row("select version from objects where bucket=?1 and key=?2 order by (deleted_at is null) desc, version desc limit 1", params![bucket, key], |r| r.get::<_, i64>(0).map(|v| v as u64))
                .optional()?;
            match v {
                Some(v) => load_version(tx, bucket, key, v)?,
                None => None,
            }
        } else {
            current(tx, bucket, key)?
        };
        Ok(r)
    }

    /// Every version of a key, newest first.
    #[cfg(test)]
    pub fn versions(&self, bucket: &str, key: &str) -> Result<Vec<ObjectMeta>> {
        let tx = self.read_tx()?;
        let tx = tx.as_deref().unwrap_or(&self.conn);
        let versions: Vec<u64> = {
            let mut st = tx.prepare(
                "select version from objects where bucket=?1 and key=?2 order by version desc",
            )?;
            let rows = st.query_map(params![bucket, key], |r| {
                r.get::<_, i64>(0).map(|v| v as u64)
            })?;
            rows.collect::<std::result::Result<Vec<_>, _>>()?
        };
        let mut out = Vec::new();
        for v in versions {
            if let Some(m) = load_version(tx, bucket, key, v)? {
                out.push(m);
            }
        }
        Ok(out)
    }

    /// One page of `bucket`'s current keys that start with `prefix`, after `start_after`, at
    /// most `max_keys` (1..=1000) entries and common prefixes together. With a delimiter, the keys
    /// whose rest after the prefix holds it roll up into one common prefix each, which is skipped
    /// in one step ([`prefix_end`]); a common prefix the start is inside of (or is) was on an
    /// earlier page and is not shown again. `next_token` is the page's last key or common prefix.
    pub fn list(
        &self,
        bucket: &str,
        prefix: &str,
        delimiter: Option<&str>,
        start_after: Option<&str>,
        max_keys: u32,
    ) -> Result<ListPage> {
        let max = max_keys.clamp(1, 1000) as usize;
        let delimiter = delimiter.filter(|d| !d.is_empty());
        let mut page = ListPage::default();
        // the keys from `from` on: past `start_after`, and starting with `prefix` up to `end`
        let mut from = match start_after {
            Some(m) => key_after(m).max(prefix.to_string()),
            None => prefix.to_string(),
        };
        let end = prefix_end(prefix);
        let entry = |r: &rusqlite::Row<'_>| -> rusqlite::Result<ListEntry> {
            Ok(ListEntry {
                // the column that `current` reads for `ObjectMeta`, in the same way
                version: r.get::<_, i64>(4)? as u64,
                key: r.get(0)?,
                size: azlin_proto::units::ByteSize::new(r.get::<_, i64>(1)? as u64),
                etag: r.get(2)?,
                last_modified: r.get(3)?,
            })
        };
        // the rows are stepped one by one and the statement dropped at a common prefix, so a
        // folder costs one row read, not a page of them (K7-5: a listing of 1000 folders read
        // about 500k rows)
        let mut last: Option<String> = None;
        'fill: while page.entries.len() + page.common_prefixes.len() < max {
            let room = max - page.entries.len() - page.common_prefixes.len();
            let at = from.clone();
            let mut st = match &end {
                Some(_) => self.conn.prepare_cached("select key, size, etag, created_at, version from objects where bucket=?1 and deleted_at is null and key >= ?2 and key < ?3 order by key limit ?4")?,
                None => self.conn.prepare_cached("select key, size, etag, created_at, version from objects where bucket=?1 and deleted_at is null and key >= ?2 order by key limit ?3")?,
            };
            let mut rows = match &end {
                Some(end) => st.query(params![bucket, at, end, room as i64])?,
                None => st.query(params![bucket, at, room as i64])?,
            };
            let mut any = false;
            while let Some(r) = rows.next()? {
                any = true;
                #[cfg(test)]
                LIST_ROWS.with(|n| n.set(n.get() + 1));
                let row = entry(r)?;
                // the range holds only keys that start with the prefix
                let rest = row.key.strip_prefix(prefix).unwrap_or_default();
                let common = delimiter.and_then(|d| {
                    rest.split_once(d)
                        .map(|(head, _)| format!("{prefix}{head}{d}"))
                });
                if let Some(cp) = common {
                    if start_after.is_none_or(|m| cp.as_str() > m) {
                        page.common_prefixes.push(cp.clone());
                        last = Some(cp.clone());
                    }
                    match prefix_end(&cp) {
                        Some(next) => from = next,
                        // nothing sorts above it
                        None => return Ok(page),
                    }
                    continue 'fill;
                }
                from = key_after(&row.key);
                last = Some(row.key.clone());
                page.entries.push(row);
            }
            if !any {
                return Ok(page);
            }
        }
        // a full page: truncated when anything follows
        let more: Option<i64> = match &end {
            Some(end) => self.conn.query_row(
                "select 1 from objects where bucket=?1 and deleted_at is null and key >= ?2 and key < ?3 limit 1",
                params![bucket, from, end],
                |r| r.get(0),
            ),
            None => self.conn.query_row(
                "select 1 from objects where bucket=?1 and deleted_at is null and key >= ?2 limit 1",
                params![bucket, from],
                |r| r.get(0),
            ),
        }
        .optional()?;
        if more.is_some() {
            page.is_truncated = true;
            page.next_token = last;
        }
        Ok(page)
    }

    /// Upload `upload_id`'s head: its key, type, metadata and each part's number, size, ETag and
    /// time, never the parts' chunk lists (R22). UploadPart, Complete, Abort and ListParts need
    /// none of them, and loading every part's chunks (one chunk row each) under the state
    /// machine's mutex was O(parts x chunks) per request while the apply waited. Each part's
    /// `chunks` is empty here; the completion's apply reads them itself.
    pub fn upload(&self, bucket: &str, upload_id: &str) -> Result<Option<UploadMeta>> {
        let tx = self.read_tx()?;
        let tx = tx.as_deref().unwrap_or(&self.conn);
        read_upload(tx, bucket, upload_id, false)
    }

    /// The unfinished uploads of `bucket` under `prefix` as `(upload id, key, created at)`, in (key,
    /// upload id) order, at most `max`, after the markers (S3's `key-marker` and `upload-id-marker`,
    /// the last upload the previous page showed): with a key marker alone, the keys after it; with
    /// both, also the later uploads of the marker's own key. An upload-id marker without a key
    /// marker names nothing and is ignored (REVIEW28 B6-8: the markers were ignored, and every page
    /// was the first).
    pub fn uploads(
        &self,
        bucket: &str,
        prefix: &str,
        key_marker: Option<&str>,
        upload_id_marker: Option<&str>,
        max: usize,
    ) -> Result<Vec<(String, String, i64)>> {
        let row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<(String, String, i64)> {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        };
        // NULL parameters switch a bound or a marker off: no end above the prefix, no marker
        let end = prefix_end(prefix);
        let id_marker = key_marker.and(upload_id_marker);
        let mut st = self.conn.prepare(
            "select upload_id, key, created_at from uploads where bucket = ?1 and key >= ?2 \
             and (?3 is null or key < ?3) \
             and (?4 is null or key > ?4 or (key = ?4 and ?5 is not null and upload_id > ?5)) \
             order by key, upload_id limit ?6",
        )?;
        let rows = st.query_map(
            params![bucket, prefix, end, key_marker, id_marker, max as i64],
            row,
        )?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// The chunk's row. A row that does not read or decode is [`Read::Failed`], never absent
    /// (K5-3: an unread chunk below 4 of 6 was counted as an orphan, so no repair and no page).
    pub fn chunk(&self, id: &[u8; 16]) -> Read<ChunkRef> {
        Read::lookup(load_chunk(&self.conn, id))
    }

    // ---- placed writes ------------------------------------------------------------------------------

    /// An upload session, open or committed.
    pub fn session(&self, id: &[u8; 16]) -> Result<Option<SessionRow>> {
        session_row(&self.conn, id)
    }

    /// Bytes the open sessions of `bucket`'s owner hold against its quota.
    pub fn reserved(&self, bucket: &str) -> Result<u64> {
        reserved_tx(&self.conn, bucket, None, i64::MIN)
    }

    /// The deletes of `bucket` applied at or after `since`: its tombstones from then whose key
    /// has no live version (an overwrite's tombstone leaves one), the leader's delete count
    /// after a leader change ([`crate::s3d::Node::delete_throttle`]). The tombstones index
    /// bounds it to that window's.
    pub fn deletes_since(&self, bucket: &str, since: i64) -> Result<u64> {
        let n: i64 = self.conn.query_row(
            "select count(*) from objects o where o.deleted_at >= ?2 and o.bucket = ?1 and not exists (select 1 from objects c where c.bucket = o.bucket and c.key = o.key and c.deleted_at is null)",
            params![bucket, since],
            |r| r.get(0),
        )?;
        Ok(u64::try_from(n).unwrap_or(0))
    }

    /// The oldest sessions that ended without a commit, for the garbage collection.
    pub fn orphans(&self, limit: usize) -> Result<Vec<OrphanRow>> {
        self.orphans_after(None, limit)
    }

    /// [`MetaDb::orphans`] after the session `after` (its time and id), in the same order: the
    /// garbage collection reads them a page per pass (K7-4).
    pub fn orphans_after(
        &self,
        after: Option<(i64, [u8; 16])>,
        limit: usize,
    ) -> Result<Vec<OrphanRow>> {
        let (at, session) = after.map_or((i64::MIN, Vec::new()), |(a, s)| (a, s.to_vec()));
        let mut st = self.conn.prepare(
            "select session, bucket, nonce, chunk_limit, at from orphans where (at, session) > (?1, ?2) order by at, session limit ?3",
        )?;
        let rows: Vec<(Vec<u8>, String, Vec<u8>, i64, i64)> = st
            .query_map(params![at, session, limit as i64], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })?
            .collect::<std::result::Result<_, _>>()?;
        rows.into_iter()
            .map(|(session, bucket, nonce, limit, at)| {
                Ok(OrphanRow {
                    session: id16(&session, "orphan session")?,
                    bucket,
                    nonce: id32(&nonce, "orphan nonce")?,
                    chunk_limit: u32::try_from(limit).unwrap_or(0),
                    at,
                })
            })
            .collect()
    }

    /// Whether `nonce` is spoken for by anything but `session` (K2-2): another session, open or
    /// committed, opened with it; another ended session queued for the GC under it; or a chunk a
    /// commit made from it (its first id). A nonce is random and used once, so on a sound log
    /// this is never true: the leader refuses a session that would reuse one.
    pub fn nonce_in_use(&self, nonce: &[u8; 32], session: &[u8; 16]) -> Result<bool> {
        let other_session: Option<i64> = self
            .conn
            .query_row(
                "select 1 from sessions where nonce=?1 and id<>?2 limit 1",
                params![&nonce[..], &session[..]],
                |r| r.get(0),
            )
            .optional()?;
        let other_orphan: Option<i64> = self
            .conn
            .query_row(
                "select 1 from orphans where nonce=?1 and session<>?2 limit 1",
                params![&nonce[..], &session[..]],
                |r| r.get(0),
            )
            .optional()?;
        Ok(other_session.is_some()
            || other_orphan.is_some()
            || chunk_exists(&self.conn, &chunk_id(nonce, 0, 0))?)
    }

    /// Whether the chunk ids an ended session could have used may be dropped (K2-2): no session
    /// row holds its nonce, open or committed. One that does is another write's (a peer opened
    /// and aborted a session under a nonce it read from the log): its shards are that write's,
    /// committed or still being written.
    pub fn orphan_droppable(&self, o: &OrphanRow) -> Result<bool> {
        let held: Option<i64> = self
            .conn
            .query_row(
                "select 1 from sessions where nonce=?1 limit 1",
                params![&o.nonce[..]],
                |r| r.get(0),
            )
            .optional()?;
        Ok(held.is_none())
    }

    /// `ids` less every chunk meta.db holds a row of (K2-2): a chunk with a row is referenced,
    /// and its shards stay whatever a queue says.
    pub fn unreferenced(&self, ids: Vec<[u8; 16]>) -> Result<Vec<[u8; 16]>> {
        let mut st = self
            .conn
            .prepare_cached("select 1 from chunks where id=?1")?;
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            let known: Option<i64> = st.query_row(params![&id[..]], |r| r.get(0)).optional()?;
            if known.is_none() {
                out.push(id);
            }
        }
        Ok(out)
    }

    /// Placed chunks to drop, by (placement group, chunk) after `after`.
    pub fn deletes(&self, after: Option<(u32, [u8; 16])>, limit: usize) -> Result<Vec<DeleteRow>> {
        let (pg, chunk) = after.map_or((-1i64, Vec::new()), |(p, c)| (i64::from(p), c.to_vec()));
        let mut st = self.conn.prepare(
            "select pg, chunk, bucket, at from deletes where (pg, chunk) > (?1, ?2) order by pg, chunk limit ?3",
        )?;
        let rows: Vec<(i64, Vec<u8>, String, i64)> = st
            .query_map(params![pg, chunk, limit as i64], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })?
            .collect::<std::result::Result<_, _>>()?;
        rows.into_iter()
            .map(|(pg, chunk, bucket, at)| {
                Ok(DeleteRow {
                    pg: u32::try_from(pg).unwrap_or(0),
                    chunk: id16(&chunk, "delete chunk")?,
                    bucket,
                    at,
                })
            })
            .collect()
    }

    /// Chunks saved with a position missing, by (placement group, chunk) after `after`.
    pub fn degraded(
        &self,
        after: Option<(u32, [u8; 16])>,
        limit: usize,
    ) -> Result<Vec<DegradedRow>> {
        let (pg, chunk) = after.map_or((-1i64, Vec::new()), |(p, c)| (i64::from(p), c.to_vec()));
        let mut st = self.conn.prepare(
            "select pg, chunk, missing, at from degraded where (pg, chunk) > (?1, ?2) order by pg, chunk limit ?3",
        )?;
        let rows: Vec<(i64, Vec<u8>, i64, i64)> = st
            .query_map(params![pg, chunk, limit as i64], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })?
            .collect::<std::result::Result<_, _>>()?;
        rows.into_iter()
            .map(|(pg, chunk, missing, at)| {
                Ok(DegradedRow {
                    pg: u32::try_from(pg).unwrap_or(0),
                    chunk: id16(&chunk, "degraded chunk")?,
                    missing: u8::try_from(missing & 0x3f).unwrap_or(0),
                    at,
                })
            })
            .collect()
    }

    /// Object versions after `after` in (version, bucket, key) order, tombstoned ones included
    /// (they stay restorable until purged): the off-site copy's work list.
    pub fn versions_after(
        &self,
        after: Option<&VersionCursor>,
        limit: usize,
    ) -> Result<Vec<VersionRow>> {
        let (v, b, k) = match after {
            Some(c) => (sql_u64(c.version), c.bucket.as_str(), c.key.as_str()),
            None => (-1, "", ""),
        };
        let mut st = self.conn.prepare(VERSIONS_AFTER)?;
        let rows = st.query_map(params![v, b, k, limit as i64], |r| {
            Ok(VersionRow {
                bucket: r.get(0)?,
                key: r.get(1)?,
                version: r.get::<_, i64>(2)?.max(0) as u64,
                size: r.get::<_, i64>(3)?.max(0) as u64,
                created_at: r.get(4)?,
                deleted_at: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// The object versions among at most `limit` rows of `objects` after rowid `after` whose
    /// chunk lists hold any of `wanted`, and the last rowid read (none once the scan reached the
    /// end). The off-site repair walks the table with it a page at a time to find the object of a
    /// lost chunk: meta.db keeps no index from a chunk to its objects.
    pub fn versions_holding(
        &self,
        wanted: &[[u8; 16]],
        after: i64,
        limit: usize,
    ) -> Result<(Vec<ChunkUse>, Option<i64>)> {
        let tx = self.read_tx()?;
        let tx = tx.as_deref().unwrap_or(&self.conn);
        let rows: Vec<(i64, String, String, i64, Vec<u8>)> = {
            let mut st = tx.prepare(
                "select rowid, bucket, key, version, chunks from objects where rowid > ?1 order by rowid limit ?2",
            )?;
            let rows = st.query_map(params![after, limit as i64], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })?;
            rows.collect::<std::result::Result<Vec<_>, _>>()?
        };
        let mut out = Vec::new();
        for (_, bucket, key, version, blob) in &rows {
            let ids: Vec<[u8; 16]> = dec(blob)?;
            if !ids.iter().any(|id| wanted.contains(id)) {
                continue;
            }
            let mut offset = 0u64;
            for id in &ids {
                let c = must_chunk(tx, id)?;
                let len = u64::from(c.len);
                if wanted.contains(id) {
                    out.push(ChunkUse {
                        bucket: bucket.clone(),
                        key: key.clone(),
                        version: (*version).max(0) as u64,
                        offset,
                        chunk: c,
                    });
                }
                offset = offset.saturating_add(len);
            }
        }
        let next = if rows.len() < limit {
            None
        } else {
            rows.last().map(|r| r.0)
        };
        Ok((out, next))
    }

    /// One version's metadata, tombstoned or not (the off-site copy reads what it copies).
    pub fn version(&self, bucket: &str, key: &str, version: u64) -> Result<Option<ObjectMeta>> {
        let tx = self.read_tx()?;
        let tx = tx.as_deref().unwrap_or(&self.conn);
        load_version(tx, bucket, key, version)
    }

    /// The share a version's bytes are charged to (S14), none for the bucket's owner or a
    /// version that is not there: what the off-site copy's sidecar keeps (n34).
    pub fn writer(&self, bucket: &str, key: &str, version: u64) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "select writer from objects where bucket=?1 and key=?2 and version=?3",
                params![bucket, key, sql_u64(version)],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()?
            .flatten())
    }

    /// When a version was deleted: `Some(None)` while it is current, `Some(Some(t))` for a
    /// tombstone, None when the version is not there (purged). Reads only the objects table, so
    /// it works on any snapshot.
    pub fn deleted_at(&self, bucket: &str, key: &str, version: u64) -> Result<Option<Option<i64>>> {
        Ok(self
            .conn
            .query_row(
                "select deleted_at from objects where bucket=?1 and key=?2 and version=?3",
                params![bucket, key, sql_u64(version)],
                |r| r.get::<_, Option<i64>>(0),
            )
            .optional()?)
    }

    /// How far THIS replica got with restore request `id` (REVIEW28 X-AR2-A4): the answers kept
    /// under the request ids of its pages, read from the first page on
    /// ([`crate::s3d::repair::restore_page_id`], K2-4), at most `pages_max` pages. The status of
    /// the request's row in the control database is a report any node token can write; this is
    /// what the leader decides from. A page answer that is no restored page ends the request as
    /// failed, as the leader's own loop ends it. Reads only the `requests` table.
    pub fn restore_ran(&self, id: &str, pages_max: u32) -> Read<RestoreRan> {
        Read::total(self.walk_restore_answers(id, pages_max))
    }

    fn walk_restore_answers(&self, id: &str, pages_max: u32) -> Result<RestoreRan> {
        let mut after: Option<String> = None;
        let mut objects = 0u64;
        for _ in 0..pages_max {
            let rid = request_id_of(&crate::s3d::repair::restore_page_id(id, after.as_deref()));
            let answer: Option<Vec<u8>> = self
                .conn
                .query_row(
                    "select answer from requests where id=?1",
                    params![&rid[..]],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(answer) = answer else {
                return Ok(if after.is_none() {
                    RestoreRan::Not
                } else {
                    RestoreRan::Partly
                });
            };
            match dec::<RaftResponse>(&answer)? {
                RaftResponse::RestoredPage { objects: n, next } => {
                    objects = objects.saturating_add(n);
                    match next {
                        Some(k) => after = Some(k),
                        None => return Ok(RestoreRan::Whole { objects }),
                    }
                }
                other => {
                    return Ok(RestoreRan::Failed {
                        why: format!("{other:?}"),
                    })
                }
            }
        }
        // more pages than the cap: not known to be whole, so the leader goes on with the request
        Ok(RestoreRan::Partly)
    }

    /// The buckets that hold a live object (the current version of a key): what a snapshot of the
    /// log says a restore should bring back (REVIEW28 B4-4). Reads only the objects table, so it
    /// works on any snapshot.
    pub fn live_buckets(&self) -> Result<Vec<String>> {
        let mut st = self.conn.prepare(
            "select distinct bucket from objects where deleted_at is null order by bucket",
        )?;
        let rows = st.query_map([], |r| r.get::<_, String>(0))?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Up to `limit` live keys of `bucket` after `after` (from the first when it is empty), in
    /// key order, each with its live version, among the versions up to `upto`: a restore's
    /// comparison of a snapshot with the off-site copy, a page at a time (REVIEW28 B4-4). Reads
    /// only the objects table, so it works on any snapshot.
    pub fn live_keys_page(
        &self,
        bucket: &str,
        upto: u64,
        after: &str,
        limit: usize,
    ) -> Result<Vec<(String, u64)>> {
        let mut st = self.conn.prepare_cached(
            "select key, version from objects \
             where bucket = ?1 and deleted_at is null and version <= ?2 and key > ?3 \
             order by key limit ?4",
        )?;
        let rows = st.query_map(params![bucket, sql_u64(upto), after, limit as i64], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?.max(0) as u64))
        })?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// The disks the servers' disk monitors advise draining, as their reports committed them
    /// ([`RaftRequest::DrainAdvice`], R07).
    pub fn drain_advice(&self) -> Read<std::collections::BTreeSet<u32>> {
        Read::total(self.drain_advice_rows())
    }

    fn drain_advice_rows(&self) -> Result<std::collections::BTreeSet<u32>> {
        let mut st = self.conn.prepare("select disk from drain_advice")?;
        let disks = st
            .query_map([], |r| r.get::<_, i64>(0))?
            .collect::<std::result::Result<Vec<i64>, _>>()?;
        Ok(disks
            .into_iter()
            .filter_map(|d| u32::try_from(d).ok())
            .collect())
    }

    /// The liveness overlay as the servers and the leader reported it. A table that does not
    /// read is [`Read::Failed`], never an empty table (K5-4: every server would look up, and a
    /// server in planned maintenance would be judged down).
    pub fn liveness(&self) -> Read<Vec<(Subject, Liveness)>> {
        Read::total(self.liveness_rows())
    }

    fn liveness_rows(&self) -> Result<Vec<(Subject, Liveness)>> {
        let mut st = self
            .conn
            .prepare("select state, kind, id from liveness order by kind, id")?;
        let rows: Vec<(Vec<u8>, i64, i64)> = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<std::result::Result<_, _>>()?;
        let mut out = Vec::with_capacity(rows.len());
        for (state, kind, id) in rows {
            let Some(subject) = live_subject(kind, id) else {
                continue;
            };
            let state: LiveState = dec(&state)?;
            out.push(LiveFact { subject, state }.pair());
        }
        Ok(out)
    }

    /// The entry that last changed who is away ([`AwayMark`]). A server compares it with what the others say before it
    /// goes down for its update.
    pub fn away_mark(&self) -> Read<AwayMark> {
        Read::total(self.meta_get(AWAY_MARK)).and_then(|entry| match entry.as_deref() {
            None => Read::Found(AwayMark::NEVER),
            Some(bytes) => match <[u8; 8]>::try_from(bytes) {
                Ok(entry) => Read::Found(AwayMark::at(u64::from_be_bytes(entry))),
                Err(_) => Read::Failed(format!(
                    "{} bytes as the last change of who is away",
                    bytes.len()
                )),
            },
        })
    }

    /// A placed chunk's acknowledged shards (position, disk, BLAKE3), as its commit recorded them.
    pub fn chunk_shards(&self, id: &[u8; 16]) -> Read<Vec<azlin_proto::ingest::ShardRecord>> {
        let b = self
            .conn
            .query_row(
                "select shards from chunk_shards where chunk=?1",
                params![&id[..]],
                |r| r.get::<_, Vec<u8>>(0),
            )
            .optional();
        Read::lookup(b).and_then(|b| Read::total(dec::<Vec<azlin_proto::ingest::ShardRecord>>(&b)))
    }

    /// Purged versions after the purge log position `after`, oldest first.
    /// The place of the newest row of the purge log: 0 when it is empty. How far the copier is
    /// behind it is this less the copier's own place (REVIEW28 B4-5).
    pub fn purges_max_seq(&self) -> Result<i64> {
        Ok(self
            .conn
            .query_row("select coalesce(max(seq), 0) from purges", [], |r| r.get(0))?)
    }

    pub fn purges_after(&self, after: i64, limit: usize) -> Result<Vec<PurgeRow>> {
        let mut st = self.conn.prepare(
            "select seq, bucket, key, version, at from purges where seq > ?1 order by seq limit ?2",
        )?;
        let rows = st.query_map(params![after, limit as i64], |r| {
            Ok(PurgeRow {
                seq: r.get(0)?,
                bucket: r.get(1)?,
                key: r.get(2)?,
                version: r.get::<_, i64>(3)?.max(0) as u64,
                at: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Pieces of `slot` (on `disk` only, when given), in chunk id order after `after`: the slot
    /// audit's work list, and the evacuator's and the rebalancer's. Returns the batch
    /// and the cursor for the next call (`None` at the end of the table).
    pub fn pieces_of_slot(
        &self,
        slot: u32,
        disk: Option<&str>,
        after: Option<[u8; 16]>,
        limit: usize,
    ) -> Result<(Vec<(ChunkRef, Locator)>, Option<[u8; 16]>)> {
        let start: Vec<u8> = after.map(|a| a.to_vec()).unwrap_or_default();
        let mut st = self.conn.prepare(
            "select id, len, piece_len, rot, pieces from chunks where id > ?1 order by id limit ?2",
        )?;
        let rows: Vec<(Vec<u8>, i64, i64, i64, Vec<u8>)> = st
            .query_map(params![start, limit as i64], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        // the cursor is the last id that reads: a malformed id is skipped, never the end of the
        // table (K5: the audit, the evacuation and the rebalance stopped there as if done)
        let next = if rows.len() >= limit {
            let last = rows
                .iter()
                .rev()
                .find_map(|r| <[u8; 16]>::try_from(r.0.as_slice()).ok());
            Some(last.ok_or_else(|| {
                MetaError::Encoding(format!("chunks: {limit} ids in a row are not 16 bytes"))
            })?)
        } else {
            None
        };
        let mut out = Vec::new();
        for (id, len, piece_len, rot, pieces) in rows {
            let Ok(id) = <[u8; 16]>::try_from(id.as_slice()) else {
                continue;
            };
            let pieces: Vec<Option<Locator>> = dec(&pieces)?;
            let Some(loc) = pieces.get(slot as usize).and_then(|p| p.clone()) else {
                continue;
            };
            if disk.is_some_and(|d| loc.disk != d) {
                continue;
            }
            out.push((
                ChunkRef {
                    id,
                    len: len as u32,
                    piece_len: piece_len as u32,
                    rot: rot as u8,
                    pieces,
                    blake3: [0; 32],
                    epoch: 0,
                },
                loc,
            ));
        }
        Ok((out, next))
    }

    /// Missing pieces of `slot` in chunk id order after `after` (the repair loop's cursor),
    /// and the cursor for the next page (`None` at the end of the table).
    pub fn missing_for_slot(
        &self,
        slot: u32,
        after: Option<[u8; 16]>,
        limit: usize,
    ) -> Result<(Vec<[u8; 16]>, Option<[u8; 16]>)> {
        let start: Vec<u8> = after.map(|a| a.to_vec()).unwrap_or_default();
        let mut st = self.conn.prepare(
            "select chunk_id from missing where slot=?1 and chunk_id > ?2 order by chunk_id limit ?3",
        )?;
        let rows = st.query_map(params![slot, start, limit as i64], |r| {
            r.get::<_, Vec<u8>>(0)
        })?;
        let mut ids = Vec::new();
        let mut read = 0usize;
        for r in rows {
            read += 1;
            if let Ok(id) = <[u8; 16]>::try_from(r?.as_slice()) {
                ids.push(id);
            }
        }
        // a full page goes on after its last id that reads: a malformed id is skipped, never the
        // end of the table (K5: the pieces after it were never repaired and the pass counted done)
        let next = if read >= limit {
            Some(ids.last().copied().ok_or_else(|| {
                MetaError::Encoding(format!(
                    "missing pieces of slot {slot}: {limit} ids in a row are not 16 bytes"
                ))
            })?)
        } else {
            None
        };
        Ok((ids, next))
    }

    /// The missing pieces repair can still rebuild (ARCH27 K1-5, K1-10): of `slot` (none: of the
    /// whole block), those whose chunk keeps `k` other locators ([`crate::s3d::repair::rebuildable`]);
    /// a lost chunk's pieces are not among them. The heartbeat's `missing_pieces` and the upgrade
    /// gate count by this one rule ([`azlin_proto::control::rollout_blockers`]). At most `scan`
    /// rows are decoded; the ones past them count as rebuildable, so a long list never reads as
    /// nothing to wait for.
    pub fn missing_rebuildable(&self, slot: Option<u32>, k: usize, scan: usize) -> Read<i64> {
        let total = match self.missing_count(slot) {
            Read::Found(n) => n,
            Read::Absent => return Read::Failed("the missing pieces: no count".into()),
            Read::Failed(e) => return Read::Failed(e),
        };
        let count = || -> Result<i64> {
            let mut st = self.conn.prepare(
                "select missing.slot, chunks.pieces from missing join chunks on chunks.id = missing.chunk_id where ?1 is null or missing.slot = ?1 limit ?2",
            )?;
            let rows = st.query_map(
                params![slot, i64::try_from(scan).unwrap_or(i64::MAX)],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?)),
            )?;
            let mut lost = 0i64;
            for r in rows {
                let (slot, pieces) = r?;
                let pieces: Vec<Option<Locator>> = dec(&pieces)?;
                if !crate::s3d::repair::rebuildable(&pieces, slot as u32, k) {
                    lost += 1;
                }
            }
            Ok(total.saturating_sub(lost).max(0))
        };
        Read::total(count())
    }

    /// The missing pieces of `slot` (of every slot for none). Failed when meta.db does not read,
    /// never 0 (K5-2: a 0 silenced the pieces-missing and repair-stuck pages and opened the
    /// rollout gate).
    pub fn missing_count(&self, slot: Option<u32>) -> Read<i64> {
        Read::total(match slot {
            Some(s) => self.conn.query_row(
                "select count(*) from missing where slot=?1",
                params![s],
                |r| r.get::<_, i64>(0),
            ),
            None => self
                .conn
                .query_row("select count(*) from missing", [], |r| r.get::<_, i64>(0)),
        })
    }

    /// Bytes still to repair for a slot (sum of piece sizes).
    pub fn missing_bytes(&self, slot: u32) -> Read<i64> {
        Read::total(self.conn.query_row("select coalesce(sum(chunks.piece_len), 0) from missing join chunks on chunks.id = missing.chunk_id where missing.slot=?1", params![slot], |r| r.get::<_, i64>(0)))
    }

    pub fn garbage_for_slot(&self, slot: u32) -> Read<i64> {
        Read::total(self.conn.query_row(
            "select coalesce(sum(bytes), 0) from garbage where slot=?1",
            params![slot],
            |r| r.get::<_, i64>(0),
        ))
    }

    /// What `share` stores in `bucket` (S14): bytes and objects.
    pub fn share_usage(&self, bucket: &str, share: &str) -> Result<(u64, u64)> {
        share_usage_tx(&self.conn, bucket, share)
    }

    /// Every share that stores bytes in `bucket`, with its bytes.
    pub fn shares_of(&self, bucket: &str) -> Read<Vec<(String, u64)>> {
        let rows = || -> Result<Vec<(String, u64)>> {
            let mut st = self.conn.prepare(
                "select share, bytes from share_usage where bucket=?1 and bytes > 0 order by share",
            )?;
            let rows = st.query_map(params![bucket], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?.max(0) as u64))
            })?;
            Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
        };
        Read::total(rows())
    }

    /// The bytes of `bucket` its owner's quota counts: all of them but the shares'.
    pub fn owner_usage(&self, bucket: &str) -> Result<u64> {
        owner_used_tx(&self.conn, bucket)
    }

    /// The bucket's stored bytes and objects; absent for a bucket that never stored anything.
    pub fn usage(&self, bucket: &str) -> Read<(u64, u64)> {
        let r = self
            .conn
            .query_row(
                "select bytes, objects from bucket_usage where bucket=?1",
                params![bucket],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
            )
            .optional();
        Read::lookup(r).map(|(b, o)| (b.max(0) as u64, o.max(0) as u64))
    }

    /// What `bucket` retains: its deleted and overwritten versions not purged yet (OD28). From the
    /// counter the apply keeps (`bucket_retained`, one row per bucket that has had retained
    /// versions: a point read, where the sum over the bucket's retained rows costs as many index
    /// entries as it has, twice for every write of a drive, REVIEW28 B1-7); for a bucket with no
    /// counter row, the sum itself ([`MetaDb::retained_summed`]), which is the definition.
    pub fn retained(&self, bucket: &str) -> Read<u64> {
        let kept: std::result::Result<Option<i64>, rusqlite::Error> = self
            .conn
            .query_row(
                "select bytes from bucket_retained where bucket=?1",
                params![bucket],
                |r| r.get::<_, i64>(0),
            )
            .optional();
        match kept {
            Ok(Some(n)) => Read::Found(u64::try_from(n).unwrap_or(0)),
            Ok(None) => self.retained_summed(bucket),
            Err(e) => Read::Failed(format!("the retained bytes of {bucket}: {e}")),
        }
    }

    /// What `bucket` retains, summed over the `objects_retained` index (the bucket's retained
    /// rows only): what the counter must equal.
    pub fn retained_summed(&self, bucket: &str) -> Read<u64> {
        let n = self.conn.query_row(
            "select coalesce(sum(size), 0) from objects where bucket=?1 and deleted_at is not null",
            params![bucket],
            |r| r.get::<_, i64>(0),
        );
        Read::total(n).map(|n| u64::try_from(n).unwrap_or(0))
    }

    /// What `bucket` holds against its owner's quota: the owner's stored bytes and the parts of
    /// its unfinished uploads (the S3 front's early answer; the state machine checks again when
    /// it applies).
    ///
    /// Failed when meta.db does not read, never 0 (K5-1: a 0 signed a usage proof of 0 bytes, and
    /// the drive moved to a tier its data does not fit).
    pub fn held(&self, bucket: &str) -> Read<u64> {
        Read::total(held_tx(&self.conn, bucket, None, Skip::Nothing))
    }

    /// What `share` holds in `bucket` against its cap (S14): its stored bytes and its parts.
    pub fn share_held(&self, bucket: &str, share: &str) -> Read<u64> {
        Read::total(held_tx(&self.conn, bucket, Some(share), Skip::Nothing))
    }

    /// What an overwrite of `key` by `account` (a share, or none for the owner) frees: the size
    /// of the current version when it is charged there, else 0.
    pub fn charged_size(&self, bucket: &str, key: &str, account: Option<&str>) -> Read<u64> {
        Read::total(charged_size(&self.conn, bucket, key, account))
    }

    /// The stored bytes of every bucket with data, at most `max` of them: the leader's hourly
    /// report groups them by quota (`quota_usage`); a block holds far fewer buckets than that.
    pub fn usage_all(&self, max: usize) -> Result<Vec<(String, u64)>> {
        let mut st = self
            .conn
            .prepare("select bucket, bytes from bucket_usage order by bucket limit ?1")?;
        let rows = st.query_map(params![i64::try_from(max).unwrap_or(i64::MAX)], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })?;
        let mut out = Vec::new();
        for r in rows {
            let (bucket, bytes) = r?;
            out.push((bucket, u64::try_from(bytes).unwrap_or(0)));
        }
        Ok(out)
    }

    /// What every bucket has on the disks, at most `max` of them: its objects, and the deleted and older ones that it can
    /// still restore. The leader's record of which hours a bucket held something ([`azlin_proto::fill`]).
    pub fn on_disk_all(&self, max: usize) -> Result<std::collections::BTreeMap<String, u64>> {
        let mut st = self.conn.prepare(
            "select bucket, sum(bytes) from (select bucket, bytes from bucket_usage union all select bucket, bytes from bucket_retained) group by bucket order by bucket limit ?1",
        )?;
        let rows = st.query_map(params![i64::try_from(max).unwrap_or(i64::MAX)], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })?;
        let mut out = std::collections::BTreeMap::new();
        for r in rows {
            let (bucket, bytes) = r?;
            out.insert(bucket, u64::try_from(bytes).unwrap_or(0));
        }
        Ok(out)
    }

    /// The stored bytes and objects of every bucket with data, at most `max` of them: the
    /// leader's `block_stats` rows split them by block ([`crate::s3d::status::block_totals`]).
    pub fn usage_counts_all(&self, max: usize) -> Read<Vec<(String, u64, u64)>> {
        let read = || -> Result<Vec<(String, u64, u64)>> {
            let mut st = self.conn.prepare(
                "select bucket, bytes, objects from bucket_usage order by bucket limit ?1",
            )?;
            let rows = st.query_map(params![i64::try_from(max).unwrap_or(i64::MAX)], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })?;
            let mut out = Vec::new();
            for r in rows {
                let (bucket, bytes, objects) = r?;
                out.push((
                    bucket,
                    u64::try_from(bytes).unwrap_or(0),
                    u64::try_from(objects).unwrap_or(0),
                ));
            }
            Ok(out)
        };
        Read::total(read())
    }

    pub fn totals(&self) -> Read<(u64, u64)> {
        let r = self.conn.query_row(
            "select coalesce(sum(bytes),0), coalesce(sum(objects),0) from bucket_usage",
            [],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
        );
        Read::total(r).map(|(b, o)| (b.max(0) as u64, o.max(0) as u64))
    }

    pub fn tombstone_count(&self) -> Read<i64> {
        Read::total(self.conn.query_row(
            "select count(*) from objects where deleted_at is not null",
            [],
            |r| r.get::<_, i64>(0),
        ))
    }

    /// Chunks of cold tombstones whose piece for `slot` still sits in a hot volume: the cold mover's
    /// work, `rows` tombstones after `after` (their rowid) at a time, with the cursor for the
    /// next call (`None` at the end). A chunk another object references too (`refs` > 1) moves
    /// only when no live object holds it.
    pub fn cold_pending(
        &self,
        slot: u32,
        after: i64,
        rows: usize,
    ) -> Result<(Vec<(ChunkRef, Locator)>, Option<i64>)> {
        let mut st = self.conn.prepare(
            "select rowid, chunks from objects where cold=1 and deleted_at is not null and rowid > ?1 order by rowid limit ?2",
        )?;
        let found: Vec<(i64, Vec<u8>)> = st
            .query_map(params![after, rows as i64], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let next = if found.len() >= rows {
            found.last().map(|(id, _)| *id)
        } else {
            None
        };
        let mut out = Vec::new();
        for (_, b) in found {
            for id in dec::<Vec<[u8; 16]>>(&b)? {
                let Some(c) = load_chunk(&self.conn, &id)? else {
                    continue;
                };
                let Some(loc) = c.pieces.get(slot as usize).and_then(|p| p.clone()) else {
                    continue;
                };
                if loc.volume >= COLD_BASE {
                    continue;
                }
                if self.chunk_refs(&id)? > 1 && self.chunk_has_live_ref(&id)? {
                    continue;
                }
                out.push((c, loc));
            }
        }
        Ok((out, next))
    }

    fn chunk_refs(&self, id: &[u8; 16]) -> Result<i64> {
        Ok(self
            .conn
            .query_row(
                "select refs from chunks where id=?1",
                params![&id[..]],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(0))
    }

    /// Cold tombstones of the given buckets deleted after `since`, in one delete-time order over all
    /// of them, with their chunks (for the cold exporter).
    pub fn cold_tombstones(
        &self,
        buckets: &[String],
        since: i64,
        limit: usize,
    ) -> Result<Vec<ColdTombstone>> {
        self.cold_tombstones_after(buckets, since, None, limit)
    }

    /// As [`MetaDb::cold_tombstones`], continuing after one tombstone (`(deleted_at, bucket, key,
    /// version)` order): `tie` names the last one read when it was deleted at `since`.
    pub fn cold_tombstones_after(
        &self,
        buckets: &[String],
        since: i64,
        tie: Option<(&str, &str, u64)>,
        limit: usize,
    ) -> Result<Vec<ColdTombstone>> {
        if buckets.is_empty() {
            return Ok(Vec::new());
        }
        let names =
            serde_json::to_string(buckets).map_err(|e| MetaError::Encoding(e.to_string()))?;
        const COLS: &str = "select bucket, key, version, chunks, deleted_at from objects where bucket in (select value from json_each(?1)) and cold=1 and deleted_at is not null";
        let read =
            |r: &rusqlite::Row<'_>| -> rusqlite::Result<(String, String, i64, Vec<u8>, i64)> {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            };
        let rows: Vec<(String, String, i64, Vec<u8>, i64)> = match tie {
            None => {
                let sql = format!(
                    "{COLS} and deleted_at > ?2 order by deleted_at, bucket, key, version limit ?3"
                );
                let mut st = self.conn.prepare(&sql)?;
                let it = st.query_map(params![names, since, limit as i64], read)?;
                it.collect::<std::result::Result<Vec<_>, _>>()?
            }
            Some((bucket, key, version)) => {
                let sql = format!("{COLS} and (deleted_at, bucket, key, version) > (?2, ?3, ?4, ?5) order by deleted_at, bucket, key, version limit ?6");
                let mut st = self.conn.prepare(&sql)?;
                let it = st.query_map(
                    params![names, since, bucket, key, version as i64, limit as i64],
                    read,
                )?;
                it.collect::<std::result::Result<Vec<_>, _>>()?
            }
        };
        let mut out = Vec::new();
        for (bucket, key, version, blob, deleted_at) in rows {
            let mut chunks = Vec::new();
            for id in dec::<Vec<[u8; 16]>>(&blob)? {
                if let Some(c) = load_chunk(&self.conn, &id)? {
                    chunks.push(c);
                }
            }
            out.push(ColdTombstone {
                bucket,
                key,
                version: version as u64,
                deleted_at,
                chunks,
            });
        }
        Ok(out)
    }

    fn chunk_has_live_ref(&self, id: &[u8; 16]) -> Result<bool> {
        // Scan live objects referencing this chunk; rare path (cold mover), so a scan of blobs is fine.
        let mut st = self
            .conn
            .prepare("select chunks from objects where deleted_at is null")?;
        let blobs = st.query_map([], |r| r.get::<_, Vec<u8>>(0))?;
        for b in blobs {
            if dec::<Vec<[u8; 16]>>(&b?)?.iter().any(|c| c == id) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    #[cfg(test)]
    pub fn object_count(&self) -> Result<i64> {
        Ok(self.conn.query_row(
            "select count(*) from objects where deleted_at is null",
            [],
            |r| r.get(0),
        )?)
    }

    /// Every live chunk (the simulation's repair pass and invariant checks).
    #[cfg(feature = "dev")]
    pub fn all_chunks(&self, limit: usize, after: Option<&[u8; 16]>) -> Result<Vec<ChunkRef>> {
        let after = after.map(|a| a.to_vec()).unwrap_or_default();
        let mut st = self.conn.prepare("select id, len, piece_len, rot, pieces from chunks where id > ?1 and refs > 0 and epoch = 0 order by id limit ?2")?;
        let rows = st.query_map(params![after, limit as i64], |r| {
            let id: Vec<u8> = r.get(0)?;
            Ok((
                id,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, Vec<u8>>(4)?,
            ))
        })?;
        let mut out = Vec::new();
        for r in rows {
            let (id, len, piece_len, rot, pieces) = r?;
            out.push(ChunkRef {
                id: id
                    .try_into()
                    .map_err(|_| MetaError::Encoding("chunk id".into()))?,
                len: len as u32,
                piece_len: piece_len as u32,
                rot: rot as u8,
                pieces: dec(&pieces)?,
                blake3: [0; 32],
                epoch: 0,
            });
        }
        Ok(out)
    }
}

// ---- helpers ----------------------------------------------------------------------------------------

/// The most chunk ids a session may use ([`RaftRequest::Proposed`] holds it): as many as one
/// entry carries, all the GC derives from an ended session's nonce.
pub const SESSION_CHUNKS_MAX: usize = crate::s3d::raft::MAX_CHUNKS_PER_ENTRY;

/// `sm_meta`'s key of the group's leader time ([`MetaDb::leader_time`]): eight bytes, big endian.
const LEADER_TIME: &str = "leader_time";

/// `sm_meta`'s key of [`MetaDb::agreed_time`]: eight bytes, big endian.
const AGREED_TIME: &str = "agreed_time";

/// `sm_meta`'s key of [`MetaDb::away_mark`]: eight bytes, big endian.
const AWAY_MARK: &str = "away_mark";

/// The disks, servers and datacenters that the table does not call up, by kind and number. When this changes, chunks were
/// or will be written around somebody.
fn away(tx: &Transaction<'_>) -> Result<std::collections::BTreeSet<(i64, i64)>> {
    let mut st = tx.prepare_cached("select kind, id, state from liveness")?;
    let mut rows = st.query([])?;
    let mut out = std::collections::BTreeSet::new();
    while let Some(row) = rows.next()? {
        match dec::<LiveState>(&row.get::<_, Vec<u8>>(2)?)? {
            LiveState::Up => {}
            LiveState::Down { .. } | LiveState::Maintenance { .. } => {
                out.insert((row.get(0)?, row.get(1)?));
            }
        }
    }
    Ok(out)
}

/// Restores `keys` of `bucket` as of `as_of` (D38; [`RaftRequest::Restore`] and its pages): each
/// key's latest version at `as_of` becomes current again, a key created after it is undone. The
/// keys brought back or undone.
fn restore_keys(
    tx: &Transaction<'_>,
    index: u64,
    bucket: &str,
    keys: &[String],
    as_of: i64,
    at: i64,
) -> Result<u64> {
    let mut restored = 0u64;
    for key in keys {
        let cand: Option<(u64, Option<i64>)> = tx
            .query_row(
                "select version, deleted_at from objects where bucket=?1 and key=?2 and created_at <= ?3 order by created_at desc, version desc limit 1",
                params![bucket, key, as_of],
                |r| Ok((r.get::<_, i64>(0)? as u64, r.get(1)?)),
            )
            .optional()?;
        let Some((version, deleted_at)) = cand else {
            // The key did not exist at `as_of`: a later creation is undone.
            if let Some(cur) = current(tx, bucket, key)? {
                tombstone(tx, bucket, key, cur.version, at)?;
                adjust_usage(tx, bucket, -cur.size.to_i64(), -1)?;
                let w = writer_of(tx, bucket, key, cur.version)?;
                adjust_share(tx, bucket, w.as_deref(), -cur.size.to_i64(), -1)?;
                restored += 1;
            }
            continue;
        };
        if deleted_at.is_none() {
            continue; // already current
        }
        if let Some(cur) = current(tx, bucket, key)? {
            tombstone(tx, bucket, key, cur.version, at)?;
            adjust_usage(tx, bucket, -cur.size.to_i64(), -1)?;
            let w = writer_of(tx, bucket, key, cur.version)?;
            adjust_share(tx, bucket, w.as_deref(), -cur.size.to_i64(), -1)?;
        }
        let mut old = load_version(tx, bucket, key, version)?
            .ok_or_else(|| MetaError::Encoding("version vanished".into()))?;
        old.created_at = at;
        old.deleted_at = None;
        // the revived bytes are charged as they were when written
        let w = writer_of(tx, bucket, key, version)?;
        // One new row per key per entry; versions only need to be unique per key.
        insert_object(tx, index, bucket, key, &old)?;
        set_writer(tx, bucket, key, index, w.as_deref())?;
        adjust_usage(tx, bucket, old.size.to_i64(), 1)?;
        adjust_share(tx, bucket, w.as_deref(), old.size.to_i64(), 1)?;
        restored += 1;
    }
    Ok(restored)
}

/// [`expire_sessions`] for at most `limit` sessions, in id order (K7-2); how many it ended.
fn expire_sessions_some(tx: &Transaction<'_>, at: i64, limit: u64) -> Result<u64> {
    let ids: Vec<Vec<u8>> = {
        let mut st =
            tx.prepare("select id from sessions where expires_at < ?1 order by id limit ?2")?;
        let rows = st.query_map(params![at, sql_u64(limit)], |r| r.get::<_, Vec<u8>>(0))?;
        rows.collect::<std::result::Result<Vec<_>, _>>()?
    };
    let n = ids.len() as u64;
    for id in ids {
        let id = id16(&id, "session id")?;
        match session_row(tx, &id)? {
            Some(s) if s.committed.is_none() => orphan(tx, &s, at)?,
            Some(_) => {
                tx.execute("delete from sessions where id=?1", params![&id[..]])?;
            }
            None => {}
        }
    }
    Ok(n)
}

/// Whether `bucket`/`key` has a version that is there or can still come back (ST-34).
///
/// Example: Anna deletes a pack. As long as she can bring it back, nobody writes it a second time:
/// the registry would later purge the new object in place of the old one. Once the registry has
/// given it up ([`moves::GIVEN_UP`]) it is gone for everybody, and a device may send the same pack
/// again, although the regular work has not cleared the row away yet.
fn any_version(tx: &Transaction<'_>, bucket: &str, key: &str) -> Result<bool> {
    Ok(tx
        .query_row(
            "select 1 from objects where bucket=?1 and key=?2 \
             and (deleted_at is null or deleted_at > ?3) limit 1",
            params![bucket, key, moves::GIVEN_UP],
            |r| r.get::<_, i64>(0),
        )
        .optional()?
        .is_some())
}

/// The answer request `id` got when it applied and the fingerprint of the entry it answered
/// (none for a row from before the fingerprints), while the `requests` table keeps it.
fn request_answer(
    tx: &Transaction<'_>,
    id: &[u8; 16],
) -> Result<Option<(RaftResponse, Option<Vec<u8>>)>> {
    let row: Option<(Vec<u8>, Option<Vec<u8>>)> = tx
        .query_row(
            "select answer, fp from requests where id=?1",
            params![&id[..]],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    row.map(|(b, fp)| Ok((dec::<RaftResponse>(&b)?, fp)))
        .transpose()
}

/// The server that opened session `id` (RF4): none for a session unknown here, or opened before
/// the servers were recorded, or through a connection that proved nobody.
fn session_opener(tx: &Transaction<'_>, id: &[u8; 16]) -> Result<Option<u64>> {
    let row: Option<Option<i64>> = tx
        .query_row(
            "select opener from sessions where id=?1",
            params![&id[..]],
            |r| r.get(0),
        )
        .optional()?;
    Ok(row.flatten().and_then(|o| u64::try_from(o).ok()))
}

/// Whether `inner`, proposed by `from` and logged by `leader`, applies as its authority row
/// ([`RaftRequest::origin`]) says (RF4, K12-1); why not otherwise. The leader checked it where
/// the proposal came in; this holds it in the log itself: an entry only the leader proposes is
/// the logging leader's own, a server's report its own, a session's commit or abort its
/// opener's. `from` 0 is a proposer no connection proved (the simulation's plain one).
fn authority_at_apply(
    tx: &Transaction<'_>,
    leader: Option<u64>,
    from: u64,
    inner: &RaftRequest,
) -> Result<std::result::Result<(), String>> {
    let kind = inner.kind();
    Ok(match inner.origin() {
        Origin::Leader | Origin::Operator => match leader {
            Some(l) if l != from => Err(format!(
                "{kind} from n{from}: only the leader's own (n{l}) is applied"
            )),
            _ => Ok(()),
        },
        Origin::Reporter(Speaker::Server(n)) if from != 0 && u64::from(n) != from => Err(format!(
            "{kind} about n{n} from n{from}: a server reports only for itself"
        )),
        Origin::Opener(session) if from != 0 => match session_opener(tx, &session)? {
            Some(o) if o != from => Err(format!(
                "{kind} of session {} from n{from}: the session is n{o}'s",
                azlin_proto::hex(&session)
            )),
            _ => Ok(()),
        },
        _ => Ok(()),
    })
}

/// Applies a [`RaftRequest::Proposed`] entry (RF4): request `id`'s first answer if the same
/// entry ([`RaftRequest::fingerprint`]) applied under it before (K2-3, K2-4: nothing changes
/// again), a refusal if another one did; else `inner` as its authority row allows, its answer
/// kept under `id` for [`REQUEST_TTL_SECS`]. A session's open records who opened it; an
/// abort of a session not open yet ends it for good, so its open, should it still apply, is
/// refused and holds nothing (K2-1).
fn apply_proposed(
    tx: &Transaction<'_>,
    index: u64,
    leader: Option<u64>,
    id: &[u8; 16],
    from: u64,
    at: i64,
    inner: &RaftRequest,
    checker: &Checker,
) -> Result<RaftResponse> {
    // one request id answers only the entry it was drawn for: the same entry again (a retry, a
    // late apply) gets the first answer; another one under it is refused and applies nothing,
    // so no id can be taken first to swallow another entry (an operator's restore)
    let fp = inner.fingerprint();
    if let Some((first, stored)) = request_answer(tx, id)? {
        return Ok(match stored {
            Some(stored) if stored.as_slice() != fp.as_slice() => RaftResponse::Error(format!(
                "request id {} answered another entry: this one is not applied",
                azlin_proto::hex(id)
            )),
            _ => first,
        });
    }
    let resp = match authority_at_apply(tx, leader, from, inner)? {
        Err(why) => RaftResponse::Error(why),
        Ok(()) => {
            let resp = match inner.uncharged() {
                RaftRequest::SessionAbort { session, at } => match session_row(tx, session)? {
                    None => {
                        end_unopened(tx, session, *at)?;
                        RaftResponse::NoSuchSession
                    }
                    Some(_) => MetaDb::apply_any(tx, index, inner, By::Cluster, checker)?,
                },
                // a session may use no more chunk ids than one entry carries: the GC derives at
                // most that many from an ended one's nonce, so more would leak their shards
                RaftRequest::SessionOpen { chunk_limit, .. }
                    if *chunk_limit as usize > SESSION_CHUNKS_MAX =>
                {
                    RaftResponse::Error(format!(
                        "a session of {chunk_limit} chunk ids, over the {SESSION_CHUNKS_MAX} one entry carries"
                    ))
                }
                _ => MetaDb::apply_any(tx, index, inner, By::Cluster, checker)?,
            };
            // a placed commit that wrote nothing ends its session, as a commit that ran does
            // (a move's late write refused before its commit ran left it open for 7 days)
            if let RaftRequest::Commit { proof, .. } | RaftRequest::PartCommit { proof, .. } =
                inner.uncharged()
            {
                // whoever lost his right may have got it back: his server looks once more and asks again
                if !matches!(resp, RaftResponse::Written { .. } | RaftResponse::RightGone) {
                    if let Some(s) = session_row(tx, &proof.session)? {
                        if s.committed.is_none() {
                            orphan(tx, &s, at)?;
                        }
                    }
                }
            }
            resp
        }
    };
    if let (RaftRequest::SessionOpen { session, .. }, RaftResponse::Ok, true) =
        (inner.uncharged(), &resp, from != 0)
    {
        tx.execute(
            "update sessions set opener=?1 where id=?2 and opener is null",
            params![sql_u64(from), &session[..]],
        )?;
    }
    tx.execute(
        "insert or replace into requests(id, answer, at, fp) values(?1, ?2, ?3, ?4)",
        params![&id[..], enc(&resp)?, at, &fp[..]],
    )?;
    // the ids past their window go, a few with each entry, oldest first
    tx.execute(
        "delete from requests where id in (select id from requests where at < ?1 order by at, id limit 64)",
        params![at.saturating_sub(REQUEST_TTL_SECS.to_i64())],
    )?;
    Ok(resp)
}

/// Ends session `id` that is not open (K2-1): an ended session's mark with no nonce and no chunk
/// ids, which the open refuses ("the session has ended") and the GC passes over. An earlier end
/// stays as it is.
fn end_unopened(tx: &Transaction<'_>, id: &[u8; 16], at: i64) -> Result<()> {
    tx.execute(
        "insert or ignore into orphans(session, bucket, nonce, chunk_limit, at) values(?1, '', ?2, 0, ?3)",
        params![&id[..], &[0u8; 32][..], at],
    )?;
    Ok(())
}

/// The time in a row of [`AGREED_TIME`]. A row that does not read is an error and no time: with an early one a wait that is over would
/// begin again.
pub(super) fn agreed_time_of(row: Option<Vec<u8>>) -> Result<LeaderTime> {
    let Some(row) = row else {
        return Ok(LeaderTime::from_secs(0));
    };
    let secs = <[u8; 8]>::try_from(row.as_slice())
        .ok()
        .map(i64::from_be_bytes);
    let secs = secs.and_then(|secs| u64::try_from(secs).ok());
    secs.map(LeaderTime::from_secs).ok_or_else(|| {
        MetaError::Encoding("the last time on which the servers agreed is no time".into())
    })
}

/// Keeps `t` in the row `key` of `sm_meta` when it is later: [`LEADER_TIME`] (K8-8) or [`AGREED_TIME`]. Big-endian bytes of a time after
/// 1970 compare as the times do, so the row only moves forward.
fn note_time(tx: &Transaction<'_>, key: &str, t: i64) -> Result<()> {
    if t <= 0 {
        return Ok(());
    }
    tx.execute(
        "insert into sm_meta(key, value) values(?1, ?2) on conflict(key) do update set value = excluded.value where excluded.value > sm_meta.value",
        params![key, &t.to_be_bytes()[..]],
    )?;
    Ok(())
}

/// A chunk row, block or placed.
fn load_chunk(conn: &Connection, id: &[u8; 16]) -> Result<Option<ChunkRef>> {
    let row: Option<(i64, i64, i64, Vec<u8>, Option<Vec<u8>>, i64)> = conn
        .query_row(
            "select len, piece_len, rot, pieces, blake3, epoch from chunks where id=?1",
            params![&id[..]],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            },
        )
        .optional()?;
    let Some((len, piece_len, rot, pieces, blake3, epoch)) = row else {
        return Ok(None);
    };
    let blake3 = match blake3 {
        Some(b) => id32(&b, "chunk blake3")?,
        None => [0; 32],
    };
    Ok(Some(ChunkRef {
        id: *id,
        len: len as u32,
        piece_len: piece_len as u32,
        rot: rot as u8,
        pieces: dec(&pieces)?,
        blake3,
        epoch: epoch.max(0) as u64,
    }))
}

/// A chunk an object or part names: its row must be there.
fn must_chunk(conn: &Connection, id: &[u8; 16]) -> Result<ChunkRef> {
    load_chunk(conn, id)?.ok_or(MetaError::Sql(rusqlite::Error::QueryReturnedNoRows))
}

fn chunk_exists(conn: &Connection, id: &[u8; 16]) -> Result<bool> {
    Ok(conn
        .query_row("select 1 from chunks where id=?1", params![&id[..]], |r| {
            r.get::<_, i64>(0)
        })
        .optional()?
        .is_some())
}

fn session_row(conn: &Connection, id: &[u8; 16]) -> Result<Option<SessionRow>> {
    type Row = (String, Vec<u8>, i64, i64, i64, i64, i64, Option<Vec<u8>>);
    let row: Option<Row> = conn
        .query_row(
            "select bucket, nonce, reserved, chunk_limit, created_at, expires_at, state, result from sessions where id=?1",
            params![&id[..]],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                ))
            },
        )
        .optional()?;
    let Some((bucket, nonce, reserved, limit, created_at, expires_at, state, result)) = row else {
        return Ok(None);
    };
    let committed = match (state, result) {
        (SESSION_COMMITTED, Some(b)) => Some(dec::<RaftResponse>(&b)?),
        _ => None,
    };
    Ok(Some(SessionRow {
        id: *id,
        bucket,
        nonce: id32(&nonce, "session nonce")?,
        reserved: reserved.max(0) as u64,
        chunk_limit: u32::try_from(limit).unwrap_or(0),
        created_at,
        expires_at,
        committed,
    }))
}

/// Bytes the sessions of `bucket` still open at `at` hold for `account` (a share, or none for
/// the owner).
fn reserved_tx(conn: &Connection, bucket: &str, account: Option<&str>, at: i64) -> Result<u64> {
    let n: i64 = conn.query_row(
        "select coalesce(sum(reserved), 0) from sessions where bucket=?1 and state=?2 and expires_at >= ?3 and writer is ?4",
        params![bucket, SESSION_OPEN, at, account],
        |r| r.get(0),
    )?;
    Ok(n.max(0) as u64)
}

/// Ends a session without a commit: its nonce goes to `orphans`, its hold ends.
fn orphan(tx: &Transaction<'_>, s: &SessionRow, at: i64) -> Result<()> {
    tx.execute(
        "insert or ignore into orphans(session, bucket, nonce, chunk_limit, at) values(?1,?2,?3,?4,?5)",
        params![&s.id[..], s.bucket, &s.nonce[..], i64::from(s.chunk_limit), at],
    )?;
    tx.execute("delete from sessions where id=?1", params![&s.id[..]])?;
    Ok(())
}

/// The open session a placed commit names, or the answer the commit gets instead: an unchecked
/// proof or chunk ids that do not come from the session are refused (the session ends, so its
/// shards are cleaned up), a session committed before answers with its first answer, a missing,
/// expired or foreign one with `NoSuchSession`.
fn open_for_commit(
    tx: &Transaction<'_>,
    proof: &Proof,
    bucket: &str,
    chunks: &[ChunkRef],
    at: i64,
) -> Result<std::result::Result<SessionRow, RaftResponse>> {
    if !proof.checked {
        return Ok(Err(RaftResponse::Error(
            "a placed commit whose receipts the leader did not check".into(),
        )));
    }
    let Some(s) = session_row(tx, &proof.session)? else {
        return Ok(Err(RaftResponse::NoSuchSession));
    };
    if s.bucket != bucket {
        return Ok(Err(RaftResponse::NoSuchSession));
    }
    if let Some(answer) = s.committed {
        return Ok(Err(answer));
    }
    if s.expires_at < at {
        return Ok(Err(RaftResponse::NoSuchSession));
    }
    let from_session = chunks.len() <= s.chunk_limit as usize
        && chunks.iter().enumerate().all(|(i, c)| {
            c.is_placed()
                && u32::try_from(i).is_ok_and(|i| c.id == chunk_id(&s.nonce, proof.object, i))
        });
    if !from_session {
        orphan(tx, &s, at)?;
        return Ok(Err(RaftResponse::Error(
            "the chunk ids do not come from the session".into(),
        )));
    }
    Ok(Ok(s))
}

/// Ends a session after its commit: a written object keeps the answer for repeats and records its
/// chunks with a missing position; any other answer ends the session like an abort.
fn close_session(
    tx: &Transaction<'_>,
    s: &SessionRow,
    resp: &RaftResponse,
    missing: &[([u8; 16], u8)],
    shards: &[([u8; 16], Vec<azlin_proto::ingest::ShardRecord>)],
    at: i64,
) -> Result<()> {
    if !matches!(resp, RaftResponse::Written { .. }) {
        return orphan(tx, s, at);
    }
    tx.execute(
        "update sessions set state=?1, result=?2 where id=?3",
        params![SESSION_COMMITTED, enc(resp)?, &s.id[..]],
    )?;
    for (chunk, list) in shards {
        tx.execute(
            "insert or replace into chunk_shards(chunk, shards) values(?1, ?2)",
            params![&chunk[..], enc(list)?],
        )?;
    }
    for (chunk, bits) in missing {
        let bits = i64::from(*bits & 0x3f);
        if bits == 0 {
            continue;
        }
        tx.execute(
            "insert or replace into degraded(pg, chunk, missing, at) values(?1,?2,?3,?4)",
            params![pg_of(chunk), &chunk[..], bits, at],
        )?;
    }
    Ok(())
}

/// The retention tick's end of sessions: an open one past its time becomes an orphan, a committed
/// one forgets its answer.
fn expire_sessions(tx: &Transaction<'_>, at: i64) -> Result<()> {
    let ids: Vec<Vec<u8>> = {
        let mut st = tx.prepare("select id from sessions where expires_at < ?1 order by id")?;
        let rows = st.query_map(params![at], |r| r.get::<_, Vec<u8>>(0))?;
        rows.collect::<std::result::Result<Vec<_>, _>>()?
    };
    for id in ids {
        let id = id16(&id, "session id")?;
        match session_row(tx, &id)? {
            Some(s) if s.committed.is_none() => orphan(tx, &s, at)?,
            Some(_) => {
                tx.execute("delete from sessions where id=?1", params![&id[..]])?;
            }
            None => {}
        }
    }
    Ok(())
}

/// Stores one part of a multipart upload (a part sent again replaces the earlier one). The part
/// counts against the quota, or against the share's cap for a share's part, from now on, until
/// its upload completes, is aborted or expires.
fn part_put(
    tx: &Transaction<'_>,
    index: u64,
    bucket: &str,
    upload_id: &str,
    part: &PartMeta,
    quota: QuotaCheck,
    charge: Option<Charge<'_>>,
) -> Result<RaftResponse> {
    let exists: Option<i64> = tx
        .query_row(
            "select 1 from uploads where bucket=?1 and upload_id=?2",
            params![bucket, upload_id],
            |r| r.get(0),
        )
        .optional()?;
    if exists.is_none() {
        return Ok(RaftResponse::NoSuchUpload);
    }
    let (account, check) = account_of(charge, quota);
    let held = held_tx(tx, bucket, account, Skip::Part(upload_id, part.number))?;
    if check.refuses(held, part.size.get(), 0) {
        return Ok(RaftResponse::QuotaExceeded);
    }
    let old: Option<Vec<u8>> = tx
        .query_row(
            "select chunks from parts where bucket=?1 and upload_id=?2 and part=?3",
            params![bucket, upload_id, part.number],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(old) = old {
        release_chunks(tx, &dec::<Vec<[u8; 16]>>(&old)?, bucket, part.at)?;
    }
    let ids = insert_chunks(tx, &part.chunks)?;
    tx.execute(
        "insert or replace into parts(bucket, upload_id, part, size, etag, chunks, at, writer) values(?1,?2,?3,?4,?5,?6,?7,?8)",
        params![bucket, upload_id, part.number, part.size.to_i64(), part.etag, enc(&ids)?, part.at, account],
    )?;
    Ok(RaftResponse::Written {
        version: index,
        etag: part.etag.clone(),
        last_modified: part.at,
        size: part.size.get(),
    })
}

/// The answer a CompleteMultipartUpload of `parts` got when it applied, if the object it made is
/// still `key`'s current version: the ETag S3 gives a multipart object (the MD5 of the parts'
/// MD5s, then the count) names it. None when it is not there (R10).
fn completed(
    tx: &Transaction<'_>,
    bucket: &str,
    key: &str,
    parts: &[(u32, String)],
) -> Result<Option<RaftResponse>> {
    let Some(etag) = parts_etag(parts) else {
        return Ok(None);
    };
    Ok(current(tx, bucket, key)?
        .filter(|cur| cur.etag == etag)
        .map(|cur| RaftResponse::Written {
            version: cur.version,
            etag: cur.etag,
            last_modified: cur.created_at,
            size: cur.size.get(),
        }))
}

/// The ETag S3 gives the object made of `parts` (their numbers and ETags): the MD5 of the parts'
/// MD5s, then the count. None for an empty list or a part whose ETag is no MD5.
pub(crate) fn parts_etag(parts: &[(u32, String)]) -> Option<String> {
    if parts.is_empty() {
        return None;
    }
    let mut md5s = Vec::new();
    for (_, etag) in parts {
        md5s.extend(azlin_proto::hex_decode(etag.trim().trim_matches('"'))?);
    }
    Some(format!(
        "{}-{}",
        azlin_proto::hex(&azlin_proto::s3req::md5_digest(&md5s)),
        parts.len()
    ))
}

fn etag_matches(cond: &str, etag: &str) -> bool {
    let c = cond.trim().trim_matches('"');
    c == "*" || c == etag.trim_matches('"')
}

fn current(tx: &Connection, bucket: &str, key: &str) -> Result<Option<ObjectMeta>> {
    let v: Option<i64> = tx
        .query_row(
            "select version from objects where bucket=?1 and key=?2 and deleted_at is null",
            params![bucket, key],
            |r| r.get(0),
        )
        .optional()?;
    match v {
        Some(v) => load_version(tx, bucket, key, v as u64),
        None => Ok(None),
    }
}

fn load_version(
    tx: &Connection,
    bucket: &str,
    key: &str,
    version: u64,
) -> Result<Option<ObjectMeta>> {
    let row: Option<(i64, String, Option<String>, String, i64, Option<String>, Vec<u8>, Option<i64>)> = tx
        .query_row(
            "select size, etag, content_type, user_meta, created_at, extra, chunks, deleted_at from objects where bucket=?1 and key=?2 and version=?3",
            params![bucket, key, version as i64],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?)),
        )
        .optional()?;
    let Some((size, etag, content_type, user_meta, created_at, extra, chunks, deleted_at)) = row
    else {
        return Ok(None);
    };
    let extra: Extra = extra
        .and_then(|e| serde_json::from_str(&e).ok())
        .unwrap_or_default();
    let ids: Vec<[u8; 16]> = dec(&chunks)?;
    let mut refs = Vec::with_capacity(ids.len());
    for id in ids {
        refs.push(must_chunk(tx, &id)?);
    }
    Ok(Some(ObjectMeta {
        version,
        size: azlin_proto::units::ByteSize::new(size as u64),
        etag,
        content_type,
        user_meta: parse_meta(&user_meta),
        created_at,
        chunks: refs,
        cache_control: extra.cache_control,
        content_disposition: extra.content_disposition,
        content_encoding: extra.content_encoding,
        deleted_at,
    }))
}

fn insert_chunks(tx: &Connection, chunks: &[ChunkRef]) -> Result<Vec<[u8; 16]>> {
    let mut ids = Vec::with_capacity(chunks.len());
    for c in chunks {
        let n = tx.execute(
            "update chunks set refs = refs + 1 where id=?1",
            params![&c.id[..]],
        )?;
        if n == 0 {
            let blake3: Option<&[u8]> = c.is_placed().then_some(&c.blake3[..]);
            tx.execute(
                "insert into chunks(id, len, piece_len, rot, pieces, refs, blake3, epoch) values(?1,?2,?3,?4,?5,1,?6,?7)",
                params![&c.id[..], c.len as i64, c.piece_len as i64, c.rot as i64, enc(&c.pieces)?, blake3, sql_u64(c.epoch)],
            )?;
            for slot in c.missing_slots() {
                tx.execute(
                    "insert or ignore into missing(slot, chunk_id) values(?1, ?2)",
                    params![slot as i64, &c.id[..]],
                )?;
            }
        }
        ids.push(c.id);
    }
    Ok(ids)
}

/// Drops one reference of each chunk. A chunk whose last reference goes leaves meta.db: a block
/// chunk's pieces become garbage on their slots, a placed chunk is queued in `deletes` for its
/// placement group's disks.
fn release_chunks(tx: &Transaction<'_>, ids: &[[u8; 16]], bucket: &str, at: i64) -> Result<u64> {
    let mut bytes = 0u64;
    for id in ids {
        let row: Option<(i64, Vec<u8>, i64, i64)> = tx
            .query_row(
                "select refs, pieces, epoch, len from chunks where id=?1",
                params![&id[..]],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        let Some((refs, pieces, epoch, len)) = row else {
            continue;
        };
        if refs <= 1 {
            if epoch > 0 {
                let pg = pg_of(id);
                tx.execute(
                    "insert or replace into deletes(pg, chunk, bucket, at) values(?1,?2,?3,?4)",
                    params![pg, &id[..], bucket, at],
                )?;
                tx.execute(
                    "delete from degraded where pg=?1 and chunk=?2",
                    params![pg, &id[..]],
                )?;
                tx.execute("delete from chunk_shards where chunk=?1", params![&id[..]])?;
                bytes = bytes.saturating_add(len.max(0) as u64);
            } else {
                let pieces: Vec<Option<Locator>> = dec(&pieces)?;
                for (slot, p) in pieces.iter().enumerate() {
                    if let Some(l) = p {
                        add_garbage(tx, slot as u32, l)?;
                        bytes += l.len as u64;
                    }
                }
            }
            tx.execute("delete from chunks where id=?1", params![&id[..]])?;
            tx.execute("delete from missing where chunk_id=?1", params![&id[..]])?;
        } else {
            tx.execute(
                "update chunks set refs = refs - 1 where id=?1",
                params![&id[..]],
            )?;
        }
    }
    Ok(bytes)
}

fn add_garbage(tx: &Transaction<'_>, slot: u32, l: &Locator) -> Result<()> {
    let bytes = super::super::store::volume::needle_size(l.len) as i64;
    tx.execute(
        "insert into garbage(slot, disk, volume, bytes) values(?1,?2,?3,?4) on conflict(slot, disk, volume) do update set bytes = bytes + ?4",
        params![slot, l.disk, l.volume, bytes],
    )?;
    Ok(())
}

pub(super) fn insert_object(
    tx: &Connection,
    version: u64,
    bucket: &str,
    key: &str,
    meta: &ObjectMeta,
) -> Result<()> {
    let ids = insert_chunks(tx, &meta.chunks)?;
    let extra = Extra {
        cache_control: meta.cache_control.clone(),
        content_disposition: meta.content_disposition.clone(),
        content_encoding: meta.content_encoding.clone(),
    };
    tx.execute(
        "insert into objects(bucket, key, version, size, etag, content_type, user_meta, created_at, extra, chunks, deleted_at, cold) values(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,null,0)",
        params![
            bucket,
            key,
            version as i64,
            meta.size.to_i64(),
            meta.etag,
            meta.content_type,
            json_meta(&meta.user_meta),
            meta.created_at,
            serde_json::to_string(&extra).unwrap_or_default(),
            enc(&ids)?
        ],
    )?;
    Ok(())
}

fn tombstone(tx: &Connection, bucket: &str, key: &str, version: u64, at: i64) -> Result<()> {
    // a live version is retained from now on: its bytes join the bucket's counter (one that was
    // retained already is not counted twice)
    let live: Option<i64> = tx
        .query_row(
            "select size from objects where bucket=?1 and key=?2 and version=?3 and deleted_at is null",
            params![bucket, key, version as i64],
            |r| r.get(0),
        )
        .optional()?;
    tx.execute(
        "update objects set deleted_at=?1 where bucket=?2 and key=?3 and version=?4",
        params![at, bucket, key, version as i64],
    )?;
    if let Some(size) = live {
        adjust_retained(tx, bucket, size)?;
    }
    Ok(())
}

/// The bucket's retained bytes change by `bytes` (the counter of [`MetaDb::retained`]).
fn adjust_retained(tx: &Connection, bucket: &str, bytes: i64) -> Result<()> {
    tx.execute(
        "insert into bucket_retained(bucket, bytes) values(?1,?2) on conflict(bucket) do update set bytes = max(0, bytes + ?2)",
        params![bucket, bytes],
    )?;
    Ok(())
}

fn adjust_usage(tx: &Connection, bucket: &str, bytes: i64, objects: i64) -> Result<()> {
    tx.execute(
        "insert into bucket_usage(bucket, bytes, objects) values(?1,?2,?3) on conflict(bucket) do update set bytes = max(0, bytes + ?2), objects = max(0, objects + ?3)",
        params![bucket, bytes, objects],
    )?;
    Ok(())
}

/// The share a version's bytes are charged to (S14), none for the bucket's owner.
/// Deletes `cur`, the key's current version: its tombstone, the bucket's usage and the share
/// that wrote it.
/// [`RaftRequest::PieceRelocated`]: the chunk's locator for `slot` becomes `locator`; none marks
/// the piece missing. With `keep_k` ([`RaftRequest::PieceMissing`]) a mark that would leave the
/// chunk fewer than that many other locators is refused (`PreconditionFailed`), nothing changed.
fn relocate(
    tx: &Transaction<'_>,
    chunk_id: &[u8; 16],
    slot: u32,
    locator: Option<&Locator>,
    keep_k: Option<u32>,
) -> Result<RaftResponse> {
    let row: Option<Vec<u8>> = tx
        .query_row(
            "select pieces from chunks where id=?1",
            params![&chunk_id[..]],
            |r| r.get(0),
        )
        .optional()?;
    let Some(row) = row else {
        return Ok(RaftResponse::NotFound);
    };
    let mut pieces: Vec<Option<Locator>> = dec(&row)?;
    if let Some(k) = keep_k {
        if pieces.get(slot as usize).is_some()
            && !crate::s3d::repair::mark_keeps_k(&pieces, slot, k as usize)
        {
            return Ok(RaftResponse::PreconditionFailed);
        }
    }
    let Some(piece) = pieces.get_mut(slot as usize) else {
        return Ok(RaftResponse::Error("bad slot".into()));
    };
    if let Some(old) = piece.take() {
        if locator != Some(&old) {
            add_garbage(tx, slot, &old)?;
        }
    }
    *piece = locator.cloned();
    tx.execute(
        "update chunks set pieces=?1 where id=?2",
        params![enc(&pieces)?, &chunk_id[..]],
    )?;
    if locator.is_some() {
        tx.execute(
            "delete from missing where slot=?1 and chunk_id=?2",
            params![slot, &chunk_id[..]],
        )?;
    } else {
        tx.execute(
            "insert or ignore into missing(slot, chunk_id) values(?1, ?2)",
            params![slot, &chunk_id[..]],
        )?;
    }
    Ok(RaftResponse::Ok)
}

fn delete_current(
    tx: &Connection,
    bucket: &str,
    key: &str,
    cur: &ObjectMeta,
    at: i64,
) -> Result<RaftResponse> {
    tombstone(tx, bucket, key, cur.version, at)?;
    adjust_usage(tx, bucket, -cur.size.to_i64(), -1)?;
    let writer = writer_of(tx, bucket, key, cur.version)?;
    adjust_share(tx, bucket, writer.as_deref(), -cur.size.to_i64(), -1)?;
    Ok(RaftResponse::Deleted { existed: true })
}

fn writer_of(tx: &Connection, bucket: &str, key: &str, version: u64) -> Result<Option<String>> {
    Ok(tx
        .query_row(
            "select writer from objects where bucket=?1 and key=?2 and version=?3",
            params![bucket, key, version as i64],
            |r| r.get::<_, Option<String>>(0),
        )
        .optional()?
        .flatten())
}

/// Charges version `version` of `key` to `share` (none: the owner, as the column says already).
fn set_writer(
    tx: &Connection,
    bucket: &str,
    key: &str,
    version: u64,
    share: Option<&str>,
) -> Result<()> {
    if let Some(s) = share {
        tx.execute(
            "update objects set writer=?1 where bucket=?2 and key=?3 and version=?4",
            params![s, bucket, key, version as i64],
        )?;
    }
    Ok(())
}

/// What `share` stores in `bucket` changes by `bytes` and `objects`; nothing for the owner.
fn adjust_share(
    tx: &Connection,
    bucket: &str,
    share: Option<&str>,
    bytes: i64,
    objects: i64,
) -> Result<()> {
    let Some(s) = share else {
        return Ok(());
    };
    tx.execute(
        "insert into share_usage(bucket, share, bytes, objects) values(?1,?2,?3,?4) on conflict(bucket, share) do update set bytes = max(0, bytes + ?3), objects = max(0, objects + ?4)",
        params![bucket, s, bytes, objects],
    )?;
    Ok(())
}

/// The bytes and objects `share` stores in `bucket`.
fn share_usage_tx(conn: &Connection, bucket: &str, share: &str) -> Result<(u64, u64)> {
    let r: Option<(i64, i64)> = conn
        .query_row(
            "select bytes, objects from share_usage where bucket=?1 and share=?2",
            params![bucket, share],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    Ok(r.map(|(b, o)| (b.max(0) as u64, o.max(0) as u64))
        .unwrap_or((0, 0)))
}

/// The stored bytes of `bucket` its owner's quota counts: everything but what shares store
/// there.
pub(super) fn owner_used_tx(conn: &Connection, bucket: &str) -> Result<u64> {
    let stored: i64 = conn
        .query_row(
            "select bytes from bucket_usage where bucket=?1",
            params![bucket],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(0);
    let shared: i64 = conn.query_row(
        "select coalesce(sum(bytes), 0) from share_usage where bucket=?1",
        params![bucket],
        |r| r.get(0),
    )?;
    Ok(u64::try_from(stored)
        .unwrap_or(0)
        .saturating_sub(u64::try_from(shared).unwrap_or(0)))
}

#[cfg(test)]
thread_local! {
    /// The rows [`MetaDb::list`] stepped on this thread (K7-5's test).
    static LIST_ROWS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[allow(clippy::too_many_arguments)]
fn put(
    tx: &Transaction<'_>,
    index: u64,
    bucket: &str,
    key: &str,
    meta: &ObjectMeta,
    if_match: Option<&str>,
    if_none_match_any: bool,
    quota: QuotaCheck,
    skip: Skip<'_>,
    at: i64,
    charge: Option<Charge<'_>>,
) -> Result<RaftResponse> {
    let cur = current(tx, bucket, key)?;
    if if_none_match_any && cur.is_some() {
        return Ok(RaftResponse::PreconditionFailed);
    }
    if let Some(m) = if_match {
        match &cur {
            Some(c) if etag_matches(m, &c.etag) => {}
            _ => return Ok(RaftResponse::PreconditionFailed),
        }
    }
    // whose bytes the version this one replaces were: they leave that account
    let cur_writer = match &cur {
        Some(c) => writer_of(tx, bucket, key, c.version)?,
        None => None,
    };
    // a share's write fits its cap; the owner's quota never counts a share's bytes
    let (account, check) = account_of(charge, quota);
    let freed = match &cur {
        Some(c) if cur_writer.as_deref() == account => c.size.get(),
        _ => 0,
    };
    if check.refuses(held_tx(tx, bucket, account, skip)?, meta.size.get(), freed) {
        return Ok(RaftResponse::QuotaExceeded);
    }
    if let Some(c) = &cur {
        tombstone(tx, bucket, key, c.version, at)?;
        adjust_usage(tx, bucket, -c.size.to_i64(), -1)?;
        adjust_share(tx, bucket, cur_writer.as_deref(), -c.size.to_i64(), -1)?;
    }
    let mut m = meta.clone();
    m.created_at = at;
    m.deleted_at = None;
    insert_object(tx, index, bucket, key, &m)?;
    set_writer(tx, bucket, key, index, account)?;
    adjust_usage(tx, bucket, m.size.to_i64(), 1)?;
    adjust_share(tx, bucket, account, m.size.to_i64(), 1)?;
    Ok(RaftResponse::Written {
        version: index,
        etag: m.etag,
        last_modified: at,
        size: m.size.get(),
    })
}

/// Parts a write leaves out of what its bucket holds.
#[derive(Debug, Clone, Copy)]
enum Skip<'a> {
    Nothing,
    /// The upload whose parts a completion turns into the object.
    Upload(&'a str),
    /// The part a part sent again replaces.
    Part(&'a str, u32),
}

/// What `bucket` holds for `account` against its quota or cap: the account's stored bytes (the
/// owner's are the bucket's less what shares store there, S14) and the parts of its unfinished
/// uploads (less `skip`). Open sessions are counted apart, by their opening.
fn held_tx(conn: &Connection, bucket: &str, account: Option<&str>, skip: Skip<'_>) -> Result<u64> {
    let stored = match account {
        None => owner_used_tx(conn, bucket)?,
        Some(share) => share_usage_tx(conn, bucket, share)?.0,
    };
    let parts: i64 = match skip {
        Skip::Nothing => conn.query_row(
            "select coalesce(sum(size), 0) from parts where bucket=?1 and writer is ?2",
            params![bucket, account],
            |r| r.get(0),
        )?,
        Skip::Upload(upload) => conn.query_row(
            "select coalesce(sum(size), 0) from parts where bucket=?1 and writer is ?2 and upload_id<>?3",
            params![bucket, account, upload],
            |r| r.get(0),
        )?,
        Skip::Part(upload, number) => conn.query_row(
            "select coalesce(sum(size), 0) from parts where bucket=?1 and writer is ?2 and not (upload_id=?3 and part=?4)",
            params![bucket, account, upload, number],
            |r| r.get(0),
        )?,
    };
    Ok(stored.saturating_add(u64::try_from(parts).unwrap_or(0)))
}

/// The size of `key`'s current version when it is charged to `account` (a share, or none for the
/// owner), else 0: what an overwrite by that account frees there.
fn charged_size(conn: &Connection, bucket: &str, key: &str, account: Option<&str>) -> Result<u64> {
    let row: Option<(i64, Option<String>)> = conn
        .query_row(
            "select size, writer from objects where bucket=?1 and key=?2 and deleted_at is null",
            params![bucket, key],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    Ok(match row {
        Some((size, writer)) if writer.as_deref() == account => u64::try_from(size).unwrap_or(0),
        _ => 0,
    })
}

fn load_upload(tx: &Transaction<'_>, bucket: &str, upload_id: &str) -> Result<Option<UploadMeta>> {
    read_upload(tx, bucket, upload_id, true)
}

/// Upload `upload_id` of `bucket`: its key, type, metadata and each part's number, size, ETag and
/// time, and with `chunks` each part's chunk list (one chunk row per chunk: what a completion
/// stitches into the object).
fn read_upload(
    conn: &Connection,
    bucket: &str,
    upload_id: &str,
    chunks: bool,
) -> Result<Option<UploadMeta>> {
    let row: Option<(String, Option<String>, String, i64)> = conn
        .query_row("select key, content_type, user_meta, created_at from uploads where bucket=?1 and upload_id=?2", params![bucket, upload_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .optional()?;
    let Some((key, content_type, user_meta, created_at)) = row else {
        return Ok(None);
    };
    let mut st = conn.prepare("select part, size, etag, chunks, at from parts where bucket=?1 and upload_id=?2 order by part")?;
    let rows: Vec<(i64, i64, String, Vec<u8>, i64)> = st
        .query_map(params![bucket, upload_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })?
        .collect::<std::result::Result<_, _>>()?;
    let mut parts = Vec::new();
    for (number, size, etag, list, at) in rows {
        let mut refs = Vec::new();
        if chunks {
            for id in dec::<Vec<[u8; 16]>>(&list)? {
                refs.push(must_chunk(conn, &id)?);
            }
        }
        parts.push(PartMeta {
            number: number as u32,
            size: azlin_proto::units::ByteSize::new(size as u64),
            etag,
            chunks: refs,
            at,
        });
    }
    Ok(Some(UploadMeta {
        key,
        content_type,
        user_meta: parse_meta(&user_meta),
        created_at,
        parts,
    }))
}

fn abort_upload(tx: &Transaction<'_>, bucket: &str, upload_id: &str, at: i64) -> Result<bool> {
    let exists: Option<i64> = tx
        .query_row(
            "select 1 from uploads where bucket=?1 and upload_id=?2",
            params![bucket, upload_id],
            |r| r.get(0),
        )
        .optional()?;
    if exists.is_none() {
        return Ok(false);
    }
    let blobs: Vec<Vec<u8>> = {
        let mut st = tx.prepare("select chunks from parts where bucket=?1 and upload_id=?2")?;
        let rows: Vec<Vec<u8>> = st
            .query_map(params![bucket, upload_id], |r| r.get(0))?
            .collect::<std::result::Result<_, _>>()?;
        rows
    };
    for b in blobs {
        release_chunks(tx, &dec::<Vec<[u8; 16]>>(&b)?, bucket, at)?;
    }
    tx.execute(
        "delete from parts where bucket=?1 and upload_id=?2",
        params![bucket, upload_id],
    )?;
    tx.execute(
        "delete from uploads where bucket=?1 and upload_id=?2",
        params![bucket, upload_id],
    )?;
    Ok(true)
}

/// Deletes the selected object rows and releases their chunks; each purge is logged for the
/// off-site copy. Returns `(rows, bytes)`.
///
/// `select` says in which order the rows come. Each purge gets the next number of the log `purges`, and the off-site copy remembers the
/// number up to which it has read. When server 2 becomes the leader it goes on from the number that server 1 got to, so both must have
/// given the same number to the same purge. Without an order SQLite takes the rows as the index has them that it happens to choose.
fn purge_rows(
    tx: &Transaction<'_>,
    select: &str,
    p: impl rusqlite::Params,
    at: i64,
) -> Result<(u64, u64)> {
    let rows: Vec<(String, String, i64, Vec<u8>, i64)> = {
        let mut st = tx.prepare(select)?;
        let rows: Vec<(String, String, i64, Vec<u8>, i64)> = st
            .query_map(p, |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })?
            .collect::<std::result::Result<_, _>>()?;
        rows
    };
    let mut bytes = 0u64;
    let n = rows.len() as u64;
    for (bucket, key, version, chunks, size) in rows {
        // a retained version leaves the bucket's counter with its row
        let retained: bool = tx
            .query_row(
                "select deleted_at is not null from objects where bucket=?1 and key=?2 and version=?3",
                params![bucket, key, version],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(false);
        release_chunks(tx, &dec::<Vec<[u8; 16]>>(&chunks)?, &bucket, at)?;
        tx.execute(
            "delete from objects where bucket=?1 and key=?2 and version=?3",
            params![bucket, key, version],
        )?;
        if retained {
            adjust_retained(tx, &bucket, -size)?;
        }
        tx.execute(
            "insert into purges(bucket, key, version, at) values(?1,?2,?3,?4)",
            params![bucket, key, version, at],
        )?;
        bytes += size as u64;
    }
    Ok((n, bytes))
}

#[path = "db_moves.rs"]
pub mod moves;

#[cfg(test)]
#[path = "db_placed_tests.rs"]
mod placed_tests;

#[cfg(test)]
#[path = "db_quota_tests.rs"]
mod quota_tests;

#[cfg(test)]
#[path = "db_request_tests.rs"]
mod request_tests;

#[cfg(test)]
#[path = "db_agreed_test.rs"]
mod agreed_tests;

#[cfg(test)]
#[path = "db_page_tests.rs"]
mod page_tests;

#[cfg(test)]
#[path = "db_apply_golden_tests.rs"]
mod apply_golden_tests;

#[cfg(test)]
#[path = "db_outcome_tests.rs"]
mod outcome_tests;

#[cfg(test)]
#[path = "../review27/meta_db.rs"]
mod review27;

#[cfg(test)]
mod tests {
    use super::*;

    /// A quota no test write comes near.
    const ROOMY: QuotaCheck = QuotaCheck::Enforce(StoredBytes(u64::MAX));

    /// R13: the purge log is the off-site copier's cursor. It was numbered by SQLite's rowid,
    /// which starts again at 1 once the 30-day cleanup empties the table (and a VACUUM may
    /// renumber it), so a copier that had read up to 3 skipped the next three purges for good.
    /// Its numbers never start again now.
    #[test]
    fn the_purge_log_numbers_never_start_again() {
        let mut db = MetaDb::open_memory().unwrap();
        let put = |seed: u8| RaftRequest::Put {
            bucket: "b".into(),
            key: "k".into(),
            meta: meta("e", seed),
            if_match: None,
            if_none_match_any: false,
            quota: ROOMY,
        };
        let purge = |at: i64, before: i64| RaftRequest::Retention {
            at,
            uploads_before: 0,
            cold_before: 0,
            purge: vec![("b".into(), before)],
        };
        apply(&mut db, 1, put(1));
        apply(&mut db, 2, put(2));
        apply(&mut db, 3, purge(1_000, 1_000));
        let first = db.purges_after(0, 10).unwrap();
        assert_eq!(first.len(), 1, "the overwritten version purged");
        let last = first[0].seq;
        // a quiet month: the cleanup empties the log
        apply(&mut db, 4, purge(1_000 + 31 * 86_400, 0));
        assert!(db.purges_after(0, 10).unwrap().is_empty());
        apply(&mut db, 5, put(3));
        apply(&mut db, 6, purge(1_000 + 32 * 86_400, 1_000 + 32 * 86_400));
        let next = db.purges_after(0, 10).unwrap();
        assert_eq!(next.len(), 1);
        assert!(next[0].seq > last, "{} after {last}", next[0].seq);
        assert_eq!(
            db.purges_after(last, 10).unwrap(),
            next,
            "a copier at {last} sees it"
        );
    }

    /// K7-5: a delimiter listing read a page of rows (up to max-keys) for each common prefix and
    /// used one: 1000 folders of 500 files read about 500k rows. It steps one row per folder.
    #[test]
    fn k7_5_a_folder_listing_reads_one_row_per_folder() {
        let db = MetaDb::open_memory().unwrap();
        for f in 0..60 {
            for k in 0..40 {
                db.conn
                    .execute(
                        "insert into objects(bucket, key, version, size, etag, created_at, chunks) values('b', ?1, 1, 1, 'e', 1, x'')",
                        params![format!("dir{f:03}/file{k:03}")],
                    )
                    .unwrap();
            }
        }
        db.conn
            .execute(
                "insert into objects(bucket, key, version, size, etag, created_at, chunks) values('b', 'top', 1, 1, 'e', 1, x'')",
                [],
            )
            .unwrap();
        LIST_ROWS.with(|n| n.set(0));
        let page = db.list("b", "", Some("/"), None, 1000).unwrap();
        let read = LIST_ROWS.with(|n| n.get());
        assert_eq!(page.common_prefixes.len(), 60);
        assert_eq!(page.common_prefixes[0], "dir000/");
        assert_eq!(page.entries.len(), 1, "{:?}", page.entries);
        assert!(!page.is_truncated);
        assert!(read >= 61, "nothing counted: {read}");
        assert!(read <= 61, "{read} rows read for 60 folders and a file");
        // a page that ends inside the folders says where the next one starts
        let page = db.list("b", "", Some("/"), None, 10).unwrap();
        assert_eq!(page.common_prefixes.len(), 10);
        assert!(page.is_truncated);
        assert_eq!(page.next_token.as_deref(), Some("dir009/"));
    }

    /// K7-1: the off-site copier's work list seeks `objects_version`, not a scan of `objects`
    /// and a sort, and a meta.db made before the index gets it when it opens.
    #[test]
    fn k7_1_the_offsite_work_list_seeks_an_index_on_version() {
        let plan = |db: &MetaDb| -> Vec<String> {
            let mut st = db
                .conn
                .prepare(&format!("explain query plan {VERSIONS_AFTER}"))
                .unwrap();
            let rows = st
                .query_map(params![-1i64, "", "", 64i64], |r| r.get::<_, String>(3))
                .unwrap();
            rows.collect::<std::result::Result<Vec<_>, _>>().unwrap()
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("meta.db");
        {
            let db = MetaDb::open(&path).unwrap();
            db.conn.execute_batch("drop index objects_version").unwrap();
        }
        let db = MetaDb::open(&path).unwrap();
        let steps = plan(&db);
        // a seek on the index from the cursor on, not a full ordered SCAN of it (TESTREVIEW27
        // db.rs:3054: "USING INDEX" alone matched a SCAN too)
        assert!(
            steps.iter().any(|s| s.starts_with("SEARCH")
                && s.contains("USING INDEX objects_version")
                && s.contains("(version,bucket,key)>")),
            "{steps:?}"
        );
        assert!(!steps.iter().any(|s| s.starts_with("SCAN")), "{steps:?}");
        assert!(
            !steps.iter().any(|s| s.contains("TEMP B-TREE")),
            "{steps:?}"
        );
    }

    /// meta.db lies on the first data disk of a server without an SSD: like a disk's index it
    /// keeps its WAL index in the process's memory, not in a `-shm` file mapped from that disk,
    /// and a second connection reads what the first wrote.
    #[test]
    fn meta_db_keeps_its_wal_index_in_the_process_memory() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("meta.db");
        let db = MetaDb::open(&path).unwrap();
        let reader = MetaDb::open_reader(&path).unwrap();
        db.meta_set("k", b"v").unwrap();
        assert_eq!(reader.meta_get("k").unwrap(), Some(b"v".to_vec()));
        assert!(!dir.path().join("meta.db-shm").exists());
    }

    fn chunk(seed: u8) -> ChunkRef {
        let loc = |d: &str| {
            Some(Locator {
                disk: d.into(),
                volume: 1,
                offset: 0,
                len: 64,
                blake3: [seed; 32],
            })
        };
        ChunkRef {
            id: [seed; 16],
            len: 100,
            piece_len: 64,
            rot: 0,
            pieces: vec![loc("d0"), loc("d1"), None],
            blake3: [0; 32],
            epoch: 0,
        }
    }

    fn meta(etag: &str, seed: u8) -> ObjectMeta {
        ObjectMeta {
            size: azlin_proto::units::ByteSize::new(100),
            etag: etag.into(),
            chunks: vec![chunk(seed)],
            ..Default::default()
        }
    }

    fn apply(db: &mut MetaDb, index: u64, req: RaftRequest) -> RaftResponse {
        let tx = db.conn.transaction().unwrap();
        let r = MetaDb::apply(&tx, index, &req).unwrap();
        tx.commit().unwrap();
        r
    }

    /// A bucket move's sweep (OD21) deletes on the new block the mover's copy of an object the
    /// old block deleted, and nothing else. The copy is known by the user metadata only the
    /// operator's credential writes ([`azlin_proto::raft::MOVED_META`]), never by its time: a
    /// copy and its sweep in the same second go, a client's write over the copy in that same
    /// second stays.
    #[test]
    fn the_move_sweep_deletes_only_the_mover_s_copy_whatever_the_second() {
        let mut db = MetaDb::open_memory().unwrap();
        let at = 1_700_000_000;
        let put = |moved: bool, seed: u8| {
            let mut m = meta("e", seed);
            m.created_at = at;
            if moved {
                let mark = azlin_proto::raft::MOVED_META.to_string();
                m.user_meta = vec![(mark, "1:1700000000:2".to_string())];
            }
            RaftRequest::Put {
                bucket: "b".into(),
                key: "k".into(),
                meta: m,
                if_match: None,
                if_none_match_any: false,
                quota: ROOMY,
            }
        };
        let sweep = |key: &str| RaftRequest::DeleteMoved {
            bucket: "b".into(),
            key: key.into(),
            at,
        };
        // the mover's copy, its object deleted on the old block in the same second: swept
        apply(&mut db, 1, put(true, 1));
        assert_eq!(
            apply(&mut db, 2, sweep("k")),
            RaftResponse::Deleted { existed: true }
        );
        assert!(db.object("b", "k", false).unwrap().is_none());
        // the mover's copy, then a client's write over it in that same second: kept
        apply(&mut db, 3, put(true, 2));
        apply(&mut db, 4, put(false, 3));
        assert_eq!(
            apply(&mut db, 5, sweep("k")),
            RaftResponse::PreconditionFailed
        );
        let kept = db
            .object("b", "k", false)
            .unwrap()
            .expect("the client's write");
        assert!(kept.user_meta.is_empty(), "{kept:?}");
        // a key the new block does not hold: nothing to do
        assert_eq!(
            apply(&mut db, 6, sweep("never")),
            RaftResponse::Deleted { existed: false }
        );
    }

    /// A bucket move's late write (OD21) replaces the new block's object only while its current
    /// version is the mover's copy, in the same entry that checks it: a client's write of the
    /// very same bytes in between (the same ETag, no mark) is never overwritten, and a key the
    /// client deleted stays deleted.
    #[test]
    fn a_move_s_late_write_replaces_only_the_mover_s_copy() {
        let mut db = MetaDb::open_memory().unwrap();
        let mark = || {
            vec![(
                azlin_proto::raft::MOVED_META.to_string(),
                "1:1700000000:2".to_string(),
            )]
        };
        let put = |user_meta: Vec<(String, String)>, seed: u8| {
            let mut m = meta("e", seed);
            m.user_meta = user_meta;
            RaftRequest::Put {
                bucket: "b".into(),
                key: "k".into(),
                meta: m,
                if_match: None,
                if_none_match_any: false,
                quota: ROOMY,
            }
        };
        let late = |seed: u8| RaftRequest::PutIfMoved {
            inner: Box::new(put(mark(), seed)),
        };
        // over the mover's copy: written, and still the mover's
        apply(&mut db, 1, put(mark(), 1));
        assert!(matches!(
            apply(&mut db, 2, late(2)),
            RaftResponse::Written { .. }
        ));
        let now = db.object("b", "k", false).unwrap().expect("the late write");
        assert_eq!(now.chunks, vec![chunk(2)]);
        assert!(azlin_proto::raft::moved_copy(&now.user_meta));
        // a client's write since, with the same ETag (what an If-Match took for the copy): kept
        apply(&mut db, 3, put(vec![], 3));
        assert_eq!(apply(&mut db, 4, late(4)), RaftResponse::PreconditionFailed);
        let kept = db
            .object("b", "k", false)
            .unwrap()
            .expect("the client's write");
        assert!(kept.user_meta.is_empty(), "{kept:?}");
        assert_eq!(kept.etag, "e");
        assert_eq!(kept.chunks, vec![chunk(3)]);
        // a key the client deleted since: stays deleted
        apply(
            &mut db,
            5,
            RaftRequest::Delete {
                bucket: "b".into(),
                key: "k".into(),
                at: 1,
                if_match: None,
            },
        );
        assert_eq!(apply(&mut db, 6, late(5)), RaftResponse::PreconditionFailed);
        assert!(db.object("b", "k", false).unwrap().is_none());
    }

    /// A relocated piece and a cold move change only their own slot's locator; a slot past the
    /// chunk's pieces is refused (PieceRelocated) or passed over (ColdMoved), never a panic
    /// (n12: the slot is looked up, not indexed).
    #[test]
    fn a_piece_moves_within_its_slot_and_a_slot_past_the_pieces_changes_nothing() {
        let mut db = MetaDb::open_memory().unwrap();
        apply(
            &mut db,
            1,
            RaftRequest::Put {
                bucket: "b".into(),
                key: "k".into(),
                meta: meta("e", 7),
                if_match: None,
                if_none_match_any: false,
                quota: ROOMY,
            },
        );
        let id = [7u8; 16];
        let moved = Locator {
            disk: "d9".into(),
            volume: 2,
            offset: 0,
            len: 64,
            blake3: [7; 32],
        };
        let relocate = |slot: u32| RaftRequest::PieceRelocated {
            chunk_id: id,
            slot,
            locator: Some(moved.clone()),
        };
        assert_eq!(
            apply(&mut db, 2, relocate(3)),
            RaftResponse::Error("bad slot".into())
        );
        assert_eq!(apply(&mut db, 3, relocate(2)), RaftResponse::Ok);
        let pieces = db.chunk(&id).required("the chunk row").unwrap().pieces;
        assert_eq!(pieces.len(), 3);
        assert_eq!(pieces[2], Some(moved.clone()));
        assert_eq!(pieces[0].as_ref().map(|l| l.disk.as_str()), Some("d0"));
        let cold = |slot: u32| RaftRequest::ColdMoved {
            slot,
            moves: vec![(id, moved.clone())],
        };
        assert_eq!(apply(&mut db, 4, cold(9)), RaftResponse::Ok);
        assert_eq!(
            db.chunk(&id).required("the chunk row").unwrap().pieces,
            pieces
        );
        apply(&mut db, 5, cold(0));
        let after = db.chunk(&id).required("the chunk row").unwrap().pieces;
        assert_eq!(after[0], Some(moved));
        assert_eq!(after[1], pieces[1], "the other slots stay");
    }

    /// TESTREVIEW27 (new, meta/db.rs:515): a Delete with If-Match takes only the version it
    /// names. Without the check a client holding an old ETag deletes the newer version someone
    /// else wrote.
    #[test]
    fn a_conditional_delete_takes_only_the_version_it_names() {
        let mut db = MetaDb::open_memory().unwrap();
        let put = |key: &str, etag: &str, seed| RaftRequest::Put {
            bucket: "b".into(),
            key: key.into(),
            meta: meta(etag, seed),
            if_match: None,
            if_none_match_any: false,
            quota: ROOMY,
        };
        let delete = |key: &str, if_match: &str| RaftRequest::Delete {
            bucket: "b".into(),
            key: key.into(),
            at: 50,
            if_match: Some(if_match.into()),
        };
        apply(&mut db, 1, put("k", "e1", 1));
        apply(&mut db, 2, put("k", "e2", 2));
        assert_eq!(db.usage("b").absent_is((0, 0)).unwrap(), (100, 1));
        // the ETag of the version before: refused, nothing changes
        assert_eq!(
            apply(&mut db, 3, delete("k", "e1")),
            RaftResponse::PreconditionFailed
        );
        assert_eq!(
            apply(&mut db, 4, delete("k", "\"nope\"")),
            RaftResponse::PreconditionFailed
        );
        let cur = db.object("b", "k", false).unwrap().expect("still current");
        assert_eq!(cur.etag, "e2");
        assert_eq!(
            db.usage("b").absent_is((0, 0)).unwrap(),
            (100, 1),
            "usage unchanged"
        );
        assert_eq!(
            db.versions("b", "k").unwrap().len(),
            2,
            "no tombstone added"
        );
        assert_eq!(
            db.retained("b").required("retained").unwrap(),
            100,
            "only the overwritten version"
        );
        // the current ETag, quoted as a client sends it: deleted
        assert_eq!(
            apply(&mut db, 5, delete("k", "\"e2\"")),
            RaftResponse::Deleted { existed: true }
        );
        assert!(db.object("b", "k", false).unwrap().is_none());
        assert_eq!(db.usage("b").absent_is((0, 0)).unwrap(), (0, 0));
        // `*` names whatever version is current
        apply(&mut db, 6, put("j", "e3", 3));
        assert_eq!(
            apply(&mut db, 7, delete("j", "*")),
            RaftResponse::Deleted { existed: true }
        );
        assert!(db.object("b", "j", false).unwrap().is_none());
        // a deleted key: an old ETag deletes nothing more
        assert_eq!(
            apply(&mut db, 8, delete("k", "e2")),
            RaftResponse::Deleted { existed: false }
        );
        assert_eq!(db.retained("b").required("retained").unwrap(), 300);
    }

    /// The delete throttle's count after a leader change: a bucket's deletes applied since a
    /// time, its tombstones then whose key has no live version (an overwrite's has one).
    #[test]
    fn deletes_since_counts_the_deletes_not_the_overwrites() {
        let mut db = MetaDb::open_memory().unwrap();
        let put = |key: &str| RaftRequest::Put {
            bucket: "b".into(),
            key: key.into(),
            meta: meta("e", 7),
            if_match: None,
            if_none_match_any: false,
            quota: ROOMY,
        };
        let delete = |key: &str, at: i64| RaftRequest::Delete {
            bucket: "b".into(),
            key: key.into(),
            at,
            if_match: None,
        };
        apply(&mut db, 1, put("a"));
        apply(&mut db, 2, put("x"));
        apply(&mut db, 3, put("y"));
        apply(&mut db, 4, delete("a", 50));
        apply(&mut db, 5, delete("x", 105));
        apply(&mut db, 6, delete("y", 107));
        assert_eq!(db.deletes_since("b", 100).unwrap(), 2);
        assert_eq!(db.deletes_since("c", 0).unwrap(), 0);
        // an overwrite's tombstone is no delete (the key has a live version)
        if let RaftRequest::Put { mut meta, .. } = put("x") {
            meta.created_at = 108;
            apply(
                &mut db,
                7,
                RaftRequest::Put {
                    bucket: "b".into(),
                    key: "y".into(),
                    meta,
                    if_match: None,
                    if_none_match_any: false,
                    quota: ROOMY,
                },
            );
        }
        assert_eq!(
            db.deletes_since("b", 100).unwrap(),
            1,
            "the key put back is live"
        );
    }

    /// keep-k (ARCH27 PATTERN, s3d/mod.rs guard_mark): the leader checked that a missing mark
    /// leaves the chunk k locators against meta.db before the entry, its marks in flight in its
    /// memory; two marks across a leader change both passed and the chunk went below k. A
    /// `PieceMissing` carries k and apply checks it: the second mark is refused and changes
    /// nothing, where a `PieceRelocated` without a locator would take the last piece.
    #[test]
    fn keep_k_a_missing_mark_that_would_leave_a_chunk_below_k_is_refused_in_apply() {
        let mut db = MetaDb::open_memory().unwrap();
        apply(
            &mut db,
            1,
            RaftRequest::Put {
                bucket: "b".into(),
                key: "k".into(),
                meta: meta("e", 7),
                if_match: None,
                if_none_match_any: false,
                quota: ROOMY,
            },
        );
        let id = [7u8; 16];
        let mark = |slot: u32| RaftRequest::PieceMissing {
            chunk_id: id,
            slot,
            k: 1,
        };
        // d0, d1 and an empty slot: d0 may go, d1 keeps the chunk at k = 1
        assert_eq!(apply(&mut db, 2, mark(0)), RaftResponse::Ok);
        assert_eq!(db.missing_count(Some(0)).required("count").unwrap(), 1);
        assert_eq!(apply(&mut db, 3, mark(1)), RaftResponse::PreconditionFailed);
        let pieces = db.chunk(&id).required("the chunk row").unwrap().pieces;
        assert_eq!(
            pieces[1].as_ref().map(|l| l.disk.as_str()),
            Some("d1"),
            "the last piece went"
        );
        assert_eq!(db.missing_count(Some(1)).required("count").unwrap(), 0);
        // a slot already empty stays markable (nothing is taken)
        assert_eq!(apply(&mut db, 4, mark(2)), RaftResponse::Ok);
        // the old entry has no k: what the leader let through, apply took
        let old = RaftRequest::PieceRelocated {
            chunk_id: id,
            slot: 1,
            locator: None,
        };
        assert_eq!(apply(&mut db, 5, old), RaftResponse::Ok);
        assert_eq!(
            db.chunk(&id).required("the chunk row").unwrap().pieces[1],
            None
        );
    }

    /// TESTREVIEW27 (new, meta/db.rs:719-727): `PieceRelocated { locator: None }` marks a piece
    /// lost. Its `missing` row is what the repair rebuilds from, and the bytes it held on its
    /// disk become garbage for the compaction; marking it again changes nothing, and the rebuilt
    /// piece ends the missing row.
    #[test]
    fn a_piece_marked_lost_is_queued_for_repair_and_its_old_bytes_become_garbage() {
        let mut db = MetaDb::open_memory().unwrap();
        apply(
            &mut db,
            1,
            RaftRequest::Put {
                bucket: "b".into(),
                key: "k".into(),
                meta: meta("e", 7),
                if_match: None,
                if_none_match_any: false,
                quota: ROOMY,
            },
        );
        let id = [7u8; 16];
        assert_eq!(db.missing_count(Some(0)).required("count").unwrap(), 0);
        assert_eq!(db.garbage_for_slot(0).required("garbage").unwrap(), 0);
        let lost = RaftRequest::PieceRelocated {
            chunk_id: id,
            slot: 0,
            locator: None,
        };
        assert_eq!(apply(&mut db, 2, lost.clone()), RaftResponse::Ok);
        assert_eq!(
            db.missing_count(Some(0)).required("count").unwrap(),
            1,
            "queued for the repair"
        );
        assert_eq!(db.missing_for_slot(0, None, 10).unwrap().0, vec![id]);
        let needle = super::super::super::store::volume::needle_size(64) as i64;
        assert!(needle >= 64);
        assert_eq!(
            db.garbage_for_slot(0).required("garbage").unwrap(),
            needle,
            "the lost piece's place on d0 is garbage"
        );
        let pieces = db.chunk(&id).required("the chunk row").unwrap().pieces;
        assert_eq!(pieces[0], None);
        assert_eq!(pieces[1].as_ref().map(|l| l.disk.as_str()), Some("d1"));
        // marked again: one missing row, no garbage counted twice
        assert_eq!(apply(&mut db, 3, lost), RaftResponse::Ok);
        assert_eq!(db.missing_count(Some(0)).required("count").unwrap(), 1);
        assert_eq!(db.garbage_for_slot(0).required("garbage").unwrap(), needle);
        // the repair's rebuilt piece ends the missing row and adds no garbage
        let rebuilt = Locator {
            disk: "d5".into(),
            volume: 3,
            offset: 0,
            len: 64,
            blake3: [7; 32],
        };
        let back = RaftRequest::PieceRelocated {
            chunk_id: id,
            slot: 0,
            locator: Some(rebuilt.clone()),
        };
        assert_eq!(apply(&mut db, 4, back), RaftResponse::Ok);
        assert_eq!(db.missing_count(Some(0)).required("count").unwrap(), 0);
        assert!(db.missing_for_slot(0, None, 10).unwrap().0.is_empty());
        assert_eq!(db.garbage_for_slot(0).required("garbage").unwrap(), needle);
        assert_eq!(
            db.chunk(&id).required("the chunk row").unwrap().pieces[0],
            Some(rebuilt)
        );
        // a chunk that is not there: nothing marked
        let unknown = RaftRequest::PieceRelocated {
            chunk_id: [9; 16],
            slot: 0,
            locator: None,
        };
        assert_eq!(apply(&mut db, 5, unknown), RaftResponse::NotFound);
        assert_eq!(db.missing_count(Some(0)).required("count").unwrap(), 0);
    }

    #[test]
    fn the_cold_export_reads_the_tombstones_of_every_long_bucket_in_delete_order() {
        let mut db = MetaDb::open_memory().unwrap();
        let mut index = 0;
        let mut put_delete = |db: &mut MetaDb, bucket: &str, key: &str, seed: u8, at: i64| {
            index += 1;
            let put = RaftRequest::Put {
                bucket: bucket.into(),
                key: key.into(),
                meta: meta("e", seed),
                if_match: None,
                if_none_match_any: false,
                quota: ROOMY,
            };
            apply(db, index, put);
            index += 1;
            let del = RaftRequest::Delete {
                bucket: bucket.into(),
                key: key.into(),
                at,
                if_match: None,
            };
            apply(db, index, del);
        };
        put_delete(&mut db, "long-a", "a1", 1, 100);
        put_delete(&mut db, "short", "s1", 2, 150);
        put_delete(&mut db, "long-b", "b1", 3, 200);
        put_delete(&mut db, "long-a", "a2", 4, 300);
        put_delete(&mut db, "long-b", "b2", 5, 900);
        // the retention tick flags tombstones deleted before 500 cold (b2 is not cold yet)
        let ret = RaftRequest::Retention {
            at: 1000,
            uploads_before: 0,
            cold_before: 500,
            purge: vec![],
        };
        apply(&mut db, 99, ret);
        let long = vec!["long-a".to_string(), "long-b".to_string()];
        let rows = db.cold_tombstones(&long, 0, 10).unwrap();
        let keys: Vec<(&str, i64)> = rows
            .iter()
            .map(|t| (t.key.as_str(), t.deleted_at))
            .collect();
        assert_eq!(
            keys,
            vec![("a1", 100), ("b1", 200), ("a2", 300)],
            "one order over both buckets"
        );
        assert_eq!(rows[0].chunks.len(), 1);
        let after = db.cold_tombstones(&long, 100, 10).unwrap();
        let keys: Vec<&str> = after.iter().map(|t| t.key.as_str()).collect();
        assert_eq!(keys, vec!["b1", "a2"], "after the cursor");
        let first = db.cold_tombstones(&long, 0, 1).unwrap();
        assert_eq!(first.len(), 1, "the limit");
        assert!(db.cold_tombstones(&[], 0, 10).unwrap().is_empty());
    }

    #[test]
    fn repair_pages_through_the_missing_pieces_and_the_gate_waits_only_for_rebuildable_ones() {
        let mut db = MetaDb::open_memory().unwrap();
        // chunk(seed): slot 2 missing, two locators left: rebuildable in a 2+1 block
        for seed in 1..=5u8 {
            let put = RaftRequest::Put {
                bucket: "b".into(),
                key: format!("k{seed}"),
                meta: meta("e", seed),
                if_match: None,
                if_none_match_any: false,
                quota: ROOMY,
            };
            apply(&mut db, seed as u64, put);
        }
        let (page, next) = db.missing_for_slot(2, None, 2).unwrap();
        assert_eq!(page.iter().map(|id| id[0]).collect::<Vec<_>>(), vec![1, 2]);
        let (rest, end) = db.missing_for_slot(2, next, 10).unwrap();
        assert_eq!(
            rest.iter().map(|id| id[0]).collect::<Vec<_>>(),
            vec![3, 4, 5]
        );
        assert_eq!(end, None, "the end: the next pass starts over");
        assert_eq!(db.missing_rebuildable(None, 2, 100), Read::Found(5));
        assert_eq!(db.missing_rebuildable(Some(2), 2, 100), Read::Found(5));
        assert_eq!(db.missing_rebuildable(Some(1), 2, 100), Read::Found(0));
        // a block whose missing pieces all belong to chunks that kept one locator (lost)
        let mut lost_db = MetaDb::open_memory().unwrap();
        let mut lost = chunk(9);
        lost.pieces = vec![lost.pieces[0].clone(), None, None];
        let m = ObjectMeta {
            chunks: vec![lost],
            ..meta("e", 9)
        };
        let put = RaftRequest::Put {
            bucket: "b".into(),
            key: "lost".into(),
            meta: m,
            if_match: None,
            if_none_match_any: false,
            quota: ROOMY,
        };
        apply(&mut lost_db, 1, put);
        assert_eq!(lost_db.missing_count(None).required("count").unwrap(), 2);
        assert_eq!(
            lost_db.missing_rebuildable(None, 2, 100),
            Read::Found(0),
            "nothing the gate could wait for"
        );
        // more rows than the scan reads: the unread ones count, the gate waits
        assert_eq!(lost_db.missing_rebuildable(None, 2, 1), Read::Found(1));
        assert_eq!(
            MetaDb::open_memory()
                .unwrap()
                .missing_rebuildable(None, 2, 1),
            Read::Found(0)
        );
        lost_db.break_table_for_test("missing");
        assert!(lost_db.missing_rebuildable(None, 2, 100).is_failed());
    }

    #[test]
    fn the_cold_mover_pages_through_cold_tombstones_and_skips_chunks_a_live_object_shares() {
        // The mover must page on: if every pass read the first 2000 cold tombstones again,
        // nothing behind them would ever move. And a chunk must not scan every live object under
        // the lock.
        let mut db = MetaDb::open_memory().unwrap();
        let mut index = 0;
        let mut apply_next = |db: &mut MetaDb, req: RaftRequest| {
            index += 1;
            apply(db, index, req)
        };
        let put = |key: &str, seed: u8| RaftRequest::Put {
            bucket: "b".into(),
            key: key.into(),
            meta: meta("e", seed),
            if_match: None,
            if_none_match_any: false,
            quota: ROOMY,
        };
        let del = |key: &str| RaftRequest::Delete {
            bucket: "b".into(),
            key: key.into(),
            at: 100,
            if_match: None,
        };
        apply_next(&mut db, put("k1", 1));
        apply_next(&mut db, del("k1"));
        apply_next(&mut db, put("k2", 2));
        apply_next(&mut db, del("k2"));
        // k3 stays live; k4 is a copy of it (the same chunk), deleted
        apply_next(&mut db, put("k3", 3));
        apply_next(&mut db, put("k4", 3));
        apply_next(&mut db, del("k4"));
        let ret = RaftRequest::Retention {
            at: 1000,
            uploads_before: 0,
            cold_before: 500,
            purge: vec![],
        };
        apply_next(&mut db, ret);
        let (all, end) = db.cold_pending(0, 0, 100).unwrap();
        let ids: Vec<u8> = all.iter().map(|(c, _)| c.id[0]).collect();
        assert_eq!(ids, vec![1, 2], "chunk 3 is k3's too");
        assert_eq!(end, None);
        let (first, next) = db.cold_pending(0, 0, 1).unwrap();
        assert_eq!(first.len(), 1);
        let (second, _) = db.cold_pending(0, next.unwrap_or(0), 1).unwrap();
        assert_eq!(
            second.iter().map(|(c, _)| c.id[0]).collect::<Vec<_>>(),
            vec![2]
        );
    }

    #[test]
    fn the_slot_audit_walks_every_piece_of_a_slot_in_id_order() {
        let mut db = MetaDb::open_memory().unwrap();
        for seed in 1..=5u8 {
            let put = RaftRequest::Put {
                bucket: "b".into(),
                key: format!("k{seed}"),
                meta: meta("e", seed),
                if_match: None,
                if_none_match_any: false,
                quota: ROOMY,
            };
            apply(&mut db, seed as u64, put);
        }
        // chunk(seed): slot 0 on d0, slot 1 on d1, slot 2 missing
        let (first, next) = db.pieces_of_slot(1, None, None, 2).unwrap();
        let ids = |v: &[(ChunkRef, Locator)]| v.iter().map(|(c, _)| c.id[0]).collect::<Vec<_>>();
        assert_eq!(ids(&first), vec![1, 2]);
        let (rest, end) = db.pieces_of_slot(1, None, next, 10).unwrap();
        assert_eq!(ids(&rest), vec![3, 4, 5]);
        assert_eq!(end, None, "the end of the table");
        assert!(rest.iter().all(|(_, l)| l.disk == "d1"));
        let (none, _) = db.pieces_of_slot(2, None, None, 10).unwrap();
        assert!(none.is_empty(), "slot 2 holds nothing");
        let (on_d0, _) = db.pieces_of_slot(0, Some("d0"), None, 10).unwrap();
        assert_eq!(on_d0.len(), 5, "the evacuator's filter by disk");
        let (on_d1, _) = db.pieces_of_slot(0, Some("d1"), None, 10).unwrap();
        assert!(on_d1.is_empty());
    }

    #[test]
    fn conditional_writes_in_log_order() {
        let mut db = MetaDb::open_memory().unwrap();
        let put = |etag: &str, seed, if_match: Option<&str>, none: bool| RaftRequest::Put {
            bucket: "b".into(),
            key: "k".into(),
            meta: meta(etag, seed),
            if_match: if_match.map(String::from),
            if_none_match_any: none,
            quota: ROOMY,
        };
        assert!(matches!(
            apply(&mut db, 1, put("e1", 1, None, true)),
            RaftResponse::Written { version: 1, .. }
        ));
        assert_eq!(
            apply(&mut db, 2, put("e2", 2, None, true)),
            RaftResponse::PreconditionFailed
        );
        assert_eq!(
            apply(&mut db, 3, put("e3", 3, Some("wrong"), false)),
            RaftResponse::PreconditionFailed
        );
        assert!(matches!(
            apply(&mut db, 4, put("e4", 4, Some("e1"), false)),
            RaftResponse::Written {
                version: 4,
                last_modified: 0,
                ..
            }
        ));
        let cur = db.object("b", "k", false).unwrap().unwrap();
        assert_eq!(cur.etag, "e4");
        assert_eq!(db.usage("b").absent_is((0, 0)).unwrap(), (100, 1));
        assert_eq!(
            db.missing_count(Some(2)).required("count").unwrap(),
            2,
            "slot 2 misses both chunks"
        );
        // the old version is a tombstone, not gone
        assert_eq!(db.versions("b", "k").unwrap().len(), 2);
        assert_eq!(
            apply(
                &mut db,
                5,
                RaftRequest::Delete {
                    bucket: "b".into(),
                    key: "k".into(),
                    at: 50,
                    if_match: None
                }
            ),
            RaftResponse::Deleted { existed: true }
        );
        assert!(db.object("b", "k", false).unwrap().is_none());
        assert!(db.object("b", "k", true).unwrap().is_some());
        assert_eq!(db.usage("b").absent_is((0, 0)).unwrap(), (0, 0));
        // retention: purge nothing before its time, everything after
        let ret = |before| RaftRequest::Retention {
            at: 100,
            uploads_before: 0,
            cold_before: 0,
            purge: vec![("b".into(), before)],
        };
        assert_eq!(
            apply(&mut db, 6, ret(0)),
            RaftResponse::Purged {
                objects: 0,
                bytes: 0
            }
        );
        assert_eq!(db.tombstone_count().required("count").unwrap(), 2);
        assert_eq!(
            apply(&mut db, 7, ret(1000)),
            RaftResponse::Purged {
                objects: 2,
                bytes: 200
            }
        );
        assert_eq!(db.tombstone_count().required("count").unwrap(), 0);
        assert!(db.garbage_for_slot(0).required("count").unwrap() > 0);
        assert_eq!(db.missing_count(None).required("count").unwrap(), 0);
    }

    #[test]
    fn restore_as_of() {
        let mut db = MetaDb::open_memory().unwrap();
        let put = |key: &str, etag: &str, seed, at| {
            let mut m = meta(etag, seed);
            m.created_at = at;
            RaftRequest::Put {
                bucket: "b".into(),
                key: key.into(),
                meta: m,
                if_match: None,
                if_none_match_any: false,
                quota: ROOMY,
            }
        };
        apply(&mut db, 1, put("a", "v1", 1, 10));
        apply(&mut db, 2, put("a", "v2", 2, 20));
        apply(
            &mut db,
            3,
            RaftRequest::Delete {
                bucket: "b".into(),
                key: "a".into(),
                at: 30,
                if_match: None,
            },
        );
        apply(&mut db, 4, put("new", "n", 3, 40));
        assert_eq!(
            apply(
                &mut db,
                5,
                RaftRequest::Restore {
                    bucket: "b".into(),
                    prefix: "".into(),
                    as_of: 15,
                    at: 50
                }
            ),
            RaftResponse::Restored { objects: 2 }
        );
        assert_eq!(db.object("b", "a", false).unwrap().unwrap().etag, "v1");
        assert!(
            db.object("b", "new", false).unwrap().is_none(),
            "created after as_of: undone"
        );
        assert_eq!(db.usage("b").absent_is((0, 0)).unwrap(), (100, 1));
    }

    /// K8-8: leadership moves to a node whose clock is 100 s behind. It stamped its write by its
    /// own clock, before the version the old leader wrote, so a restore "as of" a moment after
    /// both took the older version for the newer one: it revived v1 and tombstoned v2. The new
    /// leader stamps no earlier than the group's leader time now, and the newer write stays.
    #[test]
    fn k8_8_a_new_leader_whose_clock_is_behind_stamps_no_earlier_than_the_last_entry() {
        let mut db = MetaDb::open_memory().unwrap();
        let put = |etag: &str, seed, at| {
            let mut m = meta(etag, seed);
            m.created_at = at;
            RaftRequest::Put {
                bucket: "b".into(),
                key: "a".into(),
                meta: m,
                if_match: None,
                if_none_match_any: false,
                quota: ROOMY,
            }
        };
        assert_eq!(db.leader_time().unwrap(), 0, "no entry yet");
        apply(&mut db, 1, put("v1", 1, 1000));
        assert_eq!(db.leader_time().unwrap(), 1000, "the old leader's write");
        // the new leader's clock says 900, and its entry gets the time of the one before it (`RaftNode::stamp`)
        let stamped = db.leader_time().unwrap();
        apply(&mut db, 2, put("v2", 2, stamped));
        let r = apply(
            &mut db,
            3,
            RaftRequest::Restore {
                bucket: "b".into(),
                prefix: "".into(),
                as_of: 1000,
                at: stamped,
            },
        );
        assert_eq!(
            r,
            RaftResponse::Restored { objects: 0 },
            "v2 is current as of 1000"
        );
        assert_eq!(db.object("b", "a", false).unwrap().unwrap().etag, "v2");
        // an entry with an earlier time leaves the group's leader time where it is
        apply(
            &mut db,
            4,
            RaftRequest::Delete {
                bucket: "b".into(),
                key: "x".into(),
                at: 950,
                if_match: None,
            },
        );
        assert_eq!(db.leader_time().unwrap(), 1000);
        apply(&mut db, 5, put("v3", 3, 1200));
        assert_eq!(db.leader_time().unwrap(), 1200);
    }

    #[test]
    fn multipart_and_copy_share_chunks() {
        let mut db = MetaDb::open_memory().unwrap();
        let b = "b".to_string();
        apply(
            &mut db,
            1,
            RaftRequest::MultipartCreate {
                bucket: b.clone(),
                key: "k".into(),
                upload_id: "u".into(),
                content_type: None,
                user_meta: vec![],
                at: 1,
            },
        );
        let part = |n, seed, size| PartMeta {
            number: n,
            size: azlin_proto::units::ByteSize::new(size),
            etag: azlin_proto::hex(&[seed; 16]),
            chunks: vec![chunk(seed)],
            at: 1,
        };
        apply(
            &mut db,
            2,
            RaftRequest::PartPut {
                bucket: b.clone(),
                upload_id: "u".into(),
                part: part(1, 1, MIN_PART_SIZE.get()),
                quota: ROOMY,
            },
        );
        apply(
            &mut db,
            3,
            RaftRequest::PartPut {
                bucket: b.clone(),
                upload_id: "u".into(),
                part: part(2, 2, 10),
                quota: ROOMY,
            },
        );
        let complete = |parts: Vec<(u32, String)>| RaftRequest::MultipartComplete {
            bucket: b.clone(),
            key: "k".into(),
            upload_id: "u".into(),
            parts,
            at: 5,
            if_match: None,
            if_none_match_any: false,
            quota: ROOMY,
        };
        assert_eq!(
            apply(
                &mut db,
                4,
                complete(vec![
                    (2, azlin_proto::hex(&[2; 16])),
                    (1, azlin_proto::hex(&[1; 16]))
                ])
            ),
            RaftResponse::InvalidPart
        );
        let r = apply(
            &mut db,
            5,
            complete(vec![
                (1, azlin_proto::hex(&[1; 16])),
                (2, azlin_proto::hex(&[2; 16])),
            ]),
        );
        let RaftResponse::Written { etag, size, .. } = r else {
            panic!("{r:?}")
        };
        assert!(etag.ends_with("-2"));
        assert_eq!(size, MIN_PART_SIZE.get() + 10);
        assert!(db.upload("b", "u").unwrap().is_none());
        // copy: same chunks, refs 2
        let src = db.object("b", "k", false).unwrap().unwrap();
        let copy = RaftRequest::Put {
            bucket: b.clone(),
            key: "k2".into(),
            meta: src.clone(),
            if_match: None,
            if_none_match_any: false,
            quota: ROOMY,
        };
        apply(&mut db, 6, copy);
        apply(
            &mut db,
            7,
            RaftRequest::Delete {
                bucket: b.clone(),
                key: "k".into(),
                at: 8,
                if_match: None,
            },
        );
        apply(
            &mut db,
            8,
            RaftRequest::Retention {
                at: 100,
                uploads_before: 0,
                cold_before: 0,
                purge: vec![(b.clone(), 1000)],
            },
        );
        assert!(
            matches!(db.chunk(&[1; 16]), Read::Found(_)),
            "the copy still references the chunk"
        );
        assert_eq!(db.garbage_for_slot(0).required("count").unwrap(), 0);
        // quota ceiling
        let big = RaftRequest::Put {
            bucket: b.clone(),
            key: "x".into(),
            meta: meta("e", 9),
            if_match: None,
            if_none_match_any: false,
            quota: QuotaCheck::Enforce(StoredBytes(50)),
        };
        assert_eq!(apply(&mut db, 9, big), RaftResponse::QuotaExceeded);
    }

    #[test]
    fn listing_with_delimiters_and_pages() {
        let mut db = MetaDb::open_memory().unwrap();
        let keys = ["a/1", "a/2", "a/b/3", "b", "c/1", "c/2", "d"];
        for (i, k) in keys.iter().enumerate() {
            apply(
                &mut db,
                i as u64 + 1,
                RaftRequest::Put {
                    bucket: "b".into(),
                    key: k.to_string(),
                    meta: meta("e", i as u8 + 1),
                    if_match: None,
                    if_none_match_any: false,
                    quota: ROOMY,
                },
            );
        }
        let p = db.list("b", "", Some("/"), None, 1000).unwrap();
        assert_eq!(
            p.entries.iter().map(|e| e.key.as_str()).collect::<Vec<_>>(),
            vec!["b", "d"]
        );
        assert_eq!(p.common_prefixes, vec!["a/", "c/"]);
        assert!(!p.is_truncated);
        let p = db.list("b", "a/", Some("/"), None, 1000).unwrap();
        assert_eq!(p.entries.len(), 2);
        assert_eq!(p.common_prefixes, vec!["a/b/"]);
        // pagination without delimiter: 3 per page
        let mut all = Vec::new();
        let mut token: Option<String> = None;
        loop {
            let p = db.list("b", "", None, token.as_deref(), 3).unwrap();
            all.extend(p.entries.iter().map(|e| e.key.clone()));
            if !p.is_truncated {
                break;
            }
            token = Some(p.next_token.expect("a truncated page carries a token"));
        }
        assert_eq!(all, keys);
        // pagination with delimiter: page size 2 counts prefixes
        let p = db.list("b", "", Some("/"), None, 2).unwrap();
        assert_eq!(p.common_prefixes, vec!["a/"]);
        assert_eq!(
            p.entries.iter().map(|e| e.key.as_str()).collect::<Vec<_>>(),
            vec!["b"]
        );
        assert!(p.is_truncated);
        let p2 = db
            .list("b", "", Some("/"), p.next_token.as_deref(), 2)
            .unwrap();
        assert_eq!(p2.common_prefixes, vec!["c/"]);
        assert_eq!(
            p2.entries
                .iter()
                .map(|e| e.key.as_str())
                .collect::<Vec<_>>(),
            vec!["d"]
        );
        assert!(!p2.is_truncated);
        let empty = db.list("b", "zz", None, None, 10).unwrap();
        assert!(empty.entries.is_empty() && !empty.is_truncated);
    }

    /// Runs `f` on a thread and fails when it has not returned within 20 s: a listing that loops
    /// never returns (it held the state machine's lock while it did).
    fn within_deadline<T: Send + 'static>(what: &str, f: impl FnOnce() -> T + Send + 'static) -> T {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(f());
        });
        match rx.recv_timeout(std::time::Duration::from_secs(20)) {
            Ok(v) => v,
            Err(e) => panic!("{what} did not return within 20 s: {e}"),
        }
    }

    /// `key` written (or written over) at entry `index`, created at `at`.
    fn put_key(db: &mut MetaDb, index: u64, key: &str, at: i64) {
        let mut m = meta("e", (index % 250) as u8 + 1);
        m.created_at = at;
        let r = apply(
            db,
            index,
            RaftRequest::Put {
                bucket: "b".into(),
                key: key.into(),
                meta: m,
                if_match: None,
                if_none_match_any: false,
                quota: ROOMY,
            },
        );
        assert!(matches!(r, RaftResponse::Written { .. }), "{key:?}: {r:?}");
    }

    /// Every page of a listing from `start_after` on, page size `per_page`: the keys and common
    /// prefixes in order, and whether each page but the last was full and truncated.
    fn walk(
        db: &MetaDb,
        prefix: &str,
        delimiter: Option<&str>,
        start_after: Option<&str>,
        per_page: u32,
    ) -> Vec<String> {
        let mut items: Vec<String> = Vec::new();
        let mut token = start_after.map(String::from);
        for _ in 0..1000 {
            let p = db
                .list("b", prefix, delimiter, token.as_deref(), per_page)
                .unwrap();
            let mut page: Vec<String> = p.entries.iter().map(|e| e.key.clone()).collect();
            page.extend(p.common_prefixes.iter().cloned());
            page.sort();
            assert!(
                page.len() <= per_page as usize,
                "{prefix:?} {delimiter:?}: {} items on a page of {per_page}",
                page.len()
            );
            if p.is_truncated {
                assert_eq!(page.len(), per_page as usize, "a truncated page is full");
                assert_eq!(
                    p.next_token.as_ref(),
                    page.last(),
                    "the token is the page's last item"
                );
            }
            items.extend(page);
            if !p.is_truncated {
                return items;
            }
            token = p.next_token;
        }
        panic!("{prefix:?} {delimiter:?} {per_page}: no last page after 1000 pages");
    }

    /// What a listing of `keys` shows, worked out by brute force: each key past `start_after`
    /// that starts with the prefix, as itself or as its common prefix (shown once, and never
    /// one that is not past `start_after`), in byte order.
    fn expected_listing(
        keys: &[&str],
        prefix: &str,
        delimiter: Option<&str>,
        start_after: Option<&str>,
    ) -> Vec<String> {
        let mut sorted = keys.to_vec();
        sorted.sort();
        sorted.dedup();
        let mut out: Vec<String> = Vec::new();
        for k in sorted {
            if start_after.is_some_and(|m| k <= m) {
                continue;
            }
            let Some(rest) = k.strip_prefix(prefix) else {
                continue;
            };
            let common = delimiter
                .filter(|d| !d.is_empty())
                .and_then(|d| rest.split_once(d).map(|(h, _)| format!("{prefix}{h}{d}")));
            let item = match common {
                Some(cp) if start_after.is_some_and(|m| cp.as_str() <= m) => continue,
                Some(cp) => cp,
                None => k.to_string(),
            };
            if out.last() != Some(&item) {
                out.push(item);
            }
        }
        out
    }

    #[test]
    fn the_end_of_a_prefix_is_above_every_key_that_starts_with_it() {
        assert_eq!(prefix_end("a").as_deref(), Some("b"));
        assert_eq!(prefix_end("a/").as_deref(), Some("a0"));
        assert_eq!(prefix_end("a\u{10FFFF}").as_deref(), Some("b"));
        assert_eq!(prefix_end("a\u{10FFFF}\u{10FFFF}").as_deref(), Some("b"));
        assert_eq!(prefix_end("\u{D7FF}").as_deref(), Some("\u{E000}"));
        assert_eq!(prefix_end("é").as_deref(), Some("ê"));
        assert_eq!(prefix_end("\u{FFFF}").as_deref(), Some("\u{10000}"));
        assert_eq!(
            prefix_end(""),
            None,
            "every string starts with the empty one"
        );
        assert_eq!(prefix_end("\u{10FFFF}\u{10FFFF}"), None);
        for p in ["a/", "a\u{10FFFF}", "日", "\u{D7FF}", "x\u{7F}"] {
            let end = prefix_end(p).expect("an end");
            for tail in [
                "",
                "\0",
                "\u{10FFFF}",
                "\u{10FFFF}x",
                "\u{10FFFF}\u{10FFFF}\u{10FFFF}",
                "zzz",
            ] {
                let k = format!("{p}{tail}");
                assert!(k.as_str() < end.as_str(), "{k:?} < {end:?}");
            }
            assert!(!end.starts_with(p), "{end:?} itself is past {p:?}");
        }
        assert!(key_after("a").as_str() > "a");
        assert!(key_after("a").as_str() < "a\u{1}");
    }

    /// TESTREVIEW27 (new, meta/db.rs:1129): `a/` U+10FFFF `x` starts with `a/` but sorts above
    /// `a/` + U+10FFFF, the old skip of a common prefix: a listing with "/" got the same row back
    /// for good while it held `sm.lock()`, and a prefix listing, a prefix restore and the
    /// multipart listing left the key out.
    #[test]
    fn a_key_with_u10ffff_after_a_delimiter_is_listed_once_and_restored() {
        within_deadline("the listing", || {
            let odd = "a/\u{10FFFF}x";
            let mut db = MetaDb::open_memory().unwrap();
            put_key(&mut db, 1, "a/b", 10);
            put_key(&mut db, 2, odd, 10);
            put_key(&mut db, 3, "c", 10);
            let p = db.list("b", "", Some("/"), None, 1000).unwrap();
            assert_eq!(p.common_prefixes, vec!["a/"]);
            let keys = |p: &ListPage| p.entries.iter().map(|e| e.key.clone()).collect::<Vec<_>>();
            assert_eq!(keys(&p), vec!["c"]);
            assert!(!p.is_truncated);
            let p = db.list("b", "a/", None, None, 1000).unwrap();
            assert_eq!(keys(&p), vec!["a/b", odd], "both keys of the prefix");
            let p = db.list("b", "a/", Some("/"), None, 1000).unwrap();
            assert_eq!(keys(&p), vec!["a/b", odd]);
            assert!(p.common_prefixes.is_empty());
            let p = db.list("b", "a/\u{10FFFF}", None, None, 1000).unwrap();
            assert_eq!(keys(&p), vec![odd]);
            // one item a page: the common prefix once, then the key after it
            assert_eq!(walk(&db, "", Some("/"), None, 1), vec!["a/", "c"]);
            assert_eq!(walk(&db, "a/", None, None, 1), vec!["a/b", odd]);
            // both deleted, then restored to before the deletion
            for (i, k) in ["a/b", odd].into_iter().enumerate() {
                let del = RaftRequest::Delete {
                    bucket: "b".into(),
                    key: k.into(),
                    at: 30,
                    if_match: None,
                };
                assert_eq!(
                    apply(&mut db, 10 + i as u64, del),
                    RaftResponse::Deleted { existed: true }
                );
            }
            assert!(db
                .list("b", "a/", None, None, 1000)
                .unwrap()
                .entries
                .is_empty());
            let restore = RaftRequest::Restore {
                bucket: "b".into(),
                prefix: "a/".into(),
                as_of: 20,
                at: 50,
            };
            assert_eq!(
                apply(&mut db, 20, restore),
                RaftResponse::Restored { objects: 2 },
                "the restore of the prefix takes both keys"
            );
            assert!(db.object("b", odd, false).unwrap().is_some());
            assert!(db.object("b", "a/b", false).unwrap().is_some());
            assert_eq!(db.usage("b").absent_is((0, 0)).unwrap(), (300, 3));
            // an unfinished upload of the key is listed under its prefix too
            let create = RaftRequest::MultipartCreate {
                bucket: "b".into(),
                key: odd.into(),
                upload_id: "u1".into(),
                content_type: None,
                user_meta: vec![],
                at: 60,
            };
            apply(&mut db, 30, create);
            let ups = db.uploads("b", "a/", None, None, 100).unwrap();
            assert_eq!(ups.len(), 1, "{ups:?}");
            assert_eq!(ups[0].1, odd);
        });
    }

    /// Odd keys (TESTREVIEW27 meta/db.rs:1129): empty segments, a key that is its own common
    /// prefix, a delimiter at the end, multi-byte characters beside the delimiter, a delimiter of
    /// several characters or of a multi-byte one, U+10FFFF and U+D7FF next to a delimiter, and
    /// prefixes with no end above them. Every page size walks to exactly the brute-force listing:
    /// each key or common prefix once, in order, a full page whenever one is truncated.
    #[test]
    fn odd_keys_are_listed_once_each_on_every_page_size() {
        within_deadline("the listings", || {
            let keys = [
                "a",
                "a/",
                "a//b",
                "a/b/",
                "a/b/c",
                "a/\u{10FFFF}",
                "a/\u{10FFFF}/x",
                "a/\u{10FFFF}\u{10FFFF}",
                "a\u{10FFFF}/y",
                "é/1",
                "é/2",
                "é",
                "日/本",
                "日本",
                "日本/語",
                "q::r::s",
                "q::r",
                "q:x",
                "\u{D7FF}/1",
                "\u{E000}",
                "\u{10FFFF}",
                "\u{10FFFF}/z",
                "\u{10FFFF}\u{10FFFF}",
                "z",
            ];
            let mut db = MetaDb::open_memory().unwrap();
            for (i, k) in keys.iter().enumerate() {
                put_key(&mut db, i as u64 + 1, k, 10);
            }
            let prefixes = [
                "",
                "a",
                "a/",
                "a/\u{10FFFF}",
                "é",
                "日",
                "q::",
                "\u{D7FF}",
                "\u{10FFFF}",
                "\u{10FFFF}\u{10FFFF}",
                "nothing",
            ];
            let delimiters = [
                None,
                Some("/"),
                Some("::"),
                Some("本"),
                Some("\u{10FFFF}"),
                Some(""),
            ];
            for prefix in prefixes {
                for d in delimiters {
                    let want = expected_listing(&keys, prefix, d, None);
                    for per_page in [1, 2, 3, 1000] {
                        assert_eq!(
                            walk(&db, prefix, d, None, per_page),
                            want,
                            "prefix {prefix:?}, delimiter {d:?}, {per_page} a page"
                        );
                    }
                }
            }
            assert_eq!(
                expected_listing(&keys, "", Some("/"), None).len(),
                walk(&db, "", Some("/"), None, 1).len()
            );
            // a start inside a common prefix, at one, between keys, and past every key
            for m in ["a/", "a//b", "a/b", "é", "日本", "q::r", "\u{10FFFF}", "zz"] {
                for d in [None, Some("/"), Some("::")] {
                    let want = expected_listing(&keys, "", d, Some(m));
                    for per_page in [1, 2, 1000] {
                        assert_eq!(
                            walk(&db, "", d, Some(m), per_page),
                            want,
                            "start after {m:?}, delimiter {d:?}, {per_page} a page"
                        );
                    }
                }
            }
            // the brute force is not empty where it matters
            assert_eq!(
                expected_listing(&keys, "a/", Some("/"), None),
                vec![
                    "a/",
                    "a//",
                    "a/b/",
                    "a/\u{10FFFF}",
                    "a/\u{10FFFF}/",
                    "a/\u{10FFFF}\u{10FFFF}"
                ]
            );
            assert_eq!(
                expected_listing(&keys, "", Some("/"), Some("a/"))
                    .first()
                    .map(String::as_str),
                Some("a\u{10FFFF}/"),
                "a start at a common prefix skips the whole of it"
            );
        });
    }

    // ---- shares (S14) ------------------------------------------------------------------------

    fn put_req(key: &str, seed: u8, quota: QuotaCheck) -> RaftRequest {
        RaftRequest::Put {
            bucket: "b".into(),
            key: key.into(),
            meta: meta("e", seed),
            if_match: None,
            if_none_match_any: false,
            quota,
        }
    }

    /// The owner's quota of `bytes`.
    fn quota(bytes: u64) -> QuotaCheck {
        QuotaCheck::Enforce(StoredBytes(bytes))
    }

    fn charged(share: &str, cap: u64, inner: RaftRequest) -> RaftRequest {
        RaftRequest::Charged {
            share: share.into(),
            cap_bytes: cap,
            inner: Box::new(inner),
        }
    }

    /// A participant's writes count against its share and fit the share's cap; they never fill
    /// the owner's quota, so the owner's own work still goes up (sec-share-quota-dos's server
    /// half). Before, every byte in a bucket counted against its owner.
    #[test]
    fn a_share_s_writes_fit_its_cap_and_never_count_against_the_owner() {
        let mut db = MetaDb::open_memory().unwrap();
        // the owner's quota holds two objects of 100 bytes
        assert!(matches!(
            apply(&mut db, 1, put_req("mine/1", 1, quota(200))),
            RaftResponse::Written { .. }
        ));
        // the share may store 300: three objects, not a fourth
        for (i, k) in ["shared/a", "shared/b", "shared/c"].iter().enumerate() {
            let r = apply(
                &mut db,
                2 + i as u64,
                charged("s1", 300, put_req(k, 10 + i as u8, quota(200))),
            );
            assert!(matches!(r, RaftResponse::Written { .. }), "{k}: {r:?}");
        }
        let over = apply(
            &mut db,
            5,
            charged("s1", 300, put_req("shared/d", 20, quota(200))),
        );
        assert_eq!(over, RaftResponse::QuotaExceeded, "past the cap");
        assert_eq!(db.share_usage("b", "s1").unwrap(), (300, 3));
        assert_eq!(
            db.owner_usage("b").unwrap(),
            100,
            "the owner pays for its own only"
        );
        assert_eq!(
            db.usage("b").absent_is((0, 0)).unwrap(),
            (400, 4),
            "the bucket holds everything"
        );
        // the owner's second object still fits its quota of 200
        let mine = apply(&mut db, 6, put_req("mine/2", 2, quota(200)));
        assert!(matches!(mine, RaftResponse::Written { .. }), "{mine:?}");
        let full = apply(&mut db, 7, put_req("mine/3", 3, quota(200)));
        assert_eq!(full, RaftResponse::QuotaExceeded);
    }

    /// Deleting or replacing a version gives its bytes back to whoever they were charged to,
    /// and a restored version is charged as it was when written.
    #[test]
    fn deletes_overwrites_and_restores_move_bytes_between_the_right_accounts() {
        let mut db = MetaDb::open_memory().unwrap();
        apply(
            &mut db,
            1,
            charged("s1", 1000, put_req("shared/a", 1, ROOMY)),
        );
        assert_eq!(db.share_usage("b", "s1").unwrap(), (100, 1));
        // the owner replaces the participant's file: it is the owner's now
        apply(&mut db, 2, put_req("shared/a", 2, ROOMY));
        assert_eq!(db.share_usage("b", "s1").unwrap(), (0, 0));
        assert_eq!(db.owner_usage("b").unwrap(), 100);
        // the participant writes another and deletes it
        apply(
            &mut db,
            3,
            charged("s1", 1000, put_req("shared/b", 3, ROOMY)),
        );
        assert_eq!(db.share_usage("b", "s1").unwrap(), (100, 1));
        let del = RaftRequest::Delete {
            bucket: "b".into(),
            key: "shared/b".into(),
            at: 50,
            if_match: None,
        };
        assert_eq!(
            apply(&mut db, 4, del),
            RaftResponse::Deleted { existed: true }
        );
        assert_eq!(db.share_usage("b", "s1").unwrap(), (0, 0));
        // restored as of before the delete: charged to the share again
        let restore = RaftRequest::Restore {
            bucket: "b".into(),
            prefix: "shared/b".into(),
            as_of: 49,
            at: 60,
        };
        assert!(matches!(
            apply(&mut db, 5, restore),
            RaftResponse::Restored { .. }
        ));
        assert_eq!(db.share_usage("b", "s1").unwrap(), (100, 1));
        assert_eq!(db.owner_usage("b").unwrap(), 100);
    }

    /// A share's upload session is held against its cap; only a write is ever charged.
    #[test]
    fn a_share_s_session_fits_its_cap_and_only_writes_are_charged() {
        let mut db = MetaDb::open_memory().unwrap();
        let open = |session: u8, reserved: u64| RaftRequest::SessionOpen {
            bucket: "b".into(),
            session: [session; 16],
            nonce: [session; 32],
            reserved,
            chunk_limit: 4,
            ttl_secs: 600,
            at: 10,
            quota: quota(50),
            replaces: None,
        };
        // the owner's quota of 50 does not hold a share's session; the share's cap does
        assert_eq!(
            apply(&mut db, 1, charged("s1", 500, open(1, 400))),
            RaftResponse::Ok
        );
        assert_eq!(
            apply(&mut db, 2, charged("s1", 500, open(2, 600))),
            RaftResponse::QuotaExceeded
        );
        let del = RaftRequest::Delete {
            bucket: "b".into(),
            key: "x".into(),
            at: 10,
            if_match: None,
        };
        assert!(matches!(
            apply(&mut db, 3, charged("s1", 500, del)),
            RaftResponse::Error(_)
        ));
        let nested = charged("s1", 500, charged("s2", 500, put_req("y", 1, ROOMY)));
        assert!(matches!(apply(&mut db, 4, nested), RaftResponse::Error(_)));
    }

    /// TESTREVIEW27 (existing MINOR, meta/db.rs:3618): a share's open sessions are summed
    /// against its cap (session 2 alone fits, not beside session 1), other shares and the owner
    /// are held apart, and the bound is exact.
    #[test]
    fn a_share_s_open_sessions_are_summed_against_its_cap() {
        let mut db = MetaDb::open_memory().unwrap();
        let open = |session: u8, reserved: u64| RaftRequest::SessionOpen {
            bucket: "b".into(),
            session: [session; 16],
            nonce: [session; 32],
            reserved,
            chunk_limit: 4,
            ttl_secs: 600,
            at: 10,
            quota: quota(50),
            replaces: None,
        };
        assert_eq!(
            apply(&mut db, 1, charged("s1", 500, open(1, 400))),
            RaftResponse::Ok
        );
        assert_eq!(
            apply(&mut db, 2, charged("s1", 500, open(2, 101))),
            RaftResponse::QuotaExceeded,
            "400 held + 101 > 500"
        );
        assert_eq!(
            apply(&mut db, 3, charged("s1", 500, open(2, 100))),
            RaftResponse::Ok,
            "400 + 100 = 500 fits exactly"
        );
        assert_eq!(
            apply(&mut db, 4, charged("s1", 500, open(3, 1))),
            RaftResponse::QuotaExceeded
        );
        // another share's cap and the owner's quota hold nothing of s1's
        assert_eq!(
            apply(&mut db, 5, charged("s2", 500, open(4, 500))),
            RaftResponse::Ok
        );
        assert_eq!(apply(&mut db, 6, open(5, 50)), RaftResponse::Ok);
        assert_eq!(apply(&mut db, 7, open(6, 1)), RaftResponse::QuotaExceeded);
    }

    /// REVIEW28 B6-8 (ARCH28 RF30 4e, page conformance): ListMultipartUploads ignored `key-marker` and
    /// `upload-id-marker` and never returned the next markers, though it said it was truncated: a
    /// drive with more unfinished uploads than a page could list the first page and no other. The
    /// pages of EVERY size from 1 to one past the list add up to the whole list, each upload once and
    /// in order, with the markers the handler's page hands back. Keys with several uploads cut at
    /// every place: between keys, inside a key (the upload-id marker), and after a key with one.
    /// RED by reasoning: the old query took no markers, so every page was the first and the pager
    /// never ended.
    #[test]
    fn b6_8_every_page_size_lists_the_unfinished_uploads_once_each_with_the_markers() {
        use crate::s3d::s3::upload_page;
        use azlin_proto::page::{assert_pages_cover, Cursor, Keyed, Page};
        #[derive(Debug, Clone, PartialEq, Eq)]
        struct Up {
            key: String,
            id: String,
        }
        impl Keyed for Up {
            // the sort order of the listing: key, then upload id
            type Key = (String, String);
            fn key(&self) -> Self::Key {
                (self.key.clone(), self.id.clone())
            }
        }
        let mut db = MetaDb::open_memory().unwrap();
        // an upload id names one upload of the bucket (the table's key is (bucket, upload_id), as S3's
        // ids are unique): three keys with several uploads each, and keys with one. The ids do NOT
        // ascend with the keys (b holds u1, d u2, a u3..u5, c/x u6 and u8, c/y u7): a pager that
        // orders by upload id, or resumes after an id marker without its key, gives other pages
        // (X-DELTA-TESTFIX-8: ids that ascended with the keys gave the same pages either way)
        let made = [
            ("a", "u3"),
            ("a", "u4"),
            ("a", "u5"),
            ("b", "u1"),
            ("c/x", "u6"),
            ("c/x", "u8"),
            ("c/y", "u7"),
            ("d", "u2"),
        ];
        for (n, (key, id)) in made.iter().enumerate() {
            let create = RaftRequest::MultipartCreate {
                bucket: "b".into(),
                key: (*key).into(),
                upload_id: (*id).into(),
                content_type: None,
                user_meta: vec![],
                at: 100 + n as i64,
            };
            // every upload is made: a fixture that repeats an id replaces its earlier upload and
            // lists fewer than it names (it listed 4 of 8 once)
            assert_eq!(apply(&mut db, 1 + n as u64, create), RaftResponse::Ok);
        }
        // another bucket's upload and one outside the prefix are in the table and in no listing
        let other = RaftRequest::MultipartCreate {
            bucket: "other".into(),
            key: "a".into(),
            upload_id: "u0".into(),
            content_type: None,
            user_meta: vec![],
            at: 1,
        };
        apply(&mut db, 99, other);
        let whole = |prefix: &str| -> Vec<Up> {
            db.uploads("b", prefix, None, None, 1000)
                .unwrap()
                .into_iter()
                .map(|(id, key, _)| Up { key, id })
                .collect()
        };
        // the fixture keeps what it is for (read from the table above, not from the pager): in the
        // listing's order, (key, id), the ids fall between keys as often as they rise
        let mut in_order = made.to_vec();
        in_order.sort_unstable();
        let falls = in_order
            .windows(2)
            .filter(|w| w[0].0 != w[1].0 && w[1].1 < w[0].1)
            .count();
        assert!(
            falls >= 3,
            "the upload ids ascend with the keys again: {in_order:?}"
        );
        for prefix in ["", "c/"] {
            let all = whole(prefix);
            assert_eq!(all.len(), if prefix.is_empty() { made.len() } else { 3 });
            let lister = |after: Option<Cursor<(String, String)>>, size: usize| {
                let (key_marker, id_marker) = match &after {
                    Some(c) => (Some(c.key().0.as_str()), Some(c.key().1.as_str())),
                    None => (None, None),
                };
                let rows = db
                    .uploads("b", prefix, key_marker, id_marker, size + 1)
                    .unwrap();
                let page = upload_page(&rows, size);
                let items: Vec<Up> = page
                    .shown
                    .iter()
                    .map(|(id, key, _)| Up {
                        key: key.clone(),
                        id: id.clone(),
                    })
                    .collect();
                // the markers the handler returns are the last upload shown
                if let (Some((id, key)), Some(last)) = (page.next, items.last()) {
                    assert_eq!((key, id), (last.key.as_str(), last.id.as_str()));
                }
                let next = page.next.and(items.last()).map(Cursor::after);
                Page { items, next }
            };
            assert_pages_cover(lister, &all).unwrap_or_else(|e| panic!("prefix {prefix:?}: {e}"));
        }
        // an upload-id marker without a key marker names nothing: ignored
        let ignored = db.uploads("b", "", None, Some("u2"), 1000).unwrap();
        assert_eq!(ignored.len(), made.len());
        // a key marker alone skips all of that key's uploads
        let after_a = db.uploads("b", "", Some("a"), None, 1000).unwrap();
        assert_eq!(after_a.first().map(|r| r.1.as_str()), Some("b"));
    }

    /// A bucket's purge forgets what its shares stored.
    #[test]
    fn a_bucket_purge_forgets_its_shares() {
        let mut db = MetaDb::open_memory().unwrap();
        apply(
            &mut db,
            1,
            charged("s1", 1000, put_req("shared/a", 1, ROOMY)),
        );
        let purge = RaftRequest::BucketPurge {
            bucket: "b".into(),
            at: 100,
        };
        apply(&mut db, 2, purge);
        assert_eq!(db.share_usage("b", "s1").unwrap(), (0, 0));
    }
}
