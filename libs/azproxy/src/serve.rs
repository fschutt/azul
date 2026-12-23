//! `azproxy serve`: the listeners and the loops that follow the places, in one process. The live version of a
//! site at the start is the one its `state/current` names, so a restart answers at once with what was verified before.
//!
//! A proxy serves many sites, each in its own folder `sites/<host>/`. The folders are looked at once a second: a folder
//! that appears is a new site (its live version, its certificate and its follower start), a folder that goes is a site
//! that stops. Every site has its own thread that follows its place, with its own waits and its own status, so a link
//! that is down or a file that is refused for one site changes nothing for the others. Beyond the setting `sites` a
//! folder is left alone and said once in the log.
//!
//! The listeners: the plain one on this computer's own address, always; and, when the config says HTTPS, the HTTPS
//! listener on the public address and, if there is a redirect port, a plain listener there that sends every visitor
//! to HTTPS. All are bound before any of them starts, so a port that is taken is a failure at the start, not a
//! listener that is missing. They open when the live versions of the sites are loaded ([`start_with`]).

use std::{
    collections::{BTreeMap, BTreeSet},
    io::Write as _,
    net::SocketAddr,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc, Arc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use azdrive_cli::{
    tools::{
        exit::{self, Failure},
        perm,
    },
    upload::Opener,
};
use azrun::watchdog::{self, Watched};
use azul_storage::Transport;

use crate::{
    acme_serve::{self, Renewer},
    acme_site::Responder,
    certs::Keeper,
    config::{Config, Exposure},
    limits::Limits,
    line::{self, Line},
    memory::{pinned_modified, MemoryPool, PinnedList},
    migrate,
    proxylist::ListPuller,
    pull::Puller,
    runner::Runner,
    server::{Clock, Mode, Server, Shared, Stop, Watch},
    site::Site,
    sites::Sites,
    status::{Connections, MOST_ADDRESSES},
    store::Store,
    tls::{self, Certificates, Policy},
};

/// Something that is tried again and again: its failure is said when it begins, and once more when it is over, so a full disk does not
/// fill its own journal.
#[derive(Debug)]
pub struct Trouble {
    what: &'static str,
    failing: bool,
}

impl Trouble {
    #[must_use]
    pub fn new(what: &'static str) -> Trouble {
        Trouble { what, failing: false }
    }

    /// The line for the log, when this result is another kind than the last one.
    pub fn note(&mut self, result: Result<(), String>) -> Option<String> {
        let was = std::mem::replace(&mut self.failing, result.is_err());
        match result {
            Err(why) if !was => Some(format!("{} cannot be written: {why} (said once, until it works again)", self.what)),
            Ok(()) if was => Some(format!("{} are written again", self.what)),
            _ => None,
        }
    }
}

/// One site that runs: its folder, the live version and the look at its certificate.
pub struct SiteRun {
    pub host: String,
    pub store: Store,
    pub shared: Arc<Shared>,
    /// The look at the certificate of this site; `None` without HTTPS.
    pub keeper: Option<Keeper>,
}

/// The sites of a proxy that run, and what is needed to start another: the folders are scanned with [`Fleet::scan`].
pub struct Fleet {
    proxy: Store,
    limits: Limits,
    policy: Option<Policy>,
    clock: Clock,
    pub sites: Arc<Sites>,
    /// The certificates in use, one for each site; `None` without HTTPS.
    pub certificates: Option<Arc<Certificates>>,
    pub runs: BTreeMap<String, Arc<SiteRun>>,
    /// The folders that were left alone because there is no room, so that the log says it once.
    noted: BTreeSet<String>,
    /// Whether [`Fleet::open`] leaves the live versions to [`load_all`] and the threads of the sites (a proxy that serves).
    lazy: bool,
    /// The pinned site list loaded from `control/pinned.txt`.
    pinned: PinnedList,
    /// The last observed mtime of `control/pinned.txt`.
    pinned_mtime: Option<std::time::SystemTime>,
}

impl Fleet {
    fn new(proxy: &Store, config: &Config, limits: &Limits, clock: &Clock, lazy: bool, log: &mut dyn FnMut(&str)) -> Fleet {
        let memory = Arc::new(MemoryPool::new(limits));
        let pinned = match PinnedList::load(proxy) {
            Ok(list) => list,
            Err(failure) => {
                log(&format!("no site is pinned in memory: {}", failure.message));
                PinnedList::default()
            }
        };
        let pinned_mtime = pinned_modified(proxy);
        let sites = Arc::new(Sites::with_memory(crate::app::socket_for(proxy.proxy_root()), memory).with_line(Arc::new(Line::new(line::Most::within(crate::limits::open_files_limit(), limits.connections), line::Outside::default()))));
        sites.uploads().open(proxy.clone());
        Fleet {
            proxy: proxy.clone(),
            limits: limits.clone(),
            policy: config.https.as_ref().map(|https| https.policy),
            clock: Arc::clone(clock),
            sites,
            certificates: config.https.as_ref().map(|_| Arc::new(Certificates::new())),
            runs: BTreeMap::new(),
            noted: BTreeSet::new(),
            lazy,
            pinned,
            pinned_mtime,
        }
    }

    fn open(&self, host: &str, log: &mut dyn FnMut(&str)) -> Option<Arc<SiteRun>> {
        let store = self.proxy.site(host).ok()?;
        if let Err(failure) = store.ensure() {
            log(&format!("{host}: not served: {}", failure.message));
            return None;
        }
        let is_pinned = self.pinned.contains(host);
        let site = if self.lazy {
            None
        } else {
            let site = load_current_with_pool(&store, &self.limits, host, is_pinned, self.sites.memory(), &mut |line| log(&format!("{host}: {line}")));
            match &site {
                Some(site) => log(&format!("{host}: live at the start: version {} ({} files)", site.version, site.files().len())),
                None => log(&format!("{host}: no live version at the start")),
            }
            site
        };
        let shared = Arc::new(Shared::new(site));
        for line in shared.visitor.look(&store, (self.clock)()) {
            log(&format!("{host}: {line}"));
        }
        shared.traffic.restore(&store);
        shared.kept.set_host(host);
        shared.kept.set_budget(self.sites.memory().clone());
        self.sites.memory().register(host, is_pinned, &shared);
        let keeper = self.certificates.as_ref().zip(self.policy).map(|(certificates, policy)| Keeper::new(Arc::clone(certificates), policy, host.to_string()));
        if let Some(keeper) = &keeper {
            if let (_, Some(line)) = keeper.look(&store, &self.limits, (self.clock)()) {
                log(&format!("{host}: {line}"));
            }
        }
        // Before the first request can reach it.
        if self.is_paused(host, &store, &shared) {
            self.sites.set_has_paused(true);
            shared.set_paused(true);
        }
        self.sites.add(host, Arc::clone(&shared));
        Some(Arc::new(SiteRun { host: host.to_string(), store, shared, keeper }))
    }

    /// Whether a site is paused now. A version that is there and not loaded yet does not say which other names the site has: with any pause on
    /// this server, nobody sees the site until it does.
    fn is_paused(&self, host: &str, store: &Store, shared: &Shared) -> bool {
        let live = shared.get();
        let waits = || live.is_none() && store.current().is_ok_and(|current| current.is_some());
        crate::pause::holds(self.proxy.root(), host, live.as_deref()) || (waits() && crate::pause::any(self.proxy.root()))
    }

    /// Looks at the folders: a new one is started, one that is gone is taken out. Returns the sites that were added and
    /// the ones that went.
    pub fn scan(&mut self, log: &mut dyn FnMut(&str)) -> (Vec<Arc<SiteRun>>, Vec<Arc<SiteRun>>) {
        let current_mtime = pinned_modified(&self.proxy);
        if current_mtime != self.pinned_mtime {
            self.pinned_mtime = current_mtime;
            match PinnedList::load(&self.proxy) {
                Ok(list) => {
                    self.pinned = list;
                    self.sites.memory().sync_pinned(&self.pinned);
                }
                Err(failure) => {
                    log(&format!("control/pinned.txt could not be reloaded; keeping previous list: {}", failure.message));
                }
            }
        }
        for run in self.runs.values() {
            for line in run.shared.visitor.look(&run.store, (self.clock)()) {
                log(&format!("{}: {line}", run.host));
            }
        }
        let names = self.proxy.site_names();
        let mut gone = Vec::new();
        for host in self.runs.keys().filter(|host| !names.contains(host)).cloned().collect::<Vec<_>>() {
            if let Some(run) = self.runs.remove(&host) {
                self.sites.remove(&host);
                self.sites.memory().unregister(&host);
                if let Some(certificates) = &self.certificates {
                    certificates.remove(&host);
                }
                log(&format!("{host}: the folder of the site is gone: it is not served any more"));
                gone.push(run);
            }
        }
        let mut added = Vec::new();
        let fresh: Vec<&String> = names.iter().filter(|host| !self.runs.contains_key(*host)).collect();
        for host in fresh {
            if self.runs.len() >= self.limits.sites {
                if self.noted.insert(host.clone()) {
                    log(&format!("{host}: not served: the proxy serves {} sites already, the most it takes (setting sites)", self.runs.len()));
                }
                continue;
            }
            self.noted.remove(host);
            if let Some(run) = self.open(host, log) {
                self.runs.insert(host.clone(), Arc::clone(&run));
                added.push(run);
            }
        }
        let paused: Vec<bool> = self.runs.iter().map(|(host, run)| self.is_paused(host, &run.store, &run.shared)).collect();
        if paused.contains(&true) {
            self.sites.set_has_paused(true);
        }
        for ((host, run), paused) in self.runs.iter().zip(&paused) {
            if run.shared.set_paused(*paused) {
                log(&format!("{host}: {}", if *paused { "paused: visitors get a short page and 503" } else { "goes on" }));
            }
            // the sockets that are open end with it
            self.sites.line().switch(host, line::command::is_on(&run.store) && !paused);
        }
        self.sites.set_has_paused(paused.contains(&true));
        self.sites.http2().look(self.proxy.root(), self.runs.iter().map(|(host, run)| (host.as_str(), &run.store)));
        (added, gone)
    }

    /// The site of a host that runs.
    #[must_use]
    pub fn run(&self, host: &str) -> Option<Arc<SiteRun>> {
        self.runs.get(host).cloned()
    }
}

/// Listeners that run, each in its own thread.
pub struct Started {
    /// The plain listener.
    pub addr: SocketAddr,
    /// The HTTPS listener, when the config has one.
    pub https_addr: Option<SocketAddr>,
    /// The listener that redirects to HTTPS, when the config has one.
    pub redirect_addr: Option<SocketAddr>,
    pub fleet: Fleet,
    stops: Vec<Stop>,
    watches: Vec<Watch>,
    threads: Vec<JoinHandle<()>>,
}

impl Started {
    /// The connections that every listener has open at `now`: how many, and the addresses that hold the most.
    #[must_use]
    pub fn connections(&self, now: u64) -> Connections {
        let mut held: BTreeMap<String, usize> = BTreeMap::new();
        for watch in &self.watches {
            for (address, count) in watch.addresses() {
                *held.entry(address).or_insert(0) += count;
            }
        }
        let mut addresses: Vec<(String, usize)> = held.into_iter().collect();
        addresses.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        addresses.truncate(MOST_ADDRESSES);
        Connections { checked: now, open: self.watches.iter().map(Watch::open).sum(), addresses }
    }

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
pub fn load_current(store: &Store, limits: &Limits, log: &mut dyn FnMut(&str)) -> Option<Site> {
    match store.current() {
        Ok(Some(dir)) => match Site::load_with(&dir, Some(limits)) {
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

/// [`load_current`], charging the proxy-wide [`MemoryPool`] and capping unpinned body buffers via LRU eviction.
pub fn load_current_with_pool(store: &Store, limits: &Limits, host: &str, pinned: bool, pool: &MemoryPool, log: &mut dyn FnMut(&str)) -> Option<Site> {
    match store.current() {
        Ok(Some(dir)) => {
            let budget = pool.budget_for_site(host, pinned, crate::memory::measure_version_memory(&dir), limits);
            match Site::load_with_budget(&dir, budget) {
                Ok(site) => Some(site),
                Err(failure) => {
                    log(&format!("the live version in {} cannot be loaded and is left out: {}", dir.display(), failure.message));
                    None
                }
            }
        }
        Ok(None) => None,
        Err(failure) => {
            log(&format!("the file that names the live version is not usable: {}", failure.message));
            None
        }
    }
}

/// Loads the live version of a site that has none in memory yet. A second caller waits for the first and finds it done.
pub fn load_first(store: &Store, limits: &Limits, shared: &Shared, memory: Option<&MemoryPool>, log: &mut dyn FnMut(&str)) {
    let _loads = shared.loads.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if shared.get().is_some() {
        return;
    }
    let loaded = match memory {
        Some(pool) => load_current_with_pool(store, limits, &store.site_name().unwrap_or_default(), shared.is_pinned(), pool, log),
        None => load_current(store, limits, log),
    };
    if let Some(site) = loaded {
        log(&format!("live at the start: version {} ({} files)", site.version, site.files().len()));
        shared.set(site);
    }
}

/// How long the ports stay closed after a start while the live versions are loaded. A closed port sends a browser to the next address of
/// the name, which is another server of the network; a 503 does not.
pub const CLOSED_AT_MOST: Duration = Duration::from_secs(20);

/// What a thread of [`load_all`] says about its site.
enum Loading {
    Line(String),
    Done,
}

/// Loads the live versions of all sites, each in a thread of its own, and waits for them, `patience` at most. A thread that is not done
/// by then goes on, and its site answers 503 with Retry-After until it is.
fn load_all(fleet: &Fleet, patience: Duration, log: &mut dyn FnMut(&str)) {
    let until = Instant::now() + patience;
    let (tx, rx) = mpsc::channel::<(String, Loading)>();
    let mut open: BTreeSet<String> = BTreeSet::new();
    for run in fleet.runs.values() {
        let (tx, run, limits, memory) = (tx.clone(), Arc::clone(run), fleet.limits.clone(), Arc::clone(fleet.sites.memory()));
        open.insert(run.host.clone());
        let host = run.host.clone();
        let started = thread::Builder::new().name("azproxy-load".to_string()).spawn(move || {
            load_first(&run.store, &limits, &run.shared, Some(memory.as_ref()), &mut |line| {
                // Nobody listens any more once the ports are open: the line of a late site goes to the log by itself.
                if tx.send((run.host.clone(), Loading::Line(line.to_string()))).is_err() {
                    // drop: not `eprintln!`, which panics when nobody reads the standard error any more
                    let _ = writeln!(std::io::stderr(), "{}: {line}", run.host);
                }
            });
            memory.refresh_from_shared();
            // drop: once the ports are open nobody waits for the end of a late site
            let _ = tx.send((run.host.clone(), Loading::Done));
        });
        if started.is_err() {
            open.remove(&host);
        }
    }
    drop(tx);
    while !open.is_empty() {
        match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
            Ok((host, Loading::Line(line))) => log(&format!("{host}: {line}")),
            Ok((host, Loading::Done)) => {
                open.remove(&host);
            }
            Err(_) => break,
        }
    }
    if !open.is_empty() {
        log(&format!("the ports open now, and these sites answer 503 until they are loaded: {}", open.into_iter().collect::<Vec<_>>().join(", ")));
    }
}

/// Makes the folders, moves the files of the first version into the folder of their site, loads the live versions and
/// the certificates of the sites there are, and starts listening.
///
/// # Errors
///
/// A failure of the folders (74) or of an address (78, 74, 2 for a plain address that is public).
pub fn start(store: &Store, config: &Config, limits: &Limits, clock: &Clock, log: &mut dyn FnMut(&str)) -> Result<Started, Failure> {
    start_with(store, config, limits, clock, log, None)
}

/// [`start`] for a proxy that serves: the live versions are loaded side by side, and the ports open when all are there or `patience` is
/// over. A site whose version is not loaded by then answers 503 with Retry-After until it is, so one large site does not hold up the others
/// for long.
///
/// # Errors
///
/// As [`start`].
pub fn start_with(store: &Store, config: &Config, limits: &Limits, clock: &Clock, log: &mut dyn FnMut(&str), patience: Option<Duration>) -> Result<Started, Failure> {
    // Only the folder itself: the folders of the files of a site are made in the folder of the site.
    perm::make_private_dir(store.root())?;
    let mut capped = limits.clone();
    if let Some(sentence) = crate::limits::open_files_limit().and_then(|open_files| capped.cap_by_open_files(open_files)) {
        log(&sentence);
    }
    let limits = &capped;
    for line in migrate::heal(store)? {
        log(&line);
    }
    if let Some(done) = migrate::run(store)? {
        log(&format!("the files of the first version are now the site {}: moved {}{}", done.host, done.moved.join(", "), if done.left.is_empty() { String::new() } else { format!("; left where they were because the site has them already: {}", done.left.join(", ")) }));
    }
    let mut fleet = Fleet::new(store, config, limits, clock, patience.is_some(), log);
    if patience.is_some() {
        // Before the listeners: the loop of the lists opens it.
        fleet.sites.uploads().wait_for_the_others(clock());
    }
    let _ = fleet.scan(log);
    if let Some(patience) = patience.filter(|patience| !patience.is_zero()) {
        load_all(&fleet, patience, log);
    }
    if fleet.runs.is_empty() {
        log("no site yet: run azproxy follow LINK --site HOST");
    }
    let mut servers = Vec::new();
    let plain = Server::bind_exposed(&config.bind, config.port, Mode::Plain, config.exposure, Arc::clone(&fleet.sites), limits.clone(), Arc::clone(clock))?.with_trusted(config.proxy_from.clone());
    let addr = plain.addr();
    log(&match config.exposure {
        Exposure::ThisComputer => format!("listening on http://{addr}/ (this computer only)"),
        Exposure::LocalNetwork => format!("listening on http://{addr}/ (the local network: plain HTTP, for debugging)"),
        Exposure::Public => format!("listening on http://{addr}/ (a PUBLIC address: plain HTTP, for debugging)"),
    });
    servers.push(plain);
    if !config.proxy_from.is_empty() {
        log(&format!("connections from {} start with a PROXY protocol v2 header, and the address in it is the visitor's (proxy-from)", config.proxy_from.to_text()));
    }
    let (mut https_addr, mut redirect_addr) = (None, None);
    if let (Some(https), Some(certificates)) = (&config.https, &fleet.certificates) {
        let tls_config = tls::server_config(Arc::clone(certificates), https.policy)?;
        let secure = Server::bind_mode(&https.bind, https.port, Mode::Tls { config: tls_config, certificates: Arc::clone(certificates) }, Arc::clone(&fleet.sites), limits.clone(), Arc::clone(clock))?.with_trusted(config.proxy_from.clone());
        let secure_port = secure.addr().port();
        https_addr = Some(secure.addr());
        log(&format!("listening on https://{}/ (key exchange: {})", secure.addr(), https.policy.word()));
        servers.push(secure);
        if let Some(port) = https.redirect_port {
            let redirect = Server::bind_mode(&https.bind, port, Mode::Redirect { https_port: secure_port, certificates: Arc::clone(certificates), acme: Some(Arc::new(Responder::new(store))), lists: Some(Arc::new(store.root().to_path_buf())) }, Arc::clone(&fleet.sites), limits.clone(), Arc::clone(clock))?.with_trusted(config.proxy_from.clone());
            redirect_addr = Some(redirect.addr());
            log(&format!("listening on http://{}/ (sends every request to https)", redirect.addr()));
            servers.push(redirect);
        }
    }
    let stops: Vec<Stop> = servers.iter().map(Server::stop_handle).collect();
    let watches: Vec<Watch> = servers.iter().map(Server::watch).collect();
    let mut threads = Vec::new();
    for server in servers {
        threads.push(thread::Builder::new().name("azproxy-listener".to_string()).spawn(move || server.run()).map_err(|error| Failure::io("the listener thread", &error))?);
    }
    Ok(Started { addr, https_addr, redirect_addr, fleet, stops, watches, threads })
}

/// Serves until `stop` is set: the listeners in threads, one thread for each site that follows its place, and this
/// one, which looks at the folders of the sites once a second and says what the sites say.
///
/// # Errors
///
/// As [`start`].
#[allow(clippy::too_many_arguments)]
pub fn serve(store: &Store, config: &Config, limits: &Limits, opener: &(dyn Opener + Sync), transport: &dyn Transport, clock: &Clock, stop: &AtomicBool, log: &mut dyn FnMut(&str)) -> Result<(), Failure> {
    let mut started = start_with(store, config, limits, clock, log, Some(CLOSED_AT_MOST))?;
    let memory_pool = Arc::clone(started.fleet.sites.memory());
    match crate::peers::hub::Hub::new(store, &started.fleet.sites, clock) {
        Ok(hub) => {
            // The apps that run already go on without a pause: what the runner has and where they run is known before the first request.
            hub.look_at_runner();
            hub.settle_seats();
            started.fleet.sites.set_hub(Arc::new(hub));
        }
        // A proxy with no key yet is in no network.
        Err(failure) => log(&format!("network: not started: {}", failure.message)),
    }
    let (tx, rx) = mpsc::channel::<String>();
    let restart = Arc::new(AtomicBool::new(false));
    let control_stop = Arc::new(AtomicBool::new(false));
    let mut restarting = false;
    // Goes up with every turn of the loop below, for the word to systemd that this program works.
    let turns = Arc::new(AtomicU64::new(0));
    thread::scope(|scope| {
        if let Some(watched) = Watched::of(&|name| std::env::var(name).ok(), std::process::id()) {
            let (flag, turns) = (Arc::clone(&control_stop), Arc::clone(&turns));
            let ports: Vec<SocketAddr> = [Some(started.addr), started.https_addr, started.redirect_addr].into_iter().flatten().collect();
            scope.spawn(move || {
                let mut seen = u64::MAX;
                watched.run(&flag, &mut || {
                    let turn = turns.load(Ordering::SeqCst);
                    std::mem::replace(&mut seen, turn) != turn && ports.iter().all(|port| watchdog::answers(*port, Duration::from_secs(10)))
                });
            });
        }
        // The pull of the control link: one thread for the proxy, whatever the number of sites.
        scope.spawn({
            let (flag, restart, tx) = (Arc::clone(&control_stop), Arc::clone(&restart), tx.clone());
            move || {
                Puller { store, limits, transport }.run(clock, &flag, &restart, &mut |line| {
                    let _ = tx.send(format!("control: {line}"));
                });
            }
        });
        // The signed proxy lists of the networks of this server: one thread asks the peers of each list for a newer one.
        scope.spawn({
            let (flag, tx, uploads) = (Arc::clone(&control_stop), tx.clone(), Arc::clone(started.fleet.sites.uploads()));
            move || {
                ListPuller { store, limits, transport: &crate::proxylist::peer_transport() }.run_and_tell(clock, &flag, &mut |sites, log| uploads.heard(sites).into_iter().for_each(|line| log(&line)), &mut |line| {
                    let _ = tx.send(format!("list: {line}"));
                });
            }
        });
        // The pages of the apps: made again when their time is up, one thread for the proxy.
        scope.spawn({
            let flag = Arc::clone(&control_stop);
            let around = Arc::new(crate::app::Here::new(store, config));
            let renderer = crate::kept::run::Renderer::new(Arc::clone(&started.fleet.sites), around, Arc::clone(clock));
            move || renderer.run(&flag)
        });
        // The other servers of the networks: how they stand, and the apps they run for this one.
        if let Some(hub) = started.fleet.sites.hub().cloned() {
            let (flag, tx) = (Arc::clone(&control_stop), tx.clone());
            scope.spawn(move || {
                hub.run(&flag, &mut |line| {
                    let _ = tx.send(format!("network: {line}"));
                });
            });
        }
        // The numbers of the other servers, so that each has those of all.
        if let Some(hub) = started.fleet.sites.hub().cloned() {
            let (flag, tx, sites) = (Arc::clone(&control_stop), tx.clone(), Arc::clone(&started.fleet.sites));
            scope.spawn(move || {
                crate::numbers::sync::run(&sites, &hub, &flag, &mut |line| {
                    let _ = tx.send(format!("network: {line}"));
                });
            });
        }
        // The numbers of the visitors: one thread for the proxy, whatever the number of sites.
        scope.spawn({
            let (flag, tx, sites, runtime) = (Arc::clone(&control_stop), tx.clone(), Arc::clone(&started.fleet.sites), config.runtime.clone());
            move || {
                crate::numbers::keep::run(store, &sites, runtime.as_deref(), clock, &flag, &mut |line| {
                    let _ = tx.send(line.to_string());
                });
            }
        });
        // The certificates that are kept by ACME: one thread for the proxy, whatever the number of sites.
        if config.https.is_some() {
            scope.spawn({
                let (flag, tx) = (Arc::clone(&control_stop), tx.clone());
                let roots = acme_serve::test_roots_file(&store.acme_dir());
                move || {
                    let connect = move |directory: &str, now: u64| acme_serve::connect_real(directory, now, roots.as_deref());
                    let sleep = |seconds: u64| thread::sleep(Duration::from_secs(seconds));
                    Renewer { proxy: store, limits, connect: &connect, sleep: &sleep }.run(clock, &flag, &mut |line| {
                        let _ = tx.send(format!("acme: {line}"));
                    });
                }
            });
        }
        let mut flags: BTreeMap<String, Arc<AtomicBool>> = BTreeMap::new();
        let mut pending: Vec<Arc<SiteRun>> = started.fleet.runs.values().cloned().collect();
        let mut ticks = 0u32;
        let mut telemetry = Trouble::new("the files for azproxy status");
        loop {
            for run in pending.drain(..) {
                if let Some(hub) = started.fleet.sites.hub() {
                    run.shared.set_hub(Arc::clone(hub));
                }
                let flag = Arc::new(AtomicBool::new(false));
                flags.insert(run.host.clone(), Arc::clone(&flag));
                let tx = tx.clone();
                let memory_pool = Arc::clone(&memory_pool);
                scope.spawn(move || {
                    let runner = Runner { store: &run.store, limits, opener, transport, shared: &run.shared, keeper: run.keeper.as_ref(), memory: Some(memory_pool.as_ref()) };
                    runner.run(clock, &flag, &mut |line| {
                        let _ = tx.send(format!("{}: {line}", run.host));
                    });
                });
            }
            while let Ok(line) = rx.try_recv() {
                log(&line);
            }
            if stop.load(Ordering::SeqCst) {
                break;
            }
            if restart.load(Ordering::SeqCst) {
                restarting = true;
                break;
            }
            thread::sleep(Duration::from_millis(100));
            ticks = ticks.wrapping_add(1);
            turns.fetch_add(1, Ordering::SeqCst);
            // What `azproxy status` shows of the connections and memory pool, every five seconds.
            if ticks.is_multiple_of(50) {
                let now = clock();
                let memory = started.fleet.sites.memory().snapshot(now);
                // Every site has its turn, whatever happened to the one before it.
                let mut counted = Ok(());
                for run in started.fleet.runs.values() {
                    counted = counted.and(crate::autoback::tick(run, &memory, now, log));
                }
                let written = started.connections(now).save(store).and_then(|()| memory.save(store)).and(counted);
                if let Some(line) = telemetry.note(written.map_err(|failure| failure.message)) {
                    log(&line);
                }
            }
            if ticks.is_multiple_of(10) {
                for line in started.fleet.sites.uploads().take_notes() {
                    log(&line);
                }
                let (added, gone) = started.fleet.scan(log);
                for run in gone {
                    if let Some(flag) = flags.remove(&run.host) {
                        flag.store(true, Ordering::SeqCst);
                    }
                }
                pending.extend(added);
            }
        }
        for flag in flags.values() {
            flag.store(true, Ordering::SeqCst);
        }
        control_stop.store(true, Ordering::SeqCst);
    });
    while let Ok(line) = rx.try_recv() {
        log(&line);
    }
    started.stop();
    if restarting {
        return Err(Failure::new(exit::TRY_LATER, "restart", "the settings of a signed record are to be read: the proxy ends so that the service manager starts it again"));
    }
    Ok(())
}

#[cfg(test)]
#[path = "serve_test.rs"]
mod tests;
