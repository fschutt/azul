//! What one server knows of its network: the servers of the signed list, how they stand, and the apps that run here. One thread keeps
//! it fresh ([`Hub::run`]), one more for each other server asks how it stands.

use std::{
    collections::{BTreeMap, BTreeSet},
    net::IpAddr,
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering},
        Arc, Mutex, PoisonError, RwLock, Weak,
    },
    thread,
    time::{Duration, Instant},
};

use azdrive_cli::tools::exit::Failure;
use azlin_mesh::{
    fault::{Fault, Odd},
    kept::NotCompared,
    peer::Failed,
    standing::{Change, Standing},
};
use azlin_sdt::sitemeta_run::MountSource;
use azrun::{bridge::Link, network::Network, stands::Stands};
use azul_crypto::{rng::OsRng, Rng};
use serde_json::{json, Value};

use super::{
    choose::{self, Fit, Offer},
    files::{Files, Folder},
    health::{self, App, Report, SiteLine, Tells},
    joined::{Joined, Linked},
    peer::{lock, patient, Peer},
    roster::Roster,
    seat::{self, Choice, Need, Place, Said, Seat, Seen},
    secrets::{self, Missing, Secret, Told},
    takes::{Partner, Takes},
    told::{Pages, ToldInNumbers, Way},
};
use crate::{
    answers::Hears,
    clock::Clock,
    config::NetworkPages,
    kept::word::What,
    limits::{spread, Limits},
    mayhave::{self, OfNetwork},
    netsite, orderer,
    runner_says::{MemoryCap, Walls},
    server::Shared,
    serverlist::Origin,
    site::Site,
    sites::{NetworkSites, Sites, SitesOfNetwork},
    store::{rooms::NetworkRoom, Store},
};

/// How often one server is asked for its list at most, when it has another one than this server.
const COMPARE_EVERY: Duration = patient(5000);
/// The version of this program, as the servers tell each other.
pub static VERSION: &str = env!("CARGO_PKG_VERSION");
/// The time another server has to say how it stands.
const HEALTH_TIME: Duration = patient(3000);
/// The hundredths of a second until a server is asked again that missed an answer, or that answers again after it was down.
const TURNING_HUNDREDTHS: u64 = 50;
/// The time it has to take a word about a change, while a visitor waits.
pub(super) const WORD_TIME: Duration = patient(1000);
/// The seconds for which the jobs of an app are left to another server, and how often that is said again.
const HOLD_SECONDS: u64 = 90;
const HOLD_EVERY: u64 = 20;
/// The same for a site that is paused.
pub(crate) const PAUSE_SECONDS: u64 = 120;
/// The seconds an app waits for its secrets from another server.
const SECRET_SECONDS: u64 = 60;
/// The time the runner has to answer a call of this file. It needs a millisecond; one that hangs must not stand as ready for long.
const RUNNER_TIME: Duration = patient(2000);
/// The looks at the runner (one a second) that may fail in a row before its apps count as gone.
const RUNNER_MISSES: u32 = 2;
/// The time after which an app that has no place yet is one for `azproxy status`: the servers settle it within a few seconds.
const SETTLE_TIME: Duration = Duration::from_secs(20);
/// What a person reads when the runner does not answer the question for the files of an app: an older one does not know it.
static RUNNER_SILENT: &str = "the runner of this server does not say whether it has files of the app: is azrun as new as azproxy?";
/// How long it is remembered whether a site is one of the network: a visitor and each question to a database ask for it.
const WORD_AGE: Duration = Duration::from_secs(1);
/// The lines for the log that wait at most.
const MOST_NOTES: usize = 100;

/// What the runner of this server says about an app.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AppState {
    pub live: Option<u64>,
    /// Each version with its state word.
    pub versions: Vec<(u64, String)>,
    pub places: u32,
    /// The persistent folders of the live version.
    pub folders: Vec<String>,
}

impl AppState {
    fn read(site: &Value) -> AppState {
        AppState {
            live: site["live"].as_u64(),
            versions: site["versions"].as_array().map(|list| list.iter().filter_map(|one| Some((one["version"].as_u64()?, one["state"].as_str()?.to_string()))).collect()).unwrap_or_default(),
            places: site["gate"]["places"].as_u64().and_then(|places| u32::try_from(places).ok()).unwrap_or(1),
            folders: site["folders"].as_array().map(|list| list.iter().filter_map(|folder| folder["name"].as_str().map(str::to_string)).collect()).unwrap_or_default(),
        }
    }

    #[must_use]
    pub fn is_ready(&self, version: u64) -> bool {
        self.versions.iter().any(|(number, word)| *number == version && word == "ready")
    }

    /// How the app stands for a request of `version`, or of whatever is live.
    pub fn stands(&self, version: Option<u64>) -> Stands {
        let read = |word: &str| match word {
            "ready" => Stands::Started,
            "starting" => Stands::Starting,
            "unset" => Stands::Unset,
            "draining" | "stopped" => Stands::Stopped,
            "failed" => Stands::Failed,
            _ => Stands::NotKnown,
        };
        match version.or(self.live) {
            Some(number) => self.versions.iter().find(|(have, _)| *have == number).map_or(Stands::NotKnown, |(_, word)| read(word)),
            // None is live yet. One that is ready goes live in a moment, and the runner knows when.
            None => [Stands::Starting, Stands::Started, Stands::Unset, Stands::Failed, Stands::Stopped].into_iter().find(|stands| self.versions.iter().any(|(_, word)| read(word) == *stands)).map_or(Stands::NotKnown, |stands| if stands == Stands::Started { Stands::Starting } else { stands }),
        }
    }

