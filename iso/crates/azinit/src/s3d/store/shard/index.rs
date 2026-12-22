//! The index of one disk's shards: a SQLite file that is a cache of the needle headers in the
//! disk's volumes. It answers where a shard is (and the hashes of its blocks, for range reads),
//! which shards a placement group has, the PG's digest for the light scrub, and how full each
//! volume is.
//!
//! The index can always be rebuilt from the volumes alone, so the write path never waits for it:
//! the volume append is synced before a receipt goes out, the index is written after. It runs in
//! WAL mode with `synchronous = normal`: a commit costs no flush, and a power cut may lose the last
//! commits but never leaves a half one. Each volume's row says how far it is indexed, in the same
//! transaction as the rows, so after a crash the disk scans only what came after.
//!
//! A needle changes the index the same way whether the writer just appended it or a rebuild scan
//! found it ([`Index::apply`]), so a rebuilt index is identical to the one it replaces.

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use azlin_proto::needle::shard_needle_size;
use azlin_proto::shard::{PgDigest, ShardKey, MAX_LIST};
use rusqlite::{params, Connection, ErrorCode, OptionalExtension, Row};

use super::volume::Found;

/// The layout of the tables; an index of another version is rebuilt.
const SCHEMA_VERSION: i64 = 1;

const SCHEMA: &str = r#"
create table if not exists meta(key text primary key, value integer not null);
create table if not exists shards(
  pg integer not null, chunk blob not null, pos integer not null,
  bucket integer not null, volume integer not null, offset integer not null, len integer not null,
  k integer not null, m integer not null,
  blake3 blob not null, blocks blob not null, epoch integer not null, written_at integer not null,
  dead integer not null default 0,
  primary key (pg, chunk, pos)) without rowid;
create table if not exists pg_digest(pg integer primary key, shards integer not null, digest blob not null);
create table if not exists volumes(id integer primary key, bytes integer not null, live integer not null,
  dead integer not null, sealed integer not null);
"#;

/// How a disk's index is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IndexConfig {
    /// SQLite's page cache for the index, in KiB: bounded per disk, so twelve indexes cannot take
    /// the server's memory. Beyond it the kernel's page cache keeps the index's pages.
    pub cache_kib: u32,
}

impl Default for IndexConfig {
    fn default() -> IndexConfig {
        IndexConfig {
            cache_kib: 16 * 1024,
        }
    }
}

/// One shard as the index knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Which shard.
    pub key: ShardKey,
    /// The bucket its chunk belongs to.
    pub bucket: u64,
    /// The volume its needle is in.
    pub volume: u32,
    /// Where its needle starts in the volume.
    pub offset: u64,
    /// Its payload's length.
    pub len: u32,
    /// Data shards of its chunk's code.
    pub k: u8,
    /// Parity shards of its chunk's code.
    pub m: u8,
    /// BLAKE3 of its payload.
    pub blake3: [u8; 32],
    /// The needle's block table, so a range read checks its blocks without reading the needle's
    /// header first.
    pub blocks: Vec<u8>,
    /// The epoch it was placed under.
    pub epoch: u64,
    /// When it was written, unix seconds.
    pub written_at: i64,
    /// A tombstone killed it; its bytes wait for compaction.
    pub dead: bool,
}

/// One volume as the index knows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VolumeRow {
    /// The volume's number.
    pub id: u32,
    /// Where its needles end, as far as they are indexed.
    pub bytes: u64,
    /// Bytes of its live shards' needles.
    pub live: u64,
    /// Bytes of dead needles: killed shards, tombstones, repeats, broken ones. Compaction picks
    /// volumes by it.
    pub dead: u64,
    /// The volume takes no more appends.
    pub sealed: bool,
}

