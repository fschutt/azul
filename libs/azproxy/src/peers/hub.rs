//! What one server knows of its networks: the servers of the signed lists, how they stand, and the apps that run here. One thread keeps
//! it fresh ([`Hub::run`]), one more for each other server asks how it stands.

use std::{
    collections::BTreeMap,
    net::IpAddr,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering},
        Arc, Mutex, PoisonError, RwLock, Weak,
    },
    thread,
    time::{Duration, Instant, SystemTime},
};

use azdrive_cli::tools::exit::Failure;
use azlin_sdt::{
    sitemeta_run::{MountSource, PreviewMode},
    text::hex,
    BridgeKey,
};
use azrun::bridge::Link;
use azul_crypto::{rng::OsRng, Rng};
use serde_json::{json, Value};

use super::{
    answer::Places,
    choose::{self, Fit, Offer},
    files::Folders,
    health::{self, App, Report, SiteLine},
    peer::{lock, patient, Peer},
    secrets::{self, Missing, Secret, Told},
};
use crate::{
    limits::spread,
    orderer,
    proxylist::{self, ProxyList},
    records::fingerprint,
    server::{Clock, Shared},
    sites::Sites,
    store::Store,
};

/// The version of this program, as the servers tell each other.
pub static VERSION: &str = env!("CARGO_PKG_VERSION");
/// The time another server has to say how it stands.
const HEALTH_TIME: Duration = patient(3000);
/// The hundredths of a second until a server that missed an answer is asked again.
const DOUBT_HUNDREDTHS: u64 = 50;
/// The time it has to take a word about a change, while a visitor waits.
const WORD_TIME: Duration = patient(1000);
/// The seconds for which the jobs of an app are left to another server, and how often that is said again.
const HOLD_SECONDS: u64 = 90;
const HOLD_EVERY: u64 = 20;
/// The seconds an app waits for its secrets from another server.
const SECRET_SECONDS: u64 = 60;
/// The looks at the runner (one a second) that may fail in a row before its apps count as gone.
const RUNNER_MISSES: u32 = 3;
/// The lines for the log that wait at most.
const MOST_NOTES: usize = 100;

/// The signed lists that name this server.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Roster {
    pub lists: Vec<ProxyList>,
}

impl Roster {
    /// Whether the key `id` is another server of `network`.
    #[must_use]
    pub fn is_member(&self, network: &str, id: &str, own: &str) -> bool {
        id != own && self.lists.iter().any(|list| list.network == network && list.member(id).is_some())
    }

    /// The other servers of `network` (or of any, for `None`) that have the address `from`.
    #[must_use]
    pub fn at(&self, network: Option<&str>, from: IpAddr, own: &str) -> Vec<String> {
        // A listener on `::` sees an IPv4 caller as ::ffff:a.b.c.d.
        let from = from.to_canonical();
        let lists = self.lists.iter().filter(|list| network.is_none_or(|network| list.network == network));
        lists.flat_map(|list| &list.members).filter(|member| member.id != own && member.addresses.iter().any(|address| address.to_canonical() == from)).map(|member| member.id.clone()).collect()
    }

    /// Whether the servers run the apps of each other: only a server that is in one network does. A server does not know which network a
    /// site belongs to, so one in two networks would hand the secrets, the files and the visitors of one to the servers of the other.
    #[must_use]
    pub fn shares_apps(&self) -> bool {
        self.lists.len() <= 1
    }

    fn read(store: &Store, own: &str) -> Roster {
        let lists = proxylist::networks(store.root()).iter().filter_map(|network| proxylist::held(store.root(), network).ok().flatten()).filter(|list| list.member(own).is_some()).collect();
        Roster { lists }
    }
}

/// Whether the server of `root` is in a network with others: they run the apps it has no runner for.
#[must_use]
pub fn has_others(store: &Store) -> bool {
    let proxy = Store::new(store.proxy_root());
    let Ok(own) = crate::control::proxy_fingerprint(&proxy) else { return false };
    let roster = Roster::read(&proxy, &own);
    roster.shares_apps() && roster.lists.iter().any(|list| list.members.len() > 1)
}

/// What the runner of this server says about an app.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AppState {
    pub live: Option<u64>,
    /// Each version with its state word.
    pub versions: Vec<(u64, String)>,
    pub places: u32,
    /// The persistent folders that are kept the same on every server.
    pub shared_folders: Vec<String>,
    /// When the folder with the database file was made, for an app that has one.
    pub database: Option<u64>,
}

impl AppState {
    fn read(site: &Value) -> AppState {
        let folders: Vec<&Value> = site["folders"].as_array().map(|list| list.iter().collect()).unwrap_or_default();
        let exclusive = |folder: &&Value| folder["exclusive"].as_bool().unwrap_or(false);
        AppState {
            live: site["live"].as_u64(),
            versions: site["versions"].as_array().map(|list| list.iter().filter_map(|one| Some((one["version"].as_u64()?, one["state"].as_str()?.to_string()))).collect()).unwrap_or_default(),
            places: site["gate"]["places"].as_u64().and_then(|places| u32::try_from(places).ok()).unwrap_or(1),
            shared_folders: folders.iter().filter(|folder| !exclusive(folder)).filter_map(|folder| folder["name"].as_str().map(str::to_string)).collect(),
            database: folders.iter().filter(|folder| exclusive(folder)).map(|folder| folder["made"].as_u64().unwrap_or(0)).min(),
        }
    }

    #[must_use]
    pub fn is_ready(&self, version: u64) -> bool {
        self.versions.iter().any(|(number, word)| *number == version && word == "ready")
    }

