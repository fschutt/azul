//! The pages of an app that are answered from memory. The server asks the app for a page once, as a visitor without a name, and gives what
//! came out to everybody until the page is made again: when its time is up, when a table it reads was written, and for a new version.
//!
//! - [`rules`]: which pages are kept and for how long. [`ask`]: what a request asks for, and which requests are answered from here at all.
//! - [`copy`]: a page ready to send, in each form a browser takes, and the judgement whether an answer of the app may be one.
//! - [`table`]: the pages as the threads that answer read them, without a lock.
//! - [`marks`]: which tables were written, and which ones a page reads.
//! - [`flight`]: one render of a page at a time. [`render`]: the render itself. [`run`]: the thread that starts them. [`serve`]: the way of a request.
//! - [`deploy`] and [`pick`]: the pages that are made before a new version goes live. [`fixed`]: the files that stay in memory.
//! - [`crowd`]: how many different visitors ask for an address. [`asked`]: what follows from it: which pages go first when memory is short, and which
//!   ones are made before anybody asks. [`why`]: why an address is not answered from here.
//! - [`disk`]: the copies on the disk, so that a restart begins with them. [`near`]: a page that another server of the network has. [`word`]: what
//!   the servers of a network tell each other.
//!
//! **What keeps one visitor's page from another.** The app is asked by the server with a request of its own: nothing that a visitor sends is
//! in it but the address, and that only when the rules say that it makes a page. An answer that sets a cookie, or says `private`, `no-store`
//! or `no-cache`, or holds a form token, is not kept; a cookie of which the owner says that it changes no page is left out. A visitor with a cookie that is not known to be harmless, or with a login, is always
//! answered by the app.
//!
//! **A copy that is there is given.** An old one is given while the new one is made, and an app that fails or answers 5xx takes nothing
//! away. An app that says that the page is gone (404, a redirect) does.

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex, MutexGuard, PoisonError, RwLock,
    },
    time::Instant,
};

use crate::site::Site;

pub mod ask;
pub mod asked;
pub mod copy;
pub mod crowd;
pub mod deploy;
pub mod disk;
pub mod fixed;
pub mod flight;
pub mod marks;
pub mod near;
pub mod pick;
pub mod render;
pub mod rules;
pub mod run;
pub mod serve;
pub mod table;
pub mod why;
pub mod word;

use ask::{Ask, Class, Door, Ports};
use asked::{Asked, Links, Worth};
use copy::{Copy, Varies};
use crowd::{Crowd, Lot, Standing, Strangers};
use deploy::Stage;
use flight::Flights;
use marks::{Marks, Reads};
use rules::{Known, Plan, Rules, Says};
use table::{Files, Page, Pages, View};
use why::Why;

/// The time between two renders of a page when a write comes after a quiet time: a new post is there for strangers at once. Each write soon
/// after it finds twice the pause, up to [`WRITE_STEP_MS`], so a site that is written to all the time makes a page twice a minute.
pub const WRITE_PAUSE_MS: u64 = 1_000;
/// The longest pause between two renders of a page because of a write.
pub const WRITE_STEP_MS: u64 = 30_000;
/// A page that was not made again for so long begins with the short pause.
const CALM_MS: u64 = 2 * WRITE_STEP_MS;
/// The pause is not doubled more often than this.
const MOST_RUSH: u32 = 5;
/// How long a path that is no page for everybody goes straight to the app before it is tried again.
const REFUSED_SECONDS: u64 = 600;
/// The same once the site has changed since: a page that was the way to the installation, or closed, may be there for everybody now.
const REFUSED_SECONDS_CHANGED: u64 = 20;
/// So long a page that had no room is asked of the app for each visitor, and not made in vain for the memory: more visitors may have come then.
const NO_ROOM_SECONDS: u64 = 60;
/// The most paths that are remembered so, and the most names of queries.
const MOST_REFUSED: usize = 4_096;
const MOST_LINKED_PATHS: usize = 1_024;
/// The most paths that do not look like pages and are some all the same; the ones over it go to the app.
const MOST_NAMED: usize = 4_096;
const MOST_LINKED_NAMES: usize = 16;
/// The most names of queries that are remembered from links that crawlers are told to leave alone.
const MOST_LEFT_ALONE: usize = 512;
/// How long a page that rests is there for the next visitor. What WordPress puts into a page for its forms is good for twelve hours for sure.
pub const RESTS_SECONDS: u64 = 11 * 3_600;
/// How long it rests while the site has visitors and others may write to its database: what they changed is on it within ten minutes.
pub const RESTS_IN_TURN_SECONDS: u64 = 540;
/// The wait after a render that failed: this, and twice as long each time.
const BACK_OFF_SECONDS: u64 = 30;
const LONGEST_BACK_OFF_SECONDS: u64 = 3_600;
/// The most classes of visitors that one page is kept for: more languages than a site has.
const MOST_CLASSES: usize = 24;
/// The most lines for the log that wait.
const MOST_NOTES: usize = 32;
/// The most copies that wait for the disk, and the most pages of a version that something is known of without a copy.
const MOST_TO_DISK: usize = 2_048;
const MOST_STATES: usize = 20_000;

/// The memory of the whole proxy, which all sites share.
pub trait Budget: Send + Sync {
    /// Takes `bytes` for `host`, from pages of others when there is no room. `false` when there is none.
    fn reserve(&self, host: &str, bytes: u64) -> bool;
    /// Gives back what [`Budget::reserve`] took.
    fn release(&self, host: &str, bytes: u64);
    /// The bytes that `host` may take without anybody losing a page.
    fn free(&self, host: &str) -> u64;
}

/// One copy of one page of one version.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Id {
    pub root: [u8; 32],
    /// The address of the page: its path and the query that makes it.
    pub text: Arc<str>,
    pub door: Door,
}

/// How a render ended, for everybody who waits for it.
#[derive(Clone, Debug)]
pub enum End {
    /// The page is kept.
    Kept(Arc<Copy>),
    /// The page is one for everybody, and there is no room for it beside the ones that are asked for more: whoever waits gets it, and it is gone.
    Passes(Arc<Copy>),
    /// The app has another answer, which names nobody: it is given to those who wait and not kept.
    Public(Arc<[u8]>),
    /// The page belongs to one visitor, and each of them has to ask for his own.
    Private(Why),
    /// The app could not answer: this is what it said, or nothing when that is for nobody else.
    Failed { answer: Arc<[u8]>, why: String },
    /// The app had the request until its time was over. Whoever waited is told so: asked again for him, the page would hold up the next process
    /// of the app for as long, and everybody else with it.
    OverTime,
}

/// What is known of a page besides its copies.
#[derive(Clone, Debug, Default)]
struct State {
    /// When its last render began, on the clock of the process.
    started_ms: u64,
    /// The renders in a row that came within [`CALM_MS`] of each other.
    rush: u32,
    /// The renders in a row that failed, and until when nobody tries again.
    failures: u32,
    not_before_ms: u64,
    /// Everything it was seen to read: a page that finds its answer in a cache of the app reads less, and is still made of those tables.
    reads: Reads,
    /// The tables whose writes the render that is on was started for.
    because_of: u64,
    /// The renders that may have been cut since the last good one.
    doubts: u32,
}

/// After so many renders that may have been cut, the page is like that: with the waits between them that is three to four minutes.
const MOST_DOUBTS: u32 = 4;

/// Why a path is no page for everybody, and since when: the time and the tick of the marks.
struct Refusal {
    at: u64,
    tick: u64,
    why: Why,
    /// How much it was asked for then ([`Set::has_risen`]).
    standing: Standing,
}