/// One change to the index, in the order the disk made them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// A volume exists (it gets its row before its first needle).
    Volume(u32),
    /// A needle of `volume`, as the writer appended it or a scan found it.
    Needle { volume: u32, found: Found },
    /// A volume takes no more appends.
    Seal(u32),
    /// A needle of `volume` that duplicated a live row - the same shard, the same bytes - and that the
    /// caller has read whole from the device: the row moves to it, and the needle it was at counts dead.
    /// A rebuild applies the needles of the volumes in order, so the first needle of a shard is its
    /// row; when the shard was UNLISTED (its old needle unreadable) and written again, the old needle
    /// comes first and is not read - a rebuild verifies only the two newest volumes - so the row would
    /// point at the needle the disk will not hand over while the fresh one is counted dead. The later
    /// needle that reads takes the row (X-DELTA-NODE5-4). It is made only by a scan that read the needle,
    /// and does nothing when the row is not live, has other bytes, or is at this very needle.
    Newer { volume: u32, found: Found },
    /// A live shard whose bytes were found bad (a scrub, a check): its row goes, so it reads as
    /// absent and the repair rebuilds it. It is not a deletion: a deleted shard leaves a dead
    /// row, which the repair never brings back. The needle was marked void first, so a rebuild
    /// from the volumes agrees.
    Forget {
        key: ShardKey,
        blake3: [u8; 32],
        volume: u32,
        offset: u64,
        len: u32,
    },
}

/// What a needle did to the index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Applied {
    /// A new live shard.
    Stored,
    /// The same shard with the same bytes is live already: the first needle stays.
    Duplicate,
    /// The key is live with other bytes: this needle is ignored.
    Conflict,
    /// A tombstone killed the live shard with its hash.
    Killed,
    /// A tombstone found no live shard with its hash.
    Nothing,
    /// The payload did not match its hashes, or the needle was marked void: not indexed.
    Broken,
}

/// A live shard that a compaction copied to another place on the same disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Moved {
    pub key: ShardKey,
    /// The shard's hash: only the row with exactly these bytes moves.
    pub blake3: [u8; 32],
    /// Where the copy is.
    pub volume: u32,
    pub offset: u64,
}

/// One disk's index.
pub struct Index {
    /// The connection. Only the disk's writer thread changes the index; readers go through the
    /// disk's lock.
    conn: Connection,
    /// Where the file is, for the log lines.
    path: PathBuf,
}

fn db(e: rusqlite::Error) -> io::Error {
    io::Error::other(e)
}

/// Why an index found at open is not used as it is.
enum Unusable {
    /// It is damaged (its integrity check fails, SQLite calls it corrupt or no database) or of
    /// another layout: it is moved aside and the index comes back from its copy or the volumes.
    Broken(String),
    /// It could not be read right now (no file descriptor left, an I/O error, a lock): it is
    /// kept as it is, the disk stays out, and the next open tries it again. Throwing a good
    /// index away for that would cost a restore from the copy (R02) or a rebuild of about a day.
    Now(io::Error),
}

/// An error met while opening or checking an index, sorted into [`Unusable`].
fn unusable(e: rusqlite::Error, path: &Path, what: &str) -> Unusable {
    match e.sqlite_error_code() {
        Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase) => {
            Unusable::Broken(format!("{what}: {e}"))
        }
        _ => Unusable::Now(io::Error::other(format!("{}: {what}: {e}", path.display()))),
    }
}

