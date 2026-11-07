//! A lock between processes on one computer (ARCH28 RF25, AR1-4: single flight is a guard taken
//! BEFORE the slow checks and kept for as long as the work lasts). Inside one process the form is
//! `azinit::util::exclusive::Exclusive`; this one is for contenders that are separate processes -
//! the AzCtl GUI running azctl in-process and a CLI on the same computer - which share one
//! keychain and one configuration folder, and so one pending admin token (WO-8, K2-12). A Turso
//! lease is the wrong tool for them: the admin port must stay reachable when Turso is down.
//!
//! The lock is a file in `<config dir>/locks/` held with `File::try_lock`. The operating system
//! frees it when the process ends, however it ends, so a crash leaves no stale lock to clean up;
//! the file itself staying behind means nothing.

use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::Path;

use super::config;

/// A lock that is held: free again when this is dropped.
#[must_use = "dropping it frees the lock"]
#[derive(Debug)]
pub struct FileLock {
    _file: File,
}

/// Why a lock was not taken.
#[derive(Debug)]
pub enum NotTaken {
    /// Another process holds it (or an earlier [`FileLock`] of this one does).
    Held,
    /// The name is no file name, or the folder or the file could not be opened.
    Failed(io::Error),
}

impl std::fmt::Display for NotTaken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NotTaken::Held => f.write_str("it is held by another run"),
            NotTaken::Failed(e) => write!(f, "{e}"),
        }
    }
}

/// A name that is one plain file name: letters, digits, `.`, `-`, `_`, not starting with a dot, so
/// it cannot leave the lock folder or name a hidden file.
fn plain(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 120
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

impl FileLock {
    /// The lock `name` of this computer's azctl configuration
    /// (`<config dir>/locks/<name>.lock`), or why it was not taken.
    pub fn try_named(name: &str) -> Result<FileLock, NotTaken> {
        FileLock::try_in(&config::config_dir().join("locks"), name)
    }

    /// The lock `name` in `dir`, or why it was not taken. It never waits: a holder that is not
    /// done is a refusal the caller says, not a queue.
    pub fn try_in(dir: &Path, name: &str) -> Result<FileLock, NotTaken> {
        if !plain(name) {
            let why = format!("{name:?} is not a lock name (letters, digits, '.', '-', '_')");
            return Err(NotTaken::Failed(io::Error::new(
                io::ErrorKind::InvalidInput,
                why,
            )));
        }
        std::fs::create_dir_all(dir).map_err(NotTaken::Failed)?;
        let file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(dir.join(format!("{name}.lock")))
            .map_err(NotTaken::Failed)?;
        match file.try_lock() {
            Ok(()) => Ok(FileLock { _file: file }),
            Err(TryLockError::WouldBlock) => Err(NotTaken::Held),
            Err(TryLockError::Error(e)) => Err(NotTaken::Failed(e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held(r: Result<FileLock, NotTaken>) -> bool {
        matches!(r, Err(NotTaken::Held))
    }

    /// WO-8: a second `try` of one name is refused while the first lock is alive, and succeeds
    /// when it is dropped; it never waits.
    #[test]
    fn a_lock_is_held_until_it_is_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let first = FileLock::try_in(dir.path(), "node-admin-live-n1").expect("free");
        assert!(held(FileLock::try_in(dir.path(), "node-admin-live-n1")));
        drop(first);
        drop(FileLock::try_in(dir.path(), "node-admin-live-n1").expect("free again"));
    }

    /// Another name, another folder: another lock.
    #[test]
    fn other_names_and_other_folders_are_other_locks() {
        let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let _n1 = FileLock::try_in(a.path(), "node-admin-live-n1").unwrap();
        drop(FileLock::try_in(a.path(), "node-admin-live-n2").expect("another node"));
        drop(FileLock::try_in(a.path(), "node-admin-trial-n1").expect("another environment"));
        drop(FileLock::try_in(b.path(), "node-admin-live-n1").expect("another folder"));
    }

    /// A lock file an ended run left behind holds nothing: the lock is the operating system's,
    /// not the file's.
    #[test]
    fn a_lock_file_left_behind_holds_nothing() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("old.lock"), b"left by a run that ended").unwrap();
        drop(FileLock::try_in(dir.path(), "old").expect("a leftover file is no holder"));
    }

    /// A name is one plain file name: nothing leaves the lock folder or hides.
    #[test]
    fn a_name_that_is_a_path_is_no_lock() {
        let dir = tempfile::tempdir().unwrap();
        let inner = dir.path().join("locks");
        for name in [
            "",
            ".",
            "..",
            ".hidden",
            "../up",
            "a/b",
            "a\\b",
            "with space",
        ] {
            match FileLock::try_in(&inner, name) {
                Err(NotTaken::Failed(e)) => assert_eq!(e.kind(), io::ErrorKind::InvalidInput),
                other => panic!("{name:?}: {other:?}"),
            }
        }
        assert!(!inner.exists(), "a refused name creates no folder");
        assert!(!dir.path().join("up.lock").exists());
    }

    /// The configuration folder's lock is made where the run's configuration is.
    #[test]
    fn a_named_lock_lives_in_the_configuration_folder() {
        let dir = tempfile::tempdir().unwrap();
        let io = crate::Io::new(std::io::sink(), std::io::sink())
            .with_var("AZLIN_CONFIG_DIR", dir.path().join("config"));
        let (_run, _entered) = crate::ctx::begin(io);
        let lock = FileLock::try_named("a-named-lock").expect("free");
        assert!(dir.path().join("config/locks/a-named-lock.lock").exists());
        assert!(held(FileLock::try_named("a-named-lock")));
        drop(lock);
        drop(FileLock::try_named("a-named-lock").expect("free again"));
    }
}
