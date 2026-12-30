//! The store starts with the database that [`super::start`] has prepared.
//!
//! It runs before anybody opens meta.db. A server that stops in the middle of it does the rest at its next start:
//!
//! ```text
//!  1  the vote of this server goes to the term of the restore
//!  2  meta.db and the snapshots of the empty group go into a folder of their own. Nothing is deleted
//!  3  the prepared database becomes meta.db
//!  4  the note goes
//! ```
//!
//! As long as the note is there, the steps are done once more, and each of them finds out whether it was done.

use std::io;
use std::path::{Path, PathBuf};

use openraft::storage::RaftLogStorage;
use openraft::Vote;

use super::start::{Ready, PREPARED, READY};
use super::FOLDER;
use crate::s3d::meta::sm::{file_blake3, RECOVER_FILE};
use crate::s3d::meta::LogStore;
use crate::util::durable::{rename_synced, sync_dir, DurableFile};
use crate::util::present::present;

/// A note has a few numbers and a hash.
const NOTE_MOST: u64 = 4_096;

/// Whether this start is the first one of a restored storage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Began {
    /// No restore was prepared.
    AsBefore,
    With {
        number: u64,
    },
}

/// Puts a prepared database in the place of meta.db in `dir`. `mirror` has the second copy of the log and of the snapshots.
///
/// # Errors
/// The disk does not do what it is told, or the prepared database is not the one that the note names. The store does not start then: it would
/// begin as an empty server, and the first client would write into it.
pub async fn begin(
    dir: &Path,
    mirror: Option<&Path>,
    me: u64,
    log: &LogStore,
) -> io::Result<Began> {
    let folder = dir.join(FOLDER);
    let note = DurableFile::new(folder.join(READY));
    if !present(note.path())? {
        return Ok(Began::AsBefore);
    }
    let bytes = crate::util::safe_fs::read_regular(note.path(), NOTE_MOST)?;
    let ready: Ready = serde_json::from_slice(&bytes)
        .map_err(|why| wrong(format!("{}: {why}", note.path().display())))?;
    if ready.server != me {
        return Err(wrong(format!(
            "the restore was prepared for server {}, and this is server {me}",
            ready.server
        )));
    }

    let prepared = folder.join(PREPARED);
    let database = dir.join("meta.db");
    if present(&prepared)? {
        if file_blake3(&prepared)? != ready.blake3 {
            return Err(wrong(format!(
                "{} is damaged: remove the folder and order the restore again",
                prepared.display()
            )));
        }
        votes_from(log, me, ready.term).await?;
        let old = format!("before-restore-{}", ready.number);
        for name in [
            "meta.db",
            "meta.db-wal",
            "meta.db-shm",
            "snapshots",
            RECOVER_FILE,
        ] {
            moves(dir, &old, name)?;
        }
        if let Some(mirror) = mirror {
            moves(mirror, &old, "snapshots")?;
        }
        rename_synced(&prepared, &database)?;
    } else if !present(&database)? {
        return Err(wrong(format!(
            "neither {} nor {} is there",
            prepared.display(),
            database.display()
        )));
    }
    note.remove()?;
    crate::event!(
        log::Level::Warn,
        "meta_restored",
        "the storage is back from its copy, with the number {}: this server leads it alone until the signed map brings the others in",
        ready.number
    );
    Ok(Began::With {
        number: ready.number,
    })
}

/// The next election of this server has a term above `term`. The last entry that the prepared database says it has applied is of that term, and
/// a server never votes below what it has.
async fn votes_from(log: &LogStore, me: u64, term: u64) -> io::Result<()> {
    let mut log = log.clone();
    let vote = log.read_vote().await.map_err(io::Error::other)?;
    let heard = vote.map_or(0, |vote| vote.leader_id.term);
    let term = if heard < term {
        term
    } else {
        heard.saturating_add(1)
    };
    log.save_vote(&Vote::new(term, me))
        .await
        .map_err(io::Error::other)
}

/// Moves `name` out of `dir` into the folder `old` in it. One that is not there was moved before the last stop, or never was there.
fn moves(dir: &Path, old: &str, name: &str) -> io::Result<()> {
    let from = dir.join(name);
    if !present(&from)? {
        return Ok(());
    }
    let old = dir.join(old);
    if !present(&old)? {
        std::fs::create_dir(&old)?;
        sync_dir(dir)?;
    }
    let to: PathBuf = old.join(name);
    if present(&to)? {
        return Err(wrong(format!(
            "{} and {} are both there",
            from.display(),
            to.display()
        )));
    }
    rename_synced(&from, &to)
}

fn wrong(why: String) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("the storage does not come back: {why}"),
    )
}

#[cfg(test)]
#[path = "begin_test.rs"]
mod tests;