impl Index {
    /// Opens the index at `path`. The flag says it must be rebuilt from the volumes: there was no
    /// index yet, or the old one failed its integrity check or has another layout (it is moved
    /// aside as `<name>.broken-<time>` and an event says so). An index that cannot be read right
    /// now (an error that does not say it is damaged) is an error, and stays as it is.
    pub fn open(path: &Path, cfg: IndexConfig) -> io::Result<(Index, bool)> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // an index that cannot be looked at is neither new nor damaged: the open fails, the disk stays out
        // and the next open tries again, as for an index that cannot be read right now
        // ([`Unusable::Now`]). `exists()` read the failure as "no index yet": the open made a new one and
        // the recovery scan rebuilt it from the volumes over the good one (X-DELTA-INTEGRITY3-12)
        let there = crate::util::present::present(path).map_err(|e| {
            io::Error::new(
                e.kind(),
                format!(
                    "{}: whether the index is there is not known: {e}",
                    path.display()
                ),
            )
        })?;
        if there {
            match Index::open_checked(path, cfg) {
                Ok(ix) => return Ok((ix, false)),
                Err(Unusable::Now(e)) => return Err(e),
                Err(Unusable::Broken(why)) => {
                    crate::event!(
                        log::Level::Error,
                        "shard_index",
                        "{}: {why}; moved aside, rebuilding it from the volumes",
                        path.display()
                    );
                    move_aside(path)?;
                }
            }
        }
        let ix = Index::connect(path, cfg)?;
        ix.conn
            .execute(
                "insert or replace into meta(key, value) values('schema', ?1)",
                params![SCHEMA_VERSION],
            )
            .map_err(db)?;
        Ok((ix, true))
    }

    /// A second connection to an index [`Index::open`] has opened and checked, for lookups while
    /// the writer has the first. WAL lets it read the last commit while a new one is written.
    pub fn open_reader(path: &Path, cfg: IndexConfig) -> io::Result<Index> {
        Index::connect(path, cfg)
    }

    fn open_checked(path: &Path, cfg: IndexConfig) -> Result<Index, Unusable> {
        let conn = connection(path, cfg).map_err(|e| unusable(e, path, "open"))?;
        let check: String = conn
            .query_row("pragma quick_check", [], |r| r.get(0))
            .map_err(|e| unusable(e, path, "integrity check"))?;
        if check != "ok" {
            return Err(Unusable::Broken(format!("integrity check: {check}")));
        }
        let version: Option<i64> = conn
            .query_row("select value from meta where key = 'schema'", [], |r| {
                r.get(0)
            })
            .optional()
            .map_err(|e| unusable(e, path, "schema"))?;
        if version != Some(SCHEMA_VERSION) {
            return Err(Unusable::Broken(format!(
                "layout {version:?}, not {SCHEMA_VERSION}"
            )));
        }
        Ok(Index {
            conn,
            path: path.to_path_buf(),
        })
    }

    fn connect(path: &Path, cfg: IndexConfig) -> io::Result<Index> {
        let conn = connection(path, cfg).map_err(db)?;
        Ok(Index {
            conn,
            path: path.to_path_buf(),
        })
    }

    /// Applies `changes` in one transaction and returns what each needle did, in order.
    pub fn apply(&mut self, changes: &[Change]) -> io::Result<Vec<Applied>> {
        let tx = self.conn.transaction().map_err(db)?;
        let mut out = Vec::new();
        for change in changes {
            match change {
                Change::Volume(v) => ensure_volume(&tx, *v).map_err(db)?,
                Change::Seal(v) => {
                    ensure_volume(&tx, *v).map_err(db)?;
                    tx.execute("update volumes set sealed = 1 where id = ?1", params![v])
                        .map_err(db)?;
                }
                Change::Needle { volume, found } => {
                    out.push(apply_needle(&tx, *volume, found).map_err(db)?)
                }
                Change::Newer { volume, found } => newer_needle(&tx, *volume, found).map_err(db)?,
                Change::Forget {
                    key,
                    blake3,
                    volume,
                    offset,
                    len,
                } => {
                    let gone = tx
                        .execute(
                            "delete from shards where pg = ?1 and chunk = ?2 and pos = ?3 \
                             and blake3 = ?4 and volume = ?5 and offset = ?6 and dead = 0",
                            params![key.pg, key.chunk, key.pos, blake3, volume, signed(*offset)],
                        )
                        .map_err(db)?;
                    if gone > 0 {
                        change_digest(&tx, key.pg, &key.chunk, false).map_err(db)?;
                        let size = signed(shard_needle_size(*len));
                        count(&tx, *volume, size.saturating_neg(), size).map_err(db)?;
                    }
                }
            }
        }
        tx.commit().map_err(db)?;
        Ok(out)
    }

    /// The shard under `key`, live or dead.
    pub fn get(&self, key: &ShardKey) -> io::Result<Option<Entry>> {
        self.conn
            .prepare_cached(
                "select pg, chunk, pos, bucket, volume, offset, len, k, m, blake3, blocks, epoch, \
                 written_at, dead from shards where pg = ?1 and chunk = ?2 and pos = ?3",
            )
            .and_then(|mut st| {
                st.query_row(params![key.pg, key.chunk, key.pos], entry)
                    .optional()
            })
            .map_err(db)
    }

    /// The shard under `key` if it is live.
    pub fn live(&self, key: &ShardKey) -> io::Result<Option<Entry>> {
        Ok(self.get(key)?.filter(|e| !e.dead))
    }

    /// A page of the live shards of `pg` in (chunk, position) order, starting after `after`, at
    /// most `limit` (capped at [`MAX_LIST`]); the flag says more follow.
    pub fn list_pg(
        &self,
        pg: u32,
        after: Option<([u8; 16], u8)>,
        limit: u32,
    ) -> io::Result<(Vec<Entry>, bool)> {
        let limit = limit.clamp(1, MAX_LIST);
        // no `after`: every chunk id (16 bytes) sorts after the empty blob
        let (chunk, pos): (Vec<u8>, i64) = match after {
            Some((c, p)) => (c.to_vec(), i64::from(p)),
            None => (Vec::new(), -1),
        };
        let mut st = self
            .conn
            .prepare_cached(
                "select pg, chunk, pos, bucket, volume, offset, len, k, m, blake3, blocks, epoch, \
                 written_at, dead from shards where pg = ?1 and dead = 0 \
                 and (chunk > ?2 or (chunk = ?2 and pos > ?3)) order by chunk, pos limit ?4",
            )
            .map_err(db)?;
        let rows = st
            .query_map(params![pg, chunk, pos, limit.saturating_add(1)], entry)
            .map_err(db)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(db)?);
        }
        let more = out.len() > limit as usize;
        out.truncate(limit as usize);
        Ok((out, more))
    }

    /// The live shards of `pg` and the digest of their chunk ids.
    pub fn digest(&self, pg: u32) -> io::Result<PgDigest> {
        Ok(read_digest(&self.conn, pg).map_err(db)?.unwrap_or_default())
    }

    /// How many live shards the disk holds: the sum of the groups' counts, which every change
    /// keeps in step with the shards in the same transaction.
    pub fn live_shards(&self) -> io::Result<u64> {
        self.conn
            .prepare_cached("select coalesce(sum(shards), 0) from pg_digest")
            .and_then(|mut st| st.query_row([], |r| r.get::<_, i64>(0)))
            .map(unsigned)
            .map_err(db)
    }

    /// Every volume the index knows, by number.
    pub fn volumes(&self) -> io::Result<Vec<VolumeRow>> {
        let mut st = self
            .conn
            .prepare_cached("select id, bytes, live, dead, sealed from volumes order by id")
            .map_err(db)?;
        let rows = st
            .query_map([], |r| {
                Ok(VolumeRow {
                    id: r.get(0)?,
                    bytes: unsigned(r.get(1)?),
                    live: unsigned(r.get(2)?),
                    dead: unsigned(r.get(3)?),
                    sealed: r.get::<_, i64>(4)? != 0,
                })
            })
            .map_err(db)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(db)?);
        }
        Ok(out)
    }

    /// Commits one window of a compaction in one transaction: the `moved` shards now live in
    /// the compaction's new volumes (`fresh`, sealed), the `bad` ones (their bytes failed their
    /// hash while being copied, or the disk would not hand them over in any look: X-DELTA-NODE3-2)
    /// count as missing, so the repair rebuilds them: their rows are marked dead here and go with the
    /// old volumes' rows ([`Index::forget_volumes`]). Afterwards no live
    /// shard may still point into the volumes `lo ..= hi` the window empties; if one does, nothing
    /// is committed and the error says how many, so the caller never deletes a live shard's only
    /// copy. The old volumes' rows go in [`Index::forget_volumes`], after their files.
    pub fn relocate(
        &mut self,
        moved: &[Moved],
        bad: &[(ShardKey, [u8; 32])],
        fresh: &[VolumeRow],
        lo: u32,
        hi: u32,
    ) -> io::Result<()> {
        let tx = self.conn.transaction().map_err(db)?;
        for v in fresh {
            tx.execute(
                "insert or replace into volumes(id, bytes, live, dead, sealed) \
                 values(?1, ?2, ?3, ?4, ?5)",
                params![
                    v.id,
                    signed(v.bytes),
                    signed(v.live),
                    signed(v.dead),
                    i64::from(v.sealed)
                ],
            )
            .map_err(db)?;
        }
        for m in moved {
            tx.execute(
                "update shards set volume = ?4, offset = ?5 \
                 where pg = ?1 and chunk = ?2 and pos = ?3 and blake3 = ?6 and dead = 0",
                params![
                    m.key.pg,
                    m.key.chunk,
                    m.key.pos,
                    m.volume,
                    signed(m.offset),
                    m.blake3
                ],
            )
            .map_err(db)?;
        }
        for (key, blake3) in bad {
            let changed = tx
                .execute(
                    "update shards set dead = 1 \
                     where pg = ?1 and chunk = ?2 and pos = ?3 and blake3 = ?4 and dead = 0",
                    params![key.pg, key.chunk, key.pos, blake3],
                )
                .map_err(db)?;
            if changed > 0 {
                change_digest(&tx, key.pg, &key.chunk, false).map_err(db)?;
            }
        }
        let left: i64 = tx
            .query_row(
                "select count(*) from shards where dead = 0 and volume between ?1 and ?2",
                params![lo, hi],
                |r| r.get(0),
            )
            .map_err(db)?;
        if left > 0 {
            // dropping the transaction rolls it back
            return Err(io::Error::other(format!(
                "{left} live shards would stay in volumes {lo}..={hi}; nothing committed"
            )));
        }
        tx.commit().map_err(db)
    }

    /// Forgets the volumes `lo ..= hi` after a compaction deleted their files: their rows and
    /// every shard row that points into them. Normally only dead rows are left there; a live one
    /// (a crash between the compaction's commit and the files' removal let a scan index an old
    /// needle again) leaves its group's digest too, so the survey sees the shard as missing.
    /// Returns how many live rows went.
    pub fn forget_volumes(&mut self, lo: u32, hi: u32) -> io::Result<u64> {
        let tx = self.conn.transaction().map_err(db)?;
        let live: Vec<(u32, [u8; 16])> = {
            let mut st = tx
                .prepare("select pg, chunk from shards where dead = 0 and volume between ?1 and ?2")
                .map_err(db)?;
            let rows = st
                .query_map(params![lo, hi], |r| Ok((r.get(0)?, r.get(1)?)))
                .map_err(db)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row.map_err(db)?);
            }
            out
        };
        for (pg, chunk) in &live {
            change_digest(&tx, *pg, chunk, false).map_err(db)?;
        }
        tx.execute(
            "delete from shards where volume between ?1 and ?2",
            params![lo, hi],
        )
        .map_err(db)?;
        tx.execute(
            "delete from volumes where id between ?1 and ?2",
            params![lo, hi],
        )
        .map_err(db)?;
        tx.commit().map_err(db)?;
        Ok(live.len() as u64)
    }

    /// Calls `f` with every live shard whose needle is in `volume`, row by row (a scan of the
    /// whole table: only the light scrub uses it, when a volume's live bytes disagree with its
    /// needles). `f` returns false to stop.
    pub fn for_live_in_volume(
        &self,
        volume: u32,
        mut f: impl FnMut(&Entry) -> bool,
    ) -> io::Result<()> {
        let mut st = self
            .conn
            .prepare(
                "select pg, chunk, pos, bucket, volume, offset, len, k, m, blake3, blocks, epoch, \
                 written_at, dead from shards where volume = ?1 and dead = 0",
            )
            .map_err(db)?;
        let rows = st.query_map(params![volume], entry).map_err(db)?;
        for row in rows {
            if !f(&row.map_err(db)?) {
                break;
            }
        }
        Ok(())
    }

    /// Empties every table, before a rebuild from the volumes.
    pub fn clear(&mut self) -> io::Result<()> {
        self.conn
            .execute_batch(
                "begin; delete from shards; delete from pg_digest; delete from volumes; commit;",
            )
            .map_err(db)
    }

    /// Every row of every table as text, in key order: two indexes with the same dump hold the
    /// same shards, digests and volumes. A rebuild is checked against it.
    pub fn dump(&self) -> io::Result<Vec<u8>> {
        let mut out = Vec::new();
        self.dump_to(&mut out)?;
        Ok(out)
    }

    /// [`Index::dump`] written to `out` as it is read, from one state of the index, so a dump
    /// of a full disk is never held whole (K7-7: 4-6 GB for 10M shards).
    pub fn dump_to(&self, out: &mut impl io::Write) -> io::Result<()> {
        let _one_state = self.conn.unchecked_transaction().map_err(db)?;
        let mut st = self
            .conn
            .prepare(
                "select pg, chunk, pos, bucket, volume, offset, len, k, m, blake3, blocks, epoch, \
                 written_at, dead from shards order by pg, chunk, pos",
            )
            .map_err(db)?;
        for e in st.query_map([], entry).map_err(db)? {
            let e = e.map_err(db)?;
            writeln!(
                out,
                "shard {} {} {} {} {} {} {} {} {} {} {} {} {} {}",
                e.key.pg,
                azlin_proto::hex(&e.key.chunk),
                e.key.pos,
                e.bucket,
                e.volume,
                e.offset,
                e.len,
                e.k,
                e.m,
                azlin_proto::hex(&e.blake3),
                azlin_proto::hex(&e.blocks),
                e.epoch,
                e.written_at,
                u8::from(e.dead)
            )?;
        }
        let mut st = self
            .conn
            .prepare("select pg, shards, digest from pg_digest order by pg")
            .map_err(db)?;
        let digests = st
            .query_map([], |r| {
                Ok((
                    r.get::<_, u32>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, Vec<u8>>(2)?,
                ))
            })
            .map_err(db)?;
        for d in digests {
            let (pg, n, digest) = d.map_err(db)?;
            writeln!(out, "pg {pg} {n} {}", azlin_proto::hex(&digest))?;
        }
        for v in self.volumes()? {
            writeln!(
                out,
                "volume {} {} {} {} {}",
                v.id,
                v.bytes,
                v.live,
                v.dead,
                u8::from(v.sealed)
            )?;
        }
        Ok(())
    }

    /// Writes a consistent copy of the index to `target`, which must not exist yet: SQLite's
    /// `VACUUM INTO` reads one snapshot of the index while the writer goes on (WAL).
    pub fn copy_to(&self, target: &Path) -> io::Result<()> {
        let name = target.to_str().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "the copy's path is not UTF-8")
        })?;
        self.conn
            .execute("vacuum into ?1", params![name])
            .map_err(db)?;
        Ok(())
    }

    /// SQLite's page cache in KiB, as configured.
    pub fn cache_kib(&self) -> io::Result<i64> {
        let pages: i64 = self
            .conn
            .query_row("pragma cache_size", [], |r| r.get(0))
            .map_err(db)?;
        // a negative cache size is in KiB
        Ok(pages.saturating_neg())
    }

    /// Where the index file is.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// A connection to the index at `path`, set up and with its tables there.
