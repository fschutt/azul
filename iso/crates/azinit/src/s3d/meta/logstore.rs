//! openraft's log storage (`raft.db` next to `meta.db`): vote, committed, purged, and the entries.
//! Kept in its own file so a state-machine snapshot can replace `meta.db` without touching the log.
//!
//! The log may live on two devices: the SSD and a mirror on one HDD. Every write goes to each copy
//! in its own synchronous transaction before openraft hears that it is saved, and every row
//! carries the BLAKE3 of its bytes. A read checks the sums; a bad row is taken from the other copy
//! and written back. Each copy counts its writes (`gen`): when the log opens, the copy with the
//! higher count holds the truth and the other one is rebuilt from it, so a lost SSD, or a mirror
//! that was left out for a while, loses nothing. A copy whose write fails is left out until the
//! next start, with an event, and the log goes on with the other one.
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

use std::io;
use std::ops::RangeBounds;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use openraft::storage::{LogFlushed, LogState, RaftLogReader, RaftLogStorage};
use openraft::{LogId, StorageError, StorageIOError, Vote};
use rusqlite::{params, Connection, OptionalExtension};

use azlin_proto::outcome::Read;

use crate::s3d::raft::TypeConfig;

type Entry = openraft::Entry<TypeConfig>;

/// `synchronous = full`: a vote or an entry openraft was told is saved must survive a power cut.
const SCHEMA: &str = r#"
pragma journal_mode = wal;
pragma synchronous = full;
create table if not exists kv(key text primary key, value blob not null, sum blob);
create table if not exists log(idx integer primary key, data blob not null, sum blob);
"#;

/// The write count's key in `kv`.
const GEN: &str = "gen";

/// One copy of the log.
struct LogCopy {
    /// `ssd` or `mirror`, for events and the status.
    name: &'static str,
    /// The file, for events and the status.
    path: PathBuf,
    /// The open database.
    conn: Connection,
    /// A write failed: the copy is left out until the next start.
    failed: bool,
}

/// The copies, the first one read first.
struct Copies {
    list: Vec<LogCopy>,
    /// When a copy left out is tried again ([`Copies::readmit`]), and the pause after that.
    retry: Option<(std::time::Instant, std::time::Duration)>,
}

/// The first pause before a copy left out is rebuilt and taken back; it doubles to
/// [`READMIT_MAX`] while the rebuild keeps failing.
const READMIT_FIRST: std::time::Duration = std::time::Duration::from_secs(10);
const READMIT_MAX: std::time::Duration = std::time::Duration::from_secs(600);

/// openraft's log store in `raft.db`, on one or two devices.
#[derive(Clone)]
pub struct LogStore {
    /// The copies. Calls run on tokio's blocking pool ([`LogStore::blocking`]), one at a time.
    copies: Arc<Mutex<Copies>>,
    /// Each copy's name and file, for [`LogStore::reopen`].
    paths: Arc<Vec<(&'static str, PathBuf)>>,
}

fn io_err<E: std::fmt::Display>(e: E) -> io::Error {
    io::Error::other(e.to_string())
}

fn bad_data(what: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what)
}

fn enc<T: serde::Serialize>(v: &T) -> io::Result<Vec<u8>> {
    postcard::to_allocvec(v).map_err(io_err)
}

fn dec<T: for<'a> serde::Deserialize<'a>>(b: &[u8]) -> io::Result<T> {
    postcard::from_bytes(b).map_err(io_err)
}

fn sum(data: &[u8]) -> Vec<u8> {
    blake3::hash(data).as_bytes().to_vec()
}

fn sql_idx(idx: u64) -> io::Result<i64> {
    i64::try_from(idx).map_err(io_err)
}

/// A row whose sum is missing (written before sums) or matches its bytes.
fn row_ok(data: &[u8], stored: Option<&[u8]>) -> bool {
    stored.is_none_or(|s| s == sum(data).as_slice())
}

/// A copy whose file cannot be read: the file (and its WAL) goes aside as
/// `raft.db.broken-<unix time>`, and a fresh copy at `path` is filled from `truth`.
fn rebuild_broken(
    name: &'static str,
    path: &Path,
    truth: &LogCopy,
    skip: &[i64],
) -> io::Result<LogCopy> {
    let file = path
        .file_name()
        .map(|f| f.to_string_lossy().to_string())
        .unwrap_or_else(|| "raft.db".into());
    let aside = path.with_file_name(format!("{file}.broken-{}", crate::util::now()));
    crate::util::durable::rename_synced(path, &aside)?;
    for ext in ["-wal", "-shm"] {
        let side = path.with_file_name(format!("{file}{ext}"));
        match std::fs::remove_file(&side) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    let fresh = open_copy(name, path)?;
    fresh.rebuild_from(truth, skip)?;
    Ok(fresh)
}

fn open_copy(name: &'static str, path: &Path) -> io::Result<LogCopy> {
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p)?;
    }
    let conn = crate::util::sqlite::open(path).map_err(io_err)?;
    conn.busy_timeout(std::time::Duration::from_secs(30))
        .map_err(io_err)?;
    conn.execute_batch(SCHEMA).map_err(io_err)?;
    for table in ["kv", "log"] {
        let cols: Vec<String> = {
            let mut st = conn
                .prepare(&format!("pragma table_info({table})"))
                .map_err(io_err)?;
            let rows = st
                .query_map([], |r| r.get::<_, String>(1))
                .map_err(io_err)?;
            rows.collect::<Result<_, _>>().map_err(io_err)?
        };
        if !cols.iter().any(|c| c == "sum") {
            conn.execute_batch(&format!("alter table {table} add column sum blob"))
                .map_err(io_err)?;
        }
    }
    Ok(LogCopy {
        name,
        path: path.to_path_buf(),
        conn,
        failed: false,
    })
}

/// What a copy holds when the log opens.
struct Survey {
    /// Its write count, or None when the count's own sum is bad.
    gen: Option<u64>,
    /// Entries whose bytes fail their sum.
    bad_rows: Vec<i64>,
    /// kv keys whose values fail their sum.
    bad_keys: Vec<String>,
}

