//! The sandboxes that stand by.
//!
//! A sandbox is one process that serves ONE call and is ended. It is started ahead: its program has loaded the functions of the site and
//! waits for its call, so a call finds it warm. What a call leaves behind (a global, a file, an open connection, a changed variable) ends
//! with the process, and the next call gets a process that has never seen a visitor.
//!
//! - [`Pools::call`] takes a place at the gate of the site (in the order the calls came), then a sandbox that is ready; when none is, it
//!   waits for one that starts. Whoever waits too long, or finds the queue full, is told when to come back.
//! - One thread (the keeper) starts sandboxes for the calls that wait and then ahead of the ones to come: at least one for the live version
//!   of a site, more when calls come often. It never goes over the cap of the machine: a call that waits takes the place of a sandbox that
//!   stands by for a site that was not called for the longest time.
//! - The program that a site brings is compiled before its first sandbox starts ([`Start::make_ready`]). That takes the place of no sandbox: after a restart of
//!   the runner many sites wait for the compiler, and the calls of all others go on. A call of such a site waits for it as long as its function may run, and it
//!   takes its place at the gate after that: the calls of another version of the site, which is ready, go past it.
//! - A sandbox that stands by does nothing. When one computes without a call, when three in a row end by themselves before a call comes, or when the processors
//!   work too long for sandboxes that nobody calls, then none stands by for that version for an hour: each call starts one.
//! - Each network of the server has pools of its own, and [`Together`] holds them to the one cap of the machine. The calls of all networks that
//!   wait for a sandbox stand in one queue there, in the order they came: the next free place is for the first of them. As long as a call of
//!   one network waits for a place, the others start none ahead and end one that stands by at each look.
//! - A call is given to a program once. When the program ends without an answer nobody knows how far it came, so the call fails and is not
//!   tried again: a payment is not started twice.

use std::{
    collections::{BTreeMap, VecDeque},
    io::{self, Read, Write},
    os::unix::net::UnixStream,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
    },
    thread,
    time::{Duration, Instant},
};

use serde_json::{json, Value};

use super::{
    frame::{self, Broken, Frame, Kind},
    set::{Function, FunctionSet, Runtime},
};
use crate::{
    gate::{Denied, Gate},
    logs::{redact, Logs, MIN_SECRET_BYTES},
    room::Spent,
};

/// The versions of one site that have functions at the same moment: the live one, the one before it, and previews.
const SETS_PER_SITE: usize = 8;
/// All versions of all sites.
const SETS: usize = 512;
/// How long a program may take to end by itself after its answer: what it registered for its end runs then.
const END_GRACE: Duration = Duration::from_secs(1);
/// A sandbox that nobody called in this time is replaced by a new one.
const OLD_AFTER: Duration = Duration::from_secs(3600);
/// How far back calls are counted to see how many sandboxes should stand by.
const RECENT: Duration = Duration::from_secs(10);
const RECENT_MOST: usize = 1024;
/// A start counts against the ones at the same moment for this long. One that takes longer waits for something and uses no processor, and a
/// site whose code hangs must not keep the others from starting.
const BUSY_START: Duration = Duration::from_secs(2);
/// The most bytes of the JSON of an answer: read as values it takes many times its size. The raw body of a webhook may be larger.
const MOST_JSON: usize = 1024 * 1024;
/// How long the word about the end of a sandbox may take.
const LAST_WORD: Duration = Duration::from_millis(200);
/// How often the memory of a program that runs is looked at.
const LOOK_EVERY: Duration = Duration::from_millis(25);
/// The waits after a start that failed, by how many failed in a row.
static START_AGAIN: [u64; 6] = [1, 2, 4, 8, 16, 60];
/// The same after a program of a site was not made ready, for example because the disk was full: each try may take a processor for a minute.
static PROGRAM_TRIES: [u64; 7] = [1, 4, 15, 60, 300, 900, 3600];
/// The time that the processors may work for a sandbox while it stands by. A program that waits for its call takes next to none, also in an hour.
const STANDS_BY_MAY: Duration = Duration::from_secs(1);
/// The time that the processors may work in [`UNASKED_FOR`] for sandboxes of one version that nobody called, from the start of their processes: a program may
/// also compute before it says that it is ready.
const UNASKED_MAY: Duration = Duration::from_secs(30);
const UNASKED_FOR: Duration = Duration::from_secs(3600);
/// So many sandboxes in a row may end by themselves before a call comes. An answered call begins the count anew.
const MOST_ENDS: u32 = 3;
/// How long a sandbox may stand by of which the system does not say what it does. It may have ended a moment ago, or the runner has too many files open.
const MEASURED_WITHIN: Duration = Duration::from_secs(2);
/// What a call is told that waited for the program of its site: nobody knows how long the compiler needs, and other sites may be before it.
const PROGRAM_AGAIN_S: u64 = 5;
/// The wait after a program of a site went over a limit while it was compiled. It takes as long the next time, so the server does not try it often.
const OVER_LIMIT_AGAIN: Duration = Duration::from_secs(3600);

/// The caps of the pools.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PoolLimits {
    /// The sandboxes of all sites together, whatever they do.
    pub sandboxes: usize,
    /// The calls of one site that run at the same moment.
    pub running_per_site: usize,
    /// The sandboxes that stand by for one version at most.
    pub ahead: usize,
    /// The calls of one site that wait at most, and how long.
    pub queue: usize,
    pub queue_wait: Duration,
    /// How long a sandbox may take until its program is ready.
    pub start_wait: Duration,
    /// The sandboxes that start at the same moment.
    pub starts_at_once: usize,
}

impl Default for PoolLimits {
    fn default() -> PoolLimits {
        PoolLimits {
            sandboxes: 24,
            running_per_site: 4,
            ahead: 3,
            queue: 64,
            queue_wait: Duration::from_secs(5),
            start_wait: Duration::from_secs(20),
            starts_at_once: thread::available_parallelism().map_or(2, |cores| cores.get().clamp(1, 8)),
        }
    }
}

/// One sandbox: a process with a program in it. Dropping it ends the process.
pub trait Cell: Send {
    /// The standard input and output of the program.
    fn stream(&self) -> &UnixStream;
    /// Opens what the function of this call may use, before the call is sent: its hosts and its memory.
    ///
    /// # Errors
    ///
    /// A sentence when it cannot be done; the call is not sent then.
    fn grant(&mut self, function: &Function) -> Result<(), String>;
    /// How the process ended; `None` while it is there.
    fn ended(&mut self) -> Option<Ended>;
    /// Ends the process and all that it started, now.
    fn kill(&mut self);
    /// The memory that the process took since its program was ready, in KiB; `None` where that is not known.
    fn grown_kib(&self) -> Option<u64>;
    /// The time that the processors have worked for the process.
    fn spent(&self) -> Spent;
    /// The program is ready: what it holds now is not counted as the memory of a call.
    fn settled(&mut self) {}
    fn name(&self) -> String;
}

/// How a sandbox ended, each with a sentence for the log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ended {
    /// By what its program did: it ended itself, or went over a limit that is for its site alone.
    ByItself(String),
    /// By something that others may have done: its engine ended, or the memory of the server ran out.
    ByOthers(String),
}

impl Ended {
    pub(super) fn how(&self) -> &str {
        match self {
            Ended::ByItself(how) | Ended::ByOthers(how) => how,
        }
    }
}

/// Why there is no sandbox. Each has a sentence for the log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoStart {
    /// It did not work this time. The next try is soon.
    Failed(String),
    /// What [`Start::make_ready`] made is not there, or cannot be used. It is made again before the next start.
    NotMade(String),
    /// The program of the site is over a limit of the server, which the sentence names. The next try is after [`OVER_LIMIT_AGAIN`], and until then the
    /// callers are told to come back later.
    OverLimit(String),
    /// The program of the site is none that can run. It is not tried again until the site has another one.
    Broken(String),
}