fn connection(path: &Path, cfg: IndexConfig) -> rusqlite::Result<Connection> {
    let conn = crate::util::sqlite::open(path)?;
    conn.busy_timeout(Duration::from_secs(30))?;
    // never memory-mapped: the index may lie on the data disk itself, and a page-in from a disk
    // that vanished cannot fail with an error, only with SIGBUS for the whole node
    conn.execute_batch(&format!(
        "pragma journal_mode = wal; pragma synchronous = normal; pragma temp_store = memory; \
         pragma cache_size = -{}; pragma mmap_size = 0;",
        cfg.cache_kib
    ))?;
    conn.execute_batch(SCHEMA)?;
    Ok(conn)
}

/// A stored integer that is never negative, as the unsigned number it stands for.
fn unsigned(v: i64) -> u64 {
    u64::try_from(v).unwrap_or(0)
}

/// SQLite integers are signed: a u64 is stored with the same 64 bits and read back the same way,
/// so every value round-trips (the order of values past i64::MAX is not used anywhere).
fn signed(v: u64) -> i64 {
    v as i64
}

fn entry(r: &Row) -> rusqlite::Result<Entry> {
    Ok(Entry {
        key: ShardKey {
            pg: r.get(0)?,
            chunk: r.get(1)?,
            pos: r.get(2)?,
        },
        bucket: r.get::<_, i64>(3)? as u64,
        volume: r.get(4)?,
        offset: unsigned(r.get(5)?),
        len: r.get(6)?,
        k: r.get(7)?,
        m: r.get(8)?,
        blake3: r.get(9)?,
        blocks: r.get(10)?,
        epoch: r.get::<_, i64>(11)? as u64,
        written_at: r.get(12)?,
        dead: r.get::<_, i64>(13)? != 0,
    })
}