    fn word_of(&self, version: u64) -> App {
        match self.versions.iter().find(|(number, _)| *number == version).map(|(_, word)| word.as_str()) {
            Some("ready") => App::Ready,
            Some("starting") => App::Starting,
            Some("failed") => App::Failed,
            _ => App::None,
        }
    }
}

/// An app of this server.
#[derive(Debug, Default)]
pub struct LocalApp {
    running: AtomicU32,
    state: RwLock<AppState>,
    writes: AtomicU64,
    /// Requests this server ran for others.
    pub taken: AtomicU64,
    /// The files it keeps ([`super::files`]).
    pub files: Folders,
    /// Whether later files are being fetched.
    fetching: AtomicBool,
}

impl LocalApp {
    #[must_use]
    pub fn state(&self) -> AppState {
        self.state.read().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

/// A request that runs on this server, counted while it lives.
#[derive(Debug)]
pub struct Running<'a> {
    hub: &'a Hub,
    app: Arc<LocalApp>,
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.app.running.fetch_sub(1, Ordering::Relaxed);
        self.hub.running.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Where a request can run.
#[derive(Clone, Debug)]
pub enum Step {
    Here,
    /// Another server; `exact` asks for the version of the visitor and all files, else it takes what is live there.
    There { peer: Arc<Peer>, exact: bool },
}

/// The servers of the networks of this one.
pub struct Hub {
    store: Store,
    clock: Clock,
    key: BridgeKey,
    own: String,
    runner: PathBuf,
    boot: u64,
    cores: u32,
    sites: Weak<Sites>,
    roster: RwLock<Arc<Roster>>,
    peers: RwLock<Vec<Arc<Peer>>>,
    apps: Mutex<BTreeMap<String, Arc<LocalApp>>>,
    runner_version: RwLock<Option<String>>,
    runner_misses: AtomicU32,
    running: AtomicU32,
    turn: AtomicUsize,
    /// What each server said about writes to a site: (the start of the server, the count).
    heard: Mutex<BTreeMap<(String, String), (u64, u64)>>,
    /// When the jobs of an app were last left to another server, or taken back.
    jobs: Mutex<BTreeMap<String, (bool, Instant)>>,
    notes: Mutex<Vec<String>>,
    /// For each app the digest of its latest files that this server knows of, and when it heard.
    latest: Mutex<BTreeMap<String, ([u8; 16], Instant)>>,
    /// Since when the start of an app waits for its secrets.
    waits: Mutex<BTreeMap<String, Instant>>,
    started: Instant,
    /// Handshakes of callers that run now.
    pub(super) handshakes: Places,
}

impl std::fmt::Debug for Hub {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Hub").field("own", &self.own).field("peers", &self.peers().len()).finish_non_exhaustive()
    }
}

impl Hub {
    /// The hub of the proxy of `store`, for its `sites`. It does nothing until [`Hub::run`].
    ///
    /// # Errors
    ///
    /// The failure of the key of the proxy.
    pub fn new(store: &Store, sites: &Arc<Sites>, clock: &Clock) -> Result<Hub, Failure> {
        let store = Store::new(store.proxy_root());
        let key = store.bridge_key()?;
        let own = fingerprint(&key.announced_public().map_err(|error| Failure::config("bridge-key", error.detail))?);
        let mut boot = [0u8; 8];
        if OsRng.fill(&mut boot).is_err() {
            boot = clock().to_be_bytes();
        }
        let hub = Hub {
            runner: sites.runner().map_or_else(|| crate::app::socket_for(store.root()), std::path::Path::to_path_buf),
            roster: RwLock::new(Arc::new(Roster::read(&store, &own))),
            store,
            clock: Arc::clone(clock),
            key,
            own,
            boot: u64::from_be_bytes(boot),
            cores: thread::available_parallelism().map_or(1, |cores| u32::try_from(cores.get()).unwrap_or(1)),
            sites: Arc::downgrade(sites),
            peers: RwLock::default(),
            apps: Mutex::default(),
            runner_version: RwLock::new(None),
            runner_misses: AtomicU32::new(0),
            running: AtomicU32::new(0),
            turn: AtomicUsize::new(0),
            heard: Mutex::default(),
            jobs: Mutex::default(),
            notes: Mutex::default(),
            latest: Mutex::default(),
            waits: Mutex::default(),
            started: Instant::now(),
            handshakes: Places::default(),
        };
        hub.match_peers();
        Ok(hub)
    }

    #[must_use]
    pub fn own(&self) -> &str {
        &self.own
    }

    #[must_use]
    pub fn key(&self) -> &BridgeKey {
        &self.key
    }

    #[must_use]
    pub fn runner(&self) -> &std::path::Path {
        &self.runner
    }

    /// The folder of the proxy.
    #[must_use]
    pub fn store_root(&self) -> &std::path::Path {
        self.store.root()
    }

    #[must_use]
    pub fn now(&self) -> u64 {
        (self.clock)()
    }

    #[must_use]
    pub fn roster(&self) -> Arc<Roster> {
        Arc::clone(&self.roster.read().unwrap_or_else(PoisonError::into_inner))
    }

