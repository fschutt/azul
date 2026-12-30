//! Which version of each file a restore takes, found out from the names of the copy alone.
//!
//! The copy has a small text file for each version ("the sidecar"), and its name says the version and the hash of the key. So the newest version of
//! every file is known before the first one is read. The list lies in a scratch file on the disk of this server and not in its memory: a storage has
//! millions of files.
//!
//! ```text
//!   k = hash of the key    newest version    later
//!   0x3a..                 9                 no     a part of the repository: written back in the first round
//!   0x51..                 4                 yes    a pack: written back in the second round
//! ```

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use rusqlite::params;

use super::{dav_err, layout, sidecar_name, RestoreGroup};

/// The place of a directory of the copy in the list of all directories. There is one for each bucket.
pub(super) type DirNumber = i64;

/// Which files of a directory are asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Which {
    All,
    /// Those that the first round has left for the second one ([`NewestIndex::put_off`]).
    Later,
}

/// The newest version of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct NewestKey {
    /// The hash of the key, as the number that SQLite orders by.
    pub k: i64,
    /// In which group of the copy it lies: the place in the list of the groups of this restore.
    pub group: usize,
    /// Where its sidecar lies there.
    pub path: String,
}

/// A name in the copy: one version of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Offered {
    pub k: u64,
    pub generation: u64,
    pub version: u64,
    pub group: usize,
    pub path: String,
}

/// Each key's newest version over the copy's groups. The newer generation wins, then the higher version within one
/// ([`super::newest_live_across`]); a key is its hash, as the copy names it.
#[derive(Clone)]
pub(super) struct NewestIndex {
    db: Arc<Mutex<rusqlite::Connection>>,
    file: Arc<Scratch>,
}

/// A file that nobody needs when the last handle on the list is gone.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        if let Err(why) = std::fs::remove_file(&self.0) {
            log::warn!(target: "azlin::offsite", "{}: {why}", self.0.display());
        }
    }
}

const TABLE: &str = "pragma journal_mode = off; pragma synchronous = off; pragma cache_size = -8192;
    create table newest (dir integer not null, k integer not null, gen integer not null, version integer not null,
                         grp integer not null, path text not null, later integer not null default 0,
                         primary key (dir, k)) without rowid;";

const OFFER: &str = "insert into newest (dir, k, gen, version, grp, path) values (?1, ?2, ?3, ?4, ?5, ?6)
    on conflict (dir, k) do update set gen = excluded.gen, version = excluded.version, grp = excluded.grp, path = excluded.path
    where (excluded.gen, excluded.version) > (newest.gen, newest.version)";

const PAGE: &str = "select k, grp, path from newest
    where dir = ?1 and (?2 is null or k > ?2) and later >= ?3 order by k limit ?4";

/// The hash as SQLite keeps it: it has no numbers without a sign.
pub(super) const fn number_of(k: u64) -> i64 {
    i64::from_ne_bytes(k.to_ne_bytes())
}