fn ensure_volume(c: &Connection, volume: u32) -> rusqlite::Result<()> {
    c.execute(
        "insert or ignore into volumes(id, bytes, live, dead, sealed) values(?1, 0, 0, 0, 0)",
        params![volume],
    )?;
    Ok(())
}

/// Adds to a volume's live and dead bytes.
fn count(c: &Connection, volume: u32, live: i64, dead: i64) -> rusqlite::Result<()> {
    c.execute(
        "update volumes set live = max(live + ?2, 0), dead = max(dead + ?3, 0) where id = ?1",
        params![volume, live, dead],
    )?;
    Ok(())
}

fn read_digest(c: &Connection, pg: u32) -> rusqlite::Result<Option<PgDigest>> {
    c.query_row(
        "select shards, digest from pg_digest where pg = ?1",
        params![pg],
        |r| {
            Ok(PgDigest {
                shards: unsigned(r.get(0)?),
                digest: r.get(1)?,
            })
        },
    )
    .optional()
}

/// Adds `chunk` to the digest of `pg`, or takes it away. A PG without live shards has no row.
fn change_digest(c: &Connection, pg: u32, chunk: &[u8; 16], add: bool) -> rusqlite::Result<()> {
    let mut d = read_digest(c, pg)?.unwrap_or_default();
    if add {
        d.add(chunk);
    } else {
        d.remove(chunk);
    }
    if d.shards == 0 {
        c.execute("delete from pg_digest where pg = ?1", params![pg])?;
    } else {
        c.execute(
            "insert or replace into pg_digest(pg, shards, digest) values(?1, ?2, ?3)",
            params![pg, signed(d.shards), d.digest],
        )?;
    }
    Ok(())
}