impl Refusal {
    fn holds(&self, marks: &Marks, now: u64) -> bool {
        let any = Reads { bits: u64::MAX, all: true };
        let long = if self.why == Why::NoRoom {
            NO_ROOM_SECONDS
        } else if marks.written_since(any, self.tick) == 0 {
            REFUSED_SECONDS
        } else {
            REFUSED_SECONDS_CHANGED
        };
        now < self.at.saturating_add(long)
    }
}

/// The pages of one version.
struct Set {
    site: Arc<Site>,
    rules: Option<Arc<Rules>>,
    pages: Pages,
    files: Arc<Files>,
    states: HashMap<(Arc<str>, Class), State>,
    /// The names of queries that pages of the site link to, by path.
    linked: HashMap<String, Vec<String>>,
    /// The paths that do not look like pages ([`pick::looks`]) and that the site itself names as some.
    named: HashSet<String>,
    /// The names of queries in links that crawlers are told to leave alone, on whatever page.
    left_alone: HashSet<String>,
    /// The addresses that several visitors asked for when there was no page of them.
    asked: HashMap<Arc<str>, Asked>,
    /// The links of the pages that are asked for most.
    links: Links,
    /// The addresses that are no page for everybody. One without a query stands for all queries of its path; one with a query for itself alone: a
    /// site whose posts are `/?p=1` has every one of them, and each that is gone, at the path of its front page.
    refused: HashMap<Arc<str>, Refusal>,
    /// What every page of the site differs by, as a deploy found out ([`deploy`]).
    differs: Varies,
    /// The addresses that somebody named.
    listed: HashSet<Arc<str>>,
    /// The files that pages of the version load, and whether one came that is not in memory yet.
    loads: BTreeSet<String>,
    loads_more: bool,
    /// Whether the runner says that the app of the version answers.
    ready: bool,
    stage: Stage,
}

impl Set {
    /// Why the app is asked for `text` at once, when it is. That an address had no room says nothing of the other queries of its path.
    fn refusal(&self, text: &str, marks: &Marks, now: u64) -> Option<&Refusal> {
        let of = |at: &str| self.refused.get(at).filter(|refusal| refusal.holds(marks, now));
        of(text).or_else(|| of(path_of(text)).filter(|refusal| refusal.why != Why::NoRoom))
    }

    /// Whether an address that had no room is asked for more than it was then: it is tried again at once. That is twice at most in the time of a refusal.
    fn has_risen(&mut self, text: &str, standing: Standing) -> bool {
        let risen = self.refused.get(text).is_some_and(|refusal| refusal.why == Why::NoRoom && refusal.standing < standing);
        if risen {
            self.refused.remove(text);
        }
        risen
    }

    /// How much an address is asked for, whether there is a page of it or not.
    fn standing(&self, text: &str, now: u64) -> Standing {
        let crowd = self.pages.get(text).and_then(Page::crowd).or_else(|| self.asked.get(text).map(|asked| Arc::clone(&asked.crowd)));
        crowd.map_or(Standing::Rare, |crowd| crowd.standing(now))
    }
}

#[derive(Default)]
struct Inner {
    host: Arc<str>,
    sets: Vec<Set>,
    /// The version that everybody gets.
    live: Option<[u8; 32]>,
    /// The version that is held back until its pages are made.
    next: Option<deploy::Next>,
    older: Arc<Files>,
    open: bool,
    ports: Arc<Ports>,
    bytes: usize,
    budget: Option<Arc<dyn Budget>>,
    notes: Vec<String>,
    /// The copies that are to be written to the disk, and the pages whose files are to go.
    to_disk: Vec<(Id, Class, Option<Arc<Copy>>)>,
    /// Until when no render starts that nobody waits for.
    idle_until_ms: u64,
    /// The visitors of the addresses that have no page.
    strangers: Strangers,
    /// The visitors that come with a cookie which may be a sign-in, by its name.
    cookies: HashMap<Arc<str>, Crowd>,
}

impl Inner {
    fn set(&self, root: &[u8; 32]) -> Option<&Set> {
        self.sets.iter().find(|set| set.site.root == *root)
    }

    fn set_mut(&mut self, root: &[u8; 32]) -> Option<&mut Set> {
        self.sets.iter_mut().find(|set| set.site.root == *root)
    }

    fn live(&self) -> Option<&Set> {
        self.live.and_then(|root| self.set(&root))
    }

    fn note(&mut self, line: String) {
        if self.notes.len() < MOST_NOTES {
            self.notes.push(line);
        }
    }

    fn to_disk(&mut self, id: &Id, class: Class, copy: Option<Arc<Copy>>) {
        // Only the last state of a page matters.
        self.to_disk.retain(|(have, of, _)| have != id || *of != class);
        // A disk that is slower than the renders gets the newest pages, and every deletion.
        if self.to_disk.len() >= MOST_TO_DISK {
            if let Some(at) = self.to_disk.iter().position(|(_, _, copy)| copy.is_some()) {
                self.to_disk.remove(at);
            }
        }
        self.to_disk.push((id.clone(), class, copy));
    }

    /// The classes of visitors that have a copy of an address.
    fn classes(&self, id: &Id) -> Vec<Class> {
        self.set(&id.root).and_then(|set| set.pages.get(&id.text)).map(|page| page.copies.iter().map(|copy| copy.class).collect()).unwrap_or_default()
    }

    /// Takes a page out; returns the bytes that are free.
    fn remove(&mut self, id: &Id, class: Class) -> usize {
        let Some(set) = self.set_mut(&id.root) else { return 0 };
        let Some(page) = set.pages.get(&id.text) else { return 0 };
        let mut page = page.clone();
        let Some(at) = page.copies.iter().position(|copy| copy.class == class) else { return 0 };
        let freed = page.copies.remove(at).bytes();
        set.pages.set(&id.text, Some(page));
        // What is known of a page goes with it, but for the ones that somebody named, which come back.
        if !set.listed.contains(&id.text) {
            set.states.remove(&(Arc::clone(&id.text), class));
        }
        self.bytes = self.bytes.saturating_sub(freed);
        self.to_disk(id, class, None);
        freed
    }

    /// Every copy with what it is worth, the one that goes first at the front.
    fn by_worth(&self, now: u64) -> Vec<(Worth, Id, Class, usize)> {
        let mut all = Vec::new();
        for set in &self.sets {
            for (text, page) in set.pages.iter() {
                all.extend(page.copies.iter().map(|copy| (Worth::of(copy, now), Id { root: set.site.root, text: Arc::clone(text), door: copy.class.door }, copy.class, copy.bytes())));
            }
        }
        all.sort_by(|a, b| a.0.cmp(&b.0));
        all
    }

    /// Takes the pages out that are worth least ([`Worth`]) until `wanted` bytes are free.
    fn evict(&mut self, wanted: usize, now: u64) -> (usize, usize) {
        let (mut count, mut freed) = (0, 0);
        for (_, id, class, _) in self.by_worth(now) {
            if freed >= wanted {
                break;
            }
            freed += self.remove(&id, class);
            count += 1;
        }
        (count, freed)
    }

