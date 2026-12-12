//! `azproxy serve`: the listener and the loop that follows the place, in one process. The live version at
//! the start is the one `state/current` names, so a restart answers at once with what was verified before.

use std::{
    net::SocketAddr,
    sync::{atomic::AtomicBool, Arc},
    thread::{self, JoinHandle},
};

use azdrive_cli::{tools::exit::Failure, upload::Opener};

use crate::{
    config::Config,
    limits::Limits,
    runner::Runner,
    server::{Clock, Server, Shared, Stop},
    site::Site,
    store::Store,
};

/// A listener that runs in its own thread.
pub struct Started {
    pub addr: SocketAddr,
    pub shared: Arc<Shared>,
    stop: Stop,
    thread: JoinHandle<()>,
}

impl Started {
    /// Stops the listener and waits for it.
    pub fn stop(self) {
        self.stop.stop();
        let _ = self.thread.join();
    }
}

/// The live version of a state folder: the one `state/current` names. A version that cannot be loaded is left
/// out, with a line for the log, and the proxy waits for the next look.
pub fn load_current(store: &Store, log: &mut dyn FnMut(&str)) -> Option<Site> {
    match store.current() {
        Ok(Some(dir)) => match Site::load(&dir) {
            Ok(site) => Some(site),
            Err(failure) => {
                log(&format!("the live version in {} cannot be loaded and is left out: {}", dir.display(), failure.message));
                None
            }
        },
        Ok(None) => None,
        Err(failure) => {
            log(&format!("the file that names the live version is not usable: {}", failure.message));
            None
        }
    }
}

/// Makes the folders, loads the live version, and starts listening.
///
/// # Errors
///
/// A failure of the folders (74) or of the address (78, 74).
pub fn start(store: &Store, config: &Config, limits: &Limits, clock: &Clock, log: &mut dyn FnMut(&str)) -> Result<Started, Failure> {
    store.ensure()?;
    let site = load_current(store, log);
    match &site {
        Some(site) => log(&format!("live at the start: version {} ({} files)", site.version, site.files().len())),
        None => log("no live version at the start"),
    }
    let shared = Arc::new(Shared::new(site));
    let server = Server::bind(&config.bind, config.port, Arc::clone(&shared), limits.clone(), Arc::clone(clock))?;
    let (addr, stop) = (server.addr(), server.stop_handle());
    log(&format!("listening on http://{addr}/"));
    let thread = thread::Builder::new().name("azproxy-listener".to_string()).spawn(move || server.run()).map_err(|error| Failure::io("the listener thread", &error))?;
    Ok(Started { addr, shared, stop, thread })
}

/// Serves until `stop` is set: the listener in a thread, the look at the place on this one.
///
/// # Errors
///
/// As [`start`].
pub fn serve(store: &Store, config: &Config, limits: &Limits, opener: &dyn Opener, clock: &Clock, stop: &AtomicBool, log: &mut dyn FnMut(&str)) -> Result<(), Failure> {
    let started = start(store, config, limits, clock, log)?;
    Runner { store, limits, opener, shared: &started.shared }.run(clock, stop, log);
    started.stop();
    Ok(())
}

#[cfg(test)]
#[path = "serve_test.rs"]
mod tests;