/// [`Change::Newer`]: the live row of the shard `f` is the needle of, with the same bytes, moves to `f`
/// (its row takes the header's fields as a needle stored at `f` would have given them) and the needle
/// it was at counts dead: `f` was counted dead when it met the row as a duplicate, and is live now.
fn newer_needle(c: &Connection, volume: u32, f: &Found) -> rusqlite::Result<()> {
    let h = &f.header;
    let held: Option<([u8; 32], bool, u32, u64, u32)> = c
        .query_row(
            "select blake3, dead, volume, offset, len from shards where pg = ?1 and chunk = ?2 and pos = ?3",
            params![h.pg, h.chunk, h.pos],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get::<_, i64>(1)? != 0,
                    r.get(2)?,
                    unsigned(r.get(3)?),
                    r.get(4)?,
                ))
            },
        )
        .optional()?;
    let Some((hash, false, at, offset, len)) = held else {
        return Ok(());
    };
    if hash != h.blake3 || len != h.len || (at == volume && offset == f.offset) {
        return Ok(());
    }
    let (old, size) = (
        signed(shard_needle_size(len)),
        signed(shard_needle_size(h.len)),
    );
    count(c, at, old.saturating_neg(), old)?;
    count(c, volume, size, size.saturating_neg())?;
    c.execute(
        "update shards set bucket = ?4, volume = ?5, offset = ?6, k = ?7, m = ?8, blocks = ?9, \
         epoch = ?10, written_at = ?11 where pg = ?1 and chunk = ?2 and pos = ?3",
        params![
            h.pg,
            h.chunk,
            h.pos,
            signed(h.bucket),
            volume,
            signed(f.offset),
            h.k,
            h.m,
            f.table,
            signed(h.epoch),
            h.written_at
        ],
    )?;
    Ok(())
}

