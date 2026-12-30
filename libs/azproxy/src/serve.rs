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
//! listener that is missing. What comes before they open, and in which order, is in [`opening`].

use std::{
    collections::{BTreeMap, BTreeSet},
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
    clock::Clock,
    config::Config,
    limits::Limits,
    line::{self, Line},
    memory::{pinned_modified, MemoryPool, PinnedList},
    pull::Puller,
    runner::Runner,
    server::{Mode, Server, Shared, Stop, Watch},
    site::Site,
    sites::Sites,
    status::{Connections, MemoryStatus, MOST_ADDRESSES},
    store::{
        rooms::{self, NetworkRoom},
        served::{self, Copy, OldSite, Served},
        Store,
    },
    tls::{self, Certificates, Policy},
};

mod opening;
pub use opening::{is_held_back, load_first, take_plan, CLOSED_AT_MOST};
use opening::Ready;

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

/// What the main loop saw at one moment, for the files that `azproxy status` reads.
struct Seen {
    now: u64,
    connections: Connections,
    memory: MemoryStatus,
    runs: Vec<Arc<SiteRun>>,
}

/// The way from the main loop to the thread that writes those files. The loop does not wait until they are written: systemd starts a program anew
/// whose loop stands still, and a disk that takes no writes for two minutes would then take every site away. What is read has a thread as well
/// ([`look_at_folders`]).
struct ToTheDisk {
    way: mpsc::SyncSender<Seen>,
    late: Trouble,
}

impl ToTheDisk {
    fn new() -> (ToTheDisk, mpsc::Receiver<Seen>) {
        let (way, seen) = mpsc::sync_channel(1);
        (ToTheDisk { way, late: Trouble::new("the files for azproxy status") }, seen)
    }

    /// Gives `seen` to the thread, or drops it when one from before still waits. The line for the log when that begins and when it is over.
    fn hand(&mut self, seen: Seen) -> Option<String> {
        self.late.note(self.way.try_send(seen).map_err(|_| "the disk has not taken the last ones yet".to_string()))
    }
}

/// Writes what comes over the way, until the main loop is over.
fn write_what_was_seen(store: &Store, seen: &mpsc::Receiver<Seen>, telemetry: &mut Trouble, log: &mut dyn FnMut(&str)) {
    for Seen { now, connections, memory, runs } in seen {
        // Every site has its turn, whatever happened to the one before it.
        let mut counted = Ok(());
        for run in &runs {
            counted = counted.and(crate::autoback::tick(run, &memory, now, log));
        }
        let written = connections.save(store).and_then(|()| memory.save(store)).and(counted);
        if let Some(line) = telemetry.note(written.map_err(|failure| failure.message)) {
            log(&line);
        }
    }
}

/// What the thread that looks at the folders says to the main loop.
enum Look {
    /// The sites that came and the ones that went since the last look, and all that run now.
    Done { added: Vec<Arc<SiteRun>>, gone: Vec<Arc<SiteRun>>, runs: Vec<Arc<SiteRun>> },
    /// A command moved this server to another network, or out of its own. No look comes after it: a new start opens the folder of that one, and
    /// nothing of this one is carried over in the memory.
    Moved,
}

/// Looks at the folders of the sites until `stop` is set: at once when one comes or goes, and once a second. This has a thread of its own, because a disk
/// can take minutes for an answer, and the main loop goes on meanwhile.
fn look_at_folders(fleet: &mut Fleet, store: &Store, stop: &AtomicBool, says: &mpsc::Sender<Look>, log: &mut dyn FnMut(&str)) {
    let mut ticks = 0u32;
    while !stop.load(Ordering::SeqCst) {
        let second = ticks.is_multiple_of(10);
        if second && matches!(rooms::counts(store), Ok(false)) {
            // drop: the main loop is over already, and that is what this look says as well
            let _ = says.send(Look::Moved);
            return;
        }
        if second || fleet.has_news() {
            let (added, gone) = fleet.scan(log);
            if says.send(Look::Done { added, gone, runs: fleet.runs.values().cloned().collect() }).is_err() {
                return;
            }
        }
        thread::sleep(Duration::from_millis(100));
        ticks = ticks.wrapping_add(1);
    }
}

/// How long the main loop waits for a look at the folders before it says so in the log.
const LOOK_IS_LATE: Duration = Duration::from_secs(60);