impl NoStart {
    fn why(&self) -> &str {
        match self {
            NoStart::Failed(why) | NoStart::NotMade(why) | NoStart::OverLimit(why) | NoStart::Broken(why) => why,
        }
    }
}

impl From<String> for NoStart {
    fn from(why: String) -> NoStart {
        NoStart::Failed(why)
    }
}

/// What is still to do for programs that are over, outside of the lock of the pools: a host that somebody broke into may not read what it is told, and then
/// only this work waits for it.
pub type Later = Option<Box<dyn FnOnce() + Send>>;

/// Starts sandboxes.
pub trait Start: Send + Sync {
    /// A version was announced, or something of it changed: from here on this is its program. What was made for another one goes. It is called in the order of
    /// the announcements, under the lock of the pools: what may take time comes back.
    #[must_use]
    fn announced(&self, _set: &FunctionSet) -> Later {
        None
    }

    /// Does once for a version what takes longer than a start: compiles the program that the site brought. It may wait for the ones of other sites.
    ///
    /// # Errors
    ///
    /// [`NoStart`] when no sandbox of this version can be started for now.
    fn make_ready(&self, _set: &Arc<FunctionSet>) -> Result<(), NoStart> {
        Ok(())
    }

    /// Starts the process of a sandbox. The caller speaks with the program.
    ///
    /// # Errors
    ///
    /// [`NoStart`] when the process cannot be started.
    fn start(&self, set: &Arc<FunctionSet>, logs: &Arc<Logs>) -> Result<Box<dyn Cell>, NoStart>;

    /// No sandbox of this version is started any more: what was kept for it alone goes when its last call is over. It is called
    /// as [`Start::announced`] is.
    #[must_use]
    fn over(&self, _site: &str, _version: u64) -> Later {
        None
    }
}

/// A call.
pub struct Call<'a> {
    pub site: &'a str,
    pub version: u64,
    pub name: &'a str,
    /// A JSON object, checked by the proxy: the fields of the function and nothing else.
    pub input: &'a Value,
    /// Who asks, as the proxy has verified it.
    pub identity: &'a Value,
    /// The headers and the raw body of a webhook.
    pub hook: Option<(&'a Value, &'a [u8])>,
    /// When the caller gives up.
    pub until: Instant,
}

/// The answer to a call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Done {
    /// The JSON object that the program gave.
    pub answer: Value,
    /// The raw body of the answer to a webhook.
    pub body: Vec<u8>,
    /// The call waited for a sandbox to start.
    pub cold: bool,
    pub waited_ms: u64,
    pub ran_ms: u64,
}

/// Why a call has no answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// No such site, version or function.
    Gone,
    /// It never ran: come back later.
    Busy { retry_after_s: u64 },
    /// It ran over its time and was ended.
    Timeout,
    /// It took more memory than it may and was ended.
    Memory,
    /// Its answer is over its limit.
    TooLarge,
    /// The function itself says no. The sentence is for the visitor.
    No(String),
    /// The answer holds the value of a secret of the site.
    Secret,
    /// Anything else. The sentence is for the log.
    Failed(String),
}

impl Failure {
    /// The word of the log and of the call over the socket.
    #[must_use]
    pub fn word(&self) -> &'static str {
        match self {
            Failure::Gone => "gone",
            Failure::Busy { .. } => "busy",
            Failure::Timeout => "timeout",
            Failure::Memory => "memory",
            Failure::TooLarge => "too-large",
            Failure::No(_) => "no",
            Failure::Secret => "secret",
            Failure::Failed(_) => "failed",
        }
    }
}

/// What a version has done, for the state and for the graphs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub calls: u64,
    pub ok: u64,
    pub no: u64,
    pub failed: u64,
    pub timeout: u64,
    pub busy: u64,
    /// Calls that waited for a sandbox to start.
    pub cold: u64,
    pub started: u64,
    pub start_failed: u64,
    /// The time the functions ran and the time their calls waited before, added up, in milliseconds.
    pub ran_ms: u64,
    pub waited_ms: u64,
}

struct Spare {
    cell: Box<dyn Cell>,
    since: Instant,
    /// The time that the processors had worked for it when it was ready, and at the last look.
    at_ready: Duration,
    worked: Duration,
    /// Since when the system does not say it.
    not_known: Option<Instant>,
}

/// What a look at a sandbox that stands by shows.
enum Look {
    Rests,
    /// Nobody called it for an hour.
    IsOld,
    Ended(Ended),
    /// So long, since it was ready.
    Computed(Duration),
    /// Nobody can say what it does.
    NotMeasured,
}

impl Spare {
    /// `worked` is the time that the processors worked for it until it was ready.
    fn new(cell: Box<dyn Cell>, worked: Duration) -> Spare {
        Spare { cell, since: Instant::now(), at_ready: worked, worked, not_known: None }
    }

    fn look(&mut self, now: Instant) -> Look {
        if let Some(how) = self.cell.ended() {
            return Look::Ended(how);
        }
        match self.cell.spent() {
            Spent::Known(time) => {
                self.worked = time;
                self.not_known = None;
                let computed = time.saturating_sub(self.at_ready);
                if computed > STANDS_BY_MAY {
                    return Look::Computed(computed);
                }
            }
            // One such look says nothing about the program: it ended this moment, and the next look says how, or the server had a bad moment.
            Spent::Gone | Spent::NotKnown => {
                if now.saturating_duration_since(*self.not_known.get_or_insert(now)) > MEASURED_WITHIN {
                    return Look::NotMeasured;
                }
            }
        }
        if now.saturating_duration_since(self.since) > OLD_AFTER { Look::IsOld } else { Look::Rests }
    }
}

/// Whether sandboxes of a version stand by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StandsBy {
    Yes,
    /// Its program worked or ended while nobody called it.
    NotBefore(Instant),
}

/// What the sandboxes of a version did that got no call.
#[derive(Clone, Copy, Debug)]
struct Unasked {
    since: Instant,
    worked: Duration,
    /// How many ended by themselves, one after the other.
    ends: u32,
}

impl Unasked {
    fn new(since: Instant) -> Unasked {
        Unasked { since, worked: Duration::ZERO, ends: 0 }
    }
}

/// When a start is tried again after one that failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Again {
    At(Instant),
    /// When the site has announced something else.
    WhenChanged,
}

struct Trouble {
    why: NoStart,
    again: Again,
    in_a_row: usize,
}

impl Trouble {
    /// Whether no start is tried at `now`.
    fn holds(&self, now: Instant) -> bool {
        match self.again {
            Again::At(again) => again > now,
            Again::WhenChanged => true,
        }
    }

    /// What a call is told that finds no sandbox because of it.
    fn for_a_call(&self, now: Instant) -> Failure {
        match (&self.why, self.again) {
            (NoStart::OverLimit(_), Again::At(again)) => Failure::Busy { retry_after_s: again.saturating_duration_since(now).as_secs().max(1) },
            (NoStart::OverLimit(why) | NoStart::Failed(why) | NoStart::NotMade(why) | NoStart::Broken(why), _) => Failure::Failed(format!("no sandbox can be started: {why}")),
        }
    }
}

/// How far the program of a version is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Program {
    /// Nobody has looked at it yet, or it failed.
    ToDo,
    /// It is made ready since this moment.
    InWork(Instant),
    Ready,
}

impl Program {
    /// Before the first sandbox. A program of a package needs nothing of its own: its host serves all sites.
    fn of(runtime: &Runtime) -> Program {
        match runtime {
            Runtime::FromTools { .. } => Program::Ready,
            Runtime::OfTheSite { .. } => Program::ToDo,
        }
    }
}