/// What one needle does to the index. The rules decide by the index alone, never by when the
/// needle was written, so the writer and a rebuild agree.
fn apply_needle(c: &Connection, volume: u32, f: &Found) -> rusqlite::Result<Applied> {
    let h = &f.header;
    let size = signed(shard_needle_size(h.len));
    ensure_volume(c, volume)?;
    c.execute(
        "update volumes set bytes = max(bytes, ?2) where id = ?1",
        params![volume, signed(f.offset).saturating_add(size)],
    )?;
    let held: Option<([u8; 32], bool, u32, u32)> = c
        .query_row(
            "select blake3, dead, volume, len from shards where pg = ?1 and chunk = ?2 and pos = ?3",
            params![h.pg, h.chunk, h.pos],
            |r| Ok((r.get(0)?, r.get::<_, i64>(1)? != 0, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    if h.is_tombstone() {
        // the tombstone's own bytes are dead from the start
        count(c, volume, 0, size)?;
        return match held {
            Some((hash, false, at, len)) if hash == h.blake3 => {
                c.execute(
                    "update shards set dead = 1 where pg = ?1 and chunk = ?2 and pos = ?3",
                    params![h.pg, h.chunk, h.pos],
                )?;
                let killed = signed(shard_needle_size(len));
                count(c, at, killed.saturating_neg(), killed)?;
                change_digest(c, h.pg, &h.chunk, false)?;
                Ok(Applied::Killed)
            }
            _ => Ok(Applied::Nothing),
        };
    }
    if h.is_void() || !f.intact {
        count(c, volume, 0, size)?;
        return Ok(Applied::Broken);
    }
    match held {
        Some((hash, false, _, _)) => {
            count(c, volume, 0, size)?;
            Ok(if hash == h.blake3 {
                Applied::Duplicate
            } else {
                Applied::Conflict
            })
        }
        _ => {
            c.execute(
                "insert or replace into shards(pg, chunk, pos, bucket, volume, offset, len, \
                 k, m, blake3, blocks, epoch, written_at, dead) \
                 values(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, 0)",
                params![
                    h.pg,
                    h.chunk,
                    h.pos,
                    signed(h.bucket),
                    volume,
                    signed(f.offset),
                    h.len,
                    h.k,
                    h.m,
                    h.blake3,
                    f.table,
                    signed(h.epoch),
                    h.written_at
                ],
            )?;
            count(c, volume, size, 0)?;
            change_digest(c, h.pg, &h.chunk, true)?;
            Ok(Applied::Stored)
        }
    }
}

/// Renames a broken index to `<name>.broken-<unix time>` (one is kept: an older one is deleted)
/// and removes its WAL files, which belong to it.
fn move_aside(path: &Path) -> io::Result<()> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let prefix = format!("{name}.broken-");
    if let Some(dir) = path.parent() {
        for e in std::fs::read_dir(dir)?.flatten() {
            if e.file_name().to_string_lossy().starts_with(&prefix) {
                std::fs::remove_file(e.path())?;
            }
        }
    }
    crate::util::durable::rename_synced(
        path,
        &path.with_file_name(format!("{prefix}{}", crate::util::now())),
    )?;
    remove_wal(path)
}

/// Removes the index at `path` with its WAL files; files that are not there are fine.
pub fn remove(path: &Path) -> io::Result<()> {
    remove_file(path)?;
    remove_wal(path)
}

/// Removes the WAL files of the index at `path`, which belong to that file alone.
fn remove_wal(path: &Path) -> io::Result<()> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    for ext in ["-wal", "-shm"] {
        remove_file(&path.with_file_name(format!("{name}{ext}")))?;
    }
    Ok(())
}

fn remove_file(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// Whether `path` lies on a rotating disk (Linux, from sysfs); none where that cannot be told.
#[cfg(target_os = "linux")]
pub fn on_rotational(path: &Path) -> Option<bool> {
    let st = rustix::fs::stat(path).ok()?;
    // st_dev is a u64 or a c_ulong, depending on the target
    #[allow(clippy::useless_conversion)]
    let dev = rustix::fs::Dev::from(st.st_dev);
    let base = PathBuf::from(format!(
        "/sys/dev/block/{}:{}",
        rustix::fs::major(dev),
        rustix::fs::minor(dev)
    ));
    // a whole disk has its own queue; a partition's is its disk's
    for q in [
        base.join("queue/rotational"),
        base.join("../queue/rotational"),
    ] {
        if let Ok(s) = std::fs::read_to_string(&q) {
            return Some(s.trim() == "1");
        }
    }
    None
}

#[cfg(not(target_os = "linux"))]
pub fn on_rotational(_path: &Path) -> Option<bool> {
    None
}

#[cfg(test)]
#[path = "index_tests.rs"]
mod tests;
