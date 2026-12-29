//! The ports from which the runner calls its apps.
//!
//! The apps of all sites, and on a server without a network of its own for the runner every other program too, share one loopback. Each request
//! to an app was let through by the proxy, which asked for the sign-in of the site. So an app takes a connection only when it comes from one of the
//! ports here: the engine looks at the address of whoever calls ([`crate::ways`]), and a neighbour that asks `127.0.0.1:20005` gets a closed connection.
//!
//! The engine has one rule for "takes a connection from there" and "opens a connection to there". So the ports are ones that nobody listens on, and
//! few of them: [`Callers::find`] looks for a row where that is so. A program of the server that takes one of them on purpose reaches an app;
//! an app cannot, its engine gives it no port but its own. The unit of the service has a loopback that no other program is on.

use std::{
    io,
    path::Path,
    net::TcpStream,
    ops::RangeInclusive,
    time::Duration,
};

#[cfg(unix)]
use crate::os::net::call_from;
use crate::os::net::is_free;

/// The ports of a row. An app has at most 256 requests at once, and a port calls every app at the same time.
const WIDTH: u16 = 512;
/// Where a row may begin: above the ports that apps have by default and below the ones that the system gives out by itself (32768 on Linux),
/// then below the ports of the apps.
static FIRST: [RangeInclusive<u16>; 2] = [30_208..=32_256, 10_000..=19_456];

/// The ports of one runner.
#[derive(Debug)]
pub struct Callers {
    first: u16,
    /// The one that is next; it counts on and on, and is taken modulo [`WIDTH`].
    #[cfg(unix)]
    next: std::sync::atomic::AtomicU16,
    /// Where the socket of each port lies ([`crate::inward`]). A port that is given out again takes the place of the one before, so it grows no further.
    #[cfg(windows)]
    folders: std::sync::Mutex<std::collections::HashMap<u16, std::path::PathBuf>>,
}

/// Where a process of an app listens, and the ports it takes connections from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listens {
    pub port: u16,
    pub from: RangeInclusive<u16>,
}

impl Callers {
    /// A row of ports that nobody listens on, beside the ports of the apps.
    #[must_use]
    pub fn find(apps: &RangeInclusive<u16>) -> Option<Callers> {
        let has_room = |first: &u16| {
            let mut row = *first..=*first + (WIDTH - 1);
            (row.end() < apps.start() || row.start() > apps.end()) && row.all(is_free)
        };
        FIRST.iter().cloned().flat_map(|firsts| firsts.step_by(usize::from(WIDTH))).find(has_room).map(|first| Callers {
            first,
            #[cfg(unix)]
            next: std::sync::atomic::AtomicU16::new(0),
            #[cfg(windows)]
            folders: Default::default(),
        })
    }

    /// The process that listens on `port` for the calls from here, of the version with the folder `run_dir`.
    #[must_use]
    pub fn listens(&self, port: u16, run_dir: &Path) -> Listens {
        #[cfg(windows)]
        self.folders.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(port, crate::inward::folder(run_dir));
        #[cfg(unix)]
        let _ = run_dir;
        Listens { port, from: self.first..=self.first + (WIDTH - 1) }
    }

    /// Opens a connection to the app on `port`.
    ///
    /// # Errors
    ///
    /// The one of the system; [`io::ErrorKind::ConnectionRefused`] when nobody listens there, [`io::ErrorKind::TimedOut`] after `wait`.
    #[cfg(windows)]
    pub fn call(&self, port: u16, _wait: Duration) -> io::Result<TcpStream> {
        let folder = self.folders.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&port).cloned().ok_or(io::ErrorKind::ConnectionRefused)?;
        crate::inward::call(port, &folder)
    }

    /// Opens a connection to the app on `port`.
    ///
    /// # Errors
    ///
    /// The one of the system; [`io::ErrorKind::ConnectionRefused`] when nobody listens there, [`io::ErrorKind::TimedOut`] after `wait`.
    #[cfg(unix)]
    pub fn call(&self, port: u16, wait: Duration) -> io::Result<TcpStream> {
        for _ in 0..WIDTH {
            let from = self.first + self.next.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % WIDTH;
            match call_from(from, port, wait) {
                // Another connection to this app has the port, or had it a moment ago.
                Err(error) if matches!(error.kind(), io::ErrorKind::AddrInUse | io::ErrorKind::AddrNotAvailable) => {}
                done => return done,
            }
        }
        Err(io::Error::new(io::ErrorKind::AddrNotAvailable, "every port of the runner has a connection to this app"))
    }
}

#[cfg(test)]
#[path = "callers_test.rs"]
mod tests;