    /// The other servers, each once.
    #[must_use]
    pub fn peers(&self) -> Vec<Arc<Peer>> {
        self.peers.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// The servers this one runs apps with: the others of its network, or nobody when it is in more than one ([`Roster::shares_apps`]).
    /// Everything about an app asks this and not [`Hub::peers`]: requests, files, secrets, the database, the jobs, what is given and what is
    /// taken. Only how a server stands goes over any link.
    #[must_use]
    pub fn partners(&self) -> Vec<Arc<Peer>> {
        if self.shares_apps() { self.peers() } else { Vec::new() }
    }

    pub(super) fn say(&self, line: String) {
        let mut notes = lock(&self.notes);
        if notes.len() < MOST_NOTES {
            notes.push(line);
        }
    }

    /// The app that goes by `name`.
    #[must_use]
    pub fn app(&self, name: &str) -> Arc<LocalApp> {
        Arc::clone(lock(&self.apps).entry(name.to_string()).or_default())
    }

    /// Whether a site of this name is here. What other servers say about any other name is not kept.
    #[must_use]
    pub fn knows(&self, name: &str) -> bool {
        self.sites.upgrade().is_some_and(|sites| sites.get(name).is_some())
    }

    /// Whether this server and the others run the apps of each other ([`Roster::shares_apps`]).
    #[must_use]
    pub fn shares_apps(&self) -> bool {
        self.roster().shares_apps()
    }

    /// Whether another server of a network has this address: its links do not count against the caps for visitors.
    #[must_use]
    pub fn is_server_at(&self, address: IpAddr) -> bool {
        !self.roster().at(None, address, &self.own).is_empty()
    }

    /// The site of an app here.
    #[must_use]
    pub fn site(&self, name: &str) -> Option<Arc<Shared>> {
        self.sites.upgrade()?.get(name)
    }

    /// Counts a request that runs here.
    #[must_use]
    pub fn begin(&self, name: &str) -> Running<'_> {
        let app = self.app(name);
        app.running.fetch_add(1, Ordering::Relaxed);
        self.running.fetch_add(1, Ordering::Relaxed);
        Running { hub: self, app }
    }

    /// The requests of an app and of all apps that run here, as the end of an answer says them.
    #[must_use]
    pub fn load_words(&self, name: &str) -> String {
        // A name that another server made up gets no entry here.
        let running = lock(&self.apps).get(name).map_or(0, |app| app.running.load(Ordering::Relaxed));
        format!("{running} {}", self.running.load(Ordering::Relaxed))
    }

    /// Puts the peers in line with the roster: a new server is added, one that is no member any more is cut off, one whose address
    /// changed starts anew.
    fn match_peers(&self) {
        let roster = self.roster();
        let mut wanted: Vec<Peer> = Vec::new();
        for list in &roster.lists {
            for member in list.members.iter().filter(|member| member.id != self.own) {
                if !wanted.iter().any(|have| have.id == member.id) {
                    wanted.push(Peer::new(&member.name, &member.id, &list.network, &member.addresses, member.port));
                }
            }
        }
        let mut peers = self.peers.write().unwrap_or_else(PoisonError::into_inner);
        let same = |a: &Peer, b: &Peer| a.id == b.id && a.name == b.name && a.network == b.network && a.addresses == b.addresses && a.port == b.port;
        let mut kept: Vec<Arc<Peer>> = Vec::new();
        for want in wanted {
            match peers.iter().find(|have| same(have, &want)) {
                Some(have) => kept.push(Arc::clone(have)),
                None => kept.push(Arc::new(want)),
            }
        }
        for gone in peers.iter().filter(|have| !kept.iter().any(|keep| Arc::ptr_eq(keep, have))) {
            gone.dismiss();
        }
        *peers = kept;
    }

    /// Reads the signed lists again when one of them changed.
    pub fn look_at_lists(&self) {
        let now = Arc::new(Roster::read(&self.store, &self.own));
        let changed = *self.roster() != *now;
        if changed {
            *self.roster.write().unwrap_or_else(PoisonError::into_inner) = now;
            self.match_peers();
        }
    }

    /// Asks the runner of this server how its apps stand.
    pub fn look_at_runner(&self) {
        let answer = if self.runner.exists() { Link::new(self.runner.clone()).state(None).ok() } else { None };
        // One look that fails says little (the runner is busy, or starts again): what was known stands for a few seconds. A request that
        // meets a runner that is gone is passed on whatever is known.
        if answer.is_some() {
            self.runner_misses.store(0, Ordering::Relaxed);
        } else if self.runner.exists() && self.runner_misses.fetch_add(1, Ordering::Relaxed) < RUNNER_MISSES {
            return;
        }
        let states: BTreeMap<String, AppState> = answer.as_ref().and_then(|value| value["sites"].as_object()).map(|sites| sites.iter().map(|(name, site)| (name.clone(), AppState::read(site))).collect()).unwrap_or_default();
        *self.runner_version.write().unwrap_or_else(PoisonError::into_inner) = answer.as_ref().and_then(|value| value["version"].as_str()).map(str::to_string);
        let mut apps = lock(&self.apps);
        for (name, app) in apps.iter() {
            *app.state.write().unwrap_or_else(PoisonError::into_inner) = states.get(name).cloned().unwrap_or_default();
        }
        for (name, state) in states {
            apps.entry(name).or_insert_with(|| Arc::new(LocalApp { state: RwLock::new(state), ..LocalApp::default() }));
        }
    }

    /// What this server says about itself.
    #[must_use]
    pub fn report(&self) -> Report {
        let mut report = Report { version: VERSION.to_string(), runner: self.runner_version.read().unwrap_or_else(PoisonError::into_inner).clone(), boot: self.boot, cores: self.cores, running: self.running.load(Ordering::Relaxed), sites: Vec::new() };
        let Some(sites) = self.sites.upgrade() else { return report };
        for host in sites.hosts() {
            let Some(live) = sites.get(&host).and_then(|shared| shared.get()) else { continue };
            let mut line = SiteLine { host: host.clone(), version: live.version, ..SiteLine::default() };
            line.root.copy_from_slice(&live.root[..8]);
            if self.shares_apps() && live.meta.as_ref().is_some_and(|meta| meta.run.is_some()) {
                let app = self.app(&host);
                let state = app.state();
                line.app = if state.live == Some(live.version) { state.word_of(live.version) } else { App::None };
                line.places = state.places;
                line.running = app.running.load(Ordering::Relaxed);
                line.database = state.database;
                line.writes = app.writes.load(Ordering::Relaxed);
                line.files = app.files.digest();
                line.behind = self.is_behind(&host, &app);
                line.secrets = self.held_secrets(&host).iter().map(Secret::told).collect();
            }
            report.sites.push(line);
        }
        report
    }