/// When the last look at the folders was over, so that the log says it once when the disk does not answer, and once when it does again.
struct Looks {
    last: Instant,
    late: bool,
}

impl Looks {
    fn new(now: Instant) -> Looks {
        Looks { last: now, late: false }
    }

    /// A look is over. The line for the log when the one before took long.
    fn over(&mut self, now: Instant) -> Option<String> {
        self.last = now;
        std::mem::replace(&mut self.late, false).then(|| "the folders of the sites are looked at again".to_string())
    }

    /// The line for the log when the look that runs begins to take long.
    fn wait(&mut self, now: Instant) -> Option<String> {
        let begins = !self.late && now.saturating_duration_since(self.last) >= LOOK_IS_LATE;
        self.late |= begins;
        begins.then(|| format!("the disk has not answered for {} s: the sites that run are served, and new sites and new versions wait (said once, until it answers)", LOOK_IS_LATE.as_secs()))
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
    /// The folder of the network that the server is in, for whoever speaks with the other servers.
    room: NetworkRoom,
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
    /// Whether [`Fleet::open`] leaves the live versions to [`opening::load`] and the threads of the sites (a proxy that serves).
    lazy: bool,
    /// The pinned site list loaded from `control/pinned.txt`.
    pinned: PinnedList,
    /// The last observed mtime of `control/pinned.txt`.
    pinned_mtime: Option<std::time::SystemTime>,
    /// When a folder came to the folder of the sites or went from it, as the last [`Fleet::scan`] found it.
    folders: Option<std::time::SystemTime>,
    /// The hosts whose copies of before are over, as the folder of now says ([`served::end_before`]).
    over: BTreeSet<String>,
    /// What was said about a host that nobody knows the copy of, so that the log says it once.
    unread: BTreeMap<String, String>,
    /// For the copies of before: the last time at which everybody was signed out by an order of now.
    signed_out: BTreeMap<String, u64>,
}

/// What the folders say about a host.
enum Found {
    Copy(Copy),
    /// A file could not be read that says which copy answers. The one that runs goes on, and none begins.
    NotKnown,
}

/// When a folder last came to the folder of the sites or went from it.
fn folders_changed(proxy: &Store) -> Option<std::time::SystemTime> {
    std::fs::metadata(proxy.sites_dir()).and_then(|meta| meta.modified()).ok()
}

impl Fleet {
    fn new(room: &NetworkRoom, config: &Config, limits: &Limits, clock: &Clock, lazy: bool, log: &mut dyn FnMut(&str)) -> Fleet {
        let proxy = room.store();
        let memory = Arc::new(MemoryPool::new(limits));
        let pinned = match PinnedList::load(proxy) {
            Ok(list) => list,
            Err(failure) => {
                log(&format!("no site is pinned in memory: {}", failure.message));
                PinnedList::default()
            }
        };
        let pinned_mtime = pinned_modified(proxy);
        let sites = Arc::new(Sites::with_memory(crate::runner_says::link(proxy), memory).with_line(Arc::new(Line::new(line::Most::within(crate::limits::open_files_limit(), limits.connections), line::Outside::default()))));
        sites.uploads().open(proxy.clone());
        Fleet {
            room: room.clone(),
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
            folders: None,
            over: BTreeSet::new(),
            unread: BTreeMap::new(),
            signed_out: BTreeMap::new(),
        }
    }

    /// Whether a site came or went since the last [`Fleet::scan`]: one look at one date, so it is asked every tenth of a second and a new site
    /// answers at once.
    #[must_use]
    pub fn has_news(&self) -> bool {
        folders_changed(&self.proxy) != self.folders
    }