struct Entry {
    set: Arc<FunctionSet>,
    program: Program,
    id: String,
    logs: Arc<Logs>,
    ready: VecDeque<Spare>,
    /// When each start that runs began.
    starting: Vec<Instant>,
    /// Calls that wait for a sandbox. They have a place at the gate.
    wanted: usize,
    /// Calls that wait for the program. They have none.
    for_program: usize,
    stands_by: StandsBy,
    unasked: Unasked,
    recent: VecDeque<Instant>,
    last_call: Option<Instant>,
    trouble: Option<Trouble>,
    /// How long a start takes, as a moving mean.
    start_ms: u64,
    counts: Counts,
}

struct Ending {
    cell: Box<dyn Cell>,
    until: Instant,
}

type Key = (String, u64);

#[derive(Default)]
struct State {
    sets: BTreeMap<Key, Entry>,
    gates: BTreeMap<String, Arc<Gate>>,
    ending: Vec<Ending>,
    /// Sandboxes that serve a call now, by site.
    running: BTreeMap<String, usize>,
    /// Something changed that the keeper has not looked at: it does not sleep then.
    dirty: bool,
    stopped: bool,
}

impl State {
    /// One call of `site` runs no more.
    fn runs_no_more(&mut self, site: &str) {
        if let Some(count) = self.running.get_mut(site) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                self.running.remove(site);
            }
        }
    }

    fn alive(&self) -> usize {
        self.sets.values().map(|entry| entry.ready.len() + entry.starting.len()).sum::<usize>() + self.running.values().sum::<usize>() + self.ending.len()
    }
}

/// What the pools of all networks of a runner have, for the cap of the machine, and the one queue of the calls that wait for a sandbox.
#[derive(Debug, Default)]
pub struct Together(Mutex<Shares>);

#[derive(Debug, Default)]
struct Shares {
    next: u64,
    /// How many sandboxes the pools of each network had at their last look.
    alive: BTreeMap<u64, usize>,
    /// The calls that wait, by the number of their ticket: the lowest one came first.
    queue: BTreeMap<u64, Waiting>,
}

/// A call that waits for a sandbox.
#[derive(Clone, Debug)]
struct Waiting {
    /// The number of its pools.
    pools: u64,
    key: Key,
    /// No sandbox starts for it yet, so it needs a place on the machine. Its own pools write this at each look.
    needs_place: bool,
}

/// The place of a call in the queue. It is left when this is dropped, however the call ends.
struct Ticket<'a> {
    together: &'a Together,
    number: u64,
}

impl Drop for Ticket<'_> {
    fn drop(&mut self) {
        self.together.lock().queue.remove(&self.number);
    }
}

impl Together {
    fn lock(&self) -> MutexGuard<'_, Shares> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The number of new pools.
    fn join(&self) -> u64 {
        let mut shares = self.lock();
        shares.next += 1;
        let number = shares.next;
        shares.alive.insert(number, 0);
        number
    }

    /// The end of the queue, for a call of `key` in the pools `pools`.
    fn queue(&self, pools: u64, key: &Key) -> Ticket<'_> {
        let mut shares = self.lock();
        shares.next += 1;
        let number = shares.next;
        shares.queue.insert(number, Waiting { pools, key: key.clone(), needs_place: true });
        Ticket { together: self, number }
    }

    /// How many calls of `key` in the pools `pools` came before the one with `ticket`, or before a new one. A sandbox that is ready is for them first.
    fn before(&self, pools: u64, key: &Key, ticket: Option<&Ticket<'_>>) -> usize {
        let end = ticket.map_or(u64::MAX, |ticket| ticket.number);
        self.lock().queue.range(..end).filter(|(_, waiting)| waiting.pools == pools && waiting.key == *key).count()
    }
}

impl Shares {
    /// The sandboxes of the other pools.
    fn others(&self, own: u64) -> usize {
        self.alive.iter().filter(|(number, _)| **number != own).map(|(_, alive)| alive).sum()
    }

    /// Whether a call of other pools needs a place.
    fn others_wait(&self, own: u64) -> bool {
        self.queue.values().any(|waiting| waiting.pools != own && waiting.needs_place)
    }

    /// The calls of the pools `own` that need a place, the first one first, each with the number of calls of other pools that came before it and need one too.
    /// `covered` says how many calls of a version have a sandbox that is ready or starts, and `None` for a version that starts none now.
    fn need(&mut self, own: u64, covered: &dyn Fn(&Key) -> Option<usize>) -> Vec<(Key, usize)> {
        let mut seen: BTreeMap<Key, usize> = BTreeMap::new();
        let (mut before, mut found) = (0, Vec::new());
        for waiting in self.queue.values_mut() {
            if waiting.pools == own {
                let seen = seen.entry(waiting.key.clone()).or_default();
                waiting.needs_place = covered(&waiting.key).is_some_and(|covered| *seen >= covered);
                *seen += 1;
                if waiting.needs_place {
                    found.push((waiting.key.clone(), before));
                }
            } else if waiting.needs_place {
                before += 1;
            }
        }
        found
    }
}

/// The sandboxes of all sites of one network.
pub struct Pools {
    limits: PoolLimits,
    starter: Arc<dyn Start>,
    together: Arc<Together>,
    /// Which ones of [`Together`] these are.
    number: u64,
    state: Mutex<State>,
    changed: Condvar,
}

impl std::fmt::Debug for Pools {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(out, "Pools({} sandboxes)", self.lock().alive())
    }
}

fn millis(time: Duration) -> u64 {
    u64::try_from(time.as_millis()).unwrap_or(u64::MAX)
}

/// Whether the machine has room for sandboxes that nobody asked for yet: a tenth of its memory is free.
fn memory_is_free() -> bool {
    let Ok(text) = std::fs::read_to_string("/proc/meminfo") else { return true };
    let field = |name: &str| text.lines().find_map(|line| line.strip_prefix(name)?.split_whitespace().next()?.parse::<u64>().ok());
    match (field("MemTotal:"), field("MemAvailable:")) {
        (Some(total), Some(free)) => free >= total / 10,
        _ => true,
    }
}

impl Entry {
    fn new(set: Arc<FunctionSet>, id: String, logs: Arc<Logs>) -> Entry {
        let program = Program::of(&set.runtime);
        Entry {
            set,
            program,
            id,
            logs,
            ready: VecDeque::new(),
            starting: Vec::new(),
            wanted: 0,
            for_program: 0,
            stands_by: StandsBy::Yes,
            unasked: Unasked::new(Instant::now()),
            recent: VecDeque::new(),
            last_call: None,
            trouble: None,
            start_ms: 500,
            counts: Counts::default(),
        }
    }

    /// A sandbox goes that got no call. `ended` is how, when it was not ended here.
    fn went_unasked(&mut self, version: u64, worked: Duration, ended: Option<&Ended>) {
        self.unasked.worked = self.unasked.worked.saturating_add(worked);
        match ended {
            Some(Ended::ByItself(_)) => {
                self.unasked.ends = self.unasked.ends.saturating_add(1);
                if self.unasked.ends >= MOST_ENDS {
                    // Also for the calls that wait: they would start one after the other.
                    self.failed(version, NoStart::Failed(format!("{} sandboxes in a row ended by themselves before a call came", self.unasked.ends)), &START_AGAIN);
                }
            }
            Some(Ended::ByOthers(_)) | None => {}
        }
    }

