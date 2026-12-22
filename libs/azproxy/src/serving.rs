//! Which version the running server of a site answers with, for `azproxy accept` to wait on.
//!
//! `accept` names a new version in `state/current`; the server takes it at its next look (a tenth of a second apart) and loads it. So
//! that "is live" is said only once the server answers with it, the server writes the version it answers with to `state/serving.txt`
//! (`version N`) and holds the lock of the operating system on that file for as long as it runs. `accept` waits until the file names
//! its version, at most [`WAIT_SECONDS`]. When no process holds the lock, no server runs for the site, and nothing is waited for: the
//! server takes the version when it starts.
//!
//! A version whose pages are made before it goes live ([`crate::kept::deploy`]) stands in the file as `next N` meanwhile: `accept` says so and
//! does not wait for it.

use std::{
    fs::{File, OpenOptions, TryLockError},
    io::{Read, Seek, SeekFrom, Write},
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};

use crate::store::Store;

/// The seconds `accept` waits for the running server to answer with the new version.
pub const WAIT_SECONDS: u64 = 10;

/// The file, in the state folder of the site.
#[must_use]
pub fn file_of(store: &Store) -> PathBuf {
    store.state_dir().join("serving.txt")
}

/// The server's end: the locked file, and what it says.
#[derive(Debug)]
pub struct Holder {
    file: File,
    told: Option<(u64, Option<u64>)>,
}

impl Holder {
    /// Opens and locks the file. `None` when it cannot be opened or another process holds it (a second server of the same folder,
    /// which the lock of the listener port stops anyway).
    #[must_use]
    pub fn take(store: &Store) -> Option<Holder> {
        let _ = std::fs::create_dir_all(store.state_dir());
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let file = options.open(file_of(store)).ok()?;
        file.try_lock().ok()?;
        Some(Holder { file, told: None })
    }

    /// Writes the version the server answers with, and the one it makes ready, when they are not the ones written last.
    pub fn tell(&mut self, live: Option<u64>, next: Option<u64>) {
        let Some(version) = live else { return };
        if self.told == Some((version, next)) {
            return;
        }
        let text = format!("version {version}\n{}", next.map_or_else(String::new, |next| format!("next {next}\n")));
        let written = self.file.set_len(0).and_then(|()| self.file.seek(SeekFrom::Start(0))).and_then(|_| self.file.write_all(text.as_bytes()));
        if written.is_ok() {
            self.told = Some((version, next));
        }
    }
}

/// What `accept` found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Taken {
    /// The running server answers with the version.
    Answers,
    /// No server runs for the site.
    NoServer,
    /// The server makes the pages of the version and then answers with it.
    Prepares,
    /// A server runs and did not answer with it within the wait.
    NotYet,
}

/// The version the file names.
#[must_use]
pub fn read(store: &Store) -> Option<u64> {
    line(store, "version ")
}

fn line(store: &Store, name: &str) -> Option<u64> {
    let mut text = String::new();
    File::open(file_of(store)).ok()?.take(128).read_to_string(&mut text).ok()?;
    text.lines().find_map(|line| line.strip_prefix(name))?.parse().ok()
}

/// The version that visitors get and the one that is made ready beside it, while the server holds one back.
#[must_use]
pub fn held_back(store: &Store) -> Option<(u64, u64)> {
    let pair = (line(store, "version ")?, line(store, "next ")?);
    held(store).then_some(pair)
}

/// Whether a process holds the lock of the file: a server runs for the site.
#[must_use]
pub fn held(store: &Store) -> bool {
    let Ok(file) = File::open(file_of(store)) else { return false };
    matches!(file.try_lock_shared(), Err(TryLockError::WouldBlock))
}

/// Waits until the running server answers with `version` (or a newer one), at most `wait`.
#[must_use]
pub fn wait_for(store: &Store, version: u64, wait: Duration) -> Taken {
    let deadline = Instant::now() + wait;
    loop {
        if !held(store) {
            return Taken::NoServer;
        }
        if read(store).is_some_and(|serving| serving >= version) {
            return Taken::Answers;
        }
        if line(store, "next ").is_some_and(|next| next >= version) {
            return Taken::Prepares;
        }
        if Instant::now() >= deadline {
            return Taken::NotYet;
        }
        thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(test)]
#[path = "serving_test.rs"]
mod tests;