    /// Starts the copy of a site. `replaces`: another copy of it runs still, and goes on for the visitors until the versions of this one are loaded.
    fn open(&self, host: &str, copy: &Copy, replaces: bool, log: &mut dyn FnMut(&str)) -> Option<Arc<SiteRun>> {
        let store = copy.site().clone();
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
        if let Copy::Before(old) = copy {
            shared.set_before(Arc::new(OldSite::clone(old)));
            log(&format!("{host}: the copy of the network from before answers, until the owner publishes this site in the network of now"));
        }
        for line in shared.visitor.look(&store, (self.clock)()) {
            log(&format!("{host}: {line}"));
        }
        shared.traffic.restore(&store);
        shared.kept.set_host(host);
        shared.kept.set_budget(self.sites.memory().clone());
        if replaces {
            self.sites.memory().unregister(host);
        }
        self.sites.memory().register(host, is_pinned, &shared);
        if replaces && self.lazy {
            // A file that this program has a fault with leaves the site without a version, as at a start ([`opening::load`]).
            crate::fault::hold(&azlin_contain::Wall::new(), format_args!("the loading of {host}"), || {
                load_first(&store, &self.limits, &shared, Some(self.sites.memory()), &mut |line| log(&format!("{host}: {line}")));
            });
        }
        let places = Served::look(&self.proxy).map(|served| served.certificates(host)).unwrap_or_default();
        let keeper = self.certificates.as_ref().zip(self.policy).map(|(certificates, policy)| Keeper::new(Arc::clone(certificates), policy, host.to_string()).from_places(places));
        if let Some(certificates) = self.certificates.as_ref().filter(|_| replaces) {
            certificates.remove(host);
        }
        if let Some(keeper) = &keeper {
            if let (_, Some(line)) = keeper.look(&store, &self.limits, (self.clock)()) {
                log(&format!("{host}: {line}"));
            }
        }
        // Before the first request can reach it.
        if self.shut(host, &store, &shared).is_some() {
            self.sites.set_has_paused(true);
            shared.set_paused(true);
        }
        self.sites.add(host, Arc::clone(&shared));
        if replaces {
            // The pages that are open hold sockets of the other copy.
            self.sites.line().forget(host);
        }
        Some(Arc::new(SiteRun { host: host.to_string(), store, shared, keeper }))
    }

    /// Why visitors get nothing of a site now but a short page, `None` for a site that is shown. A version that is there and not loaded yet does not say which other names the site has: with any pause on
    /// this server, nobody sees the site until it does.
    fn shut(&self, host: &str, store: &Store, shared: &Shared) -> Option<String> {
        let live = shared.get();
        let waits = || live.is_none() && store.current().is_ok_and(|current| current.is_some());
        let paused = |is: bool| is.then(|| "paused".to_string());
        // The app of another host answers for this one. When one of the two is a copy of before, the pages of one version would go with the app of another one.
        let main = shared.app_name().filter(|name| name != host).and_then(|name| Some((self.sites.get(&name)?, name)));
        if let Some((_, name)) = main.filter(|(main, _)| main.of_before().is_some() != shared.of_before().is_some()) {
            return Some(format!("its app is the one of {name}, which answers in the other network"));
        }
        let Some(old) = shared.of_before() else {
            return paused(crate::pause::holds(&self.proxy, host, live.as_deref()) || (waits() && crate::pause::any(&self.proxy)));
        };
        if self.signed_out.get(host).copied().unwrap_or(0) < old.signed_out((self.clock)()) {
            return Some("the owner signed everybody out, and that is not written down here yet".to_string());
        }
        let names = live.as_ref().and_then(|site| site.meta.as_ref()).map(|meta| meta.site.hosts.clone()).unwrap_or_default();
        old.shut(&names, (self.clock)()).or_else(|| paused(waits() && old.knows_a_pause()))
    }

    /// Ends the sessions of the copies of before when the owner signed everybody out in the network of now.
    fn sign_out(&mut self, log: &mut dyn FnMut(&str)) {
        let now = (self.clock)();
        for (host, run) in &self.runs {
            let Some(old) = run.shared.of_before() else { continue };
            let at = old.signed_out(now);
            if at <= self.signed_out.get(host).copied().unwrap_or(0) {
                continue;
            }
            match crate::visitor::journal::end_everybody(&run.store, at, now) {
                Ok(()) => {
                    self.signed_out.insert(host.clone(), at);
                }
                Err(failure) => log(&format!("{host}: visitors get nothing of it until their sessions are ended: {}", failure.message)),
            }
        }
    }