    /// Whether sandboxes may go on to stand by after what the ones before did, and whether they may again.
    fn judge(&mut self, version: u64, now: Instant) {
        match self.stands_by {
            StandsBy::NotBefore(again) if again > now => return,
            StandsBy::NotBefore(_) => {
                self.stands_by = StandsBy::Yes;
                self.unasked = Unasked::new(now);
            }
            StandsBy::Yes if now.saturating_duration_since(self.unasked.since) > UNASKED_FOR => self.unasked = Unasked::new(now),
            StandsBy::Yes => {}
        }
        let worked = self.ready.iter().fold(self.unasked.worked, |sum, spare| sum.saturating_add(spare.worked));
        if self.unasked.ends >= MOST_ENDS {
            self.none_stands_by(version, now, &format!("{} sandboxes in a row ended by themselves before a call came", self.unasked.ends));
        } else if worked > UNASKED_MAY {
            self.none_stands_by(version, now, &format!("the processors worked {} ms for sandboxes that nobody called", millis(worked)));
        }
    }

    fn none_stands_by(&mut self, version: u64, now: Instant, why: &str) {
        self.stands_by = StandsBy::NotBefore(now + UNASKED_FOR);
        self.logs.line("function", &format!("v{version}: {why}: none stands by for an hour, and each call starts its own"));
    }

    /// How many sandboxes stand by when nobody waits.
    fn ahead(&self, now: Instant, most: usize) -> usize {
        match self.stands_by {
            StandsBy::Yes if self.set.live => {}
            StandsBy::Yes | StandsBy::NotBefore(_) => return 0,
        }
        let calls = self.recent.iter().filter(|at| now.duration_since(**at) < RECENT).count() as u64;
        // As many as are called for while two of them start, and one.
        let while_starting = (calls * self.start_ms * 2).div_ceil(millis(RECENT));
        usize::try_from(while_starting + 1).unwrap_or(usize::MAX).min(most.max(1))
    }

    /// A start that was decided at `planned` is over.
    fn started(&mut self, planned: Instant) {
        if let Some(at) = self.starting.iter().position(|began| *began == planned) {
            self.starting.swap_remove(at);
        }
    }

    fn troubled(&self, now: Instant) -> Option<&Trouble> {
        self.trouble.as_ref().filter(|trouble| trouble.holds(now))
    }

    /// How long a call may wait before it runs: `usual`, and for a program that is not ready yet as long as the function may run.
    fn patience(&self, usual: Duration, time_ms: u64) -> Duration {
        match self.program {
            Program::Ready => usual,
            Program::ToDo | Program::InWork(_) => usual.max(Duration::from_millis(time_ms)),
        }
    }

    /// Notes why there is no sandbox of `version`, and when the next try is; `pauses` are the seconds to it, by how many failed in a row.
    fn failed(&mut self, version: u64, why: NoStart, pauses: &[u64]) {
        self.counts.start_failed += 1;
        let in_a_row = self.trouble.as_ref().map_or(1, |trouble| trouble.in_a_row + 1);
        let (again, next) = match &why {
            NoStart::Failed(_) | NoStart::NotMade(_) => {
                let wait = pauses.get(in_a_row - 1).or(pauses.last()).copied().unwrap_or(1);
                (Again::At(Instant::now() + Duration::from_secs(wait)), format!("the next try is in {wait} seconds"))
            }
            NoStart::OverLimit(_) => (Again::At(Instant::now() + OVER_LIMIT_AGAIN), format!("the next try is in {} minutes", OVER_LIMIT_AGAIN.as_secs() / 60)),
            NoStart::Broken(_) => (Again::WhenChanged, "it is not tried again until the site has another one".to_string()),
        };
        self.logs.line("function", &format!("v{version}: there is no sandbox: {}; {next}", why.why()));
        self.trouble = Some(Trouble { why, again, in_a_row });
    }
}