    /// The server that has the database file of an app: the oldest folder. `None` for an app that keeps none, `Some(None)` for this server.
    fn database_home(&self, name: &str) -> Option<Option<Arc<Peer>>> {
        let own = self.app(name).state().database.map(|made| (made, self.own.clone(), None));
        let others = self.partners().into_iter().filter_map(|peer| {
            let made = peer.report()?.site(name)?.database?;
            Some((made, peer.id.clone(), Some(peer)))
        });
        own.into_iter().chain(others).min_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1))).map(|(_, _, peer)| peer)
    }

    /// Where a request of the app `name` can run, the best place first. `version` and `root` are what the visitor is shown; `apart` says
    /// that it is not the live version (a preview, a share of a rollout): no other version may stand in for it, and another server is asked
    /// for it though its report names the live one only.
    #[must_use]
    pub fn steps(&self, name: &str, version: u64, root: &[u8; 32], apart: bool) -> Vec<Step> {
        let app = self.app(name);
        let state = app.state();
        let home = self.database_home(name);
        let may = |peer: Option<&Arc<Peer>>| match (&home, peer) {
            (None, _) => true,
            (Some(None), peer) => peer.is_none(),
            (Some(Some(home)), Some(peer)) => home.id == peer.id,
            (Some(Some(_)), None) => false,
        };
        let latest = lock(&self.latest).get(name).copied();
        // A server that said how it stands before the last change of the files cannot have them yet.
        let misses = |peer: &Peer| latest.is_some_and(|(digest, at)| peer.reported_before(at) && peer.files(name) != Some(digest));
        let mut offers: Vec<Offer> = Vec::new();
        let mut steps: Vec<Step> = Vec::new();
        if state.is_ready(version) && may(None) {
            offers.push(Offer { local: true, fit: if self.is_behind(name, &app) { Fit::Behind } else { Fit::Same }, doubtful: false, running: app.running.load(Ordering::Relaxed), places: state.places, all_running: self.running.load(Ordering::Relaxed), cores: self.cores });
            steps.push(Step::Here);
        }
        let others = self.partners();
        for peer in others.into_iter().filter(|peer| peer.is_up() && may(Some(peer))) {
            let Some(report) = peer.report() else { continue };
            let Some(site) = report.site(name).filter(|site| site.app == App::Ready) else { continue };
            let fit = if apart { Fit::Same } else { match (site.version == version && site.root[..] == root[..8], site.behind || misses(&peer)) {
                (true, false) => Fit::Same,
                (true, true) => Fit::Behind,
                (false, _) => Fit::Other,
            } };
            let (running, all_running) = peer.load(name);
            offers.push(Offer { local: false, fit, doubtful: peer.is_doubtful(), running, places: site.places, all_running, cores: report.cores });
            steps.push(Step::There { peer, exact: fit == Fit::Same });
        }
        let turn = self.turn.fetch_add(1, Ordering::Relaxed);
        let mut found: Vec<Step> = choose::order(&offers, turn).into_iter().map(|at| steps[at].clone()).collect();
        // A server that said it has this version may have gone live with another one since. Then that one is better than no answer.
        if !apart {
            let any: Vec<Step> = found.iter().filter_map(|step| match step { Step::There { peer, exact: true } => Some(Step::There { peer: Arc::clone(peer), exact: false }), _ => None }).collect();
            found.extend(any);
        }
        // The runner may know more than the last look at it: it is asked before a visitor is turned away.
        if may(None) && self.runner.exists() && !found.iter().any(|step| matches!(step, Step::Here)) {
            found.push(Step::Here);
        }
        found
    }

    /// Whether another server has the database of the app and does not answer: nobody else may run it.
    #[must_use]
    pub fn waits_for_database(&self, name: &str) -> Option<String> {
        self.database_home(name).flatten().filter(|home| !home.is_up()).map(|home| home.name.clone())
    }

    /// Drops the kept pages of an app, for every host it answers.
    pub fn purge(&self, name: &str) {
        let Some(sites) = self.sites.upgrade() else { return };
        for host in sites.hosts() {
            if let Some(shared) = sites.get(&host).filter(|shared| host == name || shared.app_name().as_deref() == Some(name)) {
                shared.app_cache.purge();
            }
        }
    }

    /// The app ran a request that changed something: its kept pages go, here and on the others, before the visitor has the answer, and
    /// the others hear of its new files. A server that cannot be told now sees the count of the writes at its next look.
    pub fn wrote(&self, name: &str) {
        self.purge(name);
        self.app(name).writes.fetch_add(1, Ordering::Relaxed);
        let _ = self.look_at_files(name, true);
        self.tell(name);
    }

    /// Tells the others about the writes and the files of `name`, and waits until they know.
    fn tell(&self, name: &str) {
        let app = self.app(name);
        let files = app.files.digest();
        if let Some(digest) = files {
            let mut latest = lock(&self.latest);
            if latest.get(name).is_none_or(|(have, _)| *have != digest) {
                latest.insert(name.to_string(), (digest, Instant::now()));
            }
        }
        let word = format!("changed {name} {} {} {}", self.boot, app.writes.load(Ordering::Relaxed), files.map_or_else(|| "-".to_string(), |digest| hex(&digest)));
        // One that missed its last answer is not waited for: it hears of the change when it answers again.
        let told: Vec<Arc<Peer>> = self.partners().into_iter().filter(|peer| peer.is_up() && !peer.is_doubtful() && peer.report().is_some_and(|report| report.site(name).is_some())).collect();
        let tell = |peer: &Arc<Peer>| {
            if peer.ask(&self.key, &word, 1024, WORD_TIME).is_err() {
                peer.look_soon();
            }
        };
        thread::scope(|scope| {
            for (at, peer) in told.iter().enumerate().skip(1) {
                let started = thread::Builder::new().name("azproxy-tell".to_string()).spawn_scoped(scope, move || tell(peer));
                if started.is_err() {
                    // No thread to be had: they are told one after the other.
                    told[at..].iter().for_each(tell);
                    break;
                }
            }
            told.first().into_iter().for_each(tell);
        });
    }

    /// The persistent folders of an app that are the same on every server: none with a database, none that a preview starts without (a
    /// cache, backups), none that belongs to one version.
    fn shared_folders(&self, name: &str) -> Vec<String> {
        let Some(live) = self.sites.upgrade().and_then(|sites| sites.get(name)).and_then(|shared| shared.get()) else { return Vec::new() };
        let mounts = live.meta.as_ref().and_then(|meta| meta.run.as_ref()).map(|run| run.mounts.clone()).unwrap_or_default();
        let wanted = |folder: &String| mounts.iter().any(|mount| matches!(&mount.source, MountSource::Persist { name, exclusive: false, preview, version_scope: false, .. } if name == folder && *preview != PreviewMode::Empty));
        self.app(name).state().shared_folders.into_iter().filter(wanted).collect()
    }

    /// Looks whether the app changed its files; without `now` a look that was a moment ago is enough. Returns whether it did.
    fn look_at_files(&self, name: &str, now: bool) -> bool {
        let app = self.app(name);
        let folders = self.shared_folders(name);
        if folders.is_empty() || self.partners().is_empty() || (!now && app.files.looked_just_now()) {
            return false;
        }
        match app.files.look(self, name, &folders) {
            Ok(changed) => changed,
            Err(why) => {
                app.files.trouble(&why);
                false
            }
        }
    }

    /// A request of the app ended here. An app can change files with any request of a visitor who is logged in (WordPress updates a plugin
    /// with a GET), and after the head of its answer is out.
    pub fn ran(&self, name: &str, changes: bool, logged_in: bool) {
        if (changes || logged_in) && self.look_at_files(name, changes) {
            self.purge(name);
            self.tell(name);
        }
    }

    /// Whether another server that is up has later files of the app than this one.
    fn is_behind(&self, name: &str, app: &LocalApp) -> bool {
        // A server that has just started and did not look at its files yet is behind any other that has: it may miss some.
        !app.state().shared_folders.is_empty() && self.partners().iter().any(|peer| peer.is_up() && app.files.is_behind(&peer.id, peer.files(name)))
    }

    /// Fetches the later files of the app from the servers that have them, in a thread of its own; one runs for an app at a time.
    pub fn fetch_files(self: &Arc<Hub>, name: &str) {
        let app = self.app(name);
        if !self.is_behind(name, &app) || app.fetching.swap(true, Ordering::SeqCst) {
            return;
        }
        let (hub, name) = (Arc::clone(self), name.to_string());
        let started = thread::Builder::new().name("azproxy-files".to_string()).spawn(move || {
            let app = hub.app(&name);
            // The other server may have changed more files meanwhile.
            for _ in 0..3 {
                hub.fetch_files_now(&name);
                if !hub.is_behind(&name, &app) {
                    break;
                }
            }
            hub.app(&name).fetching.store(false, Ordering::SeqCst);
        });
        if started.is_err() {
            app.fetching.store(false, Ordering::SeqCst);
        }
    }

    pub(super) fn fetch_files_now(self: &Arc<Hub>, name: &str) {
        let app = self.app(name);
        let folders = self.shared_folders(name);
        for peer in self.partners().into_iter().filter(|peer| peer.is_up()) {
            let Some(theirs) = peer.files(name).filter(|theirs| app.files.is_behind(&peer.id, Some(*theirs))) else { continue };
            match app.files.pull(self, &peer, name, &folders, theirs) {
                Ok(0) => {}
                Ok(count) => {
                    self.purge(name);
                    self.say(format!("{name}: {count} files taken from {}", peer.name));
                }
                Err(why) => {
                    if app.files.problem() != why {
                        self.say(format!("{name}: the files of {} are not all here: {why}", peer.name));
                    }
                    app.files.trouble(&why);
                }
            }
        }
    }

    /// Another server says what the digest of its files is.
    pub fn heard_files(self: &Arc<Hub>, id: &str, name: &str, digest: [u8; 16]) {
        let Some(peer) = self.partners().into_iter().find(|peer| peer.id == id).filter(|_| self.knows(name)) else { return };
        if peer.files(name) != Some(digest) {
            peer.set_files(name, digest);
            lock(&self.latest).insert(name.to_string(), (digest, Instant::now()));
        }
        self.fetch_files(name);
    }

    /// The text of the index of a folder, for another server.
    #[must_use]
    pub fn index_text(&self, name: &str, folder: &str) -> Option<String> {
        self.shares(name, folder).then(|| self.app(name).files.index(folder)).flatten().map(|index| index.to_text())
    }

    /// Whether a file of `folder` of the app may go to another server.
    #[must_use]
    pub fn shares(&self, name: &str, folder: &str) -> bool {
        self.shares_apps() && self.shared_folders(name).iter().any(|have| have == folder)
    }

    /// The names of the secrets of an app that servers hand each other: all but the ones of a database.
    fn secret_names(&self, name: &str) -> Vec<String> {
        let live = self.sites.upgrade().and_then(|sites| sites.get(name)).and_then(|shared| shared.get());
        let names = live.as_ref().and_then(|live| live.meta.as_ref()).and_then(|meta| meta.run.as_ref()).map(|run| run.secrets.clone()).unwrap_or_default();
        names.into_iter().filter(|name| !crate::app::is_external_db_secret(name)).collect()
    }

    #[must_use]
    pub fn held_secrets(&self, name: &str) -> Vec<Secret> {
        Secret::all(self.store.root(), name, &self.secret_names(name))
    }

    /// The secret `secret` of the app `name` for another server: only one that azproxy made ([`secrets`]).
    #[must_use]
    pub fn secret_for_others(&self, name: &str, secret: &str) -> Option<Secret> {
        let known = self.shares_apps() && self.secret_names(name).iter().any(|have| have == secret);
        known.then(|| Secret::read(self.store.root(), name, secret)).flatten().filter(|secret| secret.made > 0)
    }

    fn fetch_secret(&self, peer: &Arc<Peer>, name: &str, secret: &str) -> Result<Secret, String> {
        let (word, body) = peer.ask(&self.key, &format!("secret {name} {secret}"), 4 * secrets::MOST_VALUE, HEALTH_TIME).map_err(|error| error.to_string())?;
        let got = (word == "ok").then(|| Secret::parse(&String::from_utf8_lossy(&body), secret, self.now())).flatten();
        got.ok_or_else(|| format!("{} did not give the secret {secret} of {name}", peer.name))
    }

    /// What `peer` said last about the secret `secret` of `name`: `None` when it has none, `Some(None)` for one that a person set.
    fn told_of(peer: &Peer, name: &str, secret: &str) -> Option<Option<(u64, [u8; 16])>> {
        peer.report()?.site(name)?.secrets.iter().find(|told| told.name == secret).map(|told| told.made)
    }

    /// Writes down which secrets that are missing here, or were made up here, a person has set on another server. The note outlives that
    /// server being down and this one starting again; it goes when the secret is here, when the server says that it has it no more, and when
    /// it is no server of the network any more.
    fn note_secrets(&self, name: &str) {
        let partners = self.partners();
        for secret in self.secret_names(name) {
            let set_there = partners.iter().find(|peer| Hub::told_of(peer, name, &secret) == Some(None));
            let before = secrets::elsewhere(self.store.root(), name, &secret);
            let stands = before.as_ref().is_some_and(|id| partners.iter().any(|peer| peer.id == *id && peer.report().is_none()));
            let set_here = Secret::read(self.store.root(), name, &secret).is_some_and(|own| own.made == 0);
            match set_there {
                Some(peer) if !set_here => secrets::note_elsewhere(self.store.root(), name, &secret, Some(&peer.id)),
                // Nothing was heard of that server since this one started: what is written stands.
                None if stands && !set_here => {}
                _ => secrets::note_elsewhere(self.store.root(), name, &secret, None),
            }
        }
    }

    /// What to do about the secret `secret` of the app `name` that is not here. While another server may have it, the app waits, for a
    /// minute at most; one that a person set on another server is never made up here.
    #[must_use]
    pub fn missing_secret(&self, name: &str, secret: &str) -> Missing {
        let partners = self.partners();
        if partners.is_empty() {
            return Missing::Make;
        }
        self.note_secrets(name);
        if let Some(id) = secrets::elsewhere(self.store.root(), name, secret) {
            return Missing::Set(partners.iter().find(|peer| peer.id == id).map_or(id, |peer| peer.name.clone()));
        }
        let since = *lock(&self.waits).entry(name.to_string()).or_insert_with(Instant::now);
        let late = since.elapsed() >= Duration::from_secs(SECRET_SECONDS);
        if let Some(peer) = partners.iter().find(|peer| peer.is_up() && matches!(Hub::told_of(peer, name, secret), Some(Some(_)))) {
            let fetched = self.fetch_secret(peer, name, secret).and_then(|got| got.keep(self.store.root(), name));
            return match fetched {
                Ok(()) => {
                    self.say(format!("{name}: the secret {secret} of the app comes from {}", peer.name));
                    Missing::Fetched
                }
                Err(_) if late => Missing::Make,
                Err(_) => Missing::Wait,
            };
        }
        // Of the servers that could start the app now, one makes the secret.
        let mut able: Vec<String> = partners.iter().filter(|peer| peer.is_up() && peer.report().is_some_and(|report| report.runner.is_some() && report.site(name).is_some())).map(|peer| peer.id.clone()).collect();
        able.push(self.own.clone());
        let unknown = partners.iter().any(|peer| !peer.is_known());
        if late || (!unknown && orderer::orderer(&able, name) == Some(self.own.as_str())) {
            Missing::Make
        } else {
            Missing::Wait
        }
    }

    /// Gives up secrets that this server made when another one made them first, or when a person set them there: the app is stopped, and
    /// starts again with the others, or runs on that server until the secret is set here too.
    pub fn settle_secrets(&self) {
        let Some(sites) = self.sites.upgrade() else { return };
        let up: Vec<Arc<Peer>> = self.partners().into_iter().filter(|peer| peer.is_up()).collect();
        for name in sites.hosts() {
            self.note_secrets(&name);
            let mut changed = false;
            for own in self.held_secrets(&name).into_iter().filter(|own| own.made > 0) {
                if let Some(peer) = up.iter().find(|peer| Hub::told_of(peer, &name, &own.name) == Some(None)) {
                    self.say(format!("{name}: the secret {} was set on {}: the one that was made here goes", own.name, peer.name));
                    own.drop_made(self.store.root(), &name);
                    changed = true;
                } else if let Some(peer) = up.iter().find(|peer| Hub::told_of(peer, &name, &own.name).flatten().is_some_and(|theirs| own.gives_way_to(theirs))) {
                    let Ok(taken) = self.fetch_secret(peer, &name, &own.name) else { continue };
                    if taken.value != own.value && taken.keep(self.store.root(), &name).is_ok() {
                        self.say(format!("{name}: {} made the secret {} of the app first: it is taken, and the app starts again", peer.name, own.name));
                        changed = true;
                    }
                }
            }
            if changed {
                self.note_secrets(&name);
                let link = Link::new(self.runner.clone());
                for (version, _) in self.app(&name).state().versions {
                    let _ = link.stop(&name, version);
                }
                if let Some(shared) = sites.get(&name) {
                    shared.nudge();
                }
            }
        }
    }

    /// Another server says how often `name` was written to there; a number that is new drops the pages kept here.
    pub fn heard(&self, id: &str, name: &str, boot: u64, writes: u64) {
        if !self.knows(name) {
            return;
        }
        let before = lock(&self.heard).insert((id.to_string(), name.to_string()), (boot, writes));
        if before != Some((boot, writes)) && (writes > 0 || before.is_some()) {
            self.purge(name);
        }
    }

    /// Notes how a link to `peer` ended.
    pub fn note(&self, peer: &Peer, result: Result<(), String>) {
        let why = result.as_ref().err().cloned().unwrap_or_default();
        match peer.note(result, self.now()) {
            Some(true) => self.say(format!("{} answers", peer.name)),
            Some(false) => self.say(format!("{} does not answer: {why}", peer.name)),
            None => {}
        }
    }

    /// Asks one server how it stands.
    pub fn look_at(&self, peer: &Arc<Peer>) {
        let started = Instant::now();
        let answer = peer.ask_health(&self.key, health::MOST_BYTES, HEALTH_TIME).map_err(|error| error.to_string());
        let report = answer.and_then(|body| Report::parse(&String::from_utf8_lossy(&body)).ok_or_else(|| "its answer is no report".to_string()));
        match report {
            Ok(report) => {
                peer.answer_micros.store(u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX), Ordering::Relaxed);
                for site in &report.sites {
                    self.heard(&peer.id, &site.host, report.boot, site.writes);
                }
                peer.take(report);
                self.note(peer, Ok(()));
            }
            Err(why) => self.note(peer, Err(why)),
        }
    }

    /// Which server runs the jobs on a clock of `name`: one of those that have the app ready, by the same rule on every server.
    #[must_use]
    pub fn runs_jobs(&self, name: &str) -> bool {
        if let Some(home) = self.database_home(name) {
            return home.is_none();
        }
        let mut able: Vec<String> = self.partners().iter().filter(|peer| peer.is_up() && peer.report().is_some_and(|report| report.site(name).is_some_and(|site| site.app == App::Ready))).map(|peer| peer.id.clone()).collect();
        able.push(self.own.clone());
        orderer::orderer(&able, name) == Some(self.own.as_str())
    }

    /// Tells the runner which apps leave their jobs to another server.
    pub fn settle_jobs(&self) {
        let ready: Vec<String> = lock(&self.apps).iter().filter(|(_, app)| app.state().live.is_some()).map(|(name, _)| name.clone()).collect();
        for name in ready {
            let hold = !self.runs_jobs(&name);
            let before = lock(&self.jobs).get(&name).copied();
            let due = match before {
                None => hold,
                Some((was, at)) => was != hold || (hold && at.elapsed() >= Duration::from_secs(HOLD_EVERY)),
            };
            if !due {
                continue;
            }
            let body = json!({ "site": name, "seconds": if hold { HOLD_SECONDS } else { 0 } }).to_string();
            if azrun::client::post_json(&self.runner, "/v1/hold-jobs", &body).is_ok_and(|reply| reply.status == 200) {
                lock(&self.jobs).insert(name, (hold, Instant::now()));
            }
        }
    }

    /// The secrets that a person set on one server and that are missing here, each with what puts it right.
    fn secrets_to_set(&self) -> Vec<String> {
        let mut found = Vec::new();
        for site in self.report().sites {
            for secret in self.secret_names(&site.host) {
                let Some(id) = secrets::elsewhere(self.store.root(), &site.host, &secret) else { continue };
                if let Some(peer) = self.partners().into_iter().find(|peer| peer.id == id) {
                    found.push(format!("{}: the secret {secret} was set on {} and is not here, so the app runs there: azproxy set --site {} --secret {secret} --network {}", site.host, peer.name, site.host, peer.network));
                }
            }
        }
        found
    }

    /// How the servers stand, for `azproxy status`.
    #[must_use]
    pub fn status(&self) -> Value {
        let own = self.report();
        let site = |site: &SiteLine| {
            // Whether they are the same, and not their digest. Of one that a person set nobody can say.
            let ours = own.site(&site.host).map(|line| line.secrets.clone()).unwrap_or_default();
            let word = |told: &Told| match (told.made, ours.iter().find(|have| have.name == told.name)) {
                (_, None) => "missing here",
                (Some((_, theirs)), Some(Told { made: Some((_, digest)), .. })) => if theirs == *digest { "same" } else { "other" },
                _ => "set by a person",
            };
            let secrets: serde_json::Map<String, Value> = site.secrets.iter().map(|told| (told.name.clone(), json!(word(told)))).collect();
            json!({ "host": site.host, "version": site.version, "app": site.app.word(), "places": site.places, "running": site.running, "behind": site.behind, "files": site.files.map(|digest| hex(&digest)), "secrets": secrets })
        };
        let peers: Vec<Value> = self
            .peers()
            .iter()
            .map(|peer| {
                let report = peer.report();
                let (links, idle) = peer.link_counts();
                json!({
                    "name": peer.name,
                    "id": peer.id,
                    "network": peer.network,
                    "state": if peer.is_up() { "up" } else if peer.is_known() { "down" } else { "unknown" },
                    "problem": peer.problem(),
                    "azproxy": report.as_ref().map(|report| report.version.clone()),
                    "azrun": report.as_ref().and_then(|report| report.runner.clone()),
                    "cores": report.as_ref().map(|report| report.cores),
                    "running": report.as_ref().map(|report| report.running),
                    "sites": report.as_ref().map(|report| report.sites.iter().map(site).collect::<Vec<_>>()),
                    "passed": peer.passed.load(Ordering::Relaxed),
                    "failed": peer.failed.load(Ordering::Relaxed),
                    "links": links,
                    "links_idle": idle,
                    "links_opened": peer.links.load(Ordering::Relaxed),
                    "answer_ms": peer.answer_micros.load(Ordering::Relaxed) as f64 / 1000.0,
                })
            })
            .collect();
        // One after the other: the second one reads the table of the apps too.
        let mut problems: Vec<String> = lock(&self.apps).iter().map(|(name, app)| (name, app.files.problem())).filter(|(_, why)| !why.is_empty()).map(|(name, why)| format!("{name}: {why}")).collect();
        problems.extend(self.secrets_to_set());
        if !self.shares_apps() {
            problems.push(format!("this server is in {} networks, so it runs its apps by itself: a server takes part with one network only", self.roster().lists.len()));
        }
        let taken: u64 = lock(&self.apps).values().map(|app| app.taken.load(Ordering::Relaxed)).sum();
        let lists: serde_json::Map<String, Value> = self.roster().lists.iter().map(|list| (list.network.clone(), json!(list.serial))).collect();
        json!({ "checked": self.now(), "id": self.own, "azproxy": own.version, "azrun": own.runner, "cores": own.cores, "running": own.running, "taken": taken, "sites": own.sites.iter().map(site).collect::<Vec<_>>(), "lists": lists, "problems": problems, "peers": peers })
    }

    /// Keeps everything fresh until `stop`: the lists, the runner and the jobs once a second, each server every two, the file for
    /// `azproxy status` every five.
    pub fn run(self: &Arc<Hub>, stop: &AtomicBool, log: &mut dyn FnMut(&str)) {
        let mut watched: Vec<(Arc<Peer>, Arc<AtomicBool>)> = Vec::new();
        let mut written = crate::serve::Trouble::new("the state of the network");
        let mut stamp: Option<Vec<(String, Option<SystemTime>)>> = None;
        let mut round = 0u64;
        while !stop.load(Ordering::SeqCst) {
            let now: Vec<(String, Option<SystemTime>)> = proxylist::networks(self.store.root()).into_iter().map(|network| { let at = std::fs::metadata(proxylist::dir(self.store.root()).join(format!("{network}.txt"))).and_then(|meta| meta.modified()).ok(); (network, at) }).collect();
            if stamp.as_ref() != Some(&now) {
                self.look_at_lists();
                stamp = Some(now);
            }
            let peers = self.peers();
            watched.retain(|(peer, ended)| {
                let stays = peers.iter().any(|have| Arc::ptr_eq(have, peer));
                if !stays {
                    ended.store(true, Ordering::SeqCst);
                }
                stays
            });
            for peer in peers.iter().filter(|peer| !watched.iter().any(|(have, _)| Arc::ptr_eq(have, peer))).cloned().collect::<Vec<_>>() {
                let ended = Arc::new(AtomicBool::new(false));
                watched.push((Arc::clone(&peer), Arc::clone(&ended)));
                let hub = Arc::downgrade(self);
                let _ = thread::Builder::new().name("azproxy-peer".to_string()).spawn(move || watch(&hub, &peer, &ended));
            }
            self.look_at_runner();
            if !peers.is_empty() {
                self.settle_jobs();
                if round % 5 == 4 {
                    self.settle_secrets();
                    let names: Vec<String> = lock(&self.apps).iter().filter(|(_, app)| app.state().live.is_some()).map(|(name, _)| name.clone()).collect();
                    for name in names {
                        // What a job wrote, or a request that was not looked after.
                        if self.look_at_files(&name, false) {
                            self.tell(&name);
                        }
                        self.fetch_files(&name);
                    }
                }
            }
            if round % 5 == 0 {
                let text = self.status().to_string();
                let result = azdrive_cli::tools::perm::write_file(&self.store.root().join(super::STATUS_FILE), text.as_bytes(), 0o600, true);
                if let Some(line) = written.note(result.map_err(|failure| failure.message)) {
                    log(&line);
                }
            }
            for line in std::mem::take(&mut *lock(&self.notes)) {
                log(&line);
            }
            round = round.wrapping_add(1);
            for _ in 0..10 {
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                thread::sleep(Duration::from_millis(100));
            }
        }
        for (peer, ended) in watched {
            ended.store(true, Ordering::SeqCst);
            peer.cut();
            peer.forget_health();
        }
    }
}

/// Asks one server how it stands every [`health::EVERY_SECONDS`], give or take a fifth, until it is no member any more.
fn watch(hub: &Weak<Hub>, peer: &Arc<Peer>, ended: &AtomicBool) {
    let mut round = 0u64;
    while !ended.load(Ordering::SeqCst) {
        let Some(hub) = hub.upgrade() else { return };
        hub.look_at(peer);
        // One that missed an answer is asked again soon: requests may be stuck in it, and are let go when it counts as down.
        let every = if peer.is_up() && peer.is_doubtful() { DOUBT_HUNDREDTHS } else { health::EVERY_SECONDS * 100 };
        let wait = spread(every, hub.boot ^ round.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        drop(hub);
        round = round.wrapping_add(1);
        for turn in 0..wait / 10 {
            if ended.load(Ordering::SeqCst) {
                return;
            }
            // Requests that fail ask for a look at once, five times a second at most.
            if turn >= 2 && peer.takes_look() {
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
    }
}