    /// Which copy of each site answers now. Before a copy of now answers for the first time, its folder says that the ones of before are over.
    fn find(&mut self, log: &mut dyn FnMut(&str)) -> BTreeMap<String, Found> {
        let mut unread = BTreeMap::new();
        let mut found: BTreeMap<String, Found> = match Served::look(&self.proxy) {
            Ok(served) => {
                let copies = served.copies();
                let known = copies.into_iter().map(|(host, copy)| match copy {
                    Ok(copy) => (host, Found::Copy(copy)),
                    Err(failure) => {
                        unread.insert(host.clone(), failure.message);
                        (host, Found::NotKnown)
                    }
                });
                known.collect()
            }
            Err(failure) => {
                unread.insert(String::new(), failure.message);
                self.proxy.site_names().into_iter().chain(self.runs.keys().cloned()).map(|host| (host, Found::NotKnown)).collect()
            }
        };
        // What the folder of now says for sure is enough.
        for (host, what) in &mut found {
            if matches!(what, Found::NotKnown) && !self.runs.contains_key(host) && served::is_over(&self.proxy, host).unwrap_or(false) {
                if let Some(site) = self.proxy.site(host).ok().filter(|site| site.root().is_dir()) {
                    *what = Found::Copy(Copy::Now(site));
                }
            }
        }
        // A site of now that names `www.example.org` as well takes that name over from a copy of before.
        let live = self.runs.values().filter(|run| run.shared.of_before().is_none()).filter_map(|run| run.shared.get());
        let named: BTreeSet<String> = live.filter_map(|site| site.meta.as_ref().map(|meta| meta.site.hosts.clone())).flatten().collect();
        found.retain(|host, what| !(matches!(what, Found::Copy(Copy::Before(_))) && named.contains(host) && self.end_before(host, &mut unread)));
        for (host, what) in &mut found {
            let Found::Copy(Copy::Now(site)) = what else { continue };
            // One whose live version is not there yet did not answer yet.
            if site.current().is_ok_and(|current| current.is_some()) && !self.end_before(host, &mut unread) && self.runs.get(host).is_some_and(|run| run.shared.of_before().is_some()) {
                *what = Found::NotKnown;
            }
        }
        for (host, why) in &unread {
            if self.unread.get(host) != Some(why) {
                let what = if host.is_empty() { String::new() } else { format!("{host}: ") };
                log(&format!("{what}which copy of a site answers is not known, so what runs goes on: {why}"));
            }
        }
        self.unread = unread;
        found
    }

    /// Writes that the copies of `host` from before are over; false when that cannot be written.
    fn end_before(&mut self, host: &str, unread: &mut BTreeMap<String, String>) -> bool {
        if self.over.contains(host) {
            return true;
        }
        match served::end_before(&self.proxy, host) {
            Ok(()) => self.over.insert(host.to_string()),
            Err(failure) => {
                unread.insert(host.to_string(), failure.message);
                false
            }
        }
    }