    fn word_of(&self, version: u64) -> App {
        match self.versions.iter().find(|(number, _)| *number == version).map(|(_, word)| word.as_str()) {
            Some("ready") => App::Ready,
            // One that waits for its setup answers nobody, so no request goes there.
            Some("starting" | "unset") => App::Starting,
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
    settled: RwLock<Settled>,
    /// This server has said that it has files of the app. That stays so while its runner cannot say it.
    had_files: AtomicBool,
}

/// Where an app runs, and whether somebody has to say so.
#[derive(Clone, Debug)]
struct Settled {
    place: Place,
    need: Need,
    /// Since when nobody knows where it runs.
    open: Option<Instant>,
}

impl Default for Settled {
    /// Before the first look: nobody may take that for an app without files.
    fn default() -> Settled {
        Settled { place: Place::Open, need: Need::Unknown, open: None }
    }
}

impl LocalApp {
    #[must_use]
    pub fn state(&self) -> AppState {
        self.state.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    #[must_use]
    pub fn place(&self) -> Place {
        self.settled.read().unwrap_or_else(PoisonError::into_inner).place.clone()
    }

    fn need(&self) -> Need {
        self.settled.read().unwrap_or_else(PoisonError::into_inner).need
    }

    /// Notes where the app runs; returns where it ran before.
    fn settle(&self, place: Place, need: Need) -> Place {
        let mut settled = self.settled.write().unwrap_or_else(PoisonError::into_inner);
        let open = matches!(place, Place::Open | Place::Stuck(_)).then(|| settled.open.unwrap_or_else(Instant::now));
        std::mem::replace(&mut *settled, Settled { place, need, open }).place
    }

    fn open_for(&self) -> Duration {
        self.settled.read().unwrap_or_else(PoisonError::into_inner).open.map_or(Duration::ZERO, |since| since.elapsed())
    }

    /// Whether this server may run a request of the app. While its place is open, an app that runs goes on: azproxy may have started again
    /// beside it.
    #[must_use]
    pub fn runs_here(&self) -> bool {
        match self.place() {
            Place::Any | Place::Here => true,
            Place::There(_) => false,
            Place::Open | Place::Stuck(_) => self.state().live.is_some(),
        }
    }
}

/// The seats that are written down on this server.
#[derive(Debug, Default)]
struct Seats {
    known: BTreeMap<String, Result<Seat, String>>,
    /// Why they could not be read or written at the last look.
    trouble: Option<String>,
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
    /// Another server; `exact` asks for the version of the visitor, else it takes what is live there.
    There { peer: Arc<Peer>, exact: bool },
}

/// Whether a site was one of the network a moment ago.
#[derive(Debug)]
struct Asked {
    at: Instant,
    /// The network that was asked about. What was found for another one says nothing.
    network: (String, Origin),
    found: OfNetwork,
}

/// The servers of the network of this one.
pub struct Hub {
    store: Store,
    clock: Clock,
    /// The network that this server is in, as the last look found it. Another one, or none, ends all links of the one before.
    joined: RwLock<Option<Arc<Joined>>>,
    /// This server stops: it gets into no network any more.
    is_over: AtomicBool,
    /// Held during a look at the list, so that two looks do not make two sets of links.
    looking: Mutex<()>,
    own: String,
    runner: Link,
    boot: u64,
    cores: u32,
    sites: NetworkSites,
    roster: RwLock<Arc<Roster>>,
    peers: RwLock<Vec<Arc<Peer>>>,
    apps: Mutex<BTreeMap<String, Arc<LocalApp>>>,
    runner_version: RwLock<Option<String>>,
    /// What the kernel keeps the apps of this server to: for its own status, and no word for the others.
    walls: Mutex<Walls>,
    /// Whether an app that takes too much memory ends alone, for the same.
    memory_cap: Mutex<MemoryCap>,
    runner_misses: AtomicU32,
    running: AtomicU32,
    turn: AtomicUsize,
    /// What each server said about writes to a site: (the start of the server, the count).
    heard: Mutex<BTreeMap<(String, String), (u64, u64)>>,
    /// When the jobs of an app were last left to another server, or taken back.
    jobs: Mutex<BTreeMap<String, (bool, Instant)>>,
    /// The apps whose jobs the runner was told to pause, and when.
    paused_jobs: Mutex<BTreeMap<(Network, String), Instant>>,
    notes: Mutex<Vec<String>>,
    /// Where the apps that keep files run. Held while the roster changes and while a seat is given, so both see one list.
    seats: Mutex<Seats>,
    /// The folders of each app that every server has.
    files: Mutex<BTreeMap<String, Arc<Files>>>,
    /// Since when the start of an app waits for its secrets.
    waits: Mutex<BTreeMap<String, Instant>>,
    /// What the others know of the tables that were written.
    pub(super) told: super::tables::Told,
    /// Whether changes have numbers and pages come from other servers. One of the config file, for as long as the server runs.
    network_pages: NetworkPages,
    /// What was changed here and on the others, by numbers.
    pub(super) numbered: ToldInNumbers,
    /// The servers that did not answer the question for a page, and when: no visitor waits for them for a while.
    pub(super) gave_no_page: Mutex<BTreeMap<String, Instant>>,
    /// What was said last about the callers of an address that got no link: each is said once.
    callers: Mutex<BTreeMap<IpAddr, String>>,
    /// When each server was asked for its list last, and why it gave none or a wrong one, which is said once.
    compared: Mutex<BTreeMap<String, (Instant, String)>>,
    /// Which sites are of the network, as it was a moment ago ([`Hub::of_network`]).
    of_network: Mutex<BTreeMap<String, Asked>>,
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
    pub fn new(room: &NetworkRoom, sites: &Arc<Sites>, clock: &Clock, network_pages: NetworkPages) -> Result<Hub, Failure> {
        let store = room.store().proxy();
        let own = crate::control::proxy_fingerprint(&store)?;
        let mut boot = [0u8; 8];
        if OsRng.fill(&mut boot).is_err() {
            boot = clock().to_be_bytes();
        }
        let boot = u64::from_be_bytes(boot);
        let numbered = ToldInNumbers::new(&own, boot);
        let hub = Hub {
            runner: sites.runner().cloned().unwrap_or_else(|| crate::runner_says::link(&store)),
            roster: RwLock::default(),
            store,
            clock: Arc::clone(clock),
            joined: RwLock::default(),
            is_over: AtomicBool::new(false),
            looking: Mutex::default(),
            own,
            boot,
            cores: thread::available_parallelism().map_or(1, |cores| u32::try_from(cores.get()).unwrap_or(1)),
            sites: NetworkSites::new(sites),
            peers: RwLock::default(),
            apps: Mutex::default(),
            runner_version: RwLock::new(None),
            walls: Mutex::new(Walls::NotLooked),
            memory_cap: Mutex::new(MemoryCap::NotLooked),
            runner_misses: AtomicU32::new(0),
            running: AtomicU32::new(0),
            turn: AtomicUsize::new(0),
            heard: Mutex::default(),
            told: super::tables::Told::default(),
            network_pages,
            numbered,
            gave_no_page: Mutex::default(),
            jobs: Mutex::default(),
            paused_jobs: Mutex::default(),
            notes: Mutex::default(),
            seats: Mutex::default(),
            files: Mutex::default(),
            waits: Mutex::default(),
            callers: Mutex::default(),
            compared: Mutex::default(),
            of_network: Mutex::default(),
        };
        // What is wrong with the list says the status, and the first look of [`Hub::run`].
        drop(hub.look_at_lists());
        Ok(hub)
    }

    #[must_use]
    pub fn own(&self) -> &str {
        &self.own
    }

    /// The sites of this server, while it runs.
    #[must_use]
    pub fn sites(&self) -> Option<SitesOfNetwork> {
        self.sites.upgrade()
    }

    #[must_use]
    pub fn boot(&self) -> u64 {
        self.boot
    }

    /// The network that this server is in.
    #[must_use]
    pub fn joined(&self) -> Option<Arc<Joined>> {
        self.joined.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Asks the others for a newer list when that was not done yet, and lets them in after that ([`Joined::begin`]). It takes a few seconds at most.
    pub fn begin(&self) {
        if let Some(joined) = self.joined().filter(|joined| joined.door().is_none()) {
            joined.begin();
            // What came may have taken a server out, or this one.
            drop(self.look_at_lists());
        }
    }

    /// The end of this server: every link ends, also under a question to a server that says nothing, and there is no new one. The threads of [`Hub::run`] end by that.
    pub fn end(&self) {
        self.is_over.store(true, Ordering::SeqCst);
        let _one = lock(&self.looking);
        let joined = self.joined.write().unwrap_or_else(PoisonError::into_inner).take();
        joined.iter().for_each(|joined| joined.end());
    }

    /// Asks `peer` for its list when it has another one than this server, or when nobody has confirmed the one that is here yet. The newer one goes to the side that lacks it.
    fn compare_with(&self, peer: &Arc<Peer>) {
        let (Some(joined), Some(report)) = (self.joined(), peer.report().filter(|_| peer.is_up())) else { return };
        let ours = self.roster().list.as_ref().map(|list| (list.network.clone(), list.serial));
        if report.list == ours && joined.is_confirmed() {
            return;
        }
        if lock(&self.compared).get(&peer.id).is_none_or(|(at, _)| at.elapsed() >= COMPARE_EVERY) {
            self.compare(&joined, peer);
        }
    }

    /// Whether `peer` said which list it has, and holds the same one as this server now.
    fn compare(&self, joined: &Joined, peer: &Arc<Peer>) -> bool {
        let compared = joined.net.compare(peer.links());
        let why = match &compared {
            Ok(_) => String::new(),
            Err(why) => match why.as_ref() {
                // That one does not answer says how it stands.
                NotCompared::Failed(_) | NotCompared::Ended => String::new(),
                NotCompared::TheirsNotRead | NotCompared::Odd | NotCompared::Refused(_) => why.to_string(),
            },
        };
        let before = lock(&self.compared).insert(peer.id.clone(), (Instant::now(), why.clone()));
        if !why.is_empty() && before.is_none_or(|(_, before)| before != why) {
            self.say(format!("the list of the servers on {}: {why}", peer.name));
        }
        compared.is_ok()
    }

    /// Takes from the others what they have and this server has not ([`Takes`]). Only the ones are asked that said in this look which list they have.
    /// `spoke` hears each site of which another server said what it knows of its deploy keys.
    #[must_use]
    pub fn take_from_others(&self, limits: &Limits, spoke: &mut dyn FnMut(&str)) -> Vec<String> {
        let Some(joined) = self.joined().filter(|joined| joined.door().is_some()) else { return Vec::new() };
        let asked: Vec<Arc<Peer>> = self.peers().into_iter().filter(|peer| self.compare(&joined, peer)).collect();
        // A list that came may have taken one of them out, or this server.
        drop(self.look_at_lists());
        if !self.joined().is_some_and(|now| Arc::ptr_eq(&now, &joined)) {
            return Vec::new();
        }
        let linked: Vec<Linked> = asked.into_iter().filter(|peer| !peer.is_gone()).map(|peer| Linked { joined: Arc::clone(&joined), peer }).collect();
        let partners: Vec<&dyn Partner> = linked.iter().map(|one| one as &dyn Partner).collect();
        let roster = self.roster();
        let Some(list) = &roster.list else { return Vec::new() };
        Takes { store: &self.store, limits, list, own: &self.own, partners: &partners, each: super::takes::LOOK_TIME }.look(self.now(), spoke)
    }

    /// Says once why a caller at an address of the signed list got no link, or why his ended.
    pub(super) fn say_of_caller(&self, from: IpAddr, why: String) {
        if lock(&self.callers).insert(from, why.clone()).as_ref() != Some(&why) {
            self.say(format!("a link from {}: {why}", from.to_canonical()));
        }
    }

    /// The app runner of this server, for the network that it is in.
    #[must_use]
    pub fn runner(&self) -> &Link {
        &self.runner
    }

    /// The store of the proxy.
    #[must_use]
    pub fn store(&self) -> &Store {
        &self.store
    }

    #[must_use]
    pub fn now(&self) -> u64 {
        (self.clock)()
    }

    #[must_use]
    pub fn roster(&self) -> Arc<Roster> {
        Arc::clone(&self.roster.read().unwrap_or_else(PoisonError::into_inner))
    }

    /// The other servers of the network. What is about one site asks [`Hub::partners`] instead.
    #[must_use]
    pub fn peers(&self) -> Vec<Arc<Peer>> {
        self.peers.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Whether something of the site `name` may go to the other servers now. A server that was moved to this network has sites of the one before, and those are not theirs.
    #[must_use]
    pub fn is_shared(&self, name: &str) -> bool {
        self.of_network_now(name) == OfNetwork::Yes
    }

    /// Whether the site `name` is one of the network of this server, by a look at the word of the owner.
    pub(super) fn of_network_now(&self, name: &str) -> OfNetwork {
        self.roster().list.as_ref().map_or(OfNetwork::No, |list| mayhave::of_network(&self.store, list, name))
    }

    /// [`Hub::of_network_now`], as it was a moment ago.
    fn of_network(&self, name: &str) -> OfNetwork {
        let roster = self.roster();
        let Some(list) = &roster.list else { return OfNetwork::No };
        let network = (list.network.clone(), list.origin);
        let before = lock(&self.of_network).get(name).filter(|asked| asked.network == network).map(|asked| (asked.at, asked.found));
        if let Some((_, found)) = before.filter(|(at, _)| at.elapsed() < WORD_AGE) {
            return found;
        }
        // What cannot be read for a moment (no more files may be open) says what it said before.
        let found = match (mayhave::of_network(&self.store, list, name), before) {
            (OfNetwork::NotRead, Some((_, before))) => before,
            (found, _) => found,
        };
        lock(&self.of_network).insert(name.to_string(), Asked { at: Instant::now(), network, found });
        found
    }

    /// The other servers that have to do with the site `name`: all of the network when the site is one of it, and else nobody. Everything about an app asks them: requests, secrets,
    /// where it runs, its jobs, what is given and what is taken. A site of which nobody can say it now counts as one of the network here, so that this server does not run
    /// it alone; what it is told of it and what it tells goes by [`Hub::is_shared`] all the same.
    #[must_use]
    pub fn partners(&self, name: &str) -> Vec<Arc<Peer>> {
        match self.of_network(name) {
            OfNetwork::Yes | OfNetwork::NotRead => self.peers(),
            OfNetwork::No => Vec::new(),
        }
    }

    /// What goes to another server of a report of this one, and what counts of a report of another one: the sites of the network, and no word about any other site.
    fn of_network_alone(&self, mut report: Report) -> Report {
        let is_told = |name: &str| self.of_network(name) == OfNetwork::Yes;
        report.sites.retain(|site| is_told(&site.host));
        report.seats.retain(|name, _| is_told(name));
        report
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

    /// Whether a site of this name is here, and one of the network. What another server says about any other name is not kept.
    #[must_use]
    pub fn knows(&self, name: &str) -> bool {
        self.sites.upgrade().is_some_and(|sites| sites.get(name).is_some()) && self.of_network(name) == OfNetwork::Yes
    }

    #[must_use]
    pub fn network_pages(&self) -> NetworkPages {
        self.network_pages
    }

    /// Whether another server of a network has this address: its links do not count against the caps for visitors.
    #[must_use]
    pub fn is_server_at(&self, address: IpAddr) -> bool {
        self.roster().is_at(address, &self.own)
    }

    /// The site `name` here, for a question of another server.
    #[must_use]
    pub fn site_for_others(&self, name: &str) -> Option<Arc<Shared>> {
        self.site(name).filter(|_| self.is_shared(name))
    }

    /// The site of an app here.
    #[must_use]
    pub fn site(&self, name: &str) -> Option<Arc<Shared>> {
        self.sites.upgrade()?.get(name)
    }

    /// Counts a request that runs here.
    #[must_use]
    pub fn running(&self, name: &str) -> Running<'_> {
        let app = self.app(name);
        app.running.fetch_add(1, Ordering::Relaxed);
        self.running.fetch_add(1, Ordering::Relaxed);
        Running { hub: self, app }
    }

    /// The requests of an app and of all apps that run here, as the end of an answer says them.
    #[must_use]
    pub fn load_words(&self, name: &str) -> String {
        // A name that another server made up gets no entry here, and of a site that is not of the network it hears the same.
        let is_shared = self.is_shared(name);
        let running = lock(&self.apps).get(name).filter(|_| is_shared).map_or(0, |app| app.running.load(Ordering::Relaxed));
        format!("{running} {}", self.running.load(Ordering::Relaxed))
    }

    /// Puts the peers in line with the network: a new server is added, one that is no member any more is cut off, one whose address changed starts anew.
    fn match_peers(&self) {
        let (joined, roster) = (self.joined(), self.roster());
        let mut peers = self.peers.write().unwrap_or_else(PoisonError::into_inner);
        let mut stay: Vec<Arc<Peer>> = Vec::new();
        if let (Some(joined), Some(_)) = (&joined, &roster.list) {
            for links in joined.net.peers() {
                // One that came with a newer list a moment ago is there at the next look.
                let Some(id) = roster.server(&links.id) else { continue };
                let have = peers.iter().find(|have| Arc::ptr_eq(have.links(), &links) && have.id == id);
                stay.push(have.map_or_else(|| Arc::new(Peer::new(joined.net.me(), &links, &id)), Arc::clone));
            }
        }
        // One that the list names no more has ended for good in the crate, with the question above. Any other one may be asked again by the same links: its links end
        // for now, when this server cannot say at this moment who is in its network.
        for gone in peers.iter().filter(|have| !stay.iter().any(|keep| Arc::ptr_eq(keep, have))) {
            gone.cut();
        }
        *peers = stay;
    }

    /// Looks which list holds now, and does what follows from it. Returns what is wrong with it: the one that was read before holds then.
    pub fn look_at_lists(&self) -> Option<String> {
        let _one = lock(&self.looking);
        if self.is_over.load(Ordering::SeqCst) {
            return None;
        }
        let (had_joined, before) = (self.joined(), self.roster());
        let (joined, now) = Roster::look(&self.store, &self.own, &self.clock, had_joined.as_ref(), &before);
        let trouble = now.trouble.clone();
        let is_same_network = match (&had_joined, &joined) {
            (None, None) => true,
            (Some(had), Some(now)) => Arc::ptr_eq(had, now),
            (Some(_), None) | (None, Some(_)) => false,
        };
        if is_same_network && before.list == now.list {
            // Nobody joined or left: only the status says something else.
            if before.trouble != now.trouble {
                *self.roster.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(now);
            }
            return trouble;
        }
        let had = self.peers();
        self.say_of_list(&before, &now);
        {
            let _seats = lock(&self.seats);
            *self.joined.write().unwrap_or_else(PoisonError::into_inner) = joined.clone();
            *self.roster.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(now);
            self.match_peers();
        }
        if let Some(joined) = &joined {
            joined.cut_who_left();
        }
        if !is_same_network {
            had_joined.iter().for_each(|had| had.end());
            lock(&self.compared).clear();
        }
        // What a server that left wrote last is told by nobody any more.
        let here: BTreeSet<String> = self.peers().iter().map(|peer| peer.id.clone()).collect();
        had.iter().filter(|peer| !here.contains(&peer.id)).for_each(|peer| self.may_have_missed(&peer.id));
        match self.network_pages {
            NetworkPages::Own => {}
            NetworkPages::Shared => self.forget_who_left(&had),
        }
        trouble
    }

    /// Notes for the log that another list holds.
    fn say_of_list(&self, before: &Roster, now: &Roster) {
        match (&before.list, &now.list) {
            (Some(before), Some(now)) if before.network == now.network => self.say(format!("server list of {}: serial {} holds now (it was {})", now.network, now.serial, before.serial)),
            (_, Some(now)) => self.say(format!("server list of {}: serial {} holds, with {} servers", now.network, now.serial, now.members.len())),
            (Some(before), None) if now.trouble.is_none() => self.say(format!("this server is out of the network {}", before.network)),
            (_, None) => {}
        }
    }

    /// Asks the runner of this server how its apps stand.
    pub fn look_at_runner(&self) {
        let answer = if self.runner.socket().exists() { self.runner.state_within(RUNNER_TIME).ok() } else { None };
        // One look that fails says little (the runner is busy, or starts again): what was known stands for a few seconds. A request that
        // meets a runner that is gone is passed on whatever is known.
        if answer.is_some() {
            self.runner_misses.store(0, Ordering::Relaxed);
        } else if self.runner.socket().exists() && self.runner_misses.fetch_add(1, Ordering::Relaxed) < RUNNER_MISSES {
            return;
        }
        let states: BTreeMap<String, AppState> = answer.as_ref().and_then(|value| value["sites"].as_object()).map(|sites| sites.iter().map(|(name, site)| (name.clone(), AppState::read(site))).collect()).unwrap_or_default();
        *self.runner_version.write().unwrap_or_else(PoisonError::into_inner) = answer.as_ref().and_then(|value| value["version"].as_str()).map(str::to_string);
        let (walls, memory_cap) = match &answer {
            Some(state) => (Walls::read(state), MemoryCap::read(state)),
            None if self.runner.socket().exists() => (Walls::NoAnswer("several times in a row".to_string()), MemoryCap::NoAnswer("several times in a row".to_string())),
            None => (Walls::NoRunner, MemoryCap::NoRunner),
        };
        *lock(&self.walls) = walls;
        *lock(&self.memory_cap) = memory_cap;
        let mut apps = lock(&self.apps);
        for (name, app) in apps.iter() {
            *app.state.write().unwrap_or_else(PoisonError::into_inner) = states.get(name).cloned().unwrap_or_default();
        }
        for (name, state) in states {
            apps.entry(name).or_insert_with(|| Arc::new(LocalApp { state: RwLock::new(state), ..LocalApp::default() }));
        }
    }

    /// Whether a version of `host` is here and not loaded yet: this server may have files of its app and cannot say so.
    fn is_loading(&self, host: &str) -> bool {
        self.site(host).is_some_and(|shared| shared.get().is_none()) && self.store.site(host).is_ok_and(|store| !matches!(store.current(), Ok(None)))
    }

    /// What this server says about itself to the others.
    #[must_use]
    pub fn report_for_others(&self) -> Report {
        self.of_network_alone(self.report())
    }

    /// What this server says about itself, with all of its sites: for its owner.
    #[must_use]
    pub fn report(&self) -> Report {
        // The list before the seats: whoever reads the new serial here also sees every seat that was given under the old one.
        let list = self.roster().list.as_ref().map(|list| (list.network.clone(), list.serial));
        let seats = lock(&self.seats).known.iter().filter_map(|(name, seat)| Some((name.clone(), seat.clone().ok()?))).collect();
        let mut report = Report { version: VERSION.to_string(), runner: self.runner_version.read().unwrap_or_else(PoisonError::into_inner).clone(), boot: self.boot, cores: self.cores, running: self.running.load(Ordering::Relaxed), tells: self.tells(), list, seats, ..Report::default() };
        let Some(sites) = self.sites.upgrade() else { return report };
        for host in sites.hosts() {
            let Some(live) = sites.get(&host).and_then(|shared| shared.get()) else {
                if self.is_loading(&host) {
                    report.sites.push(SiteLine { host, need: Need::Unknown, ..SiteLine::default() });
                } else if sites.get(&host).is_some_and(|shared| self.with_app(&shared).is_some()) {
                    // No version for visitors yet. The others learn that the app may run here, and pass on who looks at a preview.
                    let need = self.app(&host).need();
                    let secrets = self.held_secrets(&host).iter().map(Secret::told).collect();
                    report.sites.push(SiteLine { host, need, secrets, ..SiteLine::default() });
                }
                continue;
            };
            let mut line = SiteLine { host: host.clone(), version: live.version, ..SiteLine::default() };
            line.root.copy_from_slice(&live.root[..8]);
            let has_app = live.meta.as_ref().is_some_and(|meta| meta.run.is_some());
            if has_app {
                let app = self.app(&host);
                let state = app.state();
                line.app = if state.live == Some(live.version) { state.word_of(live.version) } else { App::None };
                // While a new version starts, the runner answers with the one before. Another server may ask for it as for any other version:
                // it has no root here, so nobody takes it for the one he shows.
                if let Some(before) = state.live.filter(|before| *before != live.version && state.is_ready(*before)) {
                    (line.version, line.root, line.app) = (before, [0; 8], App::Ready);
                }
                line.places = state.places;
                line.running = app.running.load(Ordering::Relaxed);
                line.need = app.need();
                line.writes = app.writes.load(Ordering::Relaxed);
                line.secrets = self.held_secrets(&host).iter().map(Secret::told).collect();
            }
            report.sites.push(line);
        }
        report
    }

    /// Where the app `name` runs.
    #[must_use]
    pub fn place(&self, name: &str) -> Place {
        lock(&self.apps).get(name).map(|app| app.place()).unwrap_or_default()
    }

    /// [`seat::tied_folders`] of a version.
    fn kept_folders(&self, name: &str, site: &Site) -> Vec<String> {
        site.meta.as_ref().map(|meta| seat::tied_folders(&self.store, name, meta)).unwrap_or_default()
    }

    /// The folders of the app `name` that every server of the network has; none for a server without a network.
    #[must_use]
    pub fn shared_folders(&self, name: &str) -> Vec<Folder> {
        let live = self.sites.upgrade().and_then(|sites| sites.get(name)).and_then(|shared| shared.get());
        let run = live.as_ref().and_then(|live| live.meta.as_ref()).and_then(|meta| meta.run.as_ref()).filter(|_| !self.partners(name).is_empty());
        let folders = run.map(|run| run.mounts.iter()).into_iter().flatten().filter_map(|mount| match &mount.source {
            MountSource::Persist { name, quota_mb, everywhere: true, .. } => Some(Folder { name: name.clone(), quota_mb: *quota_mb }),
            _ => None,
        });
        folders.collect()
    }

    /// What this server knows of the files of an app that every server has.
    fn files(&self, name: &str) -> Arc<Files> {
        Arc::clone(lock(&self.files).entry(name.to_string()).or_default())
    }

    /// The word of another server about files that are new there.
    pub fn files_heard(self: &Arc<Hub>, peer: &str, name: &str, text: &str) -> bool {
        let folders = self.shared_folders(name);
        let Some(peer) = self.partners(name).into_iter().find(|have| have.id == peer).filter(|_| self.is_shared(name) && !folders.is_empty() && self.runner.socket().exists()) else { return false };
        self.files(name).heard(self, &peer, name, &folders, text).is_ok()
    }

    /// The digests of the files here, for another server; `None` before they were looked at.
    #[must_use]
    pub fn files_digests(&self, name: &str) -> Option<String> {
        let folders = self.shared_folders(name);
        (!folders.is_empty() && self.is_shared(name)).then(|| self.files(name).digests(&folders)).flatten()
    }

    /// Whether another server may have what is in the folder `folder` of the app `name`: only one that every server has. The others hold what no other server may read.
    #[must_use]
    pub fn gives_folder(&self, name: &str, folder: &str) -> bool {
        self.is_shared(name) && self.shared_folders(name).iter().any(|shared| shared.name == folder)
    }

    #[must_use]
    pub fn files_index(&self, name: &str, folder: &str) -> Option<String> {
        self.gives_folder(name, folder).then(|| self.files(name).index_text(folder)).flatten()
    }

    /// Where an app runs that keeps nothing for itself: on every server, once the files that all of them have are here.
    fn place_everywhere(&self, name: &str) -> Place {
        if self.shared_folders(name).is_empty() {
            return Place::Any;
        }
        let (files, partners) = (self.files(name), self.partners(name));
        if files.is_ready() || self.app(name).state().live.is_some() {
            return Place::Any;
        }
        let with_site: Vec<(Arc<Peer>, bool)> = partners.iter().filter(|peer| peer.is_up()).filter_map(|peer| peer.report().filter(|report| report.runner.is_some()).and_then(|report| Some((Arc::clone(peer), report.site(name)?.app == App::Ready)))).collect();
        // Nobody is there who could have some: the other one is off, or has no runner or not the site.
        if with_site.is_empty() && partners.iter().all(|peer| peer.is_known()) {
            files.set_ready(self, name);
            return Place::Any;
        }
        // Meanwhile the visitors go to a server that has them.
        with_site.into_iter().filter(|(_, ready)| *ready).map(|(peer, _)| peer.id.clone()).min().map_or(Place::Open, Place::There)
    }

    /// Whether this server has files of the app of `name`, or cannot say now that it has none.
    fn may_have_files(&self, name: &str) -> bool {
        let live = self.sites.upgrade().and_then(|sites| sites.get(name)).and_then(|shared| shared.get());
        live.is_none_or(|live| {
            let folders = self.kept_folders(name, &live);
            !folders.is_empty() && self.has_files(name, &folders) != Need::Empty
        })
    }

    /// Whether this server has files of an app in `folders`.
    fn has_files(&self, name: &str, folders: &[String]) -> Need {
        if !self.runner.socket().exists() {
            // A runner that is only stopped has its files still.
            return if crate::runner_says::may_have_files(&self.store) { Need::Unknown } else { Need::Empty };
        }
        let mut need = Need::Empty;
        for folder in folders {
            match self.runner.has_files(name, folder, RUNNER_TIME) {
                Ok(true) => return Need::Files,
                Ok(false) => {}
                Err(_) => need = Need::Unknown,
            }
        }
        need
    }

    /// Reads the seats that are written down here, and takes from the others what is newer.
    fn read_seats(&self) {
        let found = seat::all(&self.store);
        let reports: Vec<Arc<Report>> = self.peers().iter().filter_map(|peer| peer.report()).collect();
        let mut seats = lock(&self.seats);
        match found {
            Ok(known) => *seats = Seats { known, trouble: None },
            Err(why) => seats.trouble = Some(why),
        }
        // What a whole network knows comes before what one server was told while it was alone.
        let (alone, together): (Vec<_>, Vec<_>) = reports.iter().flat_map(|report| &report.seats).partition(|(_, seat)| seat.said == Said::Alone);
        for (name, theirs) in together.into_iter().chain(alone) {
            let before = seats.known.get(name).and_then(|own| own.as_ref().ok()).map_or(0, |own| own.number);
            if theirs.number > before.saturating_add(seat::MOST_AHEAD) {
                continue;
            }
            // The rule gave it to another server. It takes the app from no server that has files of it, or cannot say: two networks that become one
            // each have such a seat, and each has files.
            let by_rule = theirs.said == Said::Given && theirs.server != self.own;
            let better = match seats.known.get(name) {
                Some(Ok(own)) => theirs.beats(own) && !(by_rule && own.server == self.own && self.may_have_files(name)),
                // One that was said to a server while it was alone takes no app away: not from a server whose own seat cannot be read, and not from one
                // that has files of the app or has not looked yet.
                Some(Err(_)) => theirs.said != Said::Alone && !(by_rule && self.may_have_files(name)),
                // A seat that a person did not say to the whole network is for servers without files. One that has some, and was not there when the seat
                // was given, goes on with its own until a person says whose files count. One that the rule gave to this very server is taken: it was
                // given for these files.
                None => {
                    let ours = theirs.said == Said::Given && theirs.server == self.own;
                    seats.known.len() < seat::MOST && self.knows(name) && (theirs.said == Said::Network || ours || lock(&self.apps).get(name).is_some_and(|app| app.need() == Need::Empty))
                }
            };
            if better {
                // What cannot be written down holds as long as the other server says it.
                let taken = seat::take(&self.store, name, theirs).unwrap_or_else(|why| {
                    seats.trouble = Some(why);
                    theirs.clone()
                });
                seats.known.insert(name.clone(), Ok(taken));
            }
        }
    }

    /// Where the app of `site` runs as this server sees it, and whether somebody has to say so.
    fn place_of(&self, name: &str, site: &Site) -> (Place, Need) {
        let folders = self.kept_folders(name, site);
        if folders.is_empty() {
            return (self.place_everywhere(name), Need::None);
        }
        let partners = self.partners(name);
        let (app, seat) = (self.app(name), lock(&self.seats).known.get(name).cloned());
        let state = app.state();
        let runs = state.live.is_some();
        // The seat may have moved while this server was down: before it starts the app it hears the others, or learns that they are down. An
        // app that runs goes on meanwhile.
        let here = || if runs || app.place() == Place::Here || partners.iter().all(|peer| peer.is_known()) { Place::Here } else { Place::Open };
        let network = partners.first().map_or("NETWORK", |peer| peer.network.as_str());
        let say = format!("azproxy set --site {name} --runs-on SERVER --network {network}");
        if partners.is_empty() {
            // Alone: what is written down holds still. The other server has the files, whatever became of the network.
            return match seat {
                Some(Ok(seat)) if seat.server != self.own => (Place::Stuck(format!("its files are on another server (id {}), and this one shares no network with it: bring them here, then azproxy set --site {name} --runs-on here --proxy THIS_SERVER", seat.server)), Need::Unknown),
                Some(Err(why)) => (Place::Stuck(why), Need::Unknown),
                _ => (Place::Open, Need::Unknown),
            };
        }
        match seat {
            Some(Ok(seat)) if seat.server == self.own => (here(), Need::None),
            Some(Ok(seat)) if partners.iter().any(|peer| peer.id == seat.server) => (Place::There(seat.server), Need::None),
            Some(Ok(seat)) => (Place::Stuck(format!("its files are on a server that is not in the network any more (id {}): bring them to another one, then {say}", seat.server)), Need::None),
            Some(Err(why)) => (Place::Stuck(why), Need::Unknown),
            None => {
                // An app that runs here may write its first file at any moment, so it counts as one with files.
                let writes_here = runs && folders.iter().any(|folder| state.folders.contains(folder));
                let need = if writes_here { Need::Files } else { self.has_files(name, &folders) };
                if need == Need::Files {
                    app.had_files.store(true, Ordering::Relaxed);
                }
                let need = if app.had_files.load(Ordering::Relaxed) { Need::Files } else { need };
                if need == Need::Files || (need == Need::Unknown && runs) {
                    // The files are here, so it goes on here until the seat is given.
                    return (here(), need);
                }
                let has_files = |peer: &&Arc<Peer>| peer.is_up() && peer.report().is_some_and(|report| report.site(name).is_some_and(|site| site.need == Need::Files));
                // Only a server that knows that it has none passes its visitors on to the files of another one.
                if let Some(peer) = partners.iter().filter(|_| need == Need::Empty).filter(has_files).min_by(|a, b| a.id.cmp(&b.id)) {
                    return (Place::There(peer.id.clone()), need);
                }
                let silent: Vec<&str> = partners.iter().filter(|peer| peer.is_known() && !peer.is_up()).map(|peer| peer.name.as_str()).collect();
                let place = if !silent.is_empty() {
                    Place::Stuck(format!("the app keeps files, and {} may have some of it but does not answer. It starts when that server answers; to start it without: {say}", silent.join(" or ")))
                } else if app.open_for() < SETTLE_TIME {
                    Place::Open
                } else if need == Need::Unknown {
                    Place::Stuck(RUNNER_SILENT.to_string())
                } else {
                    Place::Stuck(format!("the app keeps files, and the servers have not agreed on the one that runs it: all of them have to answer and to hold the same list. To say it now: {say}"))
                };
                (place, need)
            }
        }
    }

    /// The version whose app this server places: the live one, else one that somebody looks at in a preview. A new site is a preview until it
    /// goes live, and its app needs a server for that too.
    fn with_app(&self, shared: &Shared) -> Option<Arc<Site>> {
        crate::app::shown(shared, self.now()).into_iter().next()
    }

    /// Works out where each app of this server runs, and gives the seats that are to be given when that is the work of this server.
    pub fn settle_seats(&self) {
        let Some(sites) = self.sites.upgrade() else { return };
        self.read_seats();
        for name in sites.hosts() {
            let Some(shared) = sites.get(&name) else { continue };
            let Some(site) = self.with_app(&shared) else { continue };
            // The app of another site may answer for this one.
            if self.store.site(&name).is_ok_and(|store| crate::app::name_for(&store, &site).is_some_and(|app| app != name)) {
                let _ = self.app(&name).settle(Place::Open, Need::None);
                continue;
            }
            let (place, need) = self.place_of(&name, &site);
            let before = self.app(&name).settle(place.clone(), need);
            if self.partners(&name).is_empty() {
                // The time in which the servers have to agree begins with the first other server.
                self.app(&name).settled.write().unwrap_or_else(PoisonError::into_inner).open = None;
            }
            if before != place {
                match &place {
                    Place::There(id) => self.say(format!("{name} runs on {}, where its files are", self.name_of(id))),
                    Place::Here if before != Place::Open => self.say(format!("{name} runs here now")),
                    _ => {}
                }
                shared.nudge();
            }
        }
        self.give_seats();
    }

    /// Gives a seat to each app that needs one. One server does it for the network, the one with the lowest id, and only while all of them
    /// answer, hold the same list and have said all they know: a server that is silent may have the files.
    fn give_seats(&self) {
        let mut seats = lock(&self.seats);
        let partners = self.peers();
        let roster = self.roster();
        let Some(list) = &roster.list else { return };
        if partners.is_empty() || seats.trouble.is_some() || partners.iter().any(|peer| peer.id < self.own) {
            return;
        }
        let mut reports: Vec<(String, Arc<Report>)> = Vec::new();
        for peer in &partners {
            match peer.report() {
                Some(report) if peer.is_up() && !peer.is_doubtful() && !report.cut && report.list == Some((list.network.clone(), list.serial)) => reports.push((peer.id.clone(), report)),
                _ => return,
            }
        }
        let own: BTreeMap<String, Need> = lock(&self.apps).iter().map(|(name, app)| (name.clone(), app.need())).filter(|(name, need)| *need != Need::None && self.knows(name)).collect();
        let runs = self.runner_version.read().unwrap_or_else(PoisonError::into_inner).is_some();
        let asked = reports.iter().flat_map(|(_, report)| report.sites.iter().filter(|site| site.need != Need::None).map(|site| site.host.clone()));
        let names: BTreeSet<String> = own.keys().cloned().chain(asked).collect();
        for name in names {
            if seats.known.contains_key(&name) || seats.known.len() >= seat::MOST || reports.iter().any(|(_, report)| report.seats.contains_key(&name) || report.odd_seats.contains(&name)) {
                continue;
            }
            // After a start the sites are loaded one after the other: until then this server cannot say that it has no files.
            let need = if self.is_loading(&name) { Need::Unknown } else { own.get(&name).copied().unwrap_or_default() };
            let mut seen = vec![Seen { id: self.own.clone(), need, runs }];
            seen.extend(reports.iter().filter_map(|(id, report)| Some(Seen { id: id.clone(), need: report.site(&name)?.need, runs: report.runner.is_some() })));
            let choice = match self.takes_over_from(&name) {
                Ok(Some(server)) => Choice::Give(server),
                Ok(None) => seat::choose(&name, &seen),
                Err(_) => Choice::Wait,
            };
            let Choice::Give(server) = choice else { continue };
            match seat::take(&self.store, &name, &Seat { number: 1, server, said: Said::Given }) {
                Ok(seat) => {
                    self.say(format!("{name} keeps files, so it runs on one server: {}", self.name_of(&seat.server)));
                    seats.known.insert(name, Ok(seat));
                }
                // A seat that is not written down would be given again.
                Err(why) => seats.trouble = Some(why),
            }
        }
    }

    /// The name of the server with this id.
    fn name_of(&self, id: &str) -> String {
        if id == self.own {
            return "this server".to_string();
        }
        self.peers().iter().find(|peer| peer.id == id).map_or_else(|| id.to_string(), |peer| peer.name.clone())
    }

    /// Where a request of the app `name` can run, the best place first. `version` and `root` are what the visitor is shown; `apart` says
    /// that it is not the live version (a preview, a share of a rollout): no other version may stand in for it, and another server is asked
    /// for it though its report names the live one only. `mark` is the one of the server where the app knows the visitor ([`super::stay`]).
    #[must_use]
    pub fn steps(&self, name: &str, version: u64, root: &[u8; 32], apart: bool, mark: Option<&str>) -> Vec<Step> {
        let app = self.app(name);
        let state = app.state();
        let (place, here) = (app.place(), app.runs_here());
        let may = |peer: &Peer| match &place {
            Place::Any => true,
            Place::There(id) => peer.id == *id,
            Place::Here | Place::Open | Place::Stuck(_) => false,
        };
        let knows = |id: &str| mark.is_some_and(|mark| mark == super::stay::mark_of(id));
        let mut offers: Vec<Offer> = Vec::new();
        let mut steps: Vec<Step> = Vec::new();
        if state.is_ready(version) && here {
            offers.push(Offer { local: true, fit: Fit::Same, doubtful: false, knows: knows(&self.own), running: app.running.load(Ordering::Relaxed), places: state.places, all_running: self.running.load(Ordering::Relaxed), cores: self.cores });
            steps.push(Step::Here);
        }
        let others = self.partners(name);
        for peer in others.into_iter().filter(|peer| peer.is_up() && may(peer)) {
            let Some(report) = peer.report() else { continue };
            let Some(site) = report.site(name).filter(|site| site.app == App::Ready) else { continue };
            let fit = if apart || (site.version == version && site.root[..] == root[..8]) { Fit::Same } else { Fit::Other };
            let (running, all_running) = peer.load(name);
            offers.push(Offer { local: false, fit, doubtful: peer.is_doubtful(), knows: knows(&peer.id), running, places: site.places, all_running, cores: report.cores });
            steps.push(Step::There { peer, exact: fit == Fit::Same });
        }
        let turn = self.turn.fetch_add(1, Ordering::Relaxed);
        let mut found: Vec<Step> = choose::order(&offers, turn).into_iter().map(|at| steps[at].clone()).collect();
        // A server that said it has this version may have gone live with another one since. Then that one is better than no answer.
        if !apart {
            let any: Vec<Step> = found.iter().filter_map(|step| match step { Step::There { peer, exact: true } => Some(Step::There { peer: Arc::clone(peer), exact: false }), _ => None }).collect();
            found.extend(any);
        }
        // A server may have started the app since it said how it stands: it is asked before a visitor is turned away.
        if found.is_empty() {
            let has_site = |peer: &Arc<Peer>| peer.is_up() && may(peer) && peer.report().is_some_and(|report| report.site(name).is_some());
            found.extend(self.partners(name).into_iter().filter(has_site).map(|peer| Step::There { peer, exact: apart }));
        }
        // The runner may know more than the last look at it: it is asked before a visitor is turned away.
        if here && self.runner.socket().exists() && !found.iter().any(|step| matches!(step, Step::Here)) {
            found.push(Step::Here);
        }
        found
    }

    /// Whether a server without others may start the app, by what is written down. The place of the app is not asked: after a start the site is
    /// loaded later than the first look at the seats, so it is not known when this is asked for the first time.
    #[must_use]
    pub fn may_start_alone(&self, name: &str) -> bool {
        if !self.roster().is_known() || !self.partners(name).is_empty() {
            return false;
        }
        let seats = lock(&self.seats);
        seats.trouble.is_none() && seats.known.get(name).is_none_or(|seat| seat.as_ref().is_ok_and(|seat| seat.server == self.own))
    }

    /// Why no app may be started here now, for a server that cannot say who else is in its network: the pages without an app go on.
    #[must_use]
    pub fn starts_nothing(&self) -> Option<String> {
        let roster = self.roster();
        (!roster.is_known()).then(|| format!("no app is started and no job runs until it is known which servers are in the network: {}", roster.trouble.clone().unwrap_or_default()))
    }

    /// The server whose files from the network before the site takes over, by the word of the owner, while that server is in the network.
    fn takes_over_from(&self, name: &str) -> Result<Option<String>, String> {
        let start = netsite::start_of(&self.store, name).map_err(|failure| failure.message)?;
        Ok(match start {
            Some(netsite::Start::FromBefore(server)) if server == self.own || self.peers().iter().any(|peer| peer.id == server) => Some(server),
            Some(netsite::Start::FromBefore(_) | netsite::Start::Empty) | None => None,
        })
    }

    /// Whether a request of the app is for the hub: there are other servers, or this one alone must not run the app.
    #[must_use]
    pub fn decides(&self, name: &str) -> bool {
        !self.partners(name).is_empty() || matches!(self.place(name), Place::There(_) | Place::Stuck(_))
    }

    /// Whether the app runs on another server, for its files, and that one does not answer: nobody else may run it.
    #[must_use]
    pub fn waits_for_seat(&self, name: &str) -> bool {
        matches!(self.place(name), Place::There(id) if !self.partners(name).iter().any(|peer| peer.id == id && peer.is_up()))
    }

    /// The kept pages of an app, for every host it answers.
    pub(super) fn pages(&self, name: &str) -> Vec<Arc<Shared>> {
        let Some(sites) = self.sites.upgrade() else { return Vec::new() };
        sites.hosts().iter().filter_map(|host| sites.get(host).filter(|shared| host == name || shared.app_name().as_deref() == Some(name))).collect()
    }

    /// Marks the kept pages of an app: they are made again, and visitors get the ones that are there meanwhile. Which tables were written is
    /// not said, so it is all of them.
    pub fn mark_old(&self, name: &str) {
        for shared in self.pages(name) {
            shared.kept.heard(&What::All, shared.kept.times(self.now()).now_ms);
        }
    }

    /// The app ran a request that changed something: its kept pages are old, here and on the others, before the visitor has the answer. A
    /// server that cannot be told now sees the count of the writes at its next look.
    pub fn wrote(self: &Arc<Hub>, name: &str) {
        self.pages(name).iter().for_each(|shared| shared.kept.changed());
        // The tables first: whoever sees the new count takes it that he knows them.
        match self.network_pages {
            NetworkPages::Own => self.tell_of_tables(),
            NetworkPages::Shared => self.tell_of_changes(Pages::Old(name)),
        }
        self.app(name).writes.fetch_add(1, Ordering::Relaxed);
        self.tell(name);
        let folders = self.shared_folders(name);
        if !folders.is_empty() && self.runner.socket().exists() {
            self.files(name).after_write(self, name, &folders);
        }
    }

    /// The app sent this statement to its database. When it answers nobody at that moment it is one of wp-cron or of a person at the shell, and
    /// no request will say that something changed. A write while a request runs is left to that request: a plugin that counts the views
    /// writes with every page, and would make all of them old for ever.
    pub fn app_ran(&self, name: &str, sql: &str) {
        if lock(&self.apps).get(name).is_some_and(|app| app.running.load(Ordering::SeqCst) > 0) {
            return;
        }
        self.pages(name).iter().for_each(|shared| shared.kept.ran_by_itself(sql));
    }

    /// Makes the pages old of each app that wrote by itself since the last look, here and on the others.
    pub fn tell_of_writes(self: &Arc<Hub>) {
        let Some(sites) = self.sites.upgrade() else { return };
        for host in sites.hosts() {
            if sites.get(&host).is_some_and(|shared| shared.kept.take_by_itself()) {
                self.wrote(&host);
            }
        }
    }

    /// Tells the others that go by counts about the writes to `name`, and waits until they know.
    fn tell(&self, name: &str) {
        let word = format!("changed {name} {} {}", self.boot, self.app(name).writes.load(Ordering::Relaxed));
        // One that missed its last answer is not waited for: it hears of the change when it answers again.
        let told: Vec<Arc<Peer>> = self.partners(name).into_iter().filter(|_| self.is_shared(name)).filter(|peer| peer.is_up() && !peer.is_doubtful() && self.way_to(peer) == Way::Counts && peer.report().is_some_and(|report| report.site(name).is_some())).collect();
        let tell = |peer: &Arc<Peer>| {
            if !azlin_contain::on_this_thread(|| peer.ask(&word, 1024, WORD_TIME).is_ok()).unwrap_or(false) {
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

    /// The names of the secrets of an app that servers hand each other: all but the ones of a database.
    fn secret_names(&self, name: &str) -> Vec<String> {
        let site = self.sites.upgrade().and_then(|sites| sites.get(name)).and_then(|shared| self.with_app(&shared));
        let names = site.as_ref().and_then(|site| site.meta.as_ref()).and_then(|meta| meta.run.as_ref()).map(|run| run.secrets.clone()).unwrap_or_default();
        names.into_iter().filter(|name| !crate::app::is_external_db_secret(name)).collect()
    }

    #[must_use]
    pub fn held_secrets(&self, name: &str) -> Vec<Secret> {
        Secret::all(&self.store, name, &self.secret_names(name))
    }

    /// The secret `secret` of the app `name` for another server: only one that azproxy made ([`secrets`]).
    #[must_use]
    pub fn secret_for_others(&self, name: &str, secret: &str) -> Option<Secret> {
        let known = self.is_shared(name) && self.secret_names(name).iter().any(|have| have == secret);
        known.then(|| Secret::read(&self.store, name, secret)).flatten().filter(|secret| secret.made > 0)
    }

    fn fetch_secret(&self, peer: &Arc<Peer>, name: &str, secret: &str) -> Result<Secret, String> {
        let (word, body) = peer.ask(&format!("secret {name} {secret}"), 4 * secrets::MOST_VALUE, HEALTH_TIME).map_err(|error| error.to_string())?;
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
        let partners = self.partners(name);
        for secret in self.secret_names(name) {
            let set_there = partners.iter().find(|peer| Hub::told_of(peer, name, &secret) == Some(None));
            // A note that cannot be read stays: it is no word that nobody has the secret.
            let Ok(before) = secrets::elsewhere(&self.store, name, &secret) else { continue };
            // Nothing was heard of that server since this one started, or it says something of the secret that this version cannot read.
            let stands = before.as_ref().is_some_and(|id| partners.iter().any(|peer| peer.id == *id && peer.report().is_none_or(|report| report.site(name).is_some_and(|site| site.is_unclear(&secret)))));
            let set_here = Secret::read(&self.store, name, &secret).is_some_and(|own| own.made == 0);
            match set_there {
                Some(peer) if !set_here => secrets::note_elsewhere(&self.store, name, &secret, Some(&peer.id)),
                None if stands && !set_here => {}
                _ => secrets::note_elsewhere(&self.store, name, &secret, None),
            }
        }
    }

    /// What to do about the secret `secret` of the app `name` that is not here. While another server may have it, the app waits, for a
    /// minute at most; one that a person set on another server is never made up here.
    #[must_use]
    pub fn missing_secret(&self, name: &str, secret: &str) -> Missing {
        // Asked anew: a site that came to the network a moment ago would make a second secret.
        let partners = match self.of_network_now(name) {
            OfNetwork::Yes | OfNetwork::NotRead => self.peers(),
            OfNetwork::No => Vec::new(),
        };
        if partners.is_empty() {
            return Missing::Make;
        }
        let missing = match (self.look_for_secret(&partners, name, secret), self.takes_over_from(name)) {
            // The server that has the secrets from before makes the ones that are new as well: they come from there.
            (Missing::Make, Ok(Some(server))) if server != self.own => Missing::Wait,
            (Missing::Make, Err(_)) => Missing::Wait,
            (missing, Ok(_) | Err(_)) => missing,
        };
        if missing != Missing::Wait {
            // The next secret that is missing (a later version names one more) has the whole time again.
            lock(&self.waits).remove(name);
        }
        missing
    }

    fn look_for_secret(&self, partners: &[Arc<Peer>], name: &str, secret: &str) -> Missing {
        self.note_secrets(name);
        match secrets::elsewhere(&self.store, name, secret) {
            Ok(None) => {}
            Ok(Some(id)) => return Missing::Set(partners.iter().find(|peer| peer.id == id).map_or(id, |peer| peer.name.clone())),
            // It may say that a person set the secret on another server.
            Err(_) => return Missing::Wait,
        }
        let since = *lock(&self.waits).entry(name.to_string()).or_insert_with(Instant::now);
        let late = since.elapsed() >= Duration::from_secs(SECRET_SECONDS);
        if let Some(peer) = partners.iter().find(|peer| peer.is_up() && matches!(Hub::told_of(peer, name, secret), Some(Some(_)))) {
            let fetched = self.fetch_secret(peer, name, secret).and_then(|got| got.keep(&self.store, name));
            return match fetched {
                Ok(()) => {
                    self.say(format!("{name}: the secret {secret} of the app comes from {}", peer.name));
                    Missing::Fetched
                }
                Err(_) if late => Missing::Make,
                Err(_) => Missing::Wait,
            };
        }
        // It has one, or it had one: with a second one a visitor who is logged in there is a stranger here.
        if partners.iter().any(|peer| peer.is_up() && peer.report().is_some_and(|report| report.site(name).is_some_and(|site| site.is_unclear(secret)))) {
            return Missing::Wait;
        }
        // An app that runs on this server alone has nobody else to make it.
        if self.place(name) == Place::Here {
            return Missing::Make;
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
        for name in sites.hosts() {
            self.note_secrets(&name);
            let up: Vec<Arc<Peer>> = self.partners(&name).into_iter().filter(|peer| peer.is_up()).collect();
            // The ones that another server made are here before they are needed: a person may have the app run here once that server is gone.
            for secret in self.secret_names(&name) {
                let made = |peer: &&Arc<Peer>| matches!(Hub::told_of(peer, &name, &secret), Some(Some(_)));
                if let Some(peer) = up.iter().find(made).filter(|_| Secret::read(&self.store, &name, &secret).is_none()) {
                    if self.fetch_secret(peer, &name, &secret).and_then(|got| got.keep(&self.store, &name)).is_ok() {
                        self.say(format!("{name}: the secret {secret} of the app comes from {}", peer.name));
                    }
                }
            }
            let mut changed = false;
            for own in self.held_secrets(&name).into_iter().filter(|own| own.made > 0) {
                if let Some(peer) = up.iter().find(|peer| Hub::told_of(peer, &name, &own.name) == Some(None)) {
                    self.say(format!("{name}: the secret {} was set on {}: the one that was made here goes", own.name, peer.name));
                    own.drop_made(&self.store, &name);
                    changed = true;
                } else if let Some(peer) = up.iter().find(|peer| Hub::told_of(peer, &name, &own.name).flatten().is_some_and(|theirs| own.gives_way_to(theirs))) {
                    let Ok(taken) = self.fetch_secret(peer, &name, &own.name) else { continue };
                    if taken.value != own.value && taken.keep(&self.store, &name).is_ok() {
                        self.say(format!("{name}: {} made the secret {} of the app first: it is taken, and the app starts again", peer.name, own.name));
                        changed = true;
                    }
                }
            }
            if changed {
                self.note_secrets(&name);
                for (version, _) in self.app(&name).state().versions {
                    let _ = self.runner.stop_within(&name, version, RUNNER_TIME);
                }
                if let Some(shared) = sites.get(&name) {
                    shared.nudge();
                }
            }
        }
    }

    /// Another server says how often `name` was written to there; a number that is new marks the pages kept here. `hears` says whether its words
    /// have arrived since the last one: of one that was silent the word is lost that said which tables it wrote.
    pub fn heard(&self, id: &str, name: &str, boot: u64, writes: u64, hears: Hears) {
        if !self.knows(name) {
            return;
        }
        let before = lock(&self.heard).insert((id.to_string(), name.to_string()), (boot, writes));
        if before != Some((boot, writes)) && (writes > 0 || before.is_some()) {
            let told = match hears {
                Hears::All => Some(boot),
                Hears::NotAll => None,
            };
            self.wrote_elsewhere(id, told, name);
            self.mark_old(name);
        }
    }

    /// Keeps the counts of a server that numbers its changes, for the day on which it goes by counts again. One that was started again may have
    /// written something before that nobody was told here.
    pub(super) fn keep_counts(&self, id: &str, report: &Report) {
        for site in report.sites.iter().filter(|site| self.knows(&site.host)) {
            let before = lock(&self.heard).insert((id.to_string(), site.host.clone()), (report.boot, site.writes));
            if before.is_some_and(|(boot, _)| boot != report.boot) {
                self.wrote_elsewhere(id, None, &site.host);
                self.mark_old(&site.host);
            }
        }
    }

    /// Notes how a link to `peer` ended.
    pub fn note(&self, peer: &Peer, result: Result<(), Failed>) {
        match peer.note(result, self.now()) {
            Change::Up => {
                // Of one that numbers its changes it is known what was missed.
                if self.way_to(peer) == Way::Counts {
                    self.may_have_missed(&peer.id);
                }
                self.say(format!("{} answers", peer.name));
            }
            Change::Down => self.say(format!("{} is {}", peer.name, peer.standing())),
            Change::Same => {}
        }
    }

    /// The sites of this server whose app `peer` can be asked for.
    fn ready_at(&self, peer: &Peer) -> BTreeSet<String> {
        let Some(report) = peer.report().filter(|_| peer.is_up()) else { return BTreeSet::new() };
        report.sites.iter().filter(|site| site.app == App::Ready && self.knows(&site.host)).map(|site| site.host.clone()).collect()
    }

    /// Asks one server how it stands.
    pub fn look_at(&self, peer: &Arc<Peer>) {
        let started = Instant::now();
        let answer = peer.ask_health(health::MOST_BYTES, HEALTH_TIME);
        let report = answer.and_then(|body| Report::parse(&String::from_utf8_lossy(&body)).ok_or(Failed::NoAnswer(Fault::Odd(Odd::Words))));
        match report {
            Ok(report) => {
                let report = self.of_network_alone(report);
                peer.answer_micros.store(u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX), Ordering::Relaxed);
                let hears = if peer.is_up() && !peer.is_doubtful() { Hears::All } else { Hears::NotAll };
                let gap = match (self.network_pages, report.tells) {
                    // Before it counts as one that answers: from then on nobody asks whether it wrote something that is not known here.
                    (NetworkPages::Shared, Tells::Numbers(last)) => self.heard_in_numbers(&peer.id, &report, last),
                    (NetworkPages::Own, _) | (NetworkPages::Shared, Tells::Counts) => {
                        for site in &report.sites {
                            self.heard(&peer.id, &site.host, report.boot, site.writes, hears);
                        }
                        None
                    }
                };
                let before = self.ready_at(peer);
                peer.take(report);
                // First what it wrote while it was silent, then it counts as one that answers: whoever asks [`Hub::hears`] keeps nothing old then.
                if let Some(gap) = gap {
                    self.close(peer, gap);
                }
                self.note(peer, Ok(()));
                // The pages that were tried before anybody could make them: a server that comes back has the old ones until then.
                for name in self.ready_at(peer).difference(&before) {
                    self.pages(name).iter().for_each(|shared| shared.kept.tries_again());
                }
            }
            Err(why) => self.note(peer, Err(why)),
        }
        self.compare_with(peer);
    }

    /// Which server runs the jobs on a clock of `name`: one of those that have the app ready, by the same rule on every server.
    #[must_use]
    pub fn runs_jobs(&self, name: &str) -> bool {
        if !self.roster().is_known() {
            return false;
        }
        if self.place(name) != Place::Any {
            return self.app(name).runs_here();
        }
        let mut able: Vec<String> = self.partners(name).iter().filter(|peer| peer.is_up() && peer.report().is_some_and(|report| report.site(name).is_some_and(|site| site.app == App::Ready))).map(|peer| peer.id.clone()).collect();
        able.push(self.own.clone());
        orderer::orderer(&able, name) == Some(self.own.as_str())
    }

    /// Tells the runner which apps are paused: with other servers or alone, and for a site that is paused under another of its names too.
    fn pause_jobs(&self) {
        let Some(sites) = self.sites.upgrade() else { return };
        // The app of a copy of before is in the network that the copy is from.
        let paused: Vec<(Network, String)> = sites.apps_without_jobs().into_iter().map(|(name, network)| (network.unwrap_or_else(|| self.runner.network().clone()), name)).collect();
        let told = lock(&self.paused_jobs).clone();
        for app in told.keys().filter(|app| !paused.contains(app)) {
            if self.runner.about(app.0.clone()).pause_jobs(&app.1, 0, RUNNER_TIME).is_ok() {
                lock(&self.paused_jobs).remove(app);
            }
        }
        for app in paused {
            if told.get(&app).is_none_or(|at| at.elapsed() >= Duration::from_secs(HOLD_EVERY)) && self.runner.about(app.0.clone()).pause_jobs(&app.1, PAUSE_SECONDS, RUNNER_TIME).is_ok() {
                lock(&self.paused_jobs).insert(app, Instant::now());
            }
        }
    }

    /// Tells the runner which apps leave their jobs to another server.
    pub fn settle_jobs(&self) {
        let ready: Vec<String> = lock(&self.apps).iter().filter(|(_, app)| app.state().live.is_some()).map(|(name, _)| name.clone()).collect();
        // [`Hub::pause_jobs`] says it for a copy of before.
        let is_ours = |name: &String| self.sites.upgrade().is_none_or(|sites| !sites.is_of_before(name));
        for name in ready.into_iter().filter(is_ours) {
            let hold = !self.runs_jobs(&name);
            let before = lock(&self.jobs).get(&name).copied();
            let due = match before {
                None => hold,
                Some((was, at)) => was != hold || (hold && at.elapsed() >= Duration::from_secs(HOLD_EVERY)),
            };
            if !due {
                continue;
            }
            if self.runner.hold_jobs(&name, if hold { HOLD_SECONDS } else { 0 }, RUNNER_TIME).is_ok() {
                lock(&self.jobs).insert(name, (hold, Instant::now()));
            }
        }
    }

    /// The secrets that a person set on one server and that are missing here, each with what puts it right.
    fn secrets_to_set(&self) -> Vec<String> {
        let mut found = Vec::new();
        for site in self.report().sites {
            // What runs elsewhere needs no secret here.
            if matches!(self.place(&site.host), Place::There(_)) {
                continue;
            }
            for secret in self.secret_names(&site.host) {
                let Ok(Some(id)) = secrets::elsewhere(&self.store, &site.host, &secret) else { continue };
                if let Some(peer) = self.partners(&site.host).into_iter().find(|peer| peer.id == id) {
                    found.push(format!("{}: the secret {secret} was set on {} and is not here, so the app runs there: azproxy set --site {} --secret {secret} --network {}", site.host, peer.name, site.host, peer.network));
                }
            }
        }
        found
    }

    /// What a person has to do so that each app runs with the right files.
    fn seat_problems(&self) -> Vec<String> {
        let mut found: Vec<String> = lock(&self.seats).trouble.iter().map(|why| format!("where the apps run cannot be written down: {why}")).collect();
        let apps: Vec<(String, Place, Need)> = lock(&self.apps).iter().map(|(name, app)| (name.clone(), app.place(), app.need())).collect();
        // Each of the two was told by a person that it has the files, the one while it was alone.
        let own: Vec<(String, Seat)> = lock(&self.seats).known.iter().filter_map(|(name, seat)| Some((name.clone(), seat.clone().ok()?))).collect();
        let has_files = |report: &Report, name: &str| report.site(name).is_some_and(|site| site.need == Need::Files);
        for peer in self.peers() {
            let Some(report) = peer.report() else { continue };
            let clash = |name: &str, seat: &Seat| match report.seats.get(name) {
                // Two that the rule gave, in two networks that are one now: the servers with files did not give way.
                Some(theirs) => theirs.clashes(seat) || (theirs.server != seat.server && theirs.said == Said::Given && seat.said == Said::Given),
                None => seat.said != Said::Network && seat.server != peer.id && has_files(&report, name),
            };
            for (name, seat) in own.iter().filter(|(name, seat)| clash(name, seat)) {
                let runs = self.name_of(&seat.server);
                found.push(format!("{name}: it runs on two servers, each with its own files: for {} on another one than for this server ({runs}). Say whose files count: azproxy set --site {name} --runs-on SERVER --network {}", peer.name, peer.network));
            }
        }
        for (name, place, need) in apps {
            if let Place::Stuck(why) = place {
                found.push(format!("{name}: {why}"));
            } else if let Place::There(id) = place {
                let peer = self.peers().into_iter().find(|peer| peer.id == id && peer.is_up());
                if let Some(peer) = peer.filter(|peer| peer.report().is_some_and(|report| report.runner.is_none() || report.site(&name).is_none())) {
                    found.push(format!("{name}: it runs on {}, which has no runner or no version of the site. Deploy it there, or bring its files to another server: azproxy set --site {name} --runs-on SERVER --network {}", peer.name, peer.network));
                }
            } else if need == Need::Unknown && place == Place::Here {
                found.push(format!("{name}: {RUNNER_SILENT}. The app goes on here, and no server is chosen for it"));
            } else if need == Need::Files {
                // One that was told while it was alone that it runs the app, or was given it by the rule, has files too, and says so by its seat.
                let told = |report: &Report, id: &str| report.seats.get(&name).is_some_and(|seat| seat.said != Said::Network && seat.server == id);
                let others: Vec<Arc<Peer>> = self.peers().into_iter().filter(|peer| peer.report().is_some_and(|report| has_files(&report, &name) || told(&report, &peer.id))).collect();
                if let Some(first) = others.first() {
                    let names: Vec<&str> = others.iter().map(|peer| peer.name.as_str()).collect();
                    found.push(format!("{name}: this server and {} each have files of the app, and each runs it with its own. Say whose files count: azproxy set --site {name} --runs-on SERVER --network {}", names.join(" and "), first.network));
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
            json!({ "host": site.host, "version": site.version, "app": site.app.word(), "places": site.places, "running": site.running, "secrets": secrets })
        };
        let own_site = |line: &SiteLine| {
            let mut value = site(line);
            match self.place(&line.host) {
                Place::Any => value["runs_on"] = json!("every server"),
                Place::Here => value["runs_on"] = json!("this server"),
                Place::There(id) => value["runs_on"] = json!(self.name_of(&id)),
                Place::Open | Place::Stuck(_) => {}
            }
            value
        };
        let peers: Vec<Value> = self
            .peers()
            .iter()
            .map(|peer| {
                let report = peer.report();
                let (links, idle, links_opened) = peer.link_counts();
                let (state, problem) = state_words(&peer.standing());
                json!({
                    "name": peer.name,
                    "id": peer.id,
                    "network": peer.network,
                    "state": state,
                    "problem": problem,
                    "azproxy": report.as_ref().map(|report| report.version.clone()),
                    "azrun": report.as_ref().and_then(|report| report.runner.clone()),
                    "cores": report.as_ref().map(|report| report.cores),
                    "running": report.as_ref().map(|report| report.running),
                    "sites": report.as_ref().map(|report| report.sites.iter().map(site).collect::<Vec<_>>()),
                    "passed": peer.passed.load(Ordering::Relaxed),
                    "failed": peer.failed.load(Ordering::Relaxed),
                    "failed_why": peer.last_failure().map(|why| why.to_string()),
                    "links": links,
                    "links_idle": idle,
                    "links_opened": links_opened,
                    "answer_ms": peer.answer_micros.load(Ordering::Relaxed) as f64 / 1000.0,
                })
            })
            .collect();
        let mut problems = self.seat_problems();
        problems.extend(lock(&self.files).iter().flat_map(|(name, files)| files.problems().into_iter().map(move |why| format!("{name}: {why}"))).collect::<Vec<_>>());
        problems.extend(self.secrets_to_set());
        problems.extend(lock(&self.walls).problem());
        problems.extend(lock(&self.memory_cap).problem());
        problems.extend(self.roster().trouble.clone());
        let taken: u64 = lock(&self.apps).values().map(|app| app.taken.load(Ordering::Relaxed)).sum();
        let list = self.roster().list.as_ref().map(|list| json!({ "network": list.network, "serial": list.serial }));
        json!({ "checked": self.now(), "id": self.own, "network_pages": self.network_pages.word(), "azproxy": own.version, "azrun": own.runner, "cores": own.cores, "running": own.running, "taken": taken, "sites": own.sites.iter().map(own_site).collect::<Vec<_>>(), "list": list, "problems": problems, "peers": peers })
    }

    /// One look at the runner and what follows from it; `all` with the secrets.
    pub fn look_at_apps(self: &Arc<Hub>, all: bool) {
        self.look_at_runner();
        self.settle_seats();
        self.tell_of_writes();
        match self.network_pages {
            NetworkPages::Own => self.tell_of_tables(),
            NetworkPages::Shared => self.tell_of_changes(Pages::AsTheyWere),
        }
        self.pause_jobs();
        if !self.peers().is_empty() {
            self.settle_jobs();
            if all {
                self.settle_secrets();
            }
        }
    }

    /// Looks at the files here and tells nobody.
    #[cfg(test)]
    pub fn files_seen(&self, name: &str) {
        self.files(name).seen(self, name, &self.shared_folders(name));
    }

    /// [`Hub::look_at_files`] without a wait.
    #[cfg(test)]
    pub fn look_at_files_now(self: &Arc<Hub>, name: &str) {
        self.files(name).hurry();
        self.look_at_files();
    }

    /// Keeps the files that every server has the same as on the others.
    pub fn look_at_files(self: &Arc<Hub>) {
        let Some(sites) = self.sites.upgrade().filter(|_| self.runner.socket().exists()) else { return };
        for host in sites.hosts() {
            let folders = self.shared_folders(&host);
            // The app of another site may answer for this one.
            let own = sites.get(&host).is_some_and(|shared| shared.app_name().is_none_or(|app| app == host));
            if own && !folders.is_empty() {
                self.files(&host).tick(self, &host, &folders);
            }
        }
    }

    /// Keeps everything fresh until `stop`: the list once a second, each server every two, the file for `azproxy status` every five. The
    /// apps have a thread of their own: a runner that hangs must not keep a server that was taken off the list in the network. Its threads have ended when it returns, and
    /// after `stop` the links as well ([`Hub::end`]).
    pub fn run(self: &Arc<Hub>, stop: &AtomicBool, log: &mut dyn FnMut(&str)) {
        // Dropped also after a fault. It ends the threads below before `run` begins anew, so that there are never two that look at the same apps.
        let mut threads = Threads::default();
        let ended = Arc::clone(&threads.ended);
        let (apps, flag) = (Arc::downgrade(self), Arc::clone(&ended));
        let own = Arc::clone(&ended);
        let looks = move || crate::fault::again("the look at the apps", &|| own.load(Ordering::SeqCst), &mut || {
            let mut round = 0u64;
            while !flag.load(Ordering::SeqCst) {
                let Some(hub) = apps.upgrade() else { return };
                hub.look_at_apps(round % 5 == 4);
                drop(hub);
                round = round.wrapping_add(1);
                rest(1000, &flag);
            }
        });
        match thread::Builder::new().name("azproxy-apps".to_string()).spawn(looks) {
            Ok(begun) => threads.begun.push(begun),
            Err(error) => log(&format!("no thread for the apps: {error}")),
        }
        // The files have a thread of their own, too: a large one takes its time.
        let (hub, flag) = (Arc::downgrade(self), Arc::clone(&ended));
        let own = Arc::clone(&ended);
        let copies = move || crate::fault::again("the copies of files", &|| own.load(Ordering::SeqCst), &mut || {
            while !flag.load(Ordering::SeqCst) {
                let Some(hub) = hub.upgrade() else { return };
                hub.look_at_files();
                drop(hub);
                rest(1000, &flag);
            }
        });
        match thread::Builder::new().name("azproxy-files".to_string()).spawn(copies) {
            Ok(begun) => threads.begun.push(begun),
            Err(error) => log(&format!("no thread for the files: {error}")),
        }
        let mut watched = Watched::default();
        let mut written = crate::serve::Trouble::new("the state of the network");
        let mut said: Option<String> = None;
        let mut round = 0u64;
        while !stop.load(Ordering::SeqCst) {
            // The file alone costs a look; it is read when somebody has written it.
            let trouble = self.look_at_lists();
            if let Some(why) = trouble.as_ref().filter(|why| said.as_ref() != Some(*why)) {
                log(why);
            }
            said = trouble;
            // Before the others were asked for a newer list nobody is asked for anything else: a server may have been taken out meanwhile.
            let peers = if self.joined().is_some_and(|joined| joined.door().is_some()) { self.peers() } else { Vec::new() };
            watched.keep(&peers);
            for peer in peers.iter().filter(|peer| !watched.now.iter().any(|one| Arc::ptr_eq(&one.peer, peer))).cloned().collect::<Vec<_>>() {
                let ended = Arc::new(AtomicBool::new(false));
                let hub = Arc::downgrade(self);
                let (watches, ends) = (Arc::clone(&peer), Arc::clone(&ended));
                let begun = thread::Builder::new().name("azproxy-peer".to_string()).spawn(move || crate::fault::again("the watch of one server of the network", &|| ended.load(Ordering::SeqCst), &mut || watch(&hub, &peer, &ended)));
                match begun {
                    Ok(thread) => watched.now.push(OneWatched { peer: watches, ended: ends, thread }),
                    // It is not among the watched ones, so the next round tries again.
                    Err(error) => log(&format!("the system gave no thread to watch one server of the network: {error}")),
                }
            }
            if round % 5 == 0 {
                let text = self.status().to_string();
                let result = azdrive_cli::tools::perm::write_file(&self.store.room_root().join(super::STATUS_FILE), text.as_bytes(), 0o600, true);
                if let Some(line) = written.note(result.map_err(|failure| failure.message)) {
                    log(&line);
                }
            }
            for line in std::mem::take(&mut *lock(&self.notes)) {
                log(&line);
            }
            round = round.wrapping_add(1);
            rest(1000, stop);
        }
        // The links first, so that no thread below waits for a server that says nothing.
        self.end();
    }
}

impl Drop for Hub {
    fn drop(&mut self) {
        self.end();
    }
}

/// The threads of one run of [`Hub::run`]. They have ended when this is dropped.
#[derive(Default)]
struct Threads {
    ended: Arc<AtomicBool>,
    begun: Vec<thread::JoinHandle<()>>,
}

impl Drop for Threads {
    fn drop(&mut self) {
        self.ended.store(true, Ordering::SeqCst);
        // drop: a thread that ended with a fault has ended
        self.begun.drain(..).for_each(|thread| drop(thread.join()));
    }
}

/// A server that a thread watches, with the flag that ends its thread.
struct OneWatched {
    peer: Arc<Peer>,
    ended: Arc<AtomicBool>,
    thread: thread::JoinHandle<()>,
}

impl OneWatched {
    /// Its links end too, so that the thread does not wait for an answer.
    fn end(self) -> thread::JoinHandle<()> {
        self.ended.store(true, Ordering::SeqCst);
        self.peer.cut();
        self.thread
    }
}

/// The servers that are watched. All threads have ended when this is dropped.
#[derive(Default)]
struct Watched {
    now: Vec<OneWatched>,
    /// The threads of servers that left, which end in a moment.
    ending: Vec<thread::JoinHandle<()>>,
}

impl Watched {
    /// Ends the threads of all servers but `peers`.
    fn keep(&mut self, peers: &[Arc<Peer>]) {
        let (stay, gone): (Vec<_>, Vec<_>) = std::mem::take(&mut self.now).into_iter().partition(|one| peers.iter().any(|peer| Arc::ptr_eq(peer, &one.peer)));
        self.now = stay;
        self.ending.extend(gone.into_iter().map(OneWatched::end));
        self.ending.retain(|thread| !thread.is_finished());
    }
}

impl Drop for Watched {
    fn drop(&mut self) {
        self.keep(&[]);
        // drop: a thread that ended with a fault has ended
        self.ending.drain(..).for_each(|thread| drop(thread.join()));
    }
}

/// The state of a server for `azproxy status`, and what is wrong with it; empty for nothing.
fn state_words(standing: &Standing) -> (&'static str, String) {
    match standing {
        Standing::NotAsked => ("unknown", String::new()),
        Standing::NoWord { why, .. } => (if standing.is_known() { "down" } else { "unknown" }, why.to_string()),
        Standing::Up { .. } => ("up", String::new()),
        Standing::Doubtful { why, .. } => ("up", why.to_string()),
        Standing::Down { why, .. } => ("down", why.to_string()),
        Standing::Returning { .. } => ("down", "it answers again, and counts as up when it goes on doing so".to_string()),
        Standing::Removed => ("down", standing.to_string()),
    }
}

/// Sleeps for `milliseconds`, or until `stop`.
fn rest(milliseconds: u64, stop: &AtomicBool) {
    for _ in 0..milliseconds / 100 {
        if stop.load(Ordering::SeqCst) {
            return;
        }
        thread::sleep(Duration::from_millis(100));
    }
}

/// Asks one server how it stands every [`health::EVERY_SECONDS`], give or take a fifth, until it is no member any more.
fn watch(hub: &Weak<Hub>, peer: &Arc<Peer>, ended: &AtomicBool) {
    let mut round = 0u64;
    while !ended.load(Ordering::SeqCst) {
        let Some(hub) = hub.upgrade() else { return };
        hub.look_at(peer);
        peer.drop_old_links();
        // Requests may be stuck in one that missed an answer, and are let go when it counts as down. One that is back may be the only one
        // that runs an app.
        let every = if peer.is_turning(hub.now()) { TURNING_HUNDREDTHS } else { health::EVERY_SECONDS * 100 };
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