    /// The pages that go for a new one of `worth` with so many `bytes`: `over` of them, and a few more; when it has a query, so many of its path that no
    /// more than the rules say stay; and when only visitors speak for it, so many of these that they hold no more than half of the memory. None of them
    /// is worth more than the new one; `None` when that is not enough. All pages are looked through once at most, and only when something has to go.
    fn room_for(&self, id: &Id, worth: Worth, (over, bytes): (usize, usize), rules: &Rules, now: u64) -> Option<Vec<(Id, Class)>> {
        let path = id.text.split_once('?').map(|(path, _)| path).filter(|_| worth.counts_for_the_path());
        let is_of_path = |text: &str| path.is_some_and(|path| *text != *id.text && text.strip_prefix(path).is_some_and(|rest| rest.starts_with('?')));
        let of_path: usize = if path.is_none() { 0 } else { self.set(&id.root)?.pages.iter().filter(|(text, _)| is_of_path(text)).map(|(_, page)| page.copies.len()).sum() };
        let of_visitors: usize = if worth.is_of_visitors() {
            let pages = self.sets.iter().flat_map(|set| set.pages.iter().filter(move |(text, _)| set.site.root != id.root || **text != id.text));
            pages.flat_map(|(_, page)| &page.copies).filter(|copy| copy.made.says == Says::Visitors).map(|copy| copy.bytes()).sum::<usize>() + bytes
        } else {
            0
        };
        let over_half = of_visitors.saturating_sub(rules.most_bytes / 2);
        if over == 0 && over_half == 0 && of_path < rules.most_variants {
            return Some(Vec::new());
        }
        let all = self.by_worth(now);
        let (mut goes, mut freed, mut freed_half): (Vec<(Id, Class)>, usize, usize) = (Vec::new(), 0, 0);
        let counted: Vec<_> = all.iter().filter(|(have, other, _, _)| other.root == id.root && have.counts_for_the_path() && is_of_path(&other.text)).collect();
        let many = if path.is_none() { 0 } else { (counted.len() + 1).saturating_sub(rules.most_variants) };
        for (have, other, class, bytes) in counted.into_iter().take(many) {
            if !worth.goes_before(have) {
                return None;
            }
            freed += bytes;
            freed_half += if have.is_of_visitors() { *bytes } else { 0 };
            goes.push((other.clone(), *class));
        }
        let is_new = |goes: &[(Id, Class)], other: &Id, class: Class| other != id && !goes.iter().any(|(gone, of)| gone == other && *of == class);
        for (have, other, class, bytes) in all.iter().filter(|(have, _, _, _)| have.is_of_visitors()) {
            // Here too a little more than needed.
            if over_half == 0 || freed_half >= over_half + rules.most_bytes / 64 || !worth.goes_before(have) {
                break;
            }
            if is_new(&goes, other, *class) {
                freed += bytes;
                freed_half += bytes;
                goes.push((other.clone(), *class));
            }
        }
        for (have, other, class, bytes) in &all {
            // A little more than needed, so that not each page of a full site looks through all of them.
            if over == 0 || freed >= over + rules.most_bytes / 32 || !worth.goes_before(have) {
                break;
            }
            if is_new(&goes, other, *class) {
                freed += bytes;
                goes.push((other.clone(), *class));
            }
        }
        (freed >= over && freed_half >= over_half).then_some(goes)
    }
}

/// Why a finished page is not kept.
#[derive(Clone, Debug)]
pub(crate) enum NoRoom {
    /// It is larger than one page may be.
    TooLarge,
    /// The memory is used up by pages that are worth more. This is the page.
    Full(Arc<Copy>),
    /// Its version is shown to nobody any more.
    Gone,
}

/// A page that is to be made, as [`Kept::due`] says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Due {
    pub id: Id,
    pub class: Class,
    pub reason: Reason,
}

/// Why a page is made now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Reason {
    /// Many ask for it ([`Standing::Popular`]): the next one is to find it ready.
    Many,
    /// Somebody asked for it since it was made.
    Asked,
    /// The owner named it, and nobody waits.
    Named,
    /// It is there, and nobody waits.
    Rest,
    /// A page that many ask for links to it, and it was never made.
    Ahead,
}

impl Reason {
    /// Whether nobody waits for it: such renders leave three quarters of the time to the visitors.
    #[must_use]
    pub const fn is_idle(self) -> bool {
        match self {
            Reason::Many | Reason::Asked => false,
            Reason::Named | Reason::Rest | Reason::Ahead => true,
        }
    }
}

/// What happened, counted since the start. A number that the threads which answer count themselves is not here.
#[derive(Debug, Default)]
pub struct Counts {
    pub renders: AtomicU64,
    pub unchanged: AtomicU64,
    /// The pages that another server had ([`near`]).
    pub came: AtomicU64,
    pub failed: AtomicU64,
    pub refused: AtomicU64,
    pub evicted: AtomicU64,
}

/// Whether everybody may see a path, as it was sent (percent-encoded).
pub type Gate = Arc<dyn Fn(&str) -> bool + Send + Sync>;

/// Whether a path, as it was sent, leads into the folder of the proxy. One that nobody can read does too: it is no page.
fn of_the_proxy(path: &str) -> bool {
    let ours = |path: &str| path == "/_azl" || path.starts_with("/_azl/");
    ours(path) || (path.contains('%') && crate::http::parse(format!("GET {path} HTTP/1.1\r\nHost: x").as_bytes()).map_or(true, |request| ours(&request.path)))
}

/// The path of an address.
fn path_of(text: &str) -> &str {
    text.split('?').next().unwrap_or("")
}

/// Whether a page that is made from tables stays as it is while nobody asks for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rests {
    /// It goes by its time: nobody tells what the app writes.
    No,
    /// What the app writes is known. A page whose render began after this second has seen the last write, and stays for so many seconds. One from before it
    /// goes by its time: a write in the middle of a render is not in the page for sure.
    Known { after: u64, seconds: u64 },
}

impl Rests {
    /// The seconds since 1970 at which a page is made again, and after which it is not given any more.
    fn times_of(self, copy: &Copy, now: u64) -> (u64, u64) {
        let made = &copy.made;
        match self {
            Rests::Known { after, seconds } if made.on_write => {
                // One from later than now was made before the clock was set back.
                let due = if made.at > after && made.at <= now && !copy.is_wanted() { made.due.max(made.at.saturating_add(seconds)) } else { made.due };
                (due, made.gone.max(made.at.saturating_add(RESTS_SECONDS)))
            }
            Rests::Known { .. } | Rests::No => (made.due, made.gone),
        }
    }
}

/// The pages of one site.
pub struct Kept {
    inner: Mutex<Inner>,
    view: RwLock<Arc<View>>,
    /// Goes up with each new view.
    turn: AtomicU64,
    pub marks: Marks,
    /// Whether the statements of the app come through the relay: only then a page is known to be of certain tables.
    told: AtomicBool,
    /// The app wrote while it answered nobody.
    by_itself: AtomicBool,
    /// The database of the app does not answer: the pages stay as they are, and each is given with a word about it ([`crate::outage`]).
    down: AtomicBool,
    /// The owner paused the site: nothing is given from memory ([`crate::pause`]).
    paused: AtomicBool,
    rests: RwLock<Rests>,
    flights: Flights<Id, End>,
    pub counts: Counts,
    /// See [`Kept::steps`].
    steps: AtomicU64,
    /// The start of the clock of the renders.
    born: Instant,
    /// Which paths everybody may see; `None` when there is no gate in front of the site.
    gate: RwLock<Option<Gate>>,
    /// Turns visitors into numbers.
    lot: Lot,
    /// The newest time that was heard, for who has no clock at hand (seconds since 1970).
    newest: AtomicU64,
    /// When the file for the status was written last ([`Kept::save_most_asked`]).
    said: AtomicU64,
}

impl Default for Kept {
    fn default() -> Kept {
        Kept {
            inner: Mutex::new(Inner { open: true, ..Inner::default() }),
            view: RwLock::default(),
            turn: AtomicU64::new(1),
            marks: Marks::default(),
            told: AtomicBool::new(false),
            by_itself: AtomicBool::new(false),
            down: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            rests: RwLock::new(Rests::No),
            flights: Flights::default(),
            counts: Counts::default(),
            steps: AtomicU64::new(0),
            born: Instant::now(),
            gate: RwLock::default(),
            lot: Lot::default(),
            newest: AtomicU64::new(0),
            said: AtomicU64::new(0),
        }
    }
}

