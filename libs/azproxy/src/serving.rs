//! Which version the running server of a site answers with, for `azproxy accept` to wait on.
//!
//! `accept` names a new version in `state/current`; the server takes it at its next look (a tenth of a second apart) and loads it. So
//! that "is live" is said only once the server answers with it, the server writes the version it answers with to `state/serving.txt`
//! (`version N` and `root HEX`, and the share when a rollout gives one) and holds the lock of the operating system on that file for as long as it runs. `accept` waits until the file names
//! its version, at most [`WAIT_SECONDS`].
//!
//! The server holds one more lock for as long as it runs, that of `serving.lock` in its own folder ([`Running`]). A new site has no holder
//! until the server has seen its folder, a moment later: with that lock held, the site is one that is not opened yet, and it is waited for.
//! When neither is held no server runs, and nothing is waited for: the server takes the version when it starts.
//!
//! A version whose pages are made before it goes live ([`crate::kept::deploy`]) stands in the file as `next N` meanwhile: `accept` says so and
//! does not wait for it.

use std::{
    fs::{File, OpenOptions, TryLockError},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

use azlin_sdt::text::{hex, unhex};

use crate::store::Store;

/// The seconds `accept` waits for the running server to answer with the new version.
pub const WAIT_SECONDS: u64 = 10;

/// The file, in the state folder of the site.
#[must_use]
pub fn file_of(store: &Store) -> PathBuf {
    store.state_dir().join("serving.txt")
}

/// A version by its number and its root. Two computers can give one number to two contents, so what a server shows is compared by the root.
pub type Named = (u64, [u8; 32]);

/// What a server gives the visitors of a site.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Gives {
    /// The version of everybody, or of those that a share leaves over.
    pub live: Option<Named>,
    /// The version that is made ready beside it.
    pub next: Option<Named>,
    /// A share of the visitors gets another version: of every hundred, the new one and the old one.
    pub share: Option<(u8, [u8; 32], [u8; 32])>,
}

impl Gives {
    fn text(&self) -> String {
        let mut text = String::new();
        if let Some((version, root)) = &self.live {
            text.push_str(&format!("version {version}\nroot {}\n", hex(root)));
        }
        if let Some((version, root)) = &self.next {
            text.push_str(&format!("next {version}\nnext-root {}\n", hex(root)));
        }
        if let Some((percent, new, old)) = &self.share {
            text.push_str(&format!("share {percent} {} {}\n", hex(new), hex(old)));
        }
        text
    }
}

#[cfg(feature = "server")]
impl Gives {
    /// What the picture in the memory of a server gives.
    #[must_use]
    pub fn of(shared: &crate::server::Shared) -> Gives {
        let named = |site: &std::sync::Arc<crate::site::Site>| (site.version, site.root);
        Gives { live: shared.get().as_ref().map(named), next: shared.kept.next().map(|(next, _)| named(&next)), share: shared.picture().split.as_ref().map(|split| (split.percent, split.new.root, split.old.root)) }
    }
}

/// The file whose lock says that the words of `path` hold. Windows lets nobody read a file that another process has locked, so there it is a
/// file beside it.
fn lock_of(path: &Path) -> PathBuf {
    if cfg!(windows) { path.with_extension("lock") } else { path.to_path_buf() }
}

fn open_private(path: &Path) -> Option<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path).ok()
}

/// Opens `path` and takes its lock. A process that asks whether the lock is held ([`is_held`]) has it for a moment, so it is tried again for a
/// fifth of a second. `None` when the file cannot be opened or another server holds it.
fn take_lock(path: &Path) -> Option<File> {
    let file = open_private(path)?;
    for _ in 0..40 {
        match file.try_lock() {
            Ok(()) => return Some(file),
            Err(TryLockError::WouldBlock) => thread::sleep(Duration::from_millis(5)),
            Err(TryLockError::Error(_)) => return None,
        }
    }
    None
}

/// Whether a process holds the lock of the file.
fn is_held(path: &Path) -> bool {
    let Ok(file) = File::open(path) else { return false };
    matches!(file.try_lock_shared(), Err(TryLockError::WouldBlock))
}

/// The server of a folder with all its sites: it holds the lock of `serving.lock` there for as long as it runs.
#[derive(Debug)]
pub struct Running {
    _file: File,
}

impl Running {
    /// `None` when the file cannot be opened or another server holds it (the lock of the listener port stops a second one).
    #[must_use]
    pub fn take(proxy: &Store) -> Option<Running> {
        take_lock(&running_file(proxy)).map(|file| Running { _file: file })
    }
}