impl Pools {
    /// Makes the pools and starts their keeper. `together` is the one of the machine.
    #[must_use]
    pub fn start(limits: PoolLimits, starter: Arc<dyn Start>, together: &Arc<Together>) -> Arc<Pools> {
        let pools = Arc::new(Pools { limits, starter, together: Arc::clone(together), number: together.join(), state: Mutex::new(State::default()), changed: Condvar::new() });
        let keeper = Arc::clone(&pools);
        crate::fault::begun("azrun", "the keeper of the sandboxes", thread::Builder::new().name("azrun-sandboxes".to_string()).spawn(move || crate::fault::again("azrun", "the keeper of the sandboxes", &|| keeper.lock().stopped, &mut || keeper.keep())));
        pools
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Lets go of the state and tells everybody who waits, the keeper too, that it is another one.
    fn tell(&self, mut state: MutexGuard<'_, State>) {
        state.dirty = true;
        drop(state);
        self.changed.notify_all();
    }

    /// Takes the functions of a version, or a change of them. The sandboxes that were made from other values are ended; calls that run go on.
    ///
    /// # Errors
    ///
    /// A sentence when there are too many versions.
    pub fn announce(&self, set: FunctionSet, logs: &Arc<Logs>) -> Result<Value, String> {
        let key = (set.site.clone(), set.version);
        let id = set.id();
        let mut dropped = Vec::new();
        let mut state = self.lock();
        let known = state.sets.get(&key).is_some_and(|entry| entry.id == id);
        if !known && !state.sets.contains_key(&key) {
            let here = state.sets.keys().filter(|(site, _)| *site == set.site).count();
            if here >= SETS_PER_SITE || state.sets.len() >= SETS {
                return Err(format!("{} has functions of {here} versions: stop one first", set.site));
            }
        }
        if set.live {
            for (_, entry) in state.sets.iter_mut().filter(|((site, version), _)| *site == set.site && *version != set.version) {
                if entry.set.live {
                    entry.set = Arc::new(FunctionSet { live: false, ..(*entry.set).clone() });
                }
            }
        }
        state.gates.entry(set.site.clone()).or_insert_with(|| Gate::new(self.limits.running_per_site));
        match state.sets.get_mut(&key) {
            Some(entry) if known => entry.set = Arc::new(set),
            Some(entry) => {
                logs.line("function", &format!("v{}: the functions, their secrets or the database changed: new sandboxes", set.version));
                dropped.extend(entry.ready.drain(..));
                if entry.set.runtime != set.runtime || entry.set.tree != set.tree {
                    entry.program = Program::of(&set.runtime);
                }
                entry.set = Arc::new(set);
                entry.id = id;
                entry.trouble = None;
                entry.stands_by = StandsBy::Yes;
                entry.unasked = Unasked::new(Instant::now());
            }
            None => {
                logs.line("function", &format!("v{}: {} server functions", set.version, set.functions.len()));
                state.sets.insert(key.clone(), Entry::new(Arc::new(set), id, Arc::clone(logs)));
            }
        }
        // Under the lock, so that the starter hears of two announcements in their order.
        let later = state.sets.get(&key).and_then(|entry| self.starter.announced(&entry.set));
        let view = state.sets.get(&key).map_or(Value::Null, |entry| view_of(&key, entry));
        self.tell(state);
        if let Some(work) = later {
            work();
        }
        Ok(view)
    }

    /// Ends the sandboxes that stand by for a version. A call that runs goes on to its end. Returns whether there was such a version.
    pub fn stop(&self, site: &str, version: u64) -> bool {
        let (removed, later) = {
            let mut state = self.lock();
            let removed = state.sets.remove(&(site.to_string(), version));
            if !state.sets.keys().any(|(have, _)| have == site) {
                state.gates.remove(site);
            }
            // Under the lock: the version may be announced again at the next moment, and that one has not ended.
            let later = removed.as_ref().and_then(|_| self.starter.over(site, version));
            self.tell(state);
            (removed, later)
        };
        if let Some(work) = later {
            work();
        }
        let Some(entry) = removed else { return false };
        entry.logs.line("function", &format!("v{version}: no page uses this version any more, its sandboxes are ended"));
        true
    }

    /// Ends every sandbox. No call is taken any more.
    pub fn shutdown(&self) {
        let (sets, ending) = {
            let mut state = self.lock();
            state.stopped = true;
            let mut shares = self.together.lock();
            shares.alive.remove(&self.number);
            shares.queue.retain(|_, waiting| waiting.pools != self.number);
            drop(shares);
            (std::mem::take(&mut state.sets), std::mem::take(&mut state.ending))
        };
        self.changed.notify_all();
        drop((sets, ending));
    }

    /// Runs one call to its end.
    ///
    /// # Errors
    ///
    /// [`Failure`].
    pub fn call(&self, call: &Call<'_>) -> Result<Done, Failure> {
        let key = (call.site.to_string(), call.version);
        let began = Instant::now();
        let (gate, patience) = {
            let mut state = self.lock();
            let gate = state.gates.get(call.site).map(Arc::clone).ok_or(Failure::Gone)?;
            let entry = state.sets.get_mut(&key).ok_or(Failure::Gone)?;
            let time_ms = entry.set.function(call.name).ok_or(Failure::Gone)?.time_ms;
            let patience = entry.patience(self.limits.queue_wait, time_ms);
            entry.counts.calls += 1;
            entry.last_call = Some(began);
            if entry.recent.len() >= RECENT_MOST {
                entry.recent.pop_front();
            }
            entry.recent.push_back(began);
            (gate, patience)
        };
        let result = self.call_at(&gate, &key, call, began, patience);
        let mut state = self.lock();
        if let Some(entry) = state.sets.get_mut(&key) {
            let counts = &mut entry.counts;
            match &result {
                Ok(done) => {
                    counts.ok += 1;
                    counts.cold += u64::from(done.cold);
                    counts.ran_ms += done.ran_ms;
                    counts.waited_ms += done.waited_ms;
                }
                Err(Failure::No(_)) => counts.no += 1,
                Err(Failure::Busy { .. }) => counts.busy += 1,
                Err(Failure::Timeout) => counts.timeout += 1,
                Err(_) => counts.failed += 1,
            }
        }
        result
    }

    fn call_at(&self, gate: &Arc<Gate>, key: &Key, call: &Call<'_>, began: Instant, patience: Duration) -> Result<Done, Failure> {
        let wait = patience.min(call.until.saturating_duration_since(began));
        let queue_until = began + wait;
        let mut waited = false;
        let (_place, (mut cell, set, logs, cold)) = loop {
            waited |= self.wait_for_program(key, queue_until)?;
            let place = gate.acquire(1, self.limits.queue, queue_until.saturating_duration_since(Instant::now())).map_err(|denied| match denied {
                Denied::QueueFull => Failure::Busy { retry_after_s: millis(self.limits.queue_wait).div_ceil(1000).max(1) },
                Denied::Waited => Failure::Busy { retry_after_s: 1 + (gate.waiting() / gate.total()) as u64 },
            })?;
            match self.take(key, queue_until) {
                Ok(taken) => break (place, taken),
                // The site has announced another one meanwhile. The place goes to the next call.
                Err(NotTaken::NoProgram) => drop(place),
                Err(NotTaken::Fails(failure)) => return Err(failure),
            }
        };
        let cold = cold || waited;
        let mut running = Running { pools: self, site: &key.0, counts: true };
        let Some(function) = set.function(call.name) else { return Err(Failure::Gone) };
        let started = Instant::now();
        let until = call.until.min(started + Duration::from_millis(function.time_ms));
        let result = run(cell.as_mut(), function, &set, call, until, &logs);
        let ran_ms = millis(started.elapsed());
        match &result {
            Ok(_) | Err(Failure::No(_)) => {
                // What the program registered for its end runs now, while the visitor has the answer already.
                let mut state = self.lock();
                if let Some(entry) = state.sets.get_mut(key) {
                    if std::mem::take(&mut entry.unasked.ends) >= MOST_ENDS {
                        // It was only about these ends.
                        entry.trouble = None;
                    }
                }
                if !state.stopped {
                    // Under one lock, so that nobody sees the sandbox twice.
                    running.counts = false;
                    state.runs_no_more(&key.0);
                    state.ending.push(Ending { cell, until: Instant::now() + END_GRACE });
                }
            }
            Err(_) => {
                cell.kill();
                drop(cell);
            }
        }
        drop(running);
        let waited_ms = millis(started.duration_since(began));
        let word = result.as_ref().map_or_else(Failure::word, |_| "ok");
        logs.line("function", &format!("{} v{}: {word}, {ran_ms} ms after {waited_ms} ms of waiting{}", call.name, call.version, if cold { ", started for it" } else { "" }));
        let (answer, body) = result?;
        Ok(Done { answer, body, cold, waited_ms, ran_ms })
    }

    /// Waits until the program of a version is ready, and says whether it had to.
    ///
    /// # Errors
    ///
    /// Why there is none; [`Failure::Busy`] when it takes too long, and at once when as many calls of the site wait for one as may wait at its gate.
    fn wait_for_program(&self, key: &Key, until: Instant) -> Result<bool, Failure> {
        let mut state = self.lock();
        let mut waits = false;
        loop {
            let now = Instant::now();
            if state.stopped {
                return Err(Failure::Gone);
            }
            let of_the_site: usize = state.sets.iter().filter(|((site, _), _)| *site == key.0).map(|(_, entry)| entry.for_program).sum();
            let Some(entry) = state.sets.get_mut(key) else { return Err(Failure::Gone) };
            let trouble = || entry.troubled(now).map(|trouble| trouble.for_a_call(now));
            let too_many = !waits && of_the_site >= self.limits.queue;
            let busy = || (too_many || until <= now).then_some(Failure::Busy { retry_after_s: PROGRAM_AGAIN_S });
            let result = match entry.program {
                Program::Ready => Some(Ok(waits)),
                Program::InWork(_) => busy().map(Err),
                Program::ToDo => trouble().or_else(busy).map(Err),
            };
            if let Some(result) = result {
                if waits {
                    entry.for_program = entry.for_program.saturating_sub(1);
                }
                return result;
            }
            if !waits {
                waits = true;
                entry.for_program += 1;
                state.dirty = true;
                self.changed.notify_all();
            }
            state = self.changed.wait_timeout(state, until.saturating_duration_since(now)).unwrap_or_else(PoisonError::into_inner).0;
        }
    }

    /// A sandbox that is ready, or the one that is ready next.
    fn take(&self, key: &Key, until: Instant) -> Result<Taken, NotTaken> {
        let mut state = self.lock();
        let mut ticket: Option<Ticket<'_>> = None;
        loop {
            let now = Instant::now();
            if state.stopped {
                return Err(NotTaken::Fails(Failure::Gone));
            }
            // A version whose entry went while this call waited took the count of the ones that wait with it.
            let Some(entry) = state.sets.get_mut(key) else { return Err(NotTaken::Fails(Failure::Gone)) };
            let mut found = None;
            while entry.ready.len() > self.together.before(self.number, key, ticket.as_ref()) {
                let Some(mut spare) = entry.ready.pop_front() else { break };
                // One that ended while it stood by has not seen a call: the next one is taken.
                match spare.cell.ended() {
                    None => {
                        found = Some(spare.cell);
                        break;
                    }
                    Some(ended) => {
                        entry.logs.line("function", &format!("v{}: a sandbox that stood by ended: {}", key.1, ended.how()));
                        entry.went_unasked(key.1, spare.worked, Some(&ended));
                    }
                }
            }
            if let Some(cell) = found {
                if ticket.is_some() {
                    entry.wanted = entry.wanted.saturating_sub(1);
                }
                let taken = (cell, Arc::clone(&entry.set), Arc::clone(&entry.logs), ticket.is_some());
                // Before the others are woken: the next one looks who is before it.
                drop(ticket);
                *state.running.entry(key.0.clone()).or_default() += 1;
                self.tell(state);
                return Ok(taken);
            }
            let trouble = if entry.starting.is_empty() { entry.troubled(now).map(|trouble| trouble.for_a_call(now)) } else { None };
            let left = until.saturating_duration_since(now);
            let no = match entry.program {
                Program::ToDo | Program::InWork(_) => Some(NotTaken::NoProgram),
                Program::Ready if left.is_zero() => Some(NotTaken::Fails(trouble.unwrap_or(Failure::Busy { retry_after_s: entry.start_ms.div_ceil(1000).max(1) }))),
                Program::Ready => trouble.map(NotTaken::Fails),
            };
            if let Some(no) = no {
                if ticket.is_some() {
                    entry.wanted = entry.wanted.saturating_sub(1);
                }
                drop(ticket);
                self.tell(state);
                return Err(no);
            }
            if ticket.is_none() {
                ticket = Some(self.together.queue(self.number, key));
                entry.wanted += 1;
                state.dirty = true;
                self.changed.notify_all();
            }
            state = self.changed.wait_timeout(state, left).unwrap_or_else(PoisonError::into_inner).0;
        }
    }

    /// The keeper: starts, replaces and ends sandboxes until the pools are shut down.
    fn keep(self: &Arc<Pools>) {
        loop {
            let mut gone: Vec<Box<dyn Cell>> = Vec::new();
            let mut starts = Vec::new();
            let programs;
            {
                let mut state = self.lock();
                if state.stopped {
                    return;
                }
                state.dirty = false;
                let now = Instant::now();
                self.tidy(&mut state, now, &mut gone);
                programs = to_make_ready(&mut state, now);
                self.plan(&mut state, now, &mut starts, &mut gone);
            }
            // A process is ended outside of the lock.
            drop(gone);
            for (key, set, _, planned) in programs {
                let pools = Arc::clone(self);
                let back = key.clone();
                if thread::Builder::new().name("azrun-sandbox-program".to_string()).spawn(move || pools.make_ready(&key, &set, planned)).is_err() {
                    if let Some(entry) = self.lock().sets.get_mut(&back) {
                        entry.program = Program::ToDo;
                    }
                }
            }
            for (key, set, logs, planned) in starts {
                let pools = Arc::clone(self);
                let back = key.clone();
                if thread::Builder::new().name("azrun-sandbox-start".to_string()).spawn(move || pools.start_one(&key, &set, &logs, planned)).is_err() {
                    if let Some(entry) = self.lock().sets.get_mut(&back) {
                        entry.started(planned);
                    }
                }
            }
            let state = self.lock();
            if state.stopped {
                return;
            }
            if state.dirty {
                continue;
            }
            // The place that a waiting call gets may become free in the pools of another network, which do not wake this keeper.
            let is_waited_for = state.sets.values().any(|entry| entry.wanted > 0);
            let soon = if state.ending.is_empty() && !is_waited_for { Duration::from_millis(500) } else { Duration::from_millis(20) };
            let _ = self.changed.wait_timeout(state, soon).unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// Ends what has run its time: programs after their answer, and sandboxes that stood by for an hour.
    #[allow(clippy::unused_self)]
    fn tidy(&self, state: &mut State, now: Instant, gone: &mut Vec<Box<dyn Cell>>) {
        let mut at = 0;
        while at < state.ending.len() {
            if state.ending[at].until <= now || state.ending[at].cell.ended().is_some() {
                gone.push(state.ending.swap_remove(at).cell);
            } else {
                at += 1;
            }
        }
        for ((_, version), entry) in &mut state.sets {
            let mut at = 0;
            while at < entry.ready.len() {
                let look = entry.ready[at].look(now);
                let mut ended = None;
                match look {
                    Look::Rests => {
                        at += 1;
                        continue;
                    }
                    // A call takes it this moment.
                    Look::NotMeasured if entry.wanted > 0 => {
                        at += 1;
                        continue;
                    }
                    Look::IsOld => {}
                    Look::Ended(how) => {
                        entry.logs.line("function", &format!("v{version}: a sandbox that stood by ended: {}", how.how()));
                        ended = Some(how);
                    }
                    Look::Computed(time) => entry.none_stands_by(*version, now, &format!("a sandbox computed for {} ms while nobody called it, and was ended", millis(time))),
                    Look::NotMeasured => entry.none_stands_by(*version, now, "the server cannot measure what a sandbox computes, and ended it"),
                }
                if let Some(spare) = entry.ready.remove(at) {
                    entry.went_unasked(*version, spare.worked, ended.as_ref());
                    gone.push(spare.cell);
                }
            }
            entry.judge(*version, now);
            while entry.recent.front().is_some_and(|at| now.duration_since(*at) >= RECENT) {
                entry.recent.pop_front();
            }
        }
    }

    /// Which sandboxes are started now, within what the pools of the other networks leave of the machine.
    fn plan(&self, state: &mut State, now: Instant, starts: &mut Vec<Planned>, gone: &mut Vec<Box<dyn Cell>>) {
        // Held until the starts are counted, so that two networks do not both take the last place. Nobody who has this lock takes the one of a state.
        let mut shares = self.together.lock();
        self.plan_beside(&mut shares, state, now, starts, gone);
        // Who has a sandbox that starts now needs no place any more, and the others read it here.
        let _still = shares.need(self.number, &|key| covered(state, key, now));
        shares.alive.insert(self.number, state.alive());
    }

    /// First for the calls that wait, in the order they came, then ahead for the versions that were called last.
    fn plan_beside(&self, shares: &mut Shares, state: &mut State, now: Instant, starts: &mut Vec<Planned>, gone: &mut Vec<Box<dyn Cell>>) {
        let (others, others_wait) = (shares.others(self.number), shares.others_wait(self.number));
        let mut starting = state.sets.values().flat_map(|entry| &entry.starting).filter(|began| now.duration_since(**began) < BUSY_START).count();
        let mut alive = state.alive() + others;
        let mut order: Vec<(Option<Instant>, Key)> = state.sets.iter().map(|(key, entry)| (entry.last_call, key.clone())).collect();
        order.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        if others_wait && alive >= self.limits.sandboxes {
            // It still counts here: the place is for the other network.
            let _made = make_room(state, &order, gone);
        }
        let mut start = |state: &mut State, key: &Key| {
            if let Some(entry) = state.sets.get_mut(key) {
                entry.starting.push(now);
                starts.push((key.clone(), Arc::clone(&entry.set), Arc::clone(&entry.logs), now));
            }
        };
        let need = shares.need(self.number, &|key| covered(state, key, now));
        for (key, before) in &need {
            if starting >= self.limits.starts_at_once {
                return;
            }
            // The free places are for the calls of other networks that came before this one.
            while alive + before >= self.limits.sandboxes {
                if !make_room(state, &order, gone) {
                    return;
                }
                alive -= 1;
            }
            start(state, key);
            starting += 1;
            alive += 1;
        }
        if others_wait || !memory_is_free() {
            return;
        }
        // One for each version in turn, so that none takes every start.
        loop {
            let mut any = false;
            for (_, key) in &order {
                if starting >= self.limits.starts_at_once || alive >= self.limits.sandboxes {
                    return;
                }
                let is_short = state.sets.get(key).is_some_and(|entry| entry.ready.len() + entry.starting.len() < entry.wanted + entry.ahead(now, self.limits.ahead) && entry.troubled(now).is_none() && entry.program == Program::Ready);
                if is_short {
                    start(state, key);
                    starting += 1;
                    alive += 1;
                    any = true;
                }
            }
            if !any {
                return;
            }
        }
    }

    /// Makes the program of a version ready and lets its calls go on.
    fn make_ready(&self, key: &Key, set: &Arc<FunctionSet>, planned: Instant) {
        let made = azlin_contain::on_this_thread(|| self.starter.make_ready(set)).unwrap_or_else(|fault| Err(NoStart::Failed(format!("azrun has a fault at {}", crate::fault::place(&fault)))));
        let mut state = self.lock();
        // Another program may have been announced meanwhile, and that one is in work since another moment.
        if let Some(entry) = state.sets.get_mut(key).filter(|entry| entry.program == Program::InWork(planned)) {
            match made {
                // Trouble of before stays until a sandbox has started: a program whose host never starts gets longer pauses this way.
                Ok(()) => entry.program = Program::Ready,
                Err(why) => {
                    entry.program = Program::ToDo;
                    entry.failed(key.1, why, &PROGRAM_TRIES);
                }
            }
        }
        self.tell(state);
    }

    /// Starts one sandbox and puts it where the calls find it.
    fn start_one(&self, key: &Key, set: &Arc<FunctionSet>, logs: &Arc<Logs>, planned: Instant) {
        let began = Instant::now();
        // The milliseconds that the processors worked for it, as far as it was looked at: also for one that ends before it is ready.
        let worked = AtomicU64::new(0);
        let start = || self.starter.start(set, logs).and_then(|mut cell| match prepare(cell.as_mut(), set, logs, Instant::now() + self.limits.start_wait, &worked) {
            Ok(()) => Ok(cell),
            Err(why) => {
                let how = last_word(cell.as_mut());
                cell.kill();
                Err(NoStart::Failed(format!("{why}{how}")))
            }
        });
        // A fault counts as a start that failed, so the next one comes after a pause.
        let made = azlin_contain::on_this_thread(start).unwrap_or_else(|fault| Err(NoStart::Failed(format!("azrun has a fault at {}", crate::fault::place(&fault)))));
        let took = millis(began.elapsed());
        let worked = Duration::from_millis(worked.load(Ordering::SeqCst));
        let id = set.id();
        let mut left_over = None;
        let mut state = self.lock();
        let stopped = state.stopped;
        if let Some(entry) = state.sets.get_mut(key) {
            entry.started(planned);
            match made {
                // The values changed while it started: this one was made from the old ones.
                Ok(cell) if stopped || entry.id != id => left_over = Some(cell),
                Ok(cell) => {
                    entry.start_ms = (entry.start_ms * 3 + took) / 4;
                    if entry.unasked.ends < MOST_ENDS {
                        entry.trouble = None;
                    }
                    entry.counts.started += 1;
                    entry.ready.push_back(Spare::new(cell, worked));
                }
                // The new one has not failed.
                Err(_) if stopped || entry.id != id => {}
                // Several starts wait for one host. The first of them has said that it did not come, and the program is made again.
                Err(NoStart::NotMade(_)) if entry.program != Program::Ready => {}
                Err(why) => {
                    entry.unasked.worked = entry.unasked.worked.saturating_add(worked);
                    let pauses: &[u64] = match why {
                        NoStart::NotMade(_) => {
                            entry.program = Program::ToDo;
                            &PROGRAM_TRIES
                        }
                        NoStart::Failed(_) | NoStart::OverLimit(_) | NoStart::Broken(_) => &START_AGAIN,
                    };
                    entry.failed(key.1, why, pauses);
                }
            }
        } else if let Ok(cell) = made {
            left_over = Some(cell);
        }
        self.tell(state);
        drop(left_over);
    }

    /// What the pools do, for the state of the runner: by site, a list of versions.
    #[must_use]
    pub fn view(&self, only: Option<&str>) -> Value {
        let state = self.lock();
        let mut sites = serde_json::Map::new();
        for (key, entry) in state.sets.iter().filter(|((site, _), _)| only.is_none_or(|only| only == site)) {
            let list = sites.entry(key.0.clone()).or_insert_with(|| json!({ "running": state.running.get(&key.0).copied().unwrap_or(0), "versions": [] }));
            if let Some(versions) = list["versions"].as_array_mut() {
                versions.push(view_of(key, entry));
            }
        }
        json!({ "most": self.limits.sandboxes, "alive": state.alive(), "sites": sites })
    }
}

/// A start that was decided: for whom, with what, and when.
type Planned = (Key, Arc<FunctionSet>, Arc<Logs>, Instant);
type Taken = (Box<dyn Cell>, Arc<FunctionSet>, Arc<Logs>, bool);

/// Why a call has no sandbox.
enum NotTaken {
    /// The version has another program since the call came, which is not ready.
    NoProgram,
    Fails(Failure),
}

/// The programs that are made ready from now on: of the live versions, and of the ones that somebody calls. The one that was called last comes first. How
/// many are in work at the same moment is for [`Start::make_ready`] to say.
fn to_make_ready(state: &mut State, now: Instant) -> Vec<Planned> {
    let mut list: Vec<(&Key, &mut Entry)> = state.sets.iter_mut().filter(|(_, entry)| entry.program == Program::ToDo && (entry.set.live || entry.for_program > 0) && entry.troubled(now).is_none()).collect();
    list.sort_by(|a, b| b.1.last_call.cmp(&a.1.last_call));
    list.into_iter()
        .map(|(key, entry)| {
            entry.program = Program::InWork(now);
            (key.clone(), Arc::clone(&entry.set), Arc::clone(&entry.logs), now)
        })
        .collect()
}

/// Counts a call that runs until it is dropped, whatever happens in between.
struct Running<'a> {
    pools: &'a Pools,
    site: &'a str,
    /// Whether the call is still in the count.
    counts: bool,
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        let mut state = self.pools.lock();
        if self.counts {
            state.runs_no_more(self.site);
        }
        self.pools.tell(state);
    }
}

/// How many calls of a version have a sandbox that is ready or starts. `None` for a version that starts none now: it is not there, its code did not load a moment ago,
/// or its program is not compiled yet.
fn covered(state: &State, key: &Key, now: Instant) -> Option<usize> {
    state.sets.get(key).filter(|entry| entry.troubled(now).is_none() && entry.program == Program::Ready).map(|entry| entry.ready.len() + entry.starting.len())
}

/// Ends one sandbox that stands by for a version nobody waits for: of the one that was called the longest time ago.
fn make_room(state: &mut State, order: &[(Option<Instant>, Key)], gone: &mut Vec<Box<dyn Cell>>) -> bool {
    for (_, key) in order.iter().rev() {
        let Some(entry) = state.sets.get_mut(key).filter(|entry| entry.wanted == 0) else { continue };
        if let Some(spare) = entry.ready.pop_back() {
            entry.went_unasked(key.1, spare.worked, None);
            gone.push(spare.cell);
            return true;
        }
    }
    false
}

fn view_of(key: &Key, entry: &Entry) -> Value {
    let counts = &entry.counts;
    let mut value = json!({
        "version": key.1, "live": entry.set.live, "functions": entry.set.functions.len(),
        "ready": entry.ready.len(), "starting": entry.starting.len(), "waiting": entry.wanted + entry.for_program, "start_ms": entry.start_ms,
        "calls": counts.calls, "ok": counts.ok, "no": counts.no, "failed": counts.failed, "timeout": counts.timeout, "busy": counts.busy, "cold": counts.cold,
        "started": counts.started, "start_failed": counts.start_failed, "ran_ms": counts.ran_ms, "waited_ms": counts.waited_ms,
        "unasked_ms": millis(entry.ready.iter().fold(entry.unasked.worked, |sum, spare| sum.saturating_add(spare.worked))),
    });
    if let Some(trouble) = &entry.trouble {
        value["trouble"] = json!(trouble.why.why());
    }
    value
}

/// Gives a new program what it needs and waits until it is ready. `worked` gets the milliseconds that the processors worked for it meanwhile.
fn prepare(cell: &mut dyn Cell, set: &FunctionSet, logs: &Logs, until: Instant, worked: &AtomicU64) -> Result<(), String> {
    let init = set.init()?;
    let secrets = set.secret_values();
    let measure = |cell: &dyn Cell| match cell.spent() {
        Spent::Known(time) => worked.store(millis(time), Ordering::SeqCst),
        // What it had at the look before stays.
        Spent::Gone | Spent::NotKnown => {}
    };
    let result = {
        let cell: &dyn Cell = cell;
        // What the program prints is read byte by byte, and the system is not asked for each byte.
        let mut looked: Option<Instant> = None;
        let mut look = || {
            if looked.is_none_or(|at| at.elapsed() >= LOOK_EVERY) {
                measure(cell);
                looked = Some(Instant::now());
            }
            false
        };
        let mut way = Patient { stream: cell.stream(), until, look: &mut look };
        frame::write(&mut way, Kind::Init, &init).map_err(Broken::from).map_err(|broken| (broken, Vec::new())).and_then(|()| frame::read_ready(&mut way))
    };
    measure(&*cell);
    let (noise, result) = match result {
        Ok(noise) => (noise, Ok(())),
        Err((Broken::Time, noise)) => (noise, Err("its program was not ready in time".to_string())),
        Err((broken, noise)) => (noise, Err(broken.to_string())),
    };
    for line in String::from_utf8_lossy(&noise).lines().filter(|line| !line.trim().is_empty()).take(100) {
        logs.line("function", &redact(line, &secrets));
    }
    if result.is_ok() {
        cell.settled();
    }
    result
}

/// A stream that waits until a moment, and looks at something in between: `look` gives true when the program has to end now.
struct Patient<'a> {
    stream: &'a UnixStream,
    until: Instant,
    look: &'a mut dyn FnMut() -> bool,
}