impl std::fmt::Debug for Kept {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (pages, bytes) = self.size();
        f.debug_struct("Kept").field("pages", &pages).field("bytes", &bytes).finish()
    }
}

impl Kept {
    /// The clocks of a render that begins at `now`.
    #[must_use]
    pub fn times(&self, now: u64) -> render::Times {
        render::Times { now, now_ms: u64::try_from(self.born.elapsed().as_millis()).unwrap_or(u64::MAX) }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Makes the view of what `inner` holds the one that the threads read.
    fn publish(&self, inner: &Inner) {
        let mut view = View { lot: self.lot.clone(), gate: self.gate(), host: Arc::clone(&inner.host), older: Arc::clone(&inner.older), ports: Arc::clone(&inner.ports), open: inner.open && !self.is_down() && !self.paused.load(Ordering::SeqCst), ..View::default() };
        if let Some(set) = inner.live() {
            view.root = set.site.root;
            view.version = set.site.version;
            view.rules.clone_from(&set.rules);
            view.counted = set.site.rules().filter(|rules| rules.has_door_limits()).cloned();
            view.pages = set.pages.clone();
            view.files = Arc::clone(&set.files);
        }
        *self.view.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(view);
        self.turn.fetch_add(1, Ordering::Release);
    }

    /// The number of the view: a thread whose view has this number needs no new one.
    #[must_use]
    pub fn turn(&self) -> u64 {
        self.turn.load(Ordering::Acquire)
    }

    #[must_use]
    pub fn view(&self) -> Arc<View> {
        Arc::clone(&self.view.read().unwrap_or_else(PoisonError::into_inner))
    }

    /// The host of the site: pages are kept for requests that name it and no other.
    pub fn set_host(&self, host: &str) {
        let mut inner = self.lock();
        if *inner.host != *host {
            inner.host = Arc::from(host.to_ascii_lowercase());
            self.publish(&inner);
        }
    }

    /// The ports of the listeners of the proxy, which all its sites share.
    pub fn set_ports(&self, ports: Arc<Ports>) {
        let mut inner = self.lock();
        inner.ports = ports;
        self.publish(&inner);
    }

    #[must_use]
    pub fn ports(&self) -> Arc<Ports> {
        Arc::clone(&self.lock().ports)
    }

    #[must_use]
    pub fn host(&self) -> Arc<str> {
        Arc::clone(&self.lock().host)
    }

    /// The memory of the whole proxy, which this site takes its pages from.
    pub fn set_budget(&self, budget: Arc<dyn Budget>) {
        self.lock().budget = Some(budget);
    }

    /// Whether every visitor gets the same version. While a share of two versions or a preview is on, each request is looked at by itself.
    pub fn set_open(&self, open: bool) {
        let mut inner = self.lock();
        if inner.open != open {
            inner.open = open;
            self.publish(&inner);
        }
    }

    /// Whether the owner paused the site: then every request takes the long way, where the page of the pause answers.
    pub fn set_paused(&self, paused: bool) {
        let inner = self.lock();
        if self.paused.swap(paused, Ordering::SeqCst) != paused {
            self.publish(&inner);
        }
    }

    /// Whether the database of the app does not answer.
    #[must_use]
    pub fn is_down(&self) -> bool {
        self.down.load(Ordering::SeqCst)
    }

    /// Notes whether the database of the app answers; a line for the log when that is news. While it does not, every request is looked at by itself.
    pub fn set_down(&self, down: bool) -> Option<&'static str> {
        if self.down.swap(down, Ordering::SeqCst) == down {
            return None;
        }
        self.publish(&self.lock());
        if !down {
            self.marks.all_changed();
        }
        Some(if down { "relay: the database does not answer: visitors get the kept pages with a word about it" } else { "relay: the database answers again: every page is made again" })
    }

    /// The app of the site has its database behind the relay, so what it writes is known. A page is then made again because of a write, and because of its
    /// age only when somebody asked for it since it was made: a site that nobody visits asks its database nothing.
    pub fn set_rests(&self, rests: Rests) {
        *self.rests.write().unwrap_or_else(PoisonError::into_inner) = rests;
    }

    /// Whether somebody got a page since `since` (seconds since 1970).
    #[must_use]
    pub fn is_visited_since(&self, since: u64) -> bool {
        self.lock().sets.iter().flat_map(|set| set.pages.iter()).any(|(_, page)| page.copies.iter().any(|copy| copy.asked() >= since))
    }

    /// Makes room for the pages of a version that is loaded, once. Returns whether it keeps pages.
    pub fn open(&self, site: &Arc<Site>) -> bool {
        let mut inner = self.lock();
        if let Some(set) = inner.set_mut(&site.root) {
            // The same version with other bodies in memory: the ones that were given back must not be held here.
            if !Arc::ptr_eq(&set.site, site) {
                set.site = Arc::clone(site);
            }
            return set.rules.is_some();
        }
        let rules = site.meta.as_deref().and_then(Rules::of).map(Arc::new);
        let keeps = rules.is_some();
        inner.sets.push(Set { site: Arc::clone(site), rules, pages: Pages::default(), files: Arc::default(), states: HashMap::new(), linked: HashMap::new(), named: HashSet::new(), left_alone: HashSet::new(), asked: HashMap::new(), links: Links::default(), refused: HashMap::new(), differs: Varies::default(), listed: HashSet::new(), loads: BTreeSet::new(), loads_more: true, ready: false, stage: Stage::Waits });
        keeps
    }

    /// The version that everybody gets from now on; the pages of the versions that `shown` does not name go. The files of the version before
    /// stay for the pages that are open in a browser.
    pub fn go_live(&self, live: Option<&Arc<Site>>, shown: &[[u8; 32]]) {
        let root = live.map(|site| site.root);
        if let Some(site) = live {
            self.open(site);
        }
        let (freed, budget, host) = {
            let mut inner = self.lock();
            let switched = inner.live != root;
            if switched {
                let before = inner.live().map(|before| Arc::clone(&before.files)).unwrap_or_default();
                inner.older = Arc::new(live.map(|site| before.iter().filter(|(address, _)| fixed::outlives(site, address)).map(|(address, file)| (Arc::clone(address), Arc::clone(file))).collect()).unwrap_or_default());
                let newest = self.newest.load(Ordering::Relaxed);
                inner.hand_over(root, newest);
                inner.live = root;
            }
            let next = inner.next.as_ref().map(|next| next.site.root).filter(|next| Some(*next) != root);
            if next.is_none() {
                inner.next = None;
            }
            let stays = |set: &Set| Some(set.site.root) == root || Some(set.site.root) == next || shown.contains(&set.site.root);
            let freed: usize = inner.sets.iter().filter(|set| !stays(set)).flat_map(|set| set.pages.iter()).flat_map(|(_, page)| &page.copies).map(|copy| copy.bytes()).sum();
            let before = inner.sets.len();
            inner.sets.retain(stays);
            inner.bytes = inner.bytes.saturating_sub(freed);
            let sets = inner.sets.iter().map(|set| set.site.root).collect::<Vec<_>>();
            inner.to_disk.retain(|(id, _, _)| sets.contains(&id.root));
            if switched || before != inner.sets.len() {
                self.publish(&inner);
            }
            (freed, inner.budget.clone().filter(|_| freed > 0), Arc::clone(&inner.host))
        };
        if let Some(budget) = budget {
            budget.release(&host, freed as u64);
        }
    }

    /// Lets the files of the version before go, but for the ones that the browser needs to run it: the memory is wanted elsewhere.
    pub fn drop_older(&self) {
        let mut inner = self.lock();
        let stays = |address: &str| crate::webclient::is_runtime(address.trim_start_matches('/'));
        if inner.older.keys().any(|address| !stays(address)) {
            inner.older = Arc::new(inner.older.iter().filter(|(address, _)| stays(address)).map(|(address, file)| (Arc::clone(address), Arc::clone(file))).collect());
            self.publish(&inner);
        }
    }

