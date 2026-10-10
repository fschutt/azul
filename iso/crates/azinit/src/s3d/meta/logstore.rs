//! openraft's log storage (`raft.db` next to `meta.db`): vote, committed, purged, and the entries.
//! Kept in its own file so a state-machine snapshot can replace `meta.db` without touching the log.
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

use std::ops::RangeBounds;
use std::path::Path;
use std::sync::{Arc, Mutex};

use openraft::storage::{LogFlushed, LogState, RaftLogReader, RaftLogStorage};
use openraft::{LogId, StorageError, StorageIOError, Vote};
use rusqlite::{params, Connection, OptionalExtension};

use crate::s3d::raft::TypeConfig;

type Entry = openraft::Entry<TypeConfig>;

/// `synchronous = full`: a vote or an entry openraft was told is saved must survive a power cut.
const SCHEMA: &str = r#"
pragma journal_mode = wal;
pragma synchronous = full;
create table if not exists kv(key text primary key, value blob not null);
create table if not exists log(idx integer primary key, data blob not null);
"#;

/// openraft's log store in `raft.db`.
#[derive(Clone)]
pub struct LogStore {
    /// The SQLite connection. Calls run on tokio's blocking pool ([`LogStore::blocking`]), one at a
    /// time.
    conn: Arc<Mutex<Connection>>,
}

fn io_err<E: std::fmt::Display>(e: E) -> std::io::Error {
    std::io::Error::other(e.to_string())
}

fn enc<T: serde::Serialize>(v: &T) -> std::io::Result<Vec<u8>> {
    postcard::to_allocvec(v).map_err(io_err)
}

fn dec<T: for<'a> serde::Deserialize<'a>>(b: &[u8]) -> std::io::Result<T> {
    postcard::from_bytes(b).map_err(io_err)
}

impl LogStore {
    pub fn open(path: &Path) -> std::io::Result<LogStore> {
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p)?;
        }
        let conn = Connection::open(path).map_err(io_err)?;
        conn.busy_timeout(std::time::Duration::from_secs(30))
            .map_err(io_err)?;
        conn.execute_batch(SCHEMA).map_err(io_err)?;
        Ok(LogStore {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    fn kv_get<T: for<'a> serde::Deserialize<'a>>(
        conn: &Connection,
        key: &str,
    ) -> std::io::Result<Option<T>> {
        let v: Option<Vec<u8>> = conn
            .query_row("select value from kv where key=?1", params![key], |r| {
                r.get(0)
            })
            .optional()
            .map_err(io_err)?;
        v.map(|b| dec(&b)).transpose()
    }

    fn kv_set<T: serde::Serialize>(conn: &Connection, key: &str, v: &T) -> std::io::Result<()> {
        conn.execute(
            "insert or replace into kv(key, value) values(?1, ?2)",
            params![key, enc(v)?],
        )
        .map_err(io_err)?;
        Ok(())
    }

    async fn blocking<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Connection) -> std::io::Result<T> + Send + 'static,
    ) -> std::io::Result<T> {
        let conn = self.conn.clone();
        tokio::task::spawn_blocking(move || {
            let c = conn.lock().unwrap_or_else(|p| p.into_inner());
            f(&c)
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

fn read_range(c: &Connection, start: i64, end: i64) -> std::io::Result<Vec<Entry>> {
    let mut st = c
        .prepare("select data from log where idx >= ?1 and idx < ?2 order by idx")
        .map_err(io_err)?;
    let rows = st
        .query_map(params![start, end], |r| r.get::<_, Vec<u8>>(0))
        .map_err(io_err)?;
    let mut out = Vec::new();
    for r in rows {
        out.push(dec(&r.map_err(io_err)?)?);
    }
    Ok(out)
}

impl RaftLogReader<TypeConfig> for LogStore {
    async fn try_get_log_entries<RB: RangeBounds<u64> + Clone + std::fmt::Debug + Send>(
        &mut self,
        range: RB,
    ) -> Result<Vec<Entry>, StorageError<u64>> {
        let (start, end) = index_range(&range);
        self.blocking(move |c| read_range(c, start, end))
            .await
            .map_err(|e| StorageIOError::read_logs(&e).into())
    }
}

impl RaftLogStorage<TypeConfig> for LogStore {
    type LogReader = Self;

    async fn get_log_state(&mut self) -> Result<LogState<TypeConfig>, StorageError<u64>> {
        self.blocking(|c| {
            let last_purged: Option<LogId<u64>> = LogStore::kv_get(c, "purged")?;
            let last: Option<Vec<u8>> = c
                .query_row("select data from log order by idx desc limit 1", [], |r| {
                    r.get(0)
                })
                .optional()
                .map_err(io_err)?;
            let last_log_id = match last {
                Some(b) => Some(dec::<Entry>(&b)?.log_id),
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
        self.blocking(move |c| LogStore::kv_set(c, "vote", &v))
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
        self.blocking(move |c| LogStore::kv_set(c, "committed", &committed))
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
        let rows: std::io::Result<Vec<(i64, Vec<u8>)>> = entries
            .into_iter()
            .map(|e| Ok((i64::try_from(e.log_id.index).map_err(io_err)?, enc(&e)?)))
            .collect();
        let res = self
            .blocking(move |c| {
                let rows = rows?;
                let tx = c.unchecked_transaction().map_err(io_err)?;
                for (idx, data) in rows {
                    tx.execute(
                        "insert or replace into log(idx, data) values(?1, ?2)",
                        params![idx, data],
                    )
                    .map_err(io_err)?;
                }
                tx.commit().map_err(io_err)
            })
            .await;
        match res {
            Ok(()) => {
                callback.log_io_completed(Ok(()));
                Ok(())
            }
            Err(e) => {
                callback.log_io_completed(Err(std::io::Error::other(e.to_string())));
                Err(StorageIOError::write_logs(&e).into())
            }
        }
    }

    async fn truncate(&mut self, log_id: LogId<u64>) -> Result<(), StorageError<u64>> {
        let idx = log_id.index as i64;
        self.blocking(move |c| {
            c.execute("delete from log where idx >= ?1", params![idx])
                .map_err(io_err)?;
            Ok(())
        })
        .await
        .map_err(|e| StorageIOError::write_logs(&e).into())
    }

    async fn purge(&mut self, log_id: LogId<u64>) -> Result<(), StorageError<u64>> {
        let idx = log_id.index as i64;
        self.blocking(move |c| {
            // The purged marker and the deletion in one transaction, so a crash cannot leave one
            // without the other.
            let tx = c.unchecked_transaction().map_err(io_err)?;
            LogStore::kv_set(&tx, "purged", &log_id)?;
            tx.execute("delete from log where idx <= ?1", params![idx])
                .map_err(io_err)?;
            tx.commit().map_err(io_err)
        })
        .await
        .map_err(|e| StorageIOError::write_logs(&e).into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
