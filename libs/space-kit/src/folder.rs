//! A folder that several computers write, as the drive of an account.
//!
//! An account needs two kinds of write that hold between programs: "only when nothing is there", which
//! numbers its logs, and "only when it is still this version", which keeps the index and the counters of
//! a link. A folder has neither for certain: [`LocalDrive`] looks and then renames, and on some file
//! systems (FAT, some network shares) a rename that keeps what is there is a look and a rename, too.
//! So each such write holds a file lock of the folder while it looks and writes. The lock ends with
//! the program that holds it. A file system without locks is refused: an account on it would lose
//! writes.
//!
//! Several users of a computer or a file server can share the folder. The locks have the rights every
//! other file made there gets, so whoever may write the files may take the locks.

use std::{
    io::Read,
    path::{Path, PathBuf},
    time::Duration,
};

use azul_crypto::hash::blake3_256;
use azul_storage::{
    lock::{HeldLock, LockDir},
    transfer::ProgressReader,
    BatchPut, BatchStream, Ctl, Drive, DriveError, LocalDrive, Precondition,
};

use crate::util::Result;

/// The folder of the locks, beside the files of the account.
const LOCKS: &str = ".locks";
/// How long a write waits for the others that write the same file.
const LOCK_WAIT: Duration = Duration::from_secs(60);

/// A folder as the drive of an account ([`crate::Host::drive`]).
#[derive(Debug, Clone)]
pub struct ServiceFolder {
    files: LocalDrive,
    locks: LockDir,
}

impl ServiceFolder {
    /// The folder `root`.
    #[must_use]
    pub fn new(root: impl Into<PathBuf>) -> ServiceFolder {
        let root = root.into();
        ServiceFolder { locks: LockDir::shared(root.join(LOCKS)), files: LocalDrive::new(root) }
    }

    /// The lock of `key`: one of 256, so that a folder has no more of them.
    fn lock(&self, key: &str) -> Result<HeldLock> {
        let shard = blake3_256(key.as_bytes()).first().copied().unwrap_or(0);
        self.locks.lock(&format!("{shard:02x}"), LOCK_WAIT).map_err(|e| {
            if e.is_unsupported() {
                DriveError::Unsupported(format!("{e}: an account needs a folder on a file system with file locks"))
            } else {
                DriveError::Io(e.to_string())
            }
        })
    }

    /// The lock for a write of a whole file. A new file takes none: it has a random name, and holding a
    /// lock while a big file is copied would stop the others.
    fn lock_replace(&self, key: &str, condition: &Precondition) -> Result<Option<HeldLock>> {
        match condition {
            Precondition::Absent => Ok(None),
            Precondition::Matches(_) => self.lock(key).map(Some),
        }
    }
}

impl azul_storage::DriveDelegate for ServiceFolder {
    fn below(&self) -> &dyn Drive {
        &self.files
    }

    fn conditional_writes(&self) -> bool {
        true
    }

    fn put_if(&self, key: &str, bytes: &[u8], condition: &Precondition) -> Result<Option<String>> {
        let _held = self.lock(key)?;
        self.files.put_if(key, bytes, condition)
    }

    fn put_from_if(&self, key: &str, body: &mut dyn Read, condition: &Precondition) -> Result<Option<String>> {
        let _held = self.lock_replace(key, condition)?;
        self.files.put_from_if(key, body, condition)
    }

    fn put_file_if(&self, key: &str, path: &Path, condition: &Precondition, ctl: &dyn Ctl) -> Result<Option<String>> {
        // A plain folder refuses this call. Here the file is read once, into the write above.
        let mut file = std::fs::File::open(path)?;
        Drive::put_from_if(self, key, &mut ProgressReader::new(&mut file, ctl), condition)
    }

    // A batch is written with the calls above, one after the other: each condition holds its lock.
    fn put_many(&self, items: &[BatchPut<'_>]) -> Vec<Result<Option<String>>> {
        items
            .iter()
            .map(|item| match item.condition {
                Some(condition) => Drive::put_if(self, item.key, item.bytes, condition),
                None => self.files.put(item.key, item.bytes).map(|()| None),
            })
            .collect()
    }

    fn put_from_many(&self, items: &mut [BatchStream<'_>]) -> Vec<Result<Option<String>>> {
        items
            .iter_mut()
            .map(|item| match item.condition {
                Some(condition) => Drive::put_from_if(self, item.key, &mut *item.body, condition),
                None => self.files.put_from(item.key, &mut *item.body).map(|_| None),
            })
            .collect()
    }
}

azul_storage::delegate_drive!(ServiceFolder);

#[cfg(test)]
#[path = "folder_test.rs"]
mod folder_test;