    /// Looks at the folders: a new one is started, one that is gone is taken out, and where another copy answers now, that one takes the place. Returns the sites
    /// that were added and the ones that went.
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
        self.sign_out(log);
        for run in self.runs.values() {
            for line in run.shared.visitor.look(&run.store, (self.clock)()) {
                log(&format!("{}: {line}", run.host));
            }
        }
        // The date first: a folder that comes while they are read is news for the next look.
        self.folders = folders_changed(&self.proxy);
        let found = self.find(log);
        let mut gone = Vec::new();
        for host in self.runs.keys().filter(|host| !found.contains_key(*host)).cloned().collect::<Vec<_>>() {
            if let Some(run) = self.runs.remove(&host) {
                self.signed_out.remove(&host);
                self.over.remove(&host);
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
        for (host, copy) in &found {
            let Found::Copy(copy) = copy else { continue };
            let replaces = match self.runs.get(host) {
                Some(run) if run.store.root() == copy.site().root() => continue,
                Some(_) => true,
                None => false,
            };
            if !replaces && self.runs.len() >= self.limits.sites {
                if self.noted.insert(host.clone()) {
                    log(&format!("{host}: not served: the proxy serves {} sites already, the most it takes (setting sites)", self.runs.len()));
                }
                continue;
            }
            self.noted.remove(host);
            if let Some(run) = self.open(host, copy, replaces, log) {
                self.signed_out.remove(host);
                gone.extend(self.runs.insert(host.clone(), Arc::clone(&run)));
                added.push(run);
            }
        }
        self.settle_pauses(log);
        self.sites.http2().look(self.proxy.base_root(), self.runs.iter().map(|(host, run)| (host.as_str(), &run.store)));
        (added, gone)
    }

    /// Which sites are paused now: as the pauses on this server say, and the other names in the versions that are loaded.
    fn settle_pauses(&self, log: &mut dyn FnMut(&str)) {
        let paused: Vec<Option<String>> = self.runs.iter().map(|(host, run)| self.shut(host, &run.store, &run.shared)).collect();
        let any = paused.iter().any(Option::is_some);
        if any {
            self.sites.set_has_paused(true);
        }
        for ((host, run), paused) in self.runs.iter().zip(&paused) {
            if run.shared.set_paused(paused.is_some()) {
                log(&format!("{host}: {}", paused.as_ref().map_or_else(|| "goes on".to_string(), |why| format!("{why}: visitors get a short page and 503"))));
            }
            // the sockets that are open end with it
            self.sites.line().switch(host, crate::line_command::is_on(&run.store) && paused.is_none());
        }
        self.sites.set_has_paused(any);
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

/// The connections that the listeners have open at `now`: how many, and the addresses that hold the most.
fn connections(watches: &[Watch], now: u64) -> Connections {
    let mut held: BTreeMap<String, usize> = BTreeMap::new();
    for watch in watches {
        for (address, count) in watch.addresses() {
            *held.entry(address).or_insert(0) += count;
        }
    }
    let mut addresses: Vec<(String, usize)> = held.into_iter().collect();
    addresses.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    addresses.truncate(MOST_ADDRESSES);
    Connections { checked: now, open: watches.iter().map(Watch::open).sum(), addresses }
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

/// Makes the folders, loads the live versions and the certificates of the sites there are, and starts listening.
///
/// # Errors
///
/// A failure of the folders (74) or of an address (78, 74, 2 for a plain address that is public).
pub fn start(room: &NetworkRoom, config: &Config, limits: &Limits, clock: &Clock, log: &mut dyn FnMut(&str)) -> Result<Started, Failure> {
    start_with(room, config, limits, clock, log, None, &|| {})
}

/// [`start`] for a proxy that serves: the live versions are loaded side by side, and the ports open when all are there or `patience` is
/// over. A site whose version is not loaded by then answers 503 with Retry-After until it is, so one large site does not hold up the others
/// for long. `word` is called after each step: a start that is slow is no program that hangs.
///
/// # Errors
///
/// As [`start`].
pub fn start_with(room: &NetworkRoom, config: &Config, limits: &Limits, clock: &Clock, log: &mut dyn FnMut(&str), patience: Option<Duration>, word: &dyn Fn()) -> Result<Started, Failure> {
    let store = room.store();
    // Only the folder itself: the folders of the files of a site are made in the folder of the site.
    perm::make_private_dir(store.root())?;
    let mut capped = limits.clone();
    if let Some(sentence) = crate::limits::open_files_limit().and_then(|open_files| capped.cap_by_open_files(open_files)) {
        log(&sentence);
    }
    let limits = &capped;
    for line in crate::acme_dns::forget_removed(store, true) {
        log(&line);
    }
    let mut fleet = Fleet::new(room, config, limits, clock, patience.is_some(), log);
    if patience.is_some() {
        // Before the listeners: the loop of the lists opens it.
        fleet.sites.uploads().wait_for_the_others(clock());
    }
    let _ = fleet.scan(log);
    word();
    let loaded = opening::load(fleet, patience, log);
    word();
    let placed = loaded.place(config.network_pages, clock, log);
    word();
    let ready = placed.settle(log);
    word();
    open_ports(ready, store, config, limits, clock, log)
}

/// Opens the ports of a proxy that is [`Ready`].
fn open_ports(ready: Ready, store: &Store, config: &Config, limits: &Limits, clock: &Clock, log: &mut dyn FnMut(&str)) -> Result<Started, Failure> {
    let fleet = ready.into_fleet();
    if fleet.runs.is_empty() {
        log("no site yet: run azproxy follow LINK --site HOST");
    }
    let mut servers = Vec::new();
    let plain = Server::bind(&config.bind, config.port, Arc::clone(&fleet.sites), limits.clone(), Arc::clone(clock))?.with_trusted(config.proxy_from.clone());
    let addr = plain.addr();
    log(&format!("listening on http://{addr}/ (this computer only)"));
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
            let redirect = Server::bind_mode(&https.bind, port, Mode::Redirect { https_port: secure_port, certificates: Arc::clone(certificates), acme: Some(Arc::new(Responder::new(store))) }, Arc::clone(&fleet.sites), limits.clone(), Arc::clone(clock))?.with_trusted(config.proxy_from.clone());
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

/// Follows one site until `stop` is set. A file, an app or a database of the site can have what this program has a fault with: the version that is
/// loaded answers on, the other sites notice nothing, and the look at this one begins anew after a pause that grows.
fn follow(stop: &AtomicBool, looks: &mut dyn FnMut(&mut dyn FnMut(&str)), log: &mut dyn FnMut(&str)) {
    let wall = azlin_contain::Wall::new();
    let mut faults = 0usize;
    while !stop.load(Ordering::SeqCst) {
        let began = Instant::now();
        let Err(fault) = wall.hold(|| looks(log)) else { return };
        faults = if began.elapsed() >= azlin_service_parent::QUIET { 0 } else { faults + 1 };
        let pause = azlin_service_parent::PAUSES[faults.min(azlin_service_parent::PAUSES.len() - 1)];
        log(&format!("a fault of this program at {} ended the look at this site; the next one is in {} s", crate::fault::place(&fault), pause.as_secs()));
        let until = Instant::now() + pause;
        while Instant::now() < until && !stop.load(Ordering::SeqCst) {
            thread::sleep(Duration::from_millis(100));
        }
    }
}

/// Serves until `stop` is set: the listeners in threads, one thread for each site that follows its place, one that looks at the folders of the sites
/// ([`look_at_folders`]), and this one, which starts and ends the threads of the sites and writes what all of them say to the log. It waits for no disk.
///
/// # Errors
///
/// As [`start`].
#[allow(clippy::too_many_arguments)]
pub fn serve(room: &NetworkRoom, config: &Config, limits: &Limits, opener: &(dyn Opener + Sync), transport: &dyn Transport, clock: &Clock, stop: &AtomicBool, log: &mut dyn FnMut(&str)) -> Result<(), Failure> {
    let store = room.store();
    let watched = Watched::of(&|name| std::env::var(name).ok(), std::process::id());
    let mut started = start_with(room, config, limits, clock, log, Some(CLOSED_AT_MOST), &|| {
        if let Some(watched) = &watched {
            watched.say();
        }
    })?;
    // For as long as this server runs: a site whose folder it has not seen yet is not one without a server.
    let _running = crate::serving::Running::take(store);
    let memory_pool = Arc::clone(started.fleet.sites.memory());
    let (tx, rx) = mpsc::channel::<String>();
    let restart = Arc::new(AtomicBool::new(false));
    let control_stop = Arc::new(AtomicBool::new(false));
    // Why the proxy ends so that a new start begins.
    let mut anew = None;
    // Goes up with every turn of the loop below, for the word to systemd that this program works.
    let turns = Arc::new(AtomicU64::new(0));
    thread::scope(|scope| {
        if let Some(watched) = watched {
            let (flag, turns) = (Arc::clone(&control_stop), Arc::clone(&turns));
            let ports: Vec<SocketAddr> = [Some(started.addr), started.https_addr, started.redirect_addr].into_iter().flatten().collect();
            scope.spawn(move || {
                let mut seen = u64::MAX;
                crate::fault::again("the word to systemd", &|| flag.load(Ordering::SeqCst), &mut || watched.run(&flag, &mut || {
                    let turn = turns.load(Ordering::SeqCst);
                    std::mem::replace(&mut seen, turn) != turn && ports.iter().all(|port| watchdog::answers(*port, Duration::from_secs(10)))
                }));
            });
        }
        // The pull of the control link: one thread for the proxy, whatever the number of sites.
        scope.spawn({
            let (flag, restart, tx) = (Arc::clone(&control_stop), Arc::clone(&restart), tx.clone());
            move || crate::fault::again("the control link", &|| flag.load(Ordering::SeqCst), &mut || {
                Puller { store, limits, transport }.run(clock, &flag, &restart, &mut |line| {
                    let _ = tx.send(format!("control: {line}"));
                });
            })
        });
        // What the other servers of the network have and this one has not: one thread asks all of them, first for a newer list of the servers.
        scope.spawn({
            let (flag, tx, uploads, hub) = (Arc::clone(&control_stop), tx.clone(), Arc::clone(started.fleet.sites.uploads()), started.fleet.sites.hub().cloned());
            move || crate::fault::again("what the others of the network have", &|| flag.load(Ordering::SeqCst), &mut || {
                let say = |line: &str| {
                    // drop: nobody reads the log only when the program ends
                    let _ = tx.send(format!("list: {line}"));
                };
                let mut round = 0u64;
                while !flag.load(Ordering::SeqCst) {
                    let mut spoke: Vec<String> = Vec::new();
                    if let Some(hub) = &hub {
                        hub.begin();
                        hub.take_from_others(limits, &mut |host| spoke.push(host.to_string())).iter().for_each(|line| say(line));
                    }
                    uploads.heard(&spoke).iter().for_each(|line| say(line));
                    round = round.wrapping_add(1);
                    // A server that gets into a network meanwhile asks the others at once.
                    let is_new = || hub.as_ref().and_then(|hub| hub.joined()).is_some_and(|joined| joined.door().is_none());
                    for _ in 0..limits.wait_spread(0, crate::limits::seed_of(&crate::serverlist::dir(store), round)).saturating_mul(10) {
                        if flag.load(Ordering::SeqCst) || is_new() {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
            })
        });
        // The pages of the apps: made again when their time is up, one thread for the proxy.
        scope.spawn({
            let flag = Arc::clone(&control_stop);
            let around = Arc::new(crate::app::Here::new(store, config));
            let mut renderer = crate::kept::run::Renderer::new(Arc::clone(&started.fleet.sites), around, Arc::clone(clock));
            move || crate::fault::again("the pages of the apps", &|| flag.load(Ordering::SeqCst), &mut || renderer.run(&flag))
        });
        // The other servers of the networks: how they stand, and the apps they run for this one.
        if let Some(hub) = started.fleet.sites.hub().cloned() {
            let (flag, tx) = (Arc::clone(&control_stop), tx.clone());
            scope.spawn(move || {
                crate::fault::again("the watch of the network", &|| flag.load(Ordering::SeqCst), &mut || {
                    hub.run(&flag, &mut |line| {
                        let _ = tx.send(format!("network: {line}"));
                    });
                });
            });
        }
        // The numbers of the other servers, so that each has those of all.
        if let Some(hub) = started.fleet.sites.hub().cloned() {
            let (flag, tx, sites) = (Arc::clone(&control_stop), tx.clone(), Arc::clone(&started.fleet.sites));
            scope.spawn(move || {
                crate::fault::again("the numbers of the other servers", &|| flag.load(Ordering::SeqCst), &mut || {
                    crate::numbers::sync::run(&sites, &hub, &flag, &mut |line| {
                        let _ = tx.send(format!("network: {line}"));
                    });
                });
            });
        }
        // The numbers of the visitors: one thread for the proxy, whatever the number of sites.
        scope.spawn({
            let (flag, tx, sites, runtime) = (Arc::clone(&control_stop), tx.clone(), Arc::clone(&started.fleet.sites), config.runtime.clone());
            move || {
                crate::fault::again("the numbers of the visitors", &|| flag.load(Ordering::SeqCst), &mut || {
                    crate::numbers::keep::run(store, &sites, runtime.as_deref(), clock, &flag, &mut |line| {
                        let _ = tx.send(line.to_string());
                    });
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
                    crate::fault::again("the renewal of the certificates", &|| flag.load(Ordering::SeqCst), &mut || {
                        Renewer { proxy: store, limits, connect: &connect, sleep: &sleep }.run(clock, &flag, &mut |line| {
                            let _ = tx.send(format!("acme: {line}"));
                        });
                    });
                }
            });
        }
        let mut flags: BTreeMap<String, (Arc<AtomicBool>, thread::ScopedJoinHandle<'_, ()>)> = BTreeMap::new();
        // The threads that were told to end.
        let mut leaving: BTreeMap<String, thread::ScopedJoinHandle<'_, ()>> = BTreeMap::new();
        let mut runs: Vec<Arc<SiteRun>> = started.fleet.runs.values().cloned().collect();
        let mut pending = runs.clone();
        let sites = Arc::clone(&started.fleet.sites);
        let watches = &started.watches;
        let mut ticks = 0u32;
        let (says, looks) = mpsc::channel();
        scope.spawn({
            let (fleet, flag, tx) = (&mut started.fleet, Arc::clone(&control_stop), tx.clone());
            move || {
                look_at_folders(fleet, store, &flag, &says, &mut |line| {
                    // drop: nobody reads the log only when the program ends
                    let _ = tx.send(line.to_string());
                });
            }
        });
        let mut waits = Looks::new(Instant::now());
        let (mut to_the_disk, seen) = ToTheDisk::new();
        scope.spawn({
            let (flag, tx) = (Arc::clone(&control_stop), tx.clone());
            let mut telemetry = Trouble::new("the files for azproxy status");
            move || {
                crate::fault::again("the files for azproxy status", &|| flag.load(Ordering::SeqCst), &mut || {
                    write_what_was_seen(store, &seen, &mut telemetry, &mut |line| {
                        // drop: nobody reads the log only when the program ends
                        let _ = tx.send(line.to_string());
                    });
                });
            }
        });
        loop {
            for run in pending.drain(..) {
                if let Some(hub) = sites.hub() {
                    run.shared.set_hub(Arc::clone(hub));
                }
                let flag = Arc::new(AtomicBool::new(false));
                let (host, mine, before) = (run.host.clone(), Arc::clone(&flag), leaving.remove(&run.host));
                let tx = tx.clone();
                let memory_pool = Arc::clone(&memory_pool);
                let follows = scope.spawn(move || {
                    // Two copies of a site never tell the runner at the same time which app it is to run.
                    if let Some(before) = before {
                        // drop: a fault of that thread was said by [`follow`]
                        let _ = before.join();
                    }
                    let runner = Runner { store: &run.store, limits, opener, transport, shared: &run.shared, keeper: run.keeper.as_ref(), memory: Some(memory_pool.as_ref()) };
                    let mut say = |line: &str| {
                        let _ = tx.send(format!("{}: {line}", run.host));
                    };
                    follow(&flag, &mut |say| runner.run(clock, &flag, say), &mut say);
                });
                flags.insert(host, (mine, follows));
            }
            while let Ok(line) = rx.try_recv() {
                log(&line);
            }
            if stop.load(Ordering::SeqCst) {
                break;
            }
            if restart.load(Ordering::SeqCst) {
                anew = Some("its settings were changed");
                break;
            }
            thread::sleep(Duration::from_millis(100));
            ticks = ticks.wrapping_add(1);
            turns.fetch_add(1, Ordering::SeqCst);
            // What `azproxy status` shows of the connections and memory pool, every five seconds.
            if ticks.is_multiple_of(50) {
                let now = clock();
                let seen = Seen { now, connections: connections(watches, now), memory: sites.memory().snapshot(now), runs: runs.clone() };
                if let Some(line) = to_the_disk.hand(seen) {
                    log(&line);
                }
            }
            if ticks.is_multiple_of(10) {
                for line in sites.uploads().take_notes() {
                    log(&line);
                }
            }
            // One look in each turn: the threads of what one brought are started before the next one can end them.
            let line = match looks.try_recv() {
                Ok(Look::Done { added, gone, runs: all }) => {
                    for run in gone {
                        if let Some((flag, follows)) = flags.remove(&run.host) {
                            flag.store(true, Ordering::SeqCst);
                            leaving.insert(run.host.clone(), follows);
                        }
                    }
                    pending.extend(added);
                    runs = all;
                    waits.over(Instant::now())
                }
                Ok(Look::Moved) => {
                    anew = Some("this server was moved into another network or out of its own");
                    break;
                }
                Err(mpsc::TryRecvError::Empty) => waits.wait(Instant::now()),
                Err(mpsc::TryRecvError::Disconnected) => {
                    // A panic ended that thread. It ends this program as one of this loop does, when all threads are over.
                    anew = Some("a fault of this program ended the look at the folders of the sites");
                    break;
                }
            };
            if let Some(line) = line {
                log(&line);
            }
        }
        for (flag, _) in flags.values() {
            flag.store(true, Ordering::SeqCst);
        }
        control_stop.store(true, Ordering::SeqCst);
    });
    while let Ok(line) = rx.try_recv() {
        log(&line);
    }
    started.stop();
    if let Some(why) = anew {
        return Err(Failure::new(exit::TRY_LATER, "restart", format!("{why}, so the proxy ends, and what started it starts it again")));
    }
    Ok(())
}

#[cfg(test)]
#[path = "serve_test.rs"]
mod tests;