/// The mark of an end by `look`.
const LOOKED: &str = "over its memory";

impl Patient<'_> {
    fn turn(&mut self) -> io::Result<Duration> {
        let left = self.until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        if (self.look)() {
            return Err(io::Error::other(LOOKED));
        }
        Ok(left.min(LOOK_EVERY))
    }
}

fn again(error: &io::Error) -> bool {
    matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted)
}

impl Read for Patient<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        loop {
            let turn = self.turn()?;
            self.stream.set_read_timeout(Some(turn))?;
            let mut stream = self.stream;
            match stream.read(buffer) {
                Err(error) if again(&error) => {}
                other => return other,
            }
        }
    }
}

impl Write for Patient<'_> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        loop {
            let turn = self.turn()?;
            self.stream.set_write_timeout(Some(turn))?;
            let mut stream = self.stream;
            match stream.write(buffer) {
                Err(error) if again(&error) => {}
                other => return other,
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// How a sandbox ended whose stream broke, in brackets; empty when it has not. The word of its host comes a moment after the end of the stream.
fn last_word(cell: &mut dyn Cell) -> String {
    let until = Instant::now() + LAST_WORD;
    loop {
        if let Some(ended) = cell.ended() {
            return format!(" ({})", ended.how());
        }
        if Instant::now() >= until {
            return String::new();
        }
        thread::sleep(Duration::from_millis(5));
    }
}

/// Gives the call to the program and waits for its answer: the JSON, and the raw body for a webhook.
fn run(cell: &mut dyn Cell, function: &Function, set: &FunctionSet, call: &Call<'_>, until: Instant, logs: &Logs) -> Result<(Value, Vec<u8>), Failure> {
    let secrets = set.secret_values();
    cell.grant(function).map_err(|why| Failure::Failed(format!("the sandbox could not be made ready for {}: {why}", function.name)))?;
    let mut request = json!({ "name": function.name, "input": call.input, "identity": call.identity, "time_ms": millis(until.saturating_duration_since(Instant::now())), "memory_bytes": function.memory_bytes });
    if let Some((headers, _)) = call.hook {
        request["hook"] = json!({ "headers": headers });
    }
    match &set.runtime {
        // PHP has all its variables from its start.
        Runtime::FromTools { .. } => {}
        // The variables of this one function, and of no other: the sandbox has its only call now.
        Runtime::OfTheSite { .. } => {
            let env: serde_json::Map<String, Value> = set.variables_of(function).map_err(Failure::Failed)?.into_iter().map(|(name, value)| (name, json!(value))).collect();
            request["env"] = Value::Object(env);
        }
    }
    let most_kib = function.memory_bytes / 1024;
    let mut over = false;
    let result = {
        let cell: &dyn Cell = cell;
        let mut look = || {
            over = cell.grown_kib().is_some_and(|kib| kib > most_kib);
            over
        };
        let mut way = Patient { stream: cell.stream(), until, look: &mut look };
        converse(&mut way, &request.to_string(), call.hook.map(|(_, body)| body), function)
    };
    let wrong = |text: &str| -> Failure {
        let text = redact(text, &secrets);
        logs.line("function", &format!("{}: {text}", function.name));
        Failure::Failed(text)
    };
    match result {
        Ok(Frames { first, body }) => match first.kind {
            Kind::Answer => {
                let has = |bytes: &[u8]| secrets.iter().any(|secret| secret.len() >= MIN_SECRET_BYTES && contains(bytes, secret.as_bytes()));
                if has(&first.body) || has(&body) {
                    logs.line("function", &format!("{}: the answer held the value of a secret and was not given out", function.name));
                    return Err(Failure::Secret);
                }
                match serde_json::from_slice::<Value>(&first.body) {
                    Ok(answer) if answer.is_object() => Ok((answer, body)),
                    _ => Err(wrong("the answer is no JSON object")),
                }
            }
            Kind::No => {
                let text = serde_json::from_slice::<Value>(&first.body).ok().and_then(|value| value.get("message").and_then(Value::as_str).map(str::to_string)).unwrap_or_default();
                Err(Failure::No(redact(&text.chars().filter(|c| !c.is_control()).take(500).collect::<String>(), &secrets)))
            }
            _ => {
                let value = serde_json::from_slice::<Value>(&first.body).unwrap_or(Value::Null);
                let text = |key: &str| value.get(key).and_then(Value::as_str).unwrap_or_default().chars().take(2000).collect::<String>();
                Err(wrong(&format!("{} {}", text("message"), text("where"))))
            }
        },
        Err(Broken::Time) => Err(Failure::Timeout),
        Err(Broken::TooLarge(_)) => Err(Failure::TooLarge),
        Err(_) if over => Err(Failure::Memory),
        Err(broken) => {
            let how = last_word(cell);
            Err(wrong(&format!("{broken}{how}")))
        }
    }
}

struct Frames {
    first: Frame,
    body: Vec<u8>,
}

fn converse(way: &mut Patient<'_>, request: &str, hook: Option<&[u8]>, function: &Function) -> Result<Frames, Broken> {
    frame::write(way, Kind::Call, request.as_bytes())?;
    if let Some(body) = hook {
        frame::write(way, Kind::Body, body)?;
    }
    let first = frame::read(way, function.output_bytes.min(MOST_JSON))?;
    match first.kind {
        Kind::Answer if hook.is_some() => {
            let second = frame::read(way, function.output_bytes)?;
            if second.kind == Kind::Body { Ok(Frames { first, body: second.body }) } else { Err(Broken::Garbage) }
        }
        Kind::Answer | Kind::No | Kind::Error => Ok(Frames { first, body: Vec::new() }),
        _ => Err(Broken::Garbage),
    }
}

fn contains(bytes: &[u8], part: &[u8]) -> bool {
    !part.is_empty() && bytes.windows(part.len()).any(|window| window == part)
}

#[cfg(test)]
#[path = "pool_test.rs"]
mod tests;