    /// The version that everybody gets.
    #[must_use]
    pub fn live(&self) -> Option<Arc<Site>> {
        self.lock().live().map(|set| Arc::clone(&set.site))
    }

    /// The version with this root, when pages of it may be made.
    #[must_use]
    pub fn site(&self, root: &[u8; 32]) -> Option<Arc<Site>> {
        self.lock().set(root).map(|set| Arc::clone(&set.site))
    }

    /// The rules of a version.
    #[must_use]
    pub fn rules(&self, root: &[u8; 32]) -> Option<Arc<Rules>> {
        self.lock().set(root)?.rules.clone()
    }

    /// The copy of a version that answers `ask`: for a version that not everybody gets, and for a request that is judged already.
    #[must_use]
    pub fn copy_of(&self, id: &Id, ask: &Ask<'_>) -> Option<Arc<Copy>> {
        let inner = self.lock();
        let page = inner.set(&id.root)?.pages.get(&id.text)?;
        let class = page.class(ask, id.door);
        page.copies.iter().find(|copy| copy.class == class).cloned()
    }

    /// Puts a gate in front of the pages: a path that not everybody may see is neither kept nor given.
    /// It is asked for each request, also for the files, so it holds from now on. It looks at the versions
    /// of this memory and takes its lock, so nobody asks it who holds that lock.
    pub fn set_gate(&self, gate: Option<Gate>) {
        *self.gate.write().unwrap_or_else(PoisonError::into_inner) = gate;
        self.publish(&self.lock());
    }

