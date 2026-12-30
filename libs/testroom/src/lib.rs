//! What a test needs for itself alone: a folder that no other test has, a port where nothing listens, and a port that is free.
//!
//! Tests run beside each other, in several processes and in several checkouts on one computer. A folder with a fixed name is
//! shared by two of them, and a port that was bound, noted and given back belongs to whoever binds next. The gate
//! `libs/srcgate/tests/scratch_gate.rs` keeps both out of new tests.
//!
//! - [`Room`]: `let room = Room::new("editor");`, then `room.join("a.txt")`.
//! - [`closed_address`]: where a connection is refused.
//! - [`on_free_port`]: for a program that has to be told its port. A server inside the test binds port 0 and is asked for its address.
//! - [`child`], [`stand_in`], [`stand_in_for_rustc`]: a child process that waits, talks or fails, as a test needs it. No test asks the computer for `sh`,
//!   `sleep`, `cat` or `ps`: a small container has not all of them, and they differ between systems.
//! - [`thread_time`]: how long this thread has computed. A test of speed asks for it, because the time on the wall depends on what else runs.
//! - [`named_pipe`], [`signal`], [`runs`] (Unix): what the programs `mkfifo`, `kill` and `ps` would do, by the system call.

use std::{
    fmt, fs, io,
    net::{Ipv4Addr, SocketAddr, TcpListener},
    ops::Deref,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering},
};

mod child;
mod clock;
#[cfg(unix)]
mod system;

pub use child::{child, stand_in, stand_in_for_rustc};
pub use clock::thread_time;
#[cfg(unix)]
pub use system::{named_pipe, runs, signal};

/// An empty folder of one test. It goes when the test ends green, and stays for a look when the test fails.
#[derive(Debug)]
pub struct Room(PathBuf);

impl Room {
    /// A new folder in the system's temporary folder, for this user only. `what` is a part of its name: letters, digits and `-`.
    ///
    /// # Panics
    ///
    /// When `what` has other characters, or the folder cannot be made.
    #[must_use]
    pub fn new(what: &str) -> Room {
        Room::under(&std::env::temp_dir(), what)
    }

    /// The same in another folder, for a test that needs a certain disk.
    ///
    /// # Panics
    ///
    /// As [`Room::new`].
    #[must_use]
    pub fn under(parent: &Path, what: &str) -> Room {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        assert!(!what.is_empty() && what.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'), "{what:?}: a name of letters, digits and `-`");
        loop {
            let number = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = parent.join(format!("azl-{what}-{}-{number}", std::process::id()));
            // The call fails when the folder is there already. Then it belongs to a failed test of an earlier process with this number,
            // and the next name is tried.
            match make(&path) {
                Ok(()) => return Room(path),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => panic!("{}: {e}", path.display()),
            }
        }
    }

    /// The folder.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.0
    }
}

#[cfg(unix)]
fn make(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new().mode(0o700).create(path)
}

#[cfg(not(unix))]
fn make(path: &Path) -> io::Result<()> {
    fs::create_dir(path)
}

impl Deref for Room {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for Room {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl Drop for Room {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("the folder of this test is still there: {}", self.0.display());
            return;
        }
        match fs::remove_dir_all(&self.0) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => eprintln!("the folder of this test could not be removed: {}: {e}", self.0.display()),
        }
    }
}

/// The port where nothing listens: 1. A connection to it is refused: at once on Linux and macOS, after about two seconds on Windows, which tries
/// again by itself. A test that binds port 0 gets a port from the range of the system, for example 49152 to 65535, and so never this one.
///
/// A port that was bound and given back does not serve for this: another test can get it a moment later, and a program that another
/// thread starts at that moment can still hold it. A listener that never accepts does not either: the connection is made, and waits.
pub const CLOSED_PORT: u16 = 1;

/// [`CLOSED_PORT`] on this computer.
#[must_use]
pub fn closed_address() -> SocketAddr {
    SocketAddr::from((Ipv4Addr::LOCALHOST, CLOSED_PORT))
}

/// Starts something that has to be told its port. `start` gets a port that was free a moment ago and says whether the thing got it;
/// when somebody was faster, it is asked again with another port.
///
/// # Panics
///
/// When it did not start on ten ports, with what the last try said.
pub fn on_free_port<T, E: fmt::Display>(mut start: impl FnMut(u16) -> Result<T, E>) -> T {
    let mut last = String::new();
    for _ in 0..10 {
        match free_port().map(&mut start) {
            Ok(Ok(started)) => return started,
            Ok(Err(e)) => last = e.to_string(),
            Err(e) => last = e.to_string(),
        }
    }
    panic!("it started on none of ten ports: {last}")
}

fn free_port() -> io::Result<u16> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    Ok(listener.local_addr()?.port())
}

#[cfg(test)]
#[path = "lib_test.rs"]
mod tests;