fn running_file(store: &Store) -> PathBuf {
    store.proxy_root().join("serving.lock")
}

/// Whether a server runs for the folder that the site is in.
#[must_use]
pub fn runs(store: &Store) -> bool {
    is_held(&running_file(store))
}

/// The server's end: the locked file, and what it says.
#[derive(Debug)]
pub struct Holder {
    file: File,
    _lock: File,
    told: Option<Gives>,
}

impl Holder {
    /// Opens and locks the file. `None` when it cannot be opened or another process holds it (a second server of the same folder,
    /// which the lock of the listener port stops anyway).
    #[must_use]
    pub fn take(store: &Store) -> Option<Holder> {
        let _ = std::fs::create_dir_all(store.state_dir());
        let path = file_of(store);
        let lock = take_lock(&lock_of(&path))?;
        Some(Holder { file: open_private(&path)?, _lock: lock, told: None })
    }

    /// Writes what the server gives its visitors when that is not what was written last. The words of a server that ran before are gone with
    /// the first call, also when nothing is live yet.
    pub fn tell(&mut self, gives: Gives) {
        if self.told == Some(gives) {
            return;
        }
        let written = self.file.set_len(0).and_then(|()| self.file.seek(SeekFrom::Start(0))).and_then(|_| self.file.write_all(gives.text().as_bytes()));
        if written.is_ok() {
            self.told = Some(gives);
        }
    }
}

/// What the running server of the site gives its visitors: nothing while it has not opened the site yet. `None` when no server runs for it.
#[must_use]
pub fn given(store: &Store) -> Option<Gives> {
    let Some(text) = text_of(store).filter(|_| held(store)) else {
        return runs(store).then(Gives::default);
    };
    let word = |name: &str| text.lines().find_map(|line| line.strip_prefix(name));
    let named = |number: &str, root: &str| Some((word(number)?.parse().ok()?, unhex::<32>(word(root)?)?));
    let share = word("share ").and_then(|rest| {
        let mut parts = rest.split(' ');
        Some((parts.next()?.parse().ok()?, unhex::<32>(parts.next()?)?, unhex::<32>(parts.next()?)?))
    });
    Some(Gives { live: named("version ", "root "), next: named("next ", "next-root "), share })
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

fn text_of(store: &Store) -> Option<String> {
    let mut text = String::new();
    File::open(file_of(store)).ok()?.take(1024).read_to_string(&mut text).ok()?;
    Some(text)
}

fn line(store: &Store, name: &str) -> Option<u64> {
    text_of(store)?.lines().find_map(|line| line.strip_prefix(name))?.parse().ok()
}

/// The version that visitors get and the one that is made ready beside it, while the server holds one back.
#[must_use]
pub fn held_back(store: &Store) -> Option<(u64, u64)> {
    let pair = (line(store, "version ")?, line(store, "next ")?);
    held(store).then_some(pair)
}

/// Whether a server runs for the site and has opened it.
#[must_use]
pub fn held(store: &Store) -> bool {
    is_held(&lock_of(&file_of(store)))
}

/// Waits until the running server answers with `version` (or a newer one), at most `wait`.
#[must_use]
pub fn wait_for(store: &Store, version: u64, wait: Duration) -> Taken {
    let deadline = Instant::now() + wait;
    loop {
        // The words of a server that ended count for nothing, so they are read only while the lock of the site is held.
        if held(store) {
            if read(store).is_some_and(|serving| serving >= version) {
                return Taken::Answers;
            }
            if line(store, "next ").is_some_and(|next| next >= version) {
                return Taken::Prepares;
            }
        } else if !runs(store) {
            return Taken::NoServer;
        }
        if Instant::now() >= deadline {
            return Taken::NotYet;
        }
        thread::sleep(Duration::from_millis(50));
    }
}

/// As [`wait_for`] with `soon`, and a server that makes the pages of the version first is waited for too, at most `ready`: it goes live with it by
/// itself.
#[must_use]
pub fn wait_ready(store: &Store, version: u64, soon: Duration, ready: Duration) -> Taken {
    let until = Instant::now() + ready;
    loop {
        match wait_for(store, version, soon) {
            Taken::Prepares if Instant::now() < until => thread::sleep(Duration::from_millis(200)),
            taken @ (Taken::Answers | Taken::NoServer | Taken::Prepares | Taken::NotYet) => return taken,
        }
    }
}

#[cfg(test)]
#[path = "serving_test.rs"]
mod tests;