impl NewestIndex {
    pub fn create(path: PathBuf) -> Result<NewestIndex, String> {
        // an earlier restore that was killed left it
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(why) if why.kind() == std::io::ErrorKind::NotFound => {}
            Err(why) => return Err(format!("{}: {why}", path.display())),
        }
        let made = rusqlite::Connection::open(&path);
        let made = made.and_then(|db| db.execute_batch(TABLE).map(|()| db));
        let db = made.map_err(|why| format!("{}: {why}", path.display()))?;
        Ok(NewestIndex {
            db: Arc::new(Mutex::new(db)),
            file: Arc::new(Scratch(path)),
        })
    }

    fn failed(&self, why: &rusqlite::Error) -> String {
        format!("{}: {why}", self.file.0.display())
    }

    async fn run<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut rusqlite::Connection) -> rusqlite::Result<T> + Send + 'static,
    ) -> Result<T, String> {
        let db = Arc::clone(&self.db);
        let done = tokio::task::spawn_blocking(move || {
            let mut db = db.lock().unwrap_or_else(|p| p.into_inner());
            work(&mut db)
        });
        let done = done.await.map_err(|why| why.to_string())?;
        done.map_err(|why| self.failed(&why))
    }

    /// Offers these versions: each key keeps its newest one.
    pub async fn offer(&self, dir: DirNumber, rows: Vec<Offered>) -> Result<(), String> {
        self.run(move |db| {
            let tx = db.transaction()?;
            {
                let mut put = tx.prepare_cached(OFFER)?;
                for row in rows {
                    put.execute(params![
                        dir,
                        number_of(row.k),
                        whole(row.generation),
                        whole(row.version),
                        i64::try_from(row.group).unwrap_or(i64::MAX),
                        row.path
                    ])?;
                }
            }
            tx.commit()
        })
        .await
    }

    /// The next `most` keys of a directory after `after` (from the first when there is none), in the order of their hashes.
    pub async fn page(
        &self,
        dir: DirNumber,
        which: Which,
        after: Option<i64>,
        most: usize,
    ) -> Result<Vec<NewestKey>, String> {
        let later = match which {
            Which::All => 0,
            Which::Later => 1,
        };
        let most = i64::try_from(most).unwrap_or(i64::MAX);
        self.run(move |db| {
            let mut ask = db.prepare_cached(PAGE)?;
            let rows = ask.query_map(params![dir, after, later, most], |row| {
                Ok(NewestKey {
                    k: row.get(0)?,
                    group: usize::try_from(row.get::<_, i64>(1)?).unwrap_or(usize::MAX),
                    path: row.get(2)?,
                })
            })?;
            rows.collect()
        })
        .await
    }

    /// The generation and the version of a key.
    ///
    /// The caller is on a thread that may wait for the disk.
    pub fn version_of(&self, dir: DirNumber, k: u64) -> Result<Option<(i64, i64)>, String> {
        use rusqlite::OptionalExtension;
        let db = self.db.lock().unwrap_or_else(|p| p.into_inner());
        let ask = db.prepare_cached("select gen, version from newest where dir = ?1 and k = ?2");
        let found = ask.and_then(|mut ask| {
            ask.query_row(params![dir, number_of(k)], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .optional()
        });
        found.map_err(|why| self.failed(&why))
    }

    /// These files come in the second round.
    pub async fn put_off(&self, dir: DirNumber, keys: Vec<i64>) -> Result<(), String> {
        self.run(move |db| {
            let tx = db.transaction()?;
            {
                let mut mark =
                    tx.prepare_cached("update newest set later = 1 where dir = ?1 and k = ?2")?;
                for k in keys {
                    mark.execute(params![dir, k])?;
                }
            }
            tx.commit()
        })
        .await
    }

    /// Everything of the directory after the key `last` comes in the second round.
    pub async fn put_off_after(&self, dir: DirNumber, last: i64) -> Result<(), String> {
        self.run(move |db| {
            let mark = "update newest set later = 1 where dir = ?1 and k > ?2";
            db.execute(mark, [dir, last]).map(drop)
        })
        .await
    }

    /// The directory is done, so its rows need no room on the disk any more.
    pub async fn forget(&self, dir: DirNumber) -> Result<(), String> {
        self.run(move |db| {
            db.execute("delete from newest where dir = ?1", [dir])
                .map(drop)
        })
        .await
    }
}

/// A number of the copy as SQLite keeps it. No version comes near the end of it.
fn whole(number: u64) -> i64 {
    i64::try_from(number).unwrap_or(i64::MAX)
}

/// Fills the list for the directory `name` of the copy from the names in each group, one listing of a range of versions at a time. A name that is no
/// sidecar costs what it stood for, as `path: why` in `failed`.
pub(super) async fn index_bucket(
    groups: &[RestoreGroup],
    name: &str,
    dir: DirNumber,
    index: &NewestIndex,
    failed: &mut Vec<String>,
) -> Result<(), String> {
    for (group, of) in groups.iter().enumerate() {
        let ranges = of.dav.list(&format!("objects/{name}/")).await;
        for range in ranges.map_err(dav_err)? {
            let folder = format!("objects/{name}/{range}/");
            if !layout::is_dir(&folder) {
                log::warn!(target: "azlin::offsite", "the restore passes over {folder}: the copier makes no such directory");
                continue;
            }
            let mut rows = Vec::new();
            for file in of.dav.list(&folder).await.map_err(dav_err)? {
                if !file.ends_with(".json") {
                    continue;
                }
                let path = format!("{folder}{file}");
                match sidecar_name(&file).filter(|_| layout::file(&path).is_some()) {
                    Some((version, k)) => rows.push(Offered {
                        k,
                        generation: of.generation,
                        version,
                        group,
                        path,
                    }),
                    None => failed.push(format!("{path}: not a sidecar name of the copy")),
                }
            }
            index.offer(dir, rows).await?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "newest_test.rs"]
mod tests;