impl LogCopy {
    /// Gives rows written before sums their sum, then looks at every row.
    fn survey(&self) -> io::Result<Survey> {
        self.conn.execute_batch("begin immediate").map_err(io_err)?;
        let res = (|| -> io::Result<Survey> {
            let mut bad_rows = Vec::new();
            let mut fill: Vec<(i64, Vec<u8>)> = Vec::new();
            {
                let mut st = self
                    .conn
                    .prepare("select idx, data, sum from log order by idx")
                    .map_err(io_err)?;
                let mut rows = st.query([]).map_err(io_err)?;
                while let Some(r) = rows.next().map_err(io_err)? {
                    let idx: i64 = r.get(0).map_err(io_err)?;
                    let data: Vec<u8> = r.get(1).map_err(io_err)?;
                    let s: Option<Vec<u8>> = r.get(2).map_err(io_err)?;
                    match s {
                        None => fill.push((idx, sum(&data))),
                        Some(s) if s != sum(&data) => bad_rows.push(idx),
                        Some(_) => {}
                    }
                }
            }
            for (idx, s) in fill {
                self.conn
                    .execute("update log set sum=?1 where idx=?2", params![s, idx])
                    .map_err(io_err)?;
            }
            let mut bad_keys = Vec::new();
            let kv: Vec<(String, Vec<u8>, Option<Vec<u8>>)> = {
                let mut st = self
                    .conn
                    .prepare("select key, value, sum from kv")
                    .map_err(io_err)?;
                let rows = st
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                    .map_err(io_err)?;
                rows.collect::<Result<_, _>>().map_err(io_err)?
            };
            let mut gen = Some(0);
            for (key, value, s) in kv {
                match s {
                    None => {
                        self.conn
                            .execute(
                                "update kv set sum=?1 where key=?2",
                                params![sum(&value), key],
                            )
                            .map_err(io_err)?;
                    }
                    Some(s) if s != sum(&value) => {
                        if key == GEN {
                            gen = None;
                        }
                        bad_keys.push(key);
                        continue;
                    }
                    Some(_) => {}
                }
                if key == GEN {
                    gen = dec::<u64>(&value).ok();
                }
            }
            Ok(Survey {
                gen,
                bad_rows,
                bad_keys,
            })
        })();
        let end = if res.is_ok() { "commit" } else { "rollback" };
        self.conn.execute_batch(end).map_err(io_err)?;
        res
    }

    /// One write, with the write count raised in the same transaction.
    fn write(&self, op: &dyn Fn(&Connection) -> io::Result<()>) -> io::Result<()> {
        let tx = self.conn.unchecked_transaction().map_err(io_err)?;
        op(&tx)?;
        let gen: u64 = tx
            .query_row("select value from kv where key=?1", params![GEN], |r| {
                r.get::<_, Vec<u8>>(0)
            })
            .optional()
            .map_err(io_err)?
            .and_then(|b| dec::<u64>(&b).ok())
            .unwrap_or(0);
        put_kv(&tx, GEN, &enc(&gen.saturating_add(1))?)?;
        tx.commit().map_err(io_err)
    }

    fn rows(&self, start: i64, end: i64) -> io::Result<Vec<(i64, Vec<u8>, Option<Vec<u8>>)>> {
        let mut st = self
            .conn
            .prepare("select idx, data, sum from log where idx >= ?1 and idx < ?2 order by idx")
            .map_err(io_err)?;
        let rows = st
            .query_map(params![start, end], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .map_err(io_err)?;
        rows.collect::<Result<_, _>>().map_err(io_err)
    }

    fn kv(&self, key: &str) -> io::Result<Option<(Vec<u8>, Option<Vec<u8>>)>> {
        self.conn
            .query_row(
                "select value, sum from kv where key=?1",
                params![key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(io_err)
    }

    /// Writes rows back as they are (a repair: no new write count).
    fn put_rows(&self, rows: &[(i64, Vec<u8>)]) -> io::Result<()> {
        let tx = self.conn.unchecked_transaction().map_err(io_err)?;
        for (idx, data) in rows {
            tx.execute(
                "insert or replace into log(idx, data, sum) values(?1, ?2, ?3)",
                params![idx, data, sum(data)],
            )
            .map_err(io_err)?;
        }
        tx.commit().map_err(io_err)
    }

    /// Replaces everything in this copy with `from`'s good rows, its kv and its write count.
    fn rebuild_from(&self, from: &LogCopy, skip: &[i64]) -> io::Result<()> {
        let tx = self.conn.unchecked_transaction().map_err(io_err)?;
        tx.execute_batch("delete from log; delete from kv;")
            .map_err(io_err)?;
        {
            let mut st = from
                .conn
                .prepare("select idx, data from log order by idx")
                .map_err(io_err)?;
            let mut rows = st.query([]).map_err(io_err)?;
            while let Some(r) = rows.next().map_err(io_err)? {
                let idx: i64 = r.get(0).map_err(io_err)?;
                if skip.contains(&idx) {
                    continue;
                }
                let data: Vec<u8> = r.get(1).map_err(io_err)?;
                tx.execute(
                    "insert into log(idx, data, sum) values(?1, ?2, ?3)",
                    params![idx, data, sum(&data)],
                )
                .map_err(io_err)?;
            }
        }
        {
            let mut st = from
                .conn
                .prepare("select key, value, sum from kv")
                .map_err(io_err)?;
            let rows = st
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, Vec<u8>>(1)?,
                        r.get::<_, Option<Vec<u8>>>(2)?,
                    ))
                })
                .map_err(io_err)?;
            for row in rows {
                let (key, value, s) = row.map_err(io_err)?;
                if row_ok(&value, s.as_deref()) {
                    put_kv(&tx, &key, &value)?;
                }
            }
        }
        tx.commit().map_err(io_err)
    }
}

fn put_kv(c: &Connection, key: &str, value: &[u8]) -> io::Result<()> {
    c.execute(
        "insert or replace into kv(key, value, sum) values(?1, ?2, ?3)",
        params![key, value, sum(value)],
    )
    .map_err(io_err)?;
    Ok(())
}

