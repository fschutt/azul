//! A door of an app: a port on the loopback of the runner that passes each connection on to a socket of the proxy, the one of its SQL relay or
//! one of the other ways out ([`crate::outside`]). The guest speaks TCP and has no Unix sockets (the engine answers `connect` to one with "Invalid argument"), and the runner has no
//! network but its loopback, so these ports are the ways out of it, and each leads to one place.
//!
//! The apps of all sites share the loopback of the runner. The engine lets an app connect to its own doors only ([`crate::ways`]), and what is behind
//! one asks for a password that only its app was given.

use std::{
    io::{Read, Write},
    net::{Shutdown, TcpStream},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
    thread,
    time::Duration,
};

use azlin_contain::Wall;

use crate::{
    inward::{wake, Listener},
    os::net::UnixStream,
    ports::{Lease, PortPool},
};

/// The most connections of one app through one door at once.
const MOST: usize = 128;
/// How many ports are tried when another program takes one between the lease and the bind.
const TRIES: usize = 5;

/// An open door; it closes when this is dropped. Connections that run go on to their end.
#[derive(Debug)]
pub struct DbDoor {
    lease: Lease,
    /// The folder of the version whose door it is.
    run_dir: PathBuf,
    stop: Arc<AtomicBool>,
}

impl DbDoor {
    /// Opens a port of `ports` that leads to `socket`, for the version with the folder `run_dir`.
    ///
    /// # Errors
    ///
    /// A sentence when no port is free or no thread can be started.
    pub fn open(ports: &Arc<PortPool>, socket: &Path, run_dir: &Path) -> Result<DbDoor, String> {
        for _ in 0..TRIES {
            let lease = ports.lease().ok_or("no free port for a door of the app")?;
            let Ok(listener) = Listener::bind(lease.port(), run_dir) else { continue };
            let stop = Arc::new(AtomicBool::new(false));
            let (flag, socket) = (Arc::clone(&stop), socket.to_path_buf());
            thread::Builder::new().name(format!("azrun-db-{}", lease.port())).spawn(move || crate::fault::again("azrun", "a door to a database", &|| flag.load(Ordering::SeqCst), &mut || accept(&listener, &socket, &flag))).map_err(|error| format!("cannot start a thread: {error}"))?;
            return Ok(DbDoor { lease, run_dir: run_dir.to_path_buf(), stop });
        }
        Err("no port for a door of the app can be opened".to_string())
    }

    #[must_use]
    pub fn port(&self) -> u16 {
        self.lease.port()
    }
}

impl Drop for DbDoor {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Wakes the thread that waits in `accept`, which then closes the port.
        wake(self.port(), &self.run_dir);
    }
}

struct Open(Arc<AtomicUsize>);

impl Drop for Open {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn accept(listener: &Listener, socket: &Path, stop: &AtomicBool) {
    let count = Arc::new(AtomicUsize::new(0));
    loop {
        let stream = listener.accept();
        if stop.load(Ordering::SeqCst) {
            return;
        }
        let Ok(app) = stream else {
            thread::sleep(Duration::from_millis(50));
            continue;
        };
        let before = count.fetch_add(1, Ordering::SeqCst);
        let open = Open(Arc::clone(&count));
        // A door whose proxy is away closes the connection: the driver of the app says that the server has gone.
        let Some(relay) = (before < MOST).then(|| UnixStream::connect(socket).ok()).flatten() else { continue };
        let _ = app.set_nodelay(true);
        let _ = thread::Builder::new().name("azrun-db".to_string()).spawn(move || {
            let _open = open;
            crate::fault::hold("azrun", &Wall::new(), "one connection to a database", || pass(&app, &relay));
        });
    }
}

/// Passes the bytes both ways until one side ends.
fn pass(app: &TcpStream, relay: &UnixStream) {
    thread::scope(|scope| {
        let _ = thread::Builder::new().spawn_scoped(scope, || {
            crate::fault::hold("azrun", &Wall::new(), "one way of a connection to a database", || copy(app, relay));
            // The app is gone: the relay sees the end, and its last words are not waited for.
            let _ = relay.shutdown(Shutdown::Both);
        });
        copy(relay, app);
        let _ = app.shutdown(Shutdown::Both);
        let _ = relay.shutdown(Shutdown::Both);
    });
}

fn copy(mut from: impl Read, mut to: impl Write) {
    let mut buffer = vec![0u8; 32 * 1024];
    loop {
        match from.read(&mut buffer) {
            Ok(0) => return,
            Ok(count) if to.write_all(&buffer[..count]).is_ok() => {}
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            _ => return,
        }
    }
}

#[cfg(test)]
#[path = "dbdoor_test.rs"]
mod tests;
