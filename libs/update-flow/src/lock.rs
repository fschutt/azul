//! One update at a time on a machine. The lock is on an open file: it is free again when the process that held it is gone, however it ended.

use std::{
    fs::{self, File, OpenOptions, TryLockError},
    path::Path,
};

/// The file of the lock in the folder of the updates.
pub const LOCK_FILE: &str = "update.lock";

/// The turn of an update. It lasts as long as this value.
///
/// Dropping it unlocks the file before closing it. Example of why: another thread starts a program at that moment. The new process has a copy of the open
/// file until its program runs, and with a mere close the lock would stay with that copy for some milliseconds: the next update would hear
/// [`NoTurn::Busy`] although this one is over.
#[derive(Debug)]
pub struct Turn {
    file: File,
}

impl Drop for Turn {
    fn drop(&mut self) {
        // drop: a file that fails to unlock is unlocked by the close that follows
        let _ = self.file.unlock();
    }
}

/// Why it is not this update's turn.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum NoTurn {
    /// Another update runs.
    Busy,
    /// The file cannot be opened or locked: why.
    Failed(String),
}

impl std::fmt::Display for NoTurn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NoTurn::Busy => write!(f, "another update runs on this machine"),
            NoTurn::Failed(why) => write!(f, "{why}"),
        }
    }
}

/// Takes the turn in `folder` and makes the folder if it is missing. It returns [`NoTurn::Busy`] at once while another update runs.
///
/// # Errors
///
/// [`NoTurn`].
pub fn take(folder: &Path) -> Result<Turn, NoTurn> {
    let path = folder.join(LOCK_FILE);
    let failed = |e: std::io::Error| NoTurn::Failed(format!("{}: {e}", path.display()));
    fs::create_dir_all(folder).map_err(failed)?;
    let file = OpenOptions::new().create(true).truncate(false).write(true).open(&path).map_err(failed)?;
    match file.try_lock() {
        Ok(()) => Ok(Turn { file }),
        Err(TryLockError::WouldBlock) => Err(NoTurn::Busy),
        Err(TryLockError::Error(e)) => Err(failed(e)),
    }
}

#[cfg(test)]
#[path = "lock_test.rs"]
mod tests;