impl Copies {
    /// Opens the copies and makes them agree: the copy with the most writes is the truth.
    fn open(paths: Vec<(&'static str, &Path)>) -> io::Result<Copies> {
        let mut list = Vec::new();
        let mut surveys = Vec::new();
        let mut errors = Vec::new();
        // copies that do not open or cannot be read through (SQLite's own pages damaged): built
        // anew from the truth below
        let mut broken: Vec<(&'static str, &Path)> = Vec::new();
        for (name, path) in paths {
            match open_copy(name, path).and_then(|c| c.survey().map(|s| (c, s))) {
                Ok((c, s)) => {
                    list.push(c);
                    surveys.push(s);
                }
                Err(e) => {
                    crate::event!(
                        log::Level::Error,
                        "meta_corrupt",
                        "the Raft log copy {name} at {} cannot be read: {e}; it is built anew from the other copy",
                        path.display()
                    );
                    errors.push(format!("{name}: {e}"));
                    broken.push((name, path));
                }
            }
        }
        if list.is_empty() {
            return Err(io_err(format!(
                "no Raft log copy opens: {}",
                errors.join("; ")
            )));
        }
        // the truth: the highest write count with a sound count, the first copy on a tie
        let mut best: Option<(usize, u64)> = None;
        for (i, s) in surveys.iter().enumerate() {
            if let Some(g) = s.gen {
                if best.is_none_or(|(_, b)| g > b) {
                    best = Some((i, g));
                }
            }
        }
        let Some((truth, truth_gen)) = best else {
            return Err(bad_data(
                "no Raft log copy has a sound write count: restore meta from a snapshot".into(),
            ));
        };
        for (i, s) in surveys.iter().enumerate() {
            if i == truth {
                continue;
            }
            let (Some(c), Some(t), Some(ts)) = (list.get(i), list.get(truth), surveys.get(truth))
            else {
                continue;
            };
            if s.gen == Some(truth_gen) {
                // the same history: each side's bad rows come from the other
                repair_pair(t, &ts.bad_rows, c)?;
                repair_pair(c, &s.bad_rows, t)?;
                repair_keys(t, &ts.bad_keys, c)?;
                repair_keys(c, &s.bad_keys, t)?;
            } else {
                crate::event!(
                    log::Level::Warn,
                    "meta_restored",
                    "the Raft log copy {} at {} missed writes ({:?} of {truth_gen}); rebuilt from {}",
                    c.name,
                    c.path.display(),
                    s.gen,
                    t.name
                );
                c.rebuild_from(t, &ts.bad_rows)?;
            }
        }
        for (name, path) in broken {
            let (Some(t), Some(ts)) = (list.get(truth), surveys.get(truth)) else {
                break;
            };
            match rebuild_broken(name, path, t, &ts.bad_rows) {
                Ok(c) => {
                    crate::event!(
                        log::Level::Warn,
                        "meta_restored",
                        "the Raft log copy {name} at {} was unreadable; built anew from {} (the broken file kept aside)",
                        path.display(),
                        t.name
                    );
                    list.push(c);
                }
                Err(e) => crate::event!(
                    log::Level::Error,
                    "meta_corrupt",
                    "the Raft log copy {name} at {} could not be built anew: {e}; the log goes on without it",
                    path.display()
                ),
            }
        }
        if let Some(ts) = surveys.get(truth) {
            if !ts.bad_rows.is_empty() || !ts.bad_keys.is_empty() {
                // rows the other copies could not mend stay bad: reads of them fail rather than
                // return wrong bytes
                let still = Copies::still_bad(&list, truth, ts)?;
                if !still.is_empty() {
                    crate::event!(
                        log::Level::Error,
                        "meta_corrupt",
                        "the Raft log has {} entries no copy holds intact (first {:?}): restore meta from the newest verified snapshot",
                        still.len(),
                        still.first()
                    );
                }
            }
        }
        Ok(Copies { list, retry: None })
    }

    /// The truth copy's rows that are still bad after the repairs.
    fn still_bad(list: &[LogCopy], truth: usize, s: &Survey) -> io::Result<Vec<i64>> {
        let Some(t) = list.get(truth) else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        for idx in &s.bad_rows {
            let rows = t.rows(*idx, idx.saturating_add(1))?;
            if rows.iter().any(|(_, data, s)| !row_ok(data, s.as_deref())) {
                out.push(*idx);
            }
        }
        Ok(out)
    }

    /// The healthy copies, in read order.
    fn healthy(&self) -> impl Iterator<Item = &LogCopy> {
        self.list.iter().filter(|c| !c.failed)
    }

    /// Takes back a copy left out after a failed write once its device works again (R28): it
    /// is rebuilt from a healthy copy (rows, keys, write count) and written to again. Tried
    /// [`READMIT_FIRST`] after the failure, then at doubling pauses; until then the log goes on
    /// with the other copy, and a start would take the copy with the higher write count.
    fn readmit(&mut self) {
        let now = std::time::Instant::now();
        let pause = match self.retry {
            Some((at, _)) if now < at => return,
            Some((_, pause)) => pause,
            None => return,
        };
        let Some(truth) = self.list.iter().position(|c| !c.failed) else {
            return;
        };
        let mut left = false;
        for i in 0..self.list.len() {
            let (Some(c), Some(t)) = (self.list.get(i), self.list.get(truth)) else {
                continue;
            };
            if !c.failed {
                continue;
            }
            match c.rebuild_from(t, &[]) {
                Ok(()) => {
                    crate::event!(
                        log::Level::Warn,
                        "meta_restored",
                        "the Raft log copy {} at {} works again: rebuilt from {} and written to again",
                        c.name,
                        c.path.display(),
                        t.name
                    );
                    if let Some(c) = self.list.get_mut(i) {
                        c.failed = false;
                    }
                }
                Err(e) => {
                    log::warn!(target: "azlin::raft", "the Raft log copy {} at {} is still left out: {e}", c.name, c.path.display());
                    left = true;
                }
            }
        }
        self.retry = left.then(|| (now + pause, (pause * 2).min(READMIT_MAX)));
    }

    /// One write to every healthy copy. A copy that fails is left out with an event, and taken
    /// back once its device works again ([`Copies::readmit`]); the write fails only when no copy
    /// took it.
    fn write(&mut self, op: &dyn Fn(&Connection) -> io::Result<()>) -> io::Result<()> {
        self.readmit();
        let mut took = 0usize;
        let mut last = None;
        let mut left_out = false;
        for c in self.list.iter_mut().filter(|c| !c.failed) {
            match c.write(op) {
                Ok(()) => took += 1,
                Err(e) => {
                    c.failed = true;
                    left_out = true;
                    crate::event!(
                        log::Level::Error,
                        "meta_corrupt",
                        "the Raft log copy {} at {} failed a write: {e}; it is left out until it can be rebuilt from the other copy",
                        c.name,
                        c.path.display()
                    );
                    last = Some(e);
                }
            }
        }
        if left_out && self.retry.is_none() {
            self.retry = Some((std::time::Instant::now() + READMIT_FIRST, READMIT_FIRST));
        }
        if took == 0 {
            return Err(last.unwrap_or_else(|| io_err("no Raft log copy is left")));
        }
        Ok(())
    }

    /// Entries `start..end`: from the first copy whose rows all check out. Rows that failed on an
    /// earlier copy are written back there from the good one.
    fn read(&self, start: i64, end: i64) -> io::Result<Vec<(i64, Vec<u8>)>> {
        let mut broken: Vec<&LogCopy> = Vec::new();
        let mut last = None;
        for c in self.healthy() {
            let rows = c.rows(start, end)?;
            if rows.iter().all(|(_, d, s)| row_ok(d, s.as_deref())) {
                let good: Vec<(i64, Vec<u8>)> = rows.into_iter().map(|(i, d, _)| (i, d)).collect();
                for b in broken {
                    match b.put_rows(&good) {
                        Ok(()) => crate::event!(
                            log::Level::Warn,
                            "meta_restored",
                            "Raft log entries {start}..{end} on {} failed their sums; written back from {}",
                            b.name,
                            c.name
                        ),
                        Err(e) => crate::event!(
                            log::Level::Error,
                            "meta_corrupt",
                            "Raft log entries {start}..{end} on {} failed their sums and could not be written back: {e}",
                            b.name
                        ),
                    }
                }
                return Ok(good);
            }
            let bad = rows
                .iter()
                .find(|(_, d, s)| !row_ok(d, s.as_deref()))
                .map(|(i, _, _)| *i);
            crate::event!(
                log::Level::Error,
                "meta_corrupt",
                "Raft log entry {bad:?} on {} at {} fails its sum",
                c.name,
                c.path.display()
            );
            last = Some(bad_data(format!(
                "Raft log entry {bad:?} fails its sum on every copy"
            )));
            broken.push(c);
        }
        Err(last.unwrap_or_else(|| io_err("no Raft log copy is left")))
    }

    /// A kv value from the first copy where it checks out (written back where it did not).
    fn kv(&self, key: &str) -> io::Result<Option<Vec<u8>>> {
        let mut broken: Vec<&LogCopy> = Vec::new();
        let mut last = None;
        for c in self.healthy() {
            match c.kv(key)? {
                None => return Ok(None),
                Some((value, s)) if row_ok(&value, s.as_deref()) => {
                    for b in broken {
                        if let Err(e) = put_kv(&b.conn, key, &value) {
                            crate::event!(
                                log::Level::Error,
                                "meta_corrupt",
                                "Raft {key} on {} could not be written back: {e}",
                                b.name
                            );
                        }
                    }
                    return Ok(Some(value));
                }
                Some(_) => {
                    crate::event!(
                        log::Level::Error,
                        "meta_corrupt",
                        "Raft {key} on {} fails its sum",
                        c.name
                    );
                    last = Some(bad_data(format!("Raft {key} fails its sum on every copy")));
                    broken.push(c);
                }
            }
        }
        match last {
            Some(e) => Err(e),
            None => Ok(None),
        }
    }

    fn status(&self) -> serde_json::Value {
        let copies: Vec<serde_json::Value> = self
            .list
            .iter()
            .map(|c| {
                let gen = c
                    .kv(GEN)
                    .ok()
                    .flatten()
                    .and_then(|(v, _)| dec::<u64>(&v).ok());
                let entries: Option<i64> = c
                    .conn
                    .query_row("select count(*) from log", [], |r| r.get(0))
                    .ok();
                serde_json::json!({
                    "name": c.name,
                    "path": c.path,
                    "failed": c.failed,
                    "writes": gen,
                    "entries": entries,
                })
            })
            .collect();
        serde_json::json!({ "copies": copies })
    }
}

/// Says that `what` (some entries, some keys) of the copy `c` failed their sums: the device
/// returned damaged data, which pages (`meta_corrupt`) even when the other copy mends it
/// (`meta_restored` follows then).
fn report_bad(c: &LogCopy, what: &str) {
    crate::event!(
        log::Level::Error,
        "meta_corrupt",
        "Raft log {what} on the copy {} at {} failed their sums",
        c.name,
        c.path.display()
    );
}

/// Writes `bad` rows of `to` from `from` where `from` holds them intact.
fn repair_pair(to: &LogCopy, bad: &[i64], from: &LogCopy) -> io::Result<()> {
    if !bad.is_empty() {
        report_bad(to, &format!("{} entries", bad.len()));
    }
    let mut fixed = Vec::new();
    for idx in bad {
        for (i, data, s) in from.rows(*idx, idx.saturating_add(1))? {
            if row_ok(&data, s.as_deref()) {
                fixed.push((i, data));
            }
        }
    }
    if !fixed.is_empty() {
        to.put_rows(&fixed)?;
        crate::event!(
            log::Level::Warn,
            "meta_restored",
            "{} Raft log entries on {} failed their sums; written back from {}",
            fixed.len(),
            to.name,
            from.name
        );
    }
    Ok(())
}

/// Writes `bad` kv keys of `to` from `from` where `from` holds them intact.
fn repair_keys(to: &LogCopy, bad: &[String], from: &LogCopy) -> io::Result<()> {
    if !bad.is_empty() {
        report_bad(to, &format!("{} keys", bad.len()));
    }
    for key in bad {
        if let Some((value, s)) = from.kv(key)? {
            if row_ok(&value, s.as_deref()) {
                put_kv(&to.conn, key, &value)?;
            }
        }
    }
    Ok(())
}

impl LogStore {
    /// The log in one file (tests, and nodes without a second device).
    pub fn open(path: &Path) -> io::Result<LogStore> {
        LogStore::open_mirrored(path, None)
    }

    /// The log on the SSD (`primary`) and, when given, a mirror on another device.
    pub fn open_mirrored(primary: &Path, mirror: Option<&Path>) -> io::Result<LogStore> {
        let mut paths = vec![("ssd", primary.to_path_buf())];
        if let Some(m) = mirror {
            paths.push(("mirror", m.to_path_buf()));
        }
        let copies = Copies::open(paths.iter().map(|(n, p)| (*n, p.as_path())).collect())?;
        Ok(LogStore {
            copies: Arc::new(Mutex::new(copies)),
            paths: Arc::new(paths),
        })
    }

    /// Opens the copies again, as a start does: a copy left out after a failed write (its disk
    /// was full, a hiccup) comes back, rebuilt from the other one when it missed writes. Runs
    /// before a new Raft core starts in place of a stopped one. On an error the copies stay as
    /// they were.
    pub fn reopen(&self) -> io::Result<()> {
        let mut copies = self.lock();
        let fresh = Copies::open(self.paths.iter().map(|(n, p)| (*n, p.as_path())).collect())?;
        *copies = fresh;
        Ok(())
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Copies> {
        self.copies.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Stores entries `(index, encoded entry)` on every copy.
    pub fn append_rows(&self, rows: Vec<(u64, Vec<u8>)>) -> io::Result<()> {
        let rows: Vec<(i64, Vec<u8>)> = rows
            .into_iter()
            .map(|(i, d)| Ok((sql_idx(i)?, d)))
            .collect::<io::Result<_>>()?;
        self.lock().write(&|c| {
            for (idx, data) in &rows {
                c.execute(
                    "insert or replace into log(idx, data, sum) values(?1, ?2, ?3)",
                    params![idx, data, sum(data)],
                )
                .map_err(io_err)?;
            }
            Ok(())
        })
    }

    /// Entries `start..end` as stored, checked against their sums.
    pub fn read_rows(&self, start: u64, end: u64) -> io::Result<Vec<(u64, Vec<u8>)>> {
        let start = i64::try_from(start).unwrap_or(i64::MAX);
        let end = i64::try_from(end).unwrap_or(i64::MAX);
        let rows = self.lock().read(start, end)?;
        Ok(rows
            .into_iter()
            .map(|(i, d)| (i.max(0) as u64, d))
            .collect())
    }

    pub fn set_kv(&self, key: &str, value: &[u8]) -> io::Result<()> {
        self.lock().write(&|c| put_kv(c, key, value))
    }

    pub fn get_kv(&self, key: &str) -> io::Result<Option<Vec<u8>>> {
        self.lock().kv(key)
    }

    /// The last log index the log was purged up to (entries up to it are only in snapshots);
    /// absent when it never was. Failed when it does not read or decode, never absent: "never
    /// purged" keeps a meta.db that is behind the log and calls an empty start a restore.
    pub fn purged_index(&self) -> Read<u64> {
        Read::lookup(self.get_kv("purged"))
            .and_then(|b| Read::total(dec::<LogId<u64>>(&b)).map(|l| l.index))
    }

    /// The copies for `/admin/status`: where each is, whether it was left out, its write count.
    pub fn status(&self) -> serde_json::Value {
        self.lock().status()
    }

    fn kv_get<T: for<'a> serde::Deserialize<'a>>(c: &Copies, key: &str) -> io::Result<Option<T>> {
        c.kv(key)?.map(|b| dec(&b)).transpose()
    }

    async fn blocking<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Copies) -> io::Result<T> + Send + 'static,
    ) -> io::Result<T> {
        let copies = self.copies.clone();
        tokio::task::spawn_blocking(move || {
            let mut c = copies.lock().unwrap_or_else(|p| p.into_inner());
            f(&mut c)
        })
        .await
        .map_err(io_err)?
    }
}

/// A log range as SQLite integers, saturated. A plain `u64::MAX as i64` would be -1 and match
/// nothing.
pub fn index_range<RB: RangeBounds<u64>>(range: &RB) -> (i64, i64) {
    let sat = |v: u64| i64::try_from(v).unwrap_or(i64::MAX);
    let start = match range.start_bound() {
        std::ops::Bound::Included(s) => sat(*s),
        std::ops::Bound::Excluded(s) => sat(*s).saturating_add(1),
        std::ops::Bound::Unbounded => 0,
    };
    let end = match range.end_bound() {
        std::ops::Bound::Included(e) => sat(*e).saturating_add(1),
        std::ops::Bound::Excluded(e) => sat(*e),
        std::ops::Bound::Unbounded => i64::MAX,
    };
    (start, end)
}

fn read_entries(c: &Copies, start: i64, end: i64) -> io::Result<Vec<Entry>> {
    c.read(start, end)?
        .into_iter()
        .map(|(_, d)| dec(&d))
        .collect()
}

impl RaftLogReader<TypeConfig> for LogStore {
    async fn try_get_log_entries<RB: RangeBounds<u64> + Clone + std::fmt::Debug + Send>(
        &mut self,
        range: RB,
    ) -> Result<Vec<Entry>, StorageError<u64>> {
        let (start, end) = index_range(&range);
        self.blocking(move |c| read_entries(c, start, end))
            .await
            .map_err(|e| StorageIOError::read_logs(&e).into())
    }
}

impl RaftLogStorage<TypeConfig> for LogStore {
    type LogReader = Self;

    async fn get_log_state(&mut self) -> Result<LogState<TypeConfig>, StorageError<u64>> {
        self.blocking(|c| {
            let last_purged: Option<LogId<u64>> = LogStore::kv_get(c, "purged")?;
            let last_idx: Option<i64> = c
                .healthy()
                .next()
                .ok_or_else(|| io_err("no Raft log copy is left"))?
                .conn
                .query_row("select max(idx) from log", [], |r| r.get(0))
                .map_err(io_err)?;
            let last_log_id = match last_idx {
                Some(i) => read_entries(c, i, i.saturating_add(1))?
                    .into_iter()
                    .next()
                    .map(|e| e.log_id)
                    .or(last_purged),
                None => last_purged,
            };
            Ok(LogState {
                last_purged_log_id: last_purged,
                last_log_id,
            })
        })
        .await
        .map_err(|e| StorageIOError::read_logs(&e).into())
    }

    async fn get_log_reader(&mut self) -> Self::LogReader {
        self.clone()
    }

    async fn save_vote(&mut self, vote: &Vote<u64>) -> Result<(), StorageError<u64>> {
        let v = *vote;
        self.blocking(move |c| {
            let b = enc(&v)?;
            c.write(&|conn| put_kv(conn, "vote", &b))
        })
        .await
        .map_err(|e| StorageIOError::write_vote(&e).into())
    }

    async fn read_vote(&mut self) -> Result<Option<Vote<u64>>, StorageError<u64>> {
        self.blocking(|c| LogStore::kv_get(c, "vote"))
            .await
            .map_err(|e| StorageIOError::read_vote(&e).into())
    }

    async fn save_committed(
        &mut self,
        committed: Option<LogId<u64>>,
    ) -> Result<(), StorageError<u64>> {
        self.blocking(move |c| {
            let b = enc(&committed)?;
            c.write(&|conn| put_kv(conn, "committed", &b))
        })
        .await
        .map_err(|e| StorageIOError::write(&e).into())
    }

    async fn read_committed(&mut self) -> Result<Option<LogId<u64>>, StorageError<u64>> {
        self.blocking(|c| Ok(LogStore::kv_get::<Option<LogId<u64>>>(c, "committed")?.flatten()))
            .await
            .map_err(|e| StorageIOError::read(&e).into())
    }

    async fn append<I>(
        &mut self,
        entries: I,
        callback: LogFlushed<TypeConfig>,
    ) -> Result<(), StorageError<u64>>
    where
        I: IntoIterator<Item = Entry> + Send,
        I::IntoIter: Send,
    {
        let rows: io::Result<Vec<(i64, Vec<u8>)>> = entries
            .into_iter()
            .map(|e| Ok((sql_idx(e.log_id.index)?, enc(&e)?)))
            .collect();
        let res = self
            .blocking(move |c| {
                let rows = rows?;
                c.write(&|conn| {
                    for (idx, data) in &rows {
                        conn.execute(
                            "insert or replace into log(idx, data, sum) values(?1, ?2, ?3)",
                            params![idx, data, sum(data)],
                        )
                        .map_err(io_err)?;
                    }
                    Ok(())
                })
            })
            .await;
        match res {
            Ok(()) => {
                callback.log_io_completed(Ok(()));
                Ok(())
            }
            Err(e) => {
                callback.log_io_completed(Err(io::Error::other(e.to_string())));
                Err(StorageIOError::write_logs(&e).into())
            }
        }
    }

    async fn truncate(&mut self, log_id: LogId<u64>) -> Result<(), StorageError<u64>> {
        let idx = i64::try_from(log_id.index).unwrap_or(i64::MAX);
        self.blocking(move |c| {
            c.write(&|conn| {
                conn.execute("delete from log where idx >= ?1", params![idx])
                    .map_err(io_err)?;
                Ok(())
            })
        })
        .await
        .map_err(|e| StorageIOError::write_logs(&e).into())
    }

    async fn purge(&mut self, log_id: LogId<u64>) -> Result<(), StorageError<u64>> {
        let idx = i64::try_from(log_id.index).unwrap_or(i64::MAX);
        self.blocking(move |c| {
            // the purged marker and the deletion in one transaction per copy, so a crash cannot
            // leave one without the other
            let b = enc(&log_id)?;
            c.write(&|conn| {
                put_kv(conn, "purged", &b)?;
                conn.execute("delete from log where idx <= ?1", params![idx])
                    .map_err(io_err)?;
                Ok(())
            })
        })
        .await
        .map_err(|e| StorageIOError::write_logs(&e).into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(from: u64, to: u64) -> Vec<(u64, Vec<u8>)> {
        (from..to)
            .map(|i| (i, format!("entry {i}").into_bytes()))
            .collect()
    }

    fn raw(path: &Path) -> Connection {
        Connection::open(path).unwrap()
    }

    fn files(dir: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
        (dir.join("ssd/raft.db"), dir.join("hdd/raft.db"))
    }

    /// The raft log and its mirror lie on disks that can vanish: no `-shm` file mapped from
    /// either, the WAL index stays in the process's memory.
    #[test]
    fn the_log_keeps_its_wal_index_in_the_process_memory() {
        let dir = tempfile::tempdir().unwrap();
        let (p, m) = files(dir.path());
        let log = LogStore::open_mirrored(&p, Some(&m)).unwrap();
        log.append_rows(rows(1, 3)).unwrap();
        for f in [&p, &m] {
            let shm = f.with_file_name("raft.db-shm");
            assert!(!shm.exists(), "{}", shm.display());
        }
    }

    #[test]
    fn a_mirrored_log_writes_every_entry_and_the_vote_to_both_devices_with_their_sums() {
        let dir = tempfile::tempdir().unwrap();
        let (p, m) = files(dir.path());
        let log = LogStore::open_mirrored(&p, Some(&m)).unwrap();
        log.append_rows(rows(1, 6)).unwrap();
        log.set_kv("vote", b"v1").unwrap();
        for f in [&p, &m] {
            let c = raw(f);
            let n: i64 = c
                .query_row("select count(*) from log where sum is not null", [], |r| {
                    r.get(0)
                })
                .unwrap();
            assert_eq!(n, 5, "{}", f.display());
            let vote: Vec<u8> = c
                .query_row("select value from kv where key='vote'", [], |r| r.get(0))
                .unwrap();
            assert_eq!(vote, b"v1");
        }
        assert_eq!(log.read_rows(1, 6).unwrap(), rows(1, 6));
    }

    #[test]
    fn an_entry_corrupted_on_the_ssd_is_read_from_the_mirror_and_repaired() {
        let dir = tempfile::tempdir().unwrap();
        let (p, m) = files(dir.path());
        let log = LogStore::open_mirrored(&p, Some(&m)).unwrap();
        log.append_rows(rows(1, 6)).unwrap();
        raw(&p)
            .execute("update log set data = x'00ff' where idx = 3", [])
            .unwrap();
        assert_eq!(log.read_rows(1, 6).unwrap(), rows(1, 6));
        let fixed: Vec<u8> = raw(&p)
            .query_row("select data from log where idx = 3", [], |r| r.get(0))
            .unwrap();
        assert_eq!(
            fixed, b"entry 3",
            "the bad row was written back from the mirror"
        );
    }

    #[test]
    fn an_entry_corrupted_on_both_devices_is_an_error_never_a_wrong_answer() {
        let dir = tempfile::tempdir().unwrap();
        let (p, m) = files(dir.path());
        let log = LogStore::open_mirrored(&p, Some(&m)).unwrap();
        log.append_rows(rows(1, 4)).unwrap();
        for f in [&p, &m] {
            raw(f)
                .execute("update log set data = x'00' where idx = 2", [])
                .unwrap();
        }
        let e = log.read_rows(1, 4).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::InvalidData);
    }

    #[test]
    fn a_vote_corrupted_on_the_ssd_comes_from_the_mirror() {
        let dir = tempfile::tempdir().unwrap();
        let (p, m) = files(dir.path());
        let log = LogStore::open_mirrored(&p, Some(&m)).unwrap();
        log.set_kv("vote", b"term 7").unwrap();
        raw(&p)
            .execute("update kv set value = x'01' where key = 'vote'", [])
            .unwrap();
        assert_eq!(log.get_kv("vote").unwrap(), Some(b"term 7".to_vec()));
    }

    #[test]
    fn a_copy_that_missed_writes_is_rebuilt_from_the_newer_one_when_the_log_opens() {
        let dir = tempfile::tempdir().unwrap();
        let (p, m) = files(dir.path());
        {
            let log = LogStore::open_mirrored(&p, Some(&m)).unwrap();
            log.append_rows(rows(1, 9)).unwrap();
        }
        // the mirror as it was before the last writes: fewer rows, an older write count
        {
            let c = raw(&m);
            c.execute("delete from log where idx > 4", []).unwrap();
            c.execute("update kv set value = x'00' where key = 'gen'", [])
                .unwrap();
            c.execute("update kv set sum = null where key = 'gen'", [])
                .unwrap();
        }
        let log = LogStore::open_mirrored(&p, Some(&m)).unwrap();
        assert_eq!(log.read_rows(1, 9).unwrap(), rows(1, 9));
        let n: i64 = raw(&m)
            .query_row("select count(*) from log", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 8, "the mirror holds every entry again");
    }

    /// A copy's entries, read from its file.
    fn table(path: &Path) -> Vec<(u64, Vec<u8>)> {
        let c = raw(path);
        let mut st = c.prepare("select idx, data from log order by idx").unwrap();
        let it = st
            .query_map([], |r| {
                let idx: i64 = r.get(0)?;
                Ok((u64::try_from(idx).unwrap(), r.get::<_, Vec<u8>>(1)?))
            })
            .unwrap();
        it.collect::<Result<_, _>>().unwrap()
    }

    /// A copy's write count, read from its file.
    fn write_count(path: &Path) -> u64 {
        let b: Vec<u8> = raw(path)
            .query_row("select value from kv where key = 'gen'", [], |r| r.get(0))
            .unwrap();
        dec(&b).unwrap()
    }

    /// The copy that missed writes is the longer one: a new leader overwrote entries 5.. while
    /// the other copy was left out, so that one still holds 1..9 of the old term. The write
    /// count decides, not the length nor the order of the copies: after the reopen both copies
    /// hold the newer copy's rows, and no entry the truncate removed.
    #[tokio::test]
    async fn a_copy_that_missed_a_truncate_is_rebuilt_without_the_truncated_entries() {
        let new_term = |from: u64, to: u64| -> Vec<(u64, Vec<u8>)> {
            (from..to)
                .map(|i| (i, format!("term 2 entry {i}").into_bytes()))
                .collect()
        };
        let mut truth = rows(1, 5);
        truth.extend(new_term(5, 8));
        for stale_is_mirror in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let (p, m) = files(dir.path());
            {
                let log = LogStore::open_mirrored(&p, Some(&m)).unwrap();
                log.append_rows(rows(1, 10)).unwrap();
            }
            let (fresh, stale) = if stale_is_mirror { (&p, &m) } else { (&m, &p) };
            // one copy alone takes the truncate at 5 and the new term's 5..7
            {
                let mut one = LogStore::open(fresh).unwrap();
                one.truncate(LogId::new(openraft::CommittedLeaderId::new(1, 1), 5))
                    .await
                    .unwrap();
                one.append_rows(new_term(5, 8)).unwrap();
            }
            assert_eq!(table(fresh), truth);
            assert_eq!(
                table(stale),
                rows(1, 10),
                "the stale copy is the longer one"
            );
            assert!(
                write_count(fresh) > write_count(stale),
                "{} vs {}",
                write_count(fresh),
                write_count(stale)
            );
            let log = LogStore::open_mirrored(&p, Some(&m)).unwrap();
            assert_eq!(
                log.read_rows(1, 20).unwrap(),
                truth,
                "stale {}",
                stale.display()
            );
            drop(log);
            for f in [&p, &m] {
                assert_eq!(
                    table(f),
                    truth,
                    "{}: the new term's rows, no idx 8 or 9",
                    f.display()
                );
            }
        }
    }

    #[test]
    fn losing_the_ssd_loses_no_entry() {
        let dir = tempfile::tempdir().unwrap();
        let (p, m) = files(dir.path());
        {
            let log = LogStore::open_mirrored(&p, Some(&m)).unwrap();
            log.append_rows(rows(1, 7)).unwrap();
            log.set_kv("vote", b"v").unwrap();
        }
        std::fs::remove_dir_all(p.parent().unwrap()).unwrap();
        let log = LogStore::open_mirrored(&p, Some(&m)).unwrap();
        assert_eq!(log.read_rows(1, 7).unwrap(), rows(1, 7));
        assert_eq!(log.get_kv("vote").unwrap(), Some(b"v".to_vec()));
        assert!(p.exists(), "the SSD's copy is rebuilt from the mirror");
    }

    /// Bytes overwritten in the SSD copy's SQLite file (not one row: the file's own pages) make
    /// it unreadable. The node starts on the mirror and builds a new SSD copy from it; the broken
    /// file is kept aside.
    #[test]
    fn a_copy_whose_file_is_malformed_is_rebuilt_from_the_other_when_the_log_opens() {
        use std::io::{Seek, SeekFrom, Write};
        let dir = tempfile::tempdir().unwrap();
        let (p, m) = files(dir.path());
        {
            let log = LogStore::open_mirrored(&p, Some(&m)).unwrap();
            log.append_rows(rows(1, 40)).unwrap();
            log.set_kv("vote", b"v1").unwrap();
        }
        let len = std::fs::metadata(&p).unwrap().len();
        let mut f = std::fs::OpenOptions::new().write(true).open(&p).unwrap();
        for at in [0, 4096, len / 2] {
            f.seek(SeekFrom::Start(at)).unwrap();
            f.write_all(&[0xA5; 64]).unwrap();
        }
        drop(f);
        let log = LogStore::open_mirrored(&p, Some(&m)).expect("opens on the mirror");
        assert_eq!(log.read_rows(1, 40).unwrap(), rows(1, 40));
        assert_eq!(log.get_kv("vote").unwrap().as_deref(), Some(&b"v1"[..]));
        let fresh = raw(&p);
        let n: i64 = fresh
            .query_row("select count(*) from log", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 39, "the SSD copy is whole again");
        let kept = std::fs::read_dir(p.parent().unwrap())
            .unwrap()
            .flatten()
            .any(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("raft.db.broken-")
            });
        assert!(kept, "the broken file is kept aside");
    }

    #[test]
    fn a_copy_that_fails_a_write_is_left_out_and_the_log_goes_on() {
        let dir = tempfile::tempdir().unwrap();
        let (p, m) = files(dir.path());
        let log = LogStore::open_mirrored(&p, Some(&m)).unwrap();
        log.append_rows(rows(1, 3)).unwrap();
        // the mirror's device goes bad under the running log
        raw(&m).execute_batch("drop table log").unwrap();
        log.append_rows(rows(3, 5)).unwrap();
        assert_eq!(log.read_rows(1, 5).unwrap(), rows(1, 5));
        let st = log.status();
        assert_eq!(st["copies"][1]["failed"], true, "{st}");
        assert_eq!(st["copies"][0]["failed"], false, "{st}");
    }

    /// M57: the only copy's disk fills up. The copy was left out after the failed write until
    /// the node restarted, so the log (and Raft) stayed stopped after space was freed. Opening
    /// the copies again takes it back with every entry it had.
    #[test]
    fn a_copy_left_out_on_a_full_disk_comes_back_when_the_log_opens_again() {
        let dir = tempfile::tempdir().unwrap();
        let (p, _) = files(dir.path());
        let log = LogStore::open(&p).unwrap();
        log.append_rows(rows(1, 3)).unwrap();
        {
            // the disk is full: no page more (the limit is this connection's own)
            let c = log.lock();
            let conn = &c.list[0].conn;
            let pages: i64 = conn
                .query_row("pragma page_count", [], |r| r.get(0))
                .unwrap();
            conn.execute_batch(&format!("pragma max_page_count = {pages}"))
                .unwrap();
        }
        let big = vec![(3u64, vec![7u8; 256 << 10])];
        assert!(log.append_rows(big.clone()).is_err(), "the full disk");
        assert!(log.append_rows(rows(3, 4)).is_err(), "the copy is left out");
        // space freed: the copies open again (new connections, without the limit)
        log.reopen().unwrap();
        log.append_rows(big.clone()).unwrap();
        assert_eq!(log.read_rows(1, 3).unwrap(), rows(1, 3));
        assert_eq!(log.read_rows(3, 4).unwrap(), big);
        assert_eq!(log.status()["copies"][0]["failed"], false);
    }

    #[test]
    fn the_log_tells_how_far_it_was_purged() {
        let dir = tempfile::tempdir().unwrap();
        let log = LogStore::open(&dir.path().join("raft.db")).unwrap();
        assert_eq!(log.purged_index(), Read::Absent);
        let id = LogId::new(openraft::CommittedLeaderId::new(1, 1), 40);
        log.set_kv("purged", &enc(&id).unwrap()).unwrap();
        assert_eq!(log.purged_index(), Read::Found(40));
    }

    /// K5 (ARCH27 PATTERN logstore.rs:819): a purge point that does not decode is failed, not
    /// "never purged". Read as never purged, a meta.db behind the log was kept and an empty
    /// start was called a restore from the log, with the purged entries gone.
    #[test]
    fn k5_a_purge_point_that_does_not_read_is_failed_not_never_purged() {
        let dir = tempfile::tempdir().unwrap();
        let log = LogStore::open(&dir.path().join("raft.db")).unwrap();
        let id = LogId::new(openraft::CommittedLeaderId::new(1, 1), 40);
        log.set_kv("purged", &enc(&id).unwrap()).unwrap();
        assert_eq!(log.purged_index(), Read::Found(40), "setup: it reads");
        log.set_kv("purged", &[0xff; 3]).unwrap();
        assert!(
            log.purged_index().is_failed(),
            "K5: a purge point that does not decode reads as never purged"
        );
    }

    #[test]
    fn a_raft_db_from_before_the_sums_gets_them_when_it_opens() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("raft.db");
        {
            let c = raw(&path);
            c.execute_batch(
                "create table kv(key text primary key, value blob not null);
                 create table log(idx integer primary key, data blob not null);
                 insert into log(idx, data) values(1, x'61'), (2, x'62');",
            )
            .unwrap();
        }
        let log = LogStore::open(&path).unwrap();
        assert_eq!(
            log.read_rows(1, 3).unwrap(),
            vec![(1, b"a".to_vec()), (2, b"b".to_vec())]
        );
        let n: i64 = raw(&path)
            .query_row("select count(*) from log where sum is not null", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(n, 2);
    }

    #[test]
    fn an_open_ended_log_range_reads_to_the_end_not_nothing() {
        // `u64::MAX as i64` is -1, and `idx < -1` would match no entry.
        assert_eq!(index_range(&(5..)), (5, i64::MAX));
        assert_eq!(index_range(&(5..9)), (5, 9));
        assert_eq!(index_range(&(5..=9)), (5, 10));
        assert_eq!(index_range(&(..)), (0, i64::MAX));
        assert_eq!(index_range(&(..=u64::MAX)), (0, i64::MAX), "saturates");
    }
}

#[cfg(test)]
#[path = "../review27/meta_logstore.rs"]
mod review27;