    fn gate(&self) -> Option<Gate> {
        self.gate.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Whether `query` makes a page of `path` in the version `root`: what is planned for it, and who says so.
    ///
    /// # Errors
    ///
    /// Why it does not.
    pub fn keeps(&self, root: &[u8; 32], path: &str, query: &str) -> Result<(Plan, Says), Why> {
        // The folder of the proxy: what is there it answers itself (the sign-in, the client of the database), however the path is written.
        if of_the_proxy(path) {
            return Err(Why::OfTheProxy);
        }
        if self.gate().is_some_and(|gate| !gate(path)) {
            return Err(Why::SignIn);
        }
        let now = self.newest.load(Ordering::Relaxed);
        let inner = self.lock();
        let set = inner.set(root).ok_or(Why::Settings)?;
        let linked = |name: &str| set.linked.get(path).is_some_and(|names| names.iter().any(|known| known == name));
        // A name that stands in a plain link too does nothing by itself: it is beside one that does.
        // When no more of them can be noted, each may be one.
        let is_alone = |name: &str| set.left_alone.contains(name) || set.left_alone.len() >= MOST_LEFT_ALONE;
        let left_alone = |name: &str| is_alone(name) && !set.linked.values().any(|names| names.iter().any(|known| known == name));
        let shared = !query.is_empty() && set.asked.get(format!("{path}?{query}").as_str()).is_some_and(|asked| asked.is_a_page(now));
        set.rules.as_ref().ok_or(Why::Settings)?.keeps(path, query, &Known { linked: &linked, left_alone: &left_alone, shared, named: query.is_empty() && set.named.contains(path) })
    }

    /// Why the path of `text` goes straight to the app, when it does.
    #[must_use]
    pub fn refused(&self, id: &Id, now: u64) -> Option<Why> {
        let inner = self.lock();
        inner.set(&id.root)?.refusal(&id.text, &self.marks, now).map(|refusal| refusal.why.clone())
    }

    /// The names of queries that a page of the site links to: from now on they make pages of these paths. A path without a query is noted when it does
    /// not look like a page: a link on a page for everybody is not made for one person, and only a list of pages (the owner's, the sitemap) says that a
    /// deed is a page as well, because the button of a deed is a link too.
    pub fn learn_links(&self, root: &[u8; 32], pages: &[(pick::By, String)]) {
        let mut inner = self.lock();
        let Some(set) = inner.set_mut(root) else { return };
        let Some(rules) = set.rules.clone() else { return };
        for (by, path) in pages.iter().filter(|(_, address)| !address.contains('?')) {
            let is_list = match by {
                pick::By::Listed | pick::By::Sitemap => true,
                pick::By::Front | pick::By::Menu | pick::By::Link | pick::By::Feed | pick::By::Visitors => false,
            };
            let is_named = match pick::looks(path) {
                pick::Looks::Page => false,
                pick::Looks::OfOne => true,
                pick::Looks::Deed => is_list,
            };
            if is_named && set.named.len() < MOST_NAMED {
                set.named.insert(path.clone());
            }
        }
        for (path, query) in pages.iter().filter_map(|(_, address)| address.split_once('?')) {
            if !set.linked.contains_key(path) && set.linked.len() >= MOST_LINKED_PATHS {
                continue;
            }
            for name in query.split('&').map(ask::name_of).filter(|name| rules.may_make_a_page(name)) {
                let names = set.linked.entry(path.to_string()).or_default();
                if names.len() < MOST_LINKED_NAMES && !names.iter().any(|known| known == name) {
                    names.push(name.to_string());
                }
            }
        }
    }

    /// The addresses in links that crawlers are told to leave alone: no visitors make pages of the names of their queries.
    pub(crate) fn learn_left_alone(&self, root: &[u8; 32], pages: &[String]) {
        if pages.is_empty() {
            return;
        }
        let mut inner = self.lock();
        let Some(set) = inner.set_mut(root) else { return };
        for name in pages.iter().filter_map(|address| address.split_once('?')).flat_map(|(_, query)| query.split('&').map(ask::name_of)) {
            // Both, because a plain link may have the first part of the name alone: `?cart=1` beside `?cart[remove]=5`.
            for name in [rules::name_in_letters(name), rules::name_as_read(name)].into_iter().flatten() {
                if set.left_alone.len() < MOST_LEFT_ALONE {
                    set.left_alone.insert(name);
                }
            }
        }
    }

    /// What every page of a version differs by, whatever its `Vary` says.
    pub fn set_differs(&self, root: &[u8; 32], differs: Varies) {
        if let Some(set) = self.lock().set_mut(root) {
            set.differs = differs;
        }
    }

    #[must_use]
    pub fn differs(&self, root: &[u8; 32]) -> Varies {
        self.lock().set(root).map(|set| set.differs).unwrap_or_default()
    }

    /// Notes a page that somebody named: it is made again without a visitor and goes last when memory is short.
    pub fn add_listed(&self, root: &[u8; 32], page: &Arc<str>) {
        if let Some(set) = self.lock().set_mut(root) {
            set.listed.insert(Arc::clone(page));
        }
    }

    /// The files that a page of the version loads: they are held in memory ([`fixed`]).
    pub(crate) fn learn_files(&self, root: &[u8; 32], files: Vec<String>) {
        let mut inner = self.lock();
        let Some(set) = inner.set_mut(root) else { return };
        for file in files {
            if set.loads.len() < fixed::MOST_LOADED && set.loads.insert(path_of(&file).to_string()) {
                set.loads_more = true;
            }
        }
    }

    #[must_use]
    pub fn is_listed(&self, id: &Id) -> bool {
        self.lock().set(&id.root).is_some_and(|set| set.listed.contains(&id.text))
    }

    /// The statements of the app do not come through the relay any more: what it writes is not seen.
    pub fn untold(&self) {
        self.told.store(false, Ordering::Relaxed);
        self.marks.all_changed();
    }

    /// Every page of a version is out of date: its app was switched to, and what it did then is in none of them.
    pub fn all_old(&self, root: &[u8; 32]) {
        if let Some(set) = self.lock().set(root) {
            set.pages.iter().flat_map(|(_, page)| &page.copies).for_each(|copy| copy.make_old());
        }
    }

    /// The statements of the app come through the relay: which pages a write touches is known from now on.
    pub fn ran(&self, sql: &str, now_ms: u64) {
        if !self.told.load(Ordering::Relaxed) {
            self.told.store(true, Ordering::Relaxed);
        }
        self.marks.ran(sql, now_ms);
    }

    /// Whether the statements of the app are seen.
    #[must_use]
    pub fn is_told(&self) -> bool {
        self.told.load(Ordering::Relaxed)
    }

    /// The app ran this statement while it answered nobody.
    pub fn ran_by_itself(&self, sql: &str) {
        if crate::sqlgate::effect::shows(sql) {
            self.by_itself.store(true, Ordering::SeqCst);
        }
    }

    /// Whether the app wrote by itself since the last call.
    #[must_use]
    pub fn take_by_itself(&self) -> bool {
        self.by_itself.swap(false, Ordering::SeqCst)
    }

    /// The app gave a good answer to a request that changes something. A site whose statements are seen knows what that was; any other site
    /// makes all its pages again.
    pub fn changed(&self) {
        if !self.is_told() {
            self.marks.all_changed();
        }
    }

    /// Notes that the render of a page begins; the tick stands for the moment before the app is asked.
    pub(crate) fn started(&self, id: &Id, class: Class, now_ms: u64) -> u64 {
        self.pace(id, class, now_ms);
        self.counts.renders.fetch_add(1, Ordering::Relaxed);
        self.marks.now()
    }

    /// Notes that a page came from another server: the pauses between two of them are the ones between two renders.
    pub(crate) fn came(&self, id: &Id, class: Class, now_ms: u64) {
        self.pace(id, class, now_ms);
        self.counts.came.fetch_add(1, Ordering::Relaxed);
    }

    fn pace(&self, id: &Id, class: Class, now_ms: u64) {
        let mut inner = self.lock();
        if let Some(set) = inner.set_mut(&id.root) {
            if set.states.len() >= MOST_STATES {
                let pages = &set.pages;
                set.states.retain(|(text, class), _| pages.get(text).is_some_and(|page| page.copies.iter().any(|copy| copy.class == *class)));
            }
            let state = set.states.entry((Arc::clone(&id.text), class)).or_default();
            state.rush = if now_ms.saturating_sub(state.started_ms) >= CALM_MS { 0 } else { state.rush.saturating_add(1).min(MOST_RUSH) };
            state.started_ms = now_ms;
        }
    }

    /// Whether a copy is right by all that is known here: its time is not over, and nothing was written since that it may show.
    #[must_use]
    pub(crate) fn is_right(&self, copy: &Copy, now: u64) -> bool {
        let rests = *self.rests.read().unwrap_or_else(PoisonError::into_inner);
        let is_written = copy.made.on_write && self.marks.written_since(copy.made.reads, copy.made.tick) != 0;
        !is_written && !copy.is_old() && now < rests.times_of(copy, now).0
    }

    /// The copy that a render is to replace.
    #[must_use]
    pub fn before(&self, id: &Id, class: Class) -> Option<Arc<Copy>> {
        self.lock().set(&id.root)?.pages.get(&id.text)?.copies.iter().find(|copy| copy.class == class).cloned()
    }

    /// Whether there is a copy of a page, for whatever visitors.
    #[must_use]
    pub fn has_page(&self, id: &Id) -> bool {
        self.lock().set(&id.root).is_some_and(|set| set.pages.get(&id.text).is_some())
    }

    /// What the copies of a page differ by; nothing for a page that is not there.
    #[must_use]
    pub fn varies(&self, id: &Id) -> Varies {
        self.lock().set(&id.root).and_then(|set| set.pages.get(&id.text)).map(|page| page.varies).unwrap_or_default()
    }

    /// Everything the page was seen to read, with what its last render read.
    pub(crate) fn reads(&self, id: &Id, class: Class, last: Reads) -> Reads {
        let mut inner = self.lock();
        let Some(set) = inner.set_mut(&id.root) else { return last };
        let state = set.states.entry((Arc::clone(&id.text), class)).or_default();
        state.reads = state.reads.and(last);
        state.reads
    }

    /// Puts a finished page in the place of the one before. No page goes for one that is worth less: then there is no room, and whoever made it takes the
    /// one before away as well ([`Kept::take_away`]).
    pub(crate) fn store(&self, id: &Id, varies: Varies, mut copy: Copy, changed: bool) -> Result<Arc<Copy>, NoRoom> {
        let class = copy.class;
        // A page from the disk, or from another server, was made a while ago.
        let now = self.newest.fetch_max(copy.made.at, Ordering::Relaxed).max(copy.made.at);
        let (budget, host, freed, copy) = {
            let mut inner = self.lock();
            let set = inner.set(&id.root).ok_or(NoRoom::Gone)?;
            let rules = set.rules.clone().ok_or(NoRoom::Gone)?;
            let page = set.pages.get(&id.text);
            // All copies of an address have the same visitors, and a new one has the ones that were counted before there was a page.
            let crowd = page.and_then(Page::crowd).or_else(|| set.asked.get(&id.text).map(|asked| Arc::clone(&asked.crowd)));
            copy.crowd = Some(crowd.unwrap_or_else(|| Arc::new(Crowd::new(now))));
            let copy = Arc::new(copy);
            let bytes = copy.bytes();
            if bytes > rules.most_entry || bytes > rules.most_bytes {
                return Err(NoRoom::TooLarge);
            }
            let before: usize = page.map_or(0, |page| page.copies.iter().filter(|have| have.class == class).map(|have| have.bytes()).sum());
            let over = (inner.bytes + bytes).saturating_sub(before).saturating_sub(rules.most_bytes);
            let worth = Worth::of(&copy, now);
            let Some(goes) = inner.room_for(id, worth, (over, bytes), &rules, now) else {
                return Err(NoRoom::Full(copy));
            };
            self.counts.evicted.fetch_add(goes.len() as u64, Ordering::Relaxed);
            let freed: usize = goes.iter().map(|(other, class)| inner.remove(other, *class)).sum();
            (inner.budget.clone(), Arc::clone(&inner.host), freed, copy)
        };
        let bytes = copy.bytes();
        // The memory of the proxy is asked outside the lock: it may take pages of this very site.
        if let Some(budget) = &budget {
            if freed > 0 {
                budget.release(&host, freed as u64);
            }
            if !budget.reserve(&host, bytes as u64) {
                self.publish(&self.lock());
                return Err(NoRoom::Full(copy));
            }
        }
        let mut inner = self.lock();
        let Some(set) = inner.set_mut(&id.root) else {
            drop(inner);
            if let Some(budget) = budget {
                budget.release(&host, bytes as u64);
            }
            return Err(NoRoom::Gone);
        };
        let mut page = set.pages.get(&id.text).cloned().unwrap_or_default();
        // A page that says something new about what it differs by begins anew: the copies there are of no class any more.
        let mut left: usize = if page.varies == varies { 0 } else { page.copies.drain(..).map(|copy| copy.bytes()).sum() };
        let before: usize = page.copies.iter().filter(|have| have.class == class).map(|have| have.bytes()).sum();
        page.copies.retain(|have| have.class != class);
        while page.copies.len() >= MOST_CLASSES {
            let oldest = page.copies.iter().enumerate().min_by_key(|(_, copy)| copy.asked().max(copy.made.at)).map_or(0, |(at, _)| at);
            left += page.copies.remove(oldest).bytes();
        }
        page.varies = varies;
        page.copies.push(Arc::clone(&copy));
        set.pages.set(&id.text, Some(page));
        let state = set.states.entry((Arc::clone(&id.text), class)).or_default();
        (state.failures, state.not_before_ms, state.doubts) = (0, 0, 0);
        let because_of = std::mem::take(&mut state.because_of);
        set.refused.remove(&id.text);
        if let Some(asked) = set.asked.get_mut(&id.text) {
            asked.has_copy();
        }
        inner.bytes = (inner.bytes + bytes).saturating_sub(left + before);
        inner.to_disk(id, class, Some(Arc::clone(&copy)));
        self.publish(&inner);
        drop(inner);
        if let Some(budget) = budget.filter(|_| left + before > 0) {
            budget.release(&host, (left + before) as u64);
        }
        if because_of != 0 {
            self.marks.learn(because_of, changed);
        }
        if !changed {
            self.counts.unchanged.fetch_add(1, Ordering::Relaxed);
        }
        Ok(copy)
    }

    /// Puts a page in that comes from the disk. Returns whether there was room.
    pub(crate) fn store_again(&self, id: &Id, varies: Varies, copy: Copy) -> bool {
        let class = copy.class;
        let stored = self.store(id, varies, copy, true).is_ok();
        // It is on the disk already.
        self.lock().to_disk.retain(|(have, of, _)| have != id || *of != class);
        stored
    }

    /// The app has no page for everybody at this address (any more): the copies go. With `why` the path goes straight to the app for a while.
    /// `tick` is the one of the start of the render ([`Kept::started`]). When it only had no room, the copies for other visitors stay, and with them the
    /// address is a page.
    pub(crate) fn take_away(&self, id: &Id, class: Class, why: Option<Why>, (now, tick): (u64, u64)) {
        let (freed, budget, host) = {
            let mut inner = self.lock();
            let standing = inner.set(&id.root).map_or(Standing::Rare, |set| set.standing(&id.text, now));
            let mut freed = inner.remove(id, class);
            let why = why.filter(|why| *why != Why::NoRoom || inner.classes(id).is_empty());
            let is_refused = why.is_some();
            if let Some(set) = inner.set_mut(&id.root) {
                set.states.remove(&(Arc::clone(&id.text), class));
                if let Some(why) = why {
                    if set.refused.len() >= MOST_REFUSED {
                        set.refused.retain(|_, refusal| refusal.holds(&self.marks, now));
                        if set.refused.len() >= MOST_REFUSED {
                            set.refused.clear();
                        }
                    }
                    set.refused.insert(Arc::clone(&id.text), Refusal { at: now, tick, why, standing });
                }
            }
            if is_refused {
                // The copies for the other classes of visitors are of the same page.
                let others = inner.classes(id);
                freed += others.into_iter().map(|class| inner.remove(id, class)).sum::<usize>();
            }
            if freed > 0 {
                self.publish(&inner);
            }
            (freed, inner.budget.clone().filter(|_| freed > 0), Arc::clone(&inner.host))
        };
        self.counts.refused.fetch_add(1, Ordering::Relaxed);
        if let Some(budget) = budget {
            budget.release(&host, freed as u64);
        }
    }

    /// The rules say no to an address that has copies: its visitors are gone, or its name turned out to do something. All of them go.
    pub(crate) fn no_page(&self, id: &Id) {
        let (freed, budget, host) = {
            let mut inner = self.lock();
            let classes = inner.classes(id);
            let freed: usize = classes.into_iter().map(|class| inner.remove(id, class)).sum();
            if freed > 0 {
                self.publish(&inner);
            }
            (freed, inner.budget.clone().filter(|_| freed > 0), Arc::clone(&inner.host))
        };
        if let Some(budget) = budget {
            budget.release(&host, freed as u64);
        }
    }

    /// The app can be asked again, on this server or on another one: what failed meanwhile does not wait for the end of its pause. A page
    /// that may have been cut does: its tries say how the page is only with the pauses between them ([`MOST_DOUBTS`]).
    pub(crate) fn tries_again(&self) {
        self.lock().sets.iter_mut().flat_map(|set| set.states.values_mut()).filter(|state| state.doubts == 0).for_each(|state| state.not_before_ms = 0);
    }

    /// Remembers that a page may have been cut. Returns whether it came like that so often that this is how it is.
    pub(crate) fn doubted(&self, id: &Id, class: Class) -> bool {
        let mut inner = self.lock();
        let Some(set) = inner.set_mut(&id.root) else { return false };
        let state = set.states.entry((Arc::clone(&id.text), class)).or_default();
        state.doubts = state.doubts.saturating_add(1);
        state.doubts >= MOST_DOUBTS
    }

    /// The app could not answer: what is kept stays, and nobody tries again for a while, longer each time.
    pub(crate) fn failed(&self, id: &Id, class: Class, why: &str, now_ms: u64) {
        self.counts.failed.fetch_add(1, Ordering::Relaxed);
        let mut inner = self.lock();
        let Some(set) = inner.set_mut(&id.root) else { return };
        let there = set.pages.get(&id.text).is_some();
        let state = set.states.entry((Arc::clone(&id.text), class)).or_default();
        state.failures = state.failures.saturating_add(1);
        let seconds = BACK_OFF_SECONDS.saturating_mul(1 << (state.failures - 1).min(10)).min(LONGEST_BACK_OFF_SECONDS);
        state.not_before_ms = now_ms.saturating_add(crate::limits::spread(seconds, now_ms).saturating_mul(1000));
        let first = state.failures == 1;
        if !there {
            // Nobody waits for the back-off of a page that is not there: each visitor asks the app.
            set.states.remove(&(Arc::clone(&id.text), class));
        }
        if first && there {
            let line = format!("pages: {} could not be made again and is given as it was: {why}", id.text);
            inner.note(line);
        }
    }

    /// The pages that are to be made now, the ones that most visitors ask for first ([`Reason`]): at most `room` of them. Pages whose time is over for
    /// good go. While a share of two versions is on, the pages of both are looked after.
    pub fn due(&self, now: u64, now_ms: u64, room: usize) -> Vec<Due> {
        self.hears(now);
        // No page is made again without the database, and none goes because of its age.
        // Nor is one made while the site is paused: the app is asked for nothing.
        if self.is_down() || self.paused.load(Ordering::SeqCst) {
            return Vec::new();
        }
        // The gate belongs to somebody else: it is asked outside the lock.
        let closed: HashSet<Arc<str>> = self.gate().map(|gate| self.texts().into_iter().filter(|text| !gate(path_of(text))).collect()).unwrap_or_default();
        let rests = *self.rests.read().unwrap_or_else(PoisonError::into_inner);
        let free = self.free();
        let mut inner = self.lock();
        let next = inner.next.as_ref().map(|next| next.site.root);
        let (mut found, mut gone): (Vec<asked::Candidate>, _) = (Vec::new(), Vec::new());
        // The pages of a version that is held back are made by the deploy.
        for set in inner.sets.iter().filter(|set| Some(set.site.root) != next) {
            let root = set.site.root;
            for (text, page) in set.pages.iter() {
                for copy in &page.copies {
                    let id = Id { root, text: Arc::clone(text), door: copy.class.door };
                    if closed.contains(text) {
                        gone.push((id, copy.class));
                        continue;
                    }
                    let state = set.states.get(&(Arc::clone(text), copy.class));
                    let (failures, not_before, started, rush) = state.map_or((0, 0, 0, 0), |state| (state.failures, state.not_before_ms, state.started_ms, state.rush));
                    let (due_at, gone_at) = rests.times_of(copy, now);
                    if now >= gone_at && failures == 0 {
                        gone.push((id, copy.class));
                        continue;
                    }
                    let bits = if copy.made.on_write { self.marks.written_since(copy.made.reads, copy.made.tick) } else { 0 };
                    let over = now >= due_at || copy.is_old();
                    if !over && bits == 0 {
                        continue;
                    }
                    let visitors = copy.visitors(now);
                    if (copy.made.says == Says::Visitors && Standing::of(visitors) == Standing::Rare) || (set.links.is_unasked(text, copy) && Standing::of(visitors) == Standing::Rare && copy.made.says != Says::Owner) {
                        // It was a page only as long as they asked for it, or was made ahead and nobody came.
                        gone.push((id, copy.class));
                        continue;
                    }
                    let earliest = if over { not_before } else { not_before.max(started.saturating_add(self.marks.wait_ms(bits, WRITE_STEP_MS.min(WRITE_PAUSE_MS << rush)))) };
                    if earliest <= now_ms && !self.flights.is_on(&id) {
                        found.push(asked::Candidate::new(id, copy, visitors, bits));
                    }
                }
            }
        }
        let evicted: usize = gone.iter().map(|(id, class)| inner.remove(id, *class)).sum();
        for (id, _) in &gone {
            if let Some(set) = inner.set_mut(&id.root) {
                if set.asked.get(&id.text).is_some_and(|asked| asked.crowd.standing(now) == Standing::Rare) {
                    set.asked.remove(&id.text);
                }
            }
        }
        if evicted > 0 {
            self.publish(&inner);
        }
        let least = if found.iter().any(asked::Candidate::is_popular) { inner.least_of_many(now) } else { crowd::POPULAR_FROM };
        let mut found = asked::in_order(found, least);
        let idle_may = now_ms >= inner.idle_until_ms;
        let mut idle = 0;
        found.retain(|(due, _)| {
            if due.reason.is_idle() {
                idle += 1;
            }
            !due.reason.is_idle() || (idle_may && idle == 1)
        });
        found.truncate(room);
        if idle == 0 && idle_may && found.len() < room {
            found.extend(inner.ahead(now, &self.marks, free).filter(|due| !self.flights.is_on(&due.id)).map(|due| (due, 0)));
        }
        if found.iter().any(|(due, _)| due.reason.is_idle()) {
            inner.idle_until_ms = u64::MAX;
        }
        for (due, bits) in found.iter().filter(|(due, _)| due.reason != Reason::Ahead) {
            if let Some(set) = inner.set_mut(&due.id.root) {
                set.states.entry((Arc::clone(&due.id.text), due.class)).or_default().because_of = *bits;
            }
        }
        let release = inner.budget.clone().filter(|_| evicted > 0).map(|budget| (budget, Arc::clone(&inner.host)));
        drop(inner);
        if let Some((budget, host)) = release {
            budget.release(&host, evicted as u64);
        }
        found.into_iter().map(|(due, _)| due).collect()
    }

    /// Notes the time, and returns it.
    fn hears(&self, now: u64) -> u64 {
        self.newest.store(now, Ordering::Relaxed);
        now
    }

    /// The addresses of all pages.
    fn texts(&self) -> Vec<Arc<str>> {
        self.lock().sets.iter().flat_map(|set| set.pages.iter()).map(|(text, _)| Arc::clone(text)).collect()
    }

    /// A render that nobody waited for ended after `took_ms`: the next one of its kind starts after three times that. [`Kept::due`] gives
    /// no other one out before.
    pub fn rested(&self, took_ms: u64, now_ms: u64) {
        self.lock().idle_until_ms = now_ms.saturating_add(took_ms.saturating_mul(3));
    }

    pub(crate) fn flights(&self) -> &Flights<Id, End> {
        &self.flights
    }

    /// Puts the files of a version in, which stay as long as the version does ([`fixed`]).
    pub fn set_files(&self, root: &[u8; 32], files: Files) {
        let mut inner = self.lock();
        let Some(set) = inner.set_mut(root) else { return };
        set.files = Arc::new(files);
        if inner.live == Some(*root) {
            self.publish(&inner);
        }
    }

    /// The paths of the files that the pages of a version load, when one of them is new or `again` is set.
    pub(crate) fn new_loads(&self, root: &[u8; 32], again: bool) -> Option<BTreeSet<String>> {
        let mut inner = self.lock();
        let set = inner.set_mut(root)?;
        (std::mem::replace(&mut set.loads_more, false) || again).then(|| set.loads.clone())
    }

    /// The files of a version.
    #[must_use]
    pub fn files(&self, root: &[u8; 32]) -> Arc<Files> {
        self.lock().set(root).map(|set| Arc::clone(&set.files)).unwrap_or_default()
    }

    /// Drops the pages that are worth least until `wanted` bytes are free; the caller gives them back to the memory of the
    /// proxy himself. Returns how many went and their bytes.
    pub fn evict_bytes(&self, wanted: usize) -> (usize, usize) {
        if wanted == 0 {
            return (0, 0);
        }
        let mut inner = self.lock();
        let (count, freed) = inner.evict(wanted, self.newest.load(Ordering::Relaxed));
        if count > 0 {
            self.publish(&inner);
        }
        drop(inner);
        self.counts.evicted.fetch_add(count as u64, Ordering::Relaxed);
        (count, freed)
    }

    /// Drops every page, for an owner who asks for it. Returns how many there were.
    pub fn purge(&self) -> usize {
        let (count, freed, budget, host) = {
            let mut inner = self.lock();
            let (count, freed) = inner.evict(usize::MAX, 0);
            inner.sets.iter_mut().for_each(|set| set.refused.clear());
            self.publish(&inner);
            (count, freed, inner.budget.clone().filter(|_| freed > 0), Arc::clone(&inner.host))
        };
        // What a render that is on now brings is of the time before.
        self.marks.all_changed();
        if let Some(budget) = budget {
            budget.release(&host, freed as u64);
        }
        count
    }

    /// Marks pages by their address: they are made again. Returns how many there were.
    pub fn stale(&self, texts: &[String]) -> usize {
        self.lock().live().map_or(0, |set| texts.iter().filter_map(|text| set.pages.get(text)).flat_map(|page| &page.copies).map(|copy| copy.make_old()).count())
    }

    /// How many copies and bytes are kept, without the files.
    #[must_use]
    pub fn size(&self) -> (usize, usize) {
        let inner = self.lock();
        (inner.sets.iter().map(|set| set.pages.len()).sum(), inner.bytes)
    }

    /// The lines for the log since the last call.
    pub fn take_notes(&self) -> Vec<String> {
        std::mem::take(&mut self.lock().notes)
    }

    pub(crate) fn note(&self, line: String) {
        self.lock().note(line);
    }

    /// What is to be written to the disk since the last call, at most `most` of it.
    pub(crate) fn take_to_disk(&self, most: usize) -> Vec<(Id, Class, Option<Arc<Copy>>)> {
        let mut inner = self.lock();
        let count = inner.to_disk.len().min(most);
        inner.to_disk.drain(..count).collect()
    }

    /// Takes back what the disk did not take, unless something newer waits for the same page.
    pub(crate) fn put_back(&self, left: Vec<(Id, Class, Option<Arc<Copy>>)>) {
        let mut inner = self.lock();
        for (id, class, copy) in left {
            if !inner.to_disk.iter().any(|(have, of, _)| *have == id && *of == class) {
                inner.to_disk.push((id, class, copy));
            }
        }
    }
}

/// Whether a request with this method changes something.
#[must_use]
pub fn changes(method: &str) -> bool {
    !matches!(method, "GET" | "HEAD" | "OPTIONS")
}

#[cfg(test)]
impl Kept {
    /// Other rules than the ones of the package, for the tests.
    pub(crate) fn set_rules(&self, root: &[u8; 32], rules: Rules) {
        let mut inner = self.lock();
        inner.set_mut(root).unwrap().rules = Some(Arc::new(rules));
        self.publish(&inner);
    }
}

#[cfg(test)]
#[path = "bed_test.rs"]
pub(crate) mod bed;

#[cfg(test)]
#[path = "mod_test.rs"]
mod tests;
