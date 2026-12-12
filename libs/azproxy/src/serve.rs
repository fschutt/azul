//! `azproxy serve`: the listeners and the loop that follows the place, in one process. The live version at
//! the start is the one `state/current` names, so a restart answers at once with what was verified before.
//!
//! The listeners: the plain one on this computer's own address, always; and, when the config says HTTPS, the HTTPS
//! listener on the public address and, if there is a redirect port, a plain listener there that sends every visitor
//! to HTTPS. All are bound before any of them starts, so a port that is taken is a failure at the start, not a
//! listener that is missing.

use std::{
    net::SocketAddr,
    sync::{atomic::AtomicBool, Arc},
    thread::{self, JoinHandle},
};

use azdrive_cli::{tools::exit::Failure, upload::Opener};
use azul_storage::Transport;

use crate::{
    certs::Keeper,
    config::Config,
    limits::Limits,
    runner::Runner,
    server::{Clock, Mode, Server, Shared, Stop},
    site::Site,
    store::Store,
    tls::{self, Certificates},
};

/// Listeners that run, each in its own thread.
pub struct Started {
    /// The plain listener.
    pub addr: SocketAddr,
    /// The HTTPS listener, when the config has one.
    pub https_addr: Option<SocketAddr>,
    /// The listener that redirects to HTTPS, when the config has one.
    pub redirect_addr: Option<SocketAddr>,
    pub shared: Arc<Shared>,
    /// The certificate in use and the look at it; `None` without HTTPS.
    pub keeper: Option<Keeper>,
    stops: Vec<Stop>,
    threads: Vec<JoinHandle<()>>,
}

impl Started {
    /// Stops the listeners and waits for them.
    pub fn stop(self) {
        for stop in &self.stops {
            stop.stop();
        }
        for thread in self.threads {
            let _ = thread.join();
        }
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

/// Makes the folders, loads the live version and the certificate, and starts listening.
///
/// # Errors
///
/// A failure of the folders (74) or of an address (78, 74, 2 for a plain address that is public).
pub fn start(store: &Store, config: &Config, limits: &Limits, clock: &Clock, log: &mut dyn FnMut(&str)) -> Result<Started, Failure> {
    store.ensure()?;
    let site = load_current(store, log);
    match &site {
        Some(site) => log(&format!("live at the start: version {} ({} files)", site.version, site.files().len())),
        None => log("no live version at the start"),
    }
    let shared = Arc::new(Shared::new(site));
    let mut servers = Vec::new();
    let plain = Server::bind(&config.bind, config.port, Arc::clone(&shared), limits.clone(), Arc::clone(clock))?;
    let addr = plain.addr();
    log(&format!("listening on http://{addr}/ (this computer only)"));
    servers.push(plain);
    let (mut https_addr, mut redirect_addr, mut keeper) = (None, None, None);
    if let Some(https) = &config.https {
        let certificates = Arc::new(Certificates::new());
        let held = Keeper { certificates: Arc::clone(&certificates), policy: https.policy };
        if let (_, Some(line)) = held.look(store, limits, clock()) {
            log(&line);
        }
        let tls_config = tls::server_config(Arc::clone(&certificates), https.policy)?;
        let secure = Server::bind_mode(&https.bind, https.port, Mode::Tls { config: tls_config, certificates: Arc::clone(&certificates) }, Arc::clone(&shared), limits.clone(), Arc::clone(clock))?;
        let secure_port = secure.addr().port();
        https_addr = Some(secure.addr());
        log(&format!("listening on https://{}/ (key exchange: {})", secure.addr(), https.policy.word()));
        servers.push(secure);
        if let Some(port) = https.redirect_port {
            let redirect = Server::bind_mode(&https.bind, port, Mode::Redirect { https_port: secure_port, certificates: Arc::clone(&certificates) }, Arc::clone(&shared), limits.clone(), Arc::clone(clock))?;
            redirect_addr = Some(redirect.addr());
            log(&format!("listening on http://{}/ (sends every request to https)", redirect.addr()));
            servers.push(redirect);
        }
        keeper = Some(held);
    }
    let stops: Vec<Stop> = servers.iter().map(Server::stop_handle).collect();
    let mut threads = Vec::new();
    for server in servers {
        threads.push(thread::Builder::new().name("azproxy-listener".to_string()).spawn(move || server.run()).map_err(|error| Failure::io("the listener thread", &error))?);
    }
    Ok(Started { addr, https_addr, redirect_addr, shared, keeper, stops, threads })
}

/// Serves until `stop` is set: the listener in a thread, the look at the place on this one.
///
/// # Errors
///
/// As [`start`].
pub fn serve(store: &Store, config: &Config, limits: &Limits, opener: &dyn Opener, transport: &dyn Transport, clock: &Clock, stop: &AtomicBool, log: &mut dyn FnMut(&str)) -> Result<(), Failure> {
    let started = start(store, config, limits, clock, log)?;
    Runner { store, limits, opener, transport, shared: &started.shared, keeper: started.keeper.as_ref() }.run(clock, stop, log);
    started.stop();
    Ok(())
}

#[cfg(test)]
#[path = "serve_test.rs"]
mod tests;
