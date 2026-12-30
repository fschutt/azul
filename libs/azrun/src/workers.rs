//! The workers of an app: more processes of the same version, for the requests that come at the same moment. PHP makes one page at a time, so
//! an app with one process makes its pages one after the other however many processors the server has.
//!
//! The first process is the one of the [`Instance`]; it is always there, and its supervisor looks after the others ([`Instance::tend`]).
//! When requests have waited for a moment, one more worker starts, as long as there are processors and memory for it: it makes the front page
//! once before it takes a request, so no visitor waits for its first page. A worker that had nothing to do for some minutes ends. A worker
//! that ends for any reason is not started again; the queue asks for the next one.
//!
//! The apps of a server share the memory of the service. Each keeps its first process, whatever the others do: when there is no room for one that
//! starts, or for the second process of an app whose visitors wait, the app with the most workers gives one back ([`Crews`]). It gives one back
//! too when the memory of the server runs low.
//!
//! Only an app whose data is safe with several processes gets workers ([`crate::phpwire::may_have_workers`]): one that says so and whose database is
//! behind the relay. An app on a SQLite file keeps one process, because the engine has no file locks. Every worker belongs to one version of one site and
//! runs in the sandbox, with the memory limit, of its first process. A version with workers has a gate of its own: who waits for the live version
//! starts no process of a preview.

use std::{
    fmt,
    io::{self, Read, Write},
    net::TcpStream,
    process::ExitStatus,
    sync::{atomic::Ordering, Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak},
    thread,
    time::{Duration, Instant},
};

use crate::{
    callers::Callers,
    cap::End,
    child::{self, Spawned},
    http,
    instance::Instance,
    phpwire, room,
};

/// How long requests wait before one more worker starts.
const WAITED: Duration = Duration::from_millis(300);
/// The time after a worker that did not come up, before the next one is tried.
const AFTER_A_FAILURE: Duration = Duration::from_secs(60);
/// The MiB that the first process of an app should find free, and how long it waits for them.
const FIRST_MIB: u64 = 768;
const ROOM_WITHIN: Duration = Duration::from_secs(15);
/// The first process in the list of who works.
const FIRST: u64 = 0;
/// How often a worker that makes its first page looks whether it has to end.
const LOOK: Duration = Duration::from_millis(250);

/// Why a worker ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    NothingToDo,
    /// The first process has a larger cache of compiled files now.
    LargerCache,
    AnotherAppNeedsMemory,
    /// The server, or the service of the apps, has hardly any memory left.
    ServerMemory,
    /// All processes of the site hold more than they may.
    SiteMemory,
    /// This process holds more than `memory_mb`.
    OwnMemory { held_mib: u64, limit_mib: u64 },
    RequestOverTime,
    /// It refused the connection of a request.
    NoConnection,
    VersionStops,
    /// The process ended without being told to: by itself, or the system ended it.
    Ended(End),
    NeverHealthy,
    /// There was no process: the engine could not be started.
    NotStarted,
    /// The runner itself has a fault, and it ended the thread of this process.
    Fault,
}

impl Why {
    /// Whether the next worker is tried after a while only. A worker that worked and ended by itself is replaced at once.
    fn is_no_start(self, was_ready: bool) -> bool {
        match self {
            // Where there is no memory for it, the next one is no better off.
            Why::NeverHealthy | Why::NotStarted | Why::Fault | Why::Ended(End::AppCap { .. } | End::FunctionsCap { .. } | End::AllAppsCap { .. } | End::ServerMemory) => true,
            Why::Ended(End::OwnCap { .. } | End::Status(_) | End::NotKnown | End::CauseNotRead(_)) => !was_ready,
            Why::NothingToDo | Why::LargerCache | Why::AnotherAppNeedsMemory | Why::ServerMemory | Why::SiteMemory | Why::OwnMemory { .. } | Why::RequestOverTime | Why::NoConnection | Why::VersionStops => false,
        }
    }
}

impl fmt::Display for Why {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Why::NothingToDo => f.write_str("it had nothing to do"),
            Why::LargerCache => f.write_str("it gets a larger cache of compiled files"),
            Why::AnotherAppNeedsMemory => f.write_str("another app needs its memory"),
            Why::ServerMemory => f.write_str("the memory of the server runs low"),
            Why::SiteMemory => f.write_str("the processes of the site hold more than they may"),
            Why::OwnMemory { held_mib, limit_mib } => write!(f, "it held {held_mib} MiB and the limit is {limit_mib}"),
            Why::RequestOverTime => f.write_str("a request ran over its time"),
            Why::NoConnection => f.write_str("it takes no connection"),
            Why::VersionStops => f.write_str("the version stops"),
            Why::Ended(how @ (End::OwnCap { .. } | End::AppCap { .. } | End::FunctionsCap { .. } | End::AllAppsCap { .. } | End::ServerMemory)) => fmt::Display::fmt(how, f),
            Why::Ended(how @ (End::Status(_) | End::NotKnown | End::CauseNotRead(_))) => write!(f, "the process ended on its own ({how})"),
            Why::NeverHealthy => f.write_str("it did not get healthy"),
            Why::NotStarted => f.write_str("the engine cannot be started"),
            Why::Fault => f.write_str("azrun has a fault"),
        }
    }
}

/// When a worker ends that was told to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum When {
    AfterItsAnswer,
    AtOnce,
}

/// What came of asking the apps for a worker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum GivesBack {
    /// One ends when it has answered.
    One,
    /// One is ending already.
    OnTheWay,
    /// No app has more than was asked for.
    Nobody,
}

/// What became of the workers of a version that ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum Closed {
    All,
    /// So many are there still, although their time is over.
    Left(usize),
}

/// The processes of one app, and who of them works.
#[derive(Debug, Default)]
pub struct Workers {
    team: Mutex<Team>,
    changed: Condvar,
}

#[derive(Debug, Default)]
struct Team {
    first_works: bool,
    list: Vec<Worker>,
    next: u64,
    /// No worker starts before this moment.
    not_before: Option<Instant>,
    /// Since when requests wait.
    waited_since: Option<Instant>,
    /// The requests that have their place at the gate and wait for a process: the gate has more places than there are processes when the app
    /// allows several requests at the same moment.
    in_need: usize,
    closed: bool,
}

#[derive(Debug)]
struct Worker {
    id: u64,
    port: u16,
    /// The MiB of its cache of compiled files.
    cache_mb: u64,
    pid: Option<u32>,
    ready: bool,
    /// It was ready once.
    came_up: bool,
    works: bool,
    rested_since: Instant,
    /// It takes no more requests and ends.
    leaves: Option<(Why, When)>,
}

impl Worker {
    /// Tells the worker to end. Once it has to end at once, nothing puts that off.
    fn leave(&mut self, why: Why, when: When) {
        if self.leaves.is_none_or(|(_, before)| before < when) {
            self.leaves = Some((why, when));
        }
    }
}

/// The process that makes a page now. It is free for the next request when this is dropped.
#[derive(Debug)]
pub struct Hold {
    workers: Arc<Workers>,
    id: u64,
    port: u16,
}

impl Hold {
    #[must_use]
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Whether this is the first process of the app.
    #[must_use]
    pub fn is_first(&self) -> bool {
        self.id == FIRST
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        let mut team = self.workers.lock();
        if self.id == FIRST {
            team.first_works = false;
        } else if let Some(worker) = team.list.iter_mut().find(|worker| worker.id == self.id) {
            worker.works = false;
            worker.rested_since = Instant::now();
        }
        drop(team);
        self.workers.changed.notify_all();
    }
}

/// The workers of all apps of a runner.
#[derive(Debug, Default)]
pub struct Crews {
    all: Mutex<Vec<Weak<Workers>>>,
    processors: room::Processors,
}

impl Crews {
    /// One more app; one that is gone is forgotten.
    pub fn join(&self, workers: &Arc<Workers>) {
        let mut all = self.all.lock().unwrap_or_else(PoisonError::into_inner);
        all.retain(|one| one.strong_count() > 0);
        all.push(Arc::downgrade(workers));
    }

    fn any_leaves(&self) -> bool {
        self.all.lock().unwrap_or_else(PoisonError::into_inner).iter().filter_map(Weak::upgrade).any(|one| one.lock().list.iter().any(|worker| worker.leaves.is_some()))
    }

    /// The app with the most workers gives one back, when it has more than `more_than`.
    pub fn give_back(&self, more_than: usize, why: Why) -> GivesBack {
        let all: Vec<Arc<Workers>> = self.all.lock().unwrap_or_else(PoisonError::into_inner).iter().filter_map(Weak::upgrade).collect();
        all.into_iter().map(|one| (one.count(), one)).filter(|(count, _)| *count > more_than).max_by_key(|(count, _)| *count).map_or_else(|| if self.any_leaves() { GivesBack::OnTheWay } else { GivesBack::Nobody }, |(_, one)| one.let_one_go(why))
    }
}

impl Workers {
    /// The workers that stay.
    fn count(&self) -> usize {
        self.lock().list.iter().filter(|worker| worker.leaves.is_none()).count()
    }

    /// The worker that came last ends when it has answered.
    fn let_one_go(&self, why: Why) -> GivesBack {
        let mut team = self.lock();
        if team.list.iter().any(|worker| worker.leaves.is_some()) {
            return GivesBack::OnTheWay;
        }
        let Some(last) = team.list.last_mut() else { return GivesBack::Nobody };
        last.leave(why, When::AfterItsAnswer);
        team.not_before = Some(Instant::now() + AFTER_A_FAILURE);
        drop(team);
        self.changed.notify_all();
        GivesBack::One
    }

    fn lock(&self) -> MutexGuard<'_, Team> {
        self.team.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Something changed that a request may wait for (the first process is ready).
    pub fn wake(&self) {
        self.changed.notify_all();
    }

    /// The process for one request: the first one, else the worker that is there longest, so that the last ones rest when little is to do.
    /// `first` gives the port of the first process while it is ready. Waits until `deadline`.
    #[must_use]
    pub fn take(self: &Arc<Workers>, first: &dyn Fn() -> Option<u16>, deadline: Instant) -> Option<Hold> {
        let mut team = self.lock();
        let mut waits = false;
        let hold = loop {
            if team.closed {
                break None;
            }
            if !team.first_works {
                if let Some(port) = first() {
                    team.first_works = true;
                    break Some(Hold { workers: Arc::clone(self), id: FIRST, port });
                }
            }
            if let Some(worker) = team.list.iter_mut().find(|worker| worker.ready && !worker.works && worker.leaves.is_none()) {
                worker.works = true;
                break Some(Hold { workers: Arc::clone(self), id: worker.id, port: worker.port });
            }
            let Some(left) = deadline.checked_duration_since(Instant::now()).filter(|left| !left.is_zero()) else { break None };
            if !waits {
                waits = true;
                team.in_need += 1;
            }
            // The first process gets ready without a word to this list, so nobody sleeps for long.
            team = self.changed.wait_timeout(team, left.min(Duration::from_millis(100))).unwrap_or_else(PoisonError::into_inner).0;
        };
        if waits {
            team.in_need -= 1;
        }
        hold
    }

    /// Takes the first process out of the work, when it has answered. `None` when it works for longer than `wait`.
    #[must_use]
    pub fn rest_first(self: &Arc<Workers>, wait: Duration) -> Option<Hold> {
        let deadline = Instant::now() + wait;
        let mut team = self.lock();
        while team.first_works {
            let left = deadline.checked_duration_since(Instant::now()).filter(|left| !left.is_zero())?;
            team = self.changed.wait_timeout(team, left).unwrap_or_else(PoisonError::into_inner).0;
        }
        team.first_works = true;
        Some(Hold { workers: Arc::clone(self), id: FIRST, port: 0 })
    }

    /// Whether a worker takes requests now.
    #[must_use]
    pub fn any_ready(&self) -> bool {
        self.lock().list.iter().any(|worker| worker.ready && worker.leaves.is_none())
    }

    /// The process of this request ends at once: it held the request over its time.
    pub fn end_now(&self, hold: &Hold, why: Why) {
        if let Some(worker) = self.lock().list.iter_mut().find(|worker| worker.id == hold.id) {
            worker.leave(why, When::AtOnce);
        }
        self.changed.notify_all();
    }

    /// The workers that started with a smaller cache of compiled files than the first process has now end when they have answered.
    pub fn renew_below(&self, cache_mb: u64) {
        for worker in self.lock().list.iter_mut().filter(|worker| worker.cache_mb < cache_mb && worker.leaves.is_none()) {
            worker.leave(Why::LargerCache, When::AfterItsAnswer);
        }
        self.changed.notify_all();
    }

    /// Every worker ends at once, and no other starts.
    pub fn shut(&self) {
        let mut team = self.lock();
        team.closed = true;
        for worker in &mut team.list {
            worker.leave(Why::VersionStops, When::AtOnce);
        }
        drop(team);
        self.changed.notify_all();
    }

    /// [`Workers::shut`], and waits until they are gone, at most `wait`.
    pub fn close(&self, wait: Duration) -> Closed {
        let deadline = Instant::now() + wait;
        self.shut();
        let mut team = self.lock();
        while !team.list.is_empty() {
            let Some(left) = deadline.checked_duration_since(Instant::now()).filter(|left| !left.is_zero()) else { return Closed::Left(team.list.len()) };
            team = self.changed.wait_timeout(team, left).unwrap_or_else(PoisonError::into_inner).0;
        }
        Closed::All
    }

    /// The workers for the state: port, process, whether each is ready and works.
    #[must_use]
    pub fn view(&self) -> Vec<serde_json::Value> {
        self.lock().list.iter().map(|worker| serde_json::json!({ "port": worker.port, "pid": worker.pid, "ready": worker.ready, "works": worker.works, "rss_kib": worker.pid.and_then(child::rss_kib) })).collect()
    }

    /// Whether requests have waited long enough for one more worker, and none is starting. `waiting` is who waits at the gate.
    fn wants_more(&self, waiting: usize, most: usize) -> bool {
        let mut team = self.lock();
        if waiting + team.in_need == 0 {
            team.waited_since = None;
            return false;
        }
        let since = *team.waited_since.get_or_insert_with(Instant::now);
        !team.closed && since.elapsed() >= WAITED && team.list.len() + 1 < most && team.list.iter().all(|worker| worker.ready) && team.not_before.is_none_or(|at| Instant::now() >= at)
    }

    fn enter(&self, port: u16, cache_mb: u64) -> Option<u64> {
        let mut team = self.lock();
        if team.closed {
            return None;
        }
        team.next += 1;
        let id = team.next;
        team.list.push(Worker { id, port, cache_mb, pid: None, ready: false, came_up: false, works: false, rested_since: Instant::now(), leaves: None });
        Some(id)
    }

    /// What a worker is told, without a word to the others: a look that woke them would have them look, too, and so on without an end.
    fn look<T>(&self, id: u64, read: impl FnOnce(&Worker) -> T) -> Option<T> {
        self.lock().list.iter().find(|worker| worker.id == id).map(read)
    }

    /// Changes a worker, and tells everybody.
    fn with<T>(&self, id: u64, change: impl FnOnce(&mut Worker) -> T) -> Option<T> {
        let mut team = self.lock();
        let result = team.list.iter_mut().find(|worker| worker.id == id).map(change);
        drop(team);
        self.changed.notify_all();
        result
    }

    /// The worker takes requests from now on. The ones that wait get it first: only when some wait on is one more started.
    fn comes_up(&self, id: u64) {
        let mut team = self.lock();
        team.waited_since = None;
        if let Some(worker) = team.list.iter_mut().find(|worker| worker.id == id) {
            worker.ready = true;
            worker.came_up = true;
            worker.rested_since = Instant::now();
        }
        drop(team);
        self.changed.notify_all();
    }

    fn gone(&self, id: u64, why: Why) {
        let mut team = self.lock();
        let was_ready = team.list.iter().any(|worker| worker.id == id && worker.came_up);
        team.list.retain(|worker| worker.id != id);
        if why.is_no_start(was_ready) {
            team.not_before = Some(Instant::now() + AFTER_A_FAILURE);
        }
        drop(team);
        self.changed.notify_all();
    }

    fn nap(&self, how_long: Duration) {
        let team = self.lock();
        drop(self.changed.wait_timeout(team, how_long).unwrap_or_else(PoisonError::into_inner));
    }
}

/// Reads the answer of a worker until a moment that holds for all of it, and only while the worker stays.
pub(crate) struct WhileItStays<'a> {
    pub(crate) stream: TcpStream,
    pub(crate) until: Instant,
    pub(crate) stays: &'a dyn Fn() -> bool,
}

impl Read for WhileItStays<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        loop {
            if !(self.stays)() {
                return Err(io::Error::other("it has to end"));
            }
            let left = self.until.checked_duration_since(Instant::now()).filter(|left| !left.is_zero()).ok_or_else(|| io::Error::from(io::ErrorKind::TimedOut))?;
            self.stream.set_read_timeout(Some(left.min(LOOK)))?;
            match self.stream.read(buffer) {
                Err(error) if matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {}
                read => return read,
            }
        }
    }
}

/// The front page once, as the proxy asks for a page that everybody gets, so that the files of the app are compiled. What it answers does not
/// matter. It ends after `limit`, and when `stays` says no.
fn warm(callers: &Callers, port: u16, host: &str, limit: Duration, stays: &dyn Fn() -> bool) -> Result<(), String> {
    let until = Instant::now() + limit;
    let mut stream = callers.call(port, Duration::from_secs(5)).map_err(|error| error.to_string())?;
    write!(stream, "GET / HTTP/1.1\r\nHost: {host}\r\nX-Forwarded-Proto: https\r\n{}: 1\r\nConnection: close\r\n\r\n", crate::bridge::EVERYBODY).map_err(|error| error.to_string())?;
    let mut reader = io::BufReader::new(WhileItStays { stream, until, stays });
    http::read_answer(&mut reader, 64 * 1024).map_err(|error| format!("{error:?}"))?;
    // At most 16 MiB: a front page is far below, and an endless answer ends here.
    io::copy(&mut reader.take(16 * 1024 * 1024), &mut io::sink()).map_err(|error| error.to_string())?;
    Ok(())
}

impl Instance {
    /// One look of the supervisor: starts one more worker when requests wait and there is room for it.
    pub(crate) fn tend(self: &Arc<Instance>, first_kib: Option<u64>) {
        if !self.many {
            return;
        }
        let limits = &self.ctx.limits;
        let cores = thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
        if !self.workers.wants_more(self.site.gate.waiting(), limits.workers) {
            return;
        }
        // More processes than processors only while these are idle: then the processes wait, for the database most of the time.
        if self.workers.count() + 1 >= cores && !self.ctx.crews.processors.idle().is_some_and(|idle| room::is_idle_enough(idle, cores)) {
            return;
        }
        // A worker takes about what the first process holds, and never more than the limit of a process. A first process that nobody has
        // looked at yet counts with all that it may take.
        let most = self.plan.run.limits.memory_mb;
        let first_kib = first_kib.or_else(|| self.first_kib()).unwrap_or(most * 1024);
        let one = (first_kib / 1024).max(256).min(most);
        if self.allowance.site.is_some_and(|all| self.site.held_mib(self, first_kib) + one > all) {
            return;
        }
        let needs = one + limits.room_mb;
        // Where nobody can say what is free, the first process stays alone.
        if room::free_mib().is_none_or(|free| free < needs) {
            // Whoever has two more than this app gives one back, so that the apps get equal parts of what there is.
            let more = match self.ctx.crews.give_back(self.workers.count() + 1, Why::AnotherAppNeedsMemory) {
                GivesBack::One | GivesBack::OnTheWay => "; another app gives one back",
                GivesBack::Nobody => "",
            };
            if !self.no_room.swap(true, Ordering::Relaxed) {
                self.note(&format!("requests wait, and there is no memory for one more worker (it needs {needs} MiB){more}"));
            }
            return;
        }
        self.no_room.store(false, Ordering::Relaxed);
        let Some(lease) = self.ctx.ports.lease() else { return };
        let Some(id) = self.workers.enter(lease.port(), phpwire::cache_mb(&self.plan, &self.run_dir)) else { return };
        let this = Arc::clone(self);
        let started = thread::Builder::new().name(format!("azrun-worker-v{}-{id}", self.plan.version)).spawn(move || {
            let why = azlin_contain::on_this_thread(|| this.work(id, lease.port())).unwrap_or_else(|fault| {
                this.note(&format!("worker {id}: azrun has a fault at {}", crate::fault::place(&fault)));
                // The process went with the work; its place at the gate did not.
                if this.workers.look(id, |worker| worker.ready) == Some(true) {
                    this.site.gate.take_place();
                }
                Why::Fault
            });
            this.note(&format!("worker {id} ended: {why}"));
            drop(lease);
            this.workers.gone(id, why);
        });
        if let Err(error) = started {
            self.note(&format!("worker {id}: the system gives no thread for it: {error}"));
            self.workers.gone(id, Why::NotStarted);
        }
    }

    /// The MiB that all processes of this version hold; `first_kib` is the first one.
    pub(crate) fn held_mib(&self, first_kib: Option<u64>) -> u64 {
        let pids: Vec<u32> = self.workers.lock().list.iter().filter_map(|worker| worker.pid).collect();
        (first_kib.unwrap_or(0) + pids.into_iter().filter_map(child::rss_kib).sum::<u64>()) / 1024
    }

    /// Before the first process starts: when there is no room for it, workers of other apps end, one after the other, for some seconds at most.
    pub(crate) fn room_for_the_first(&self) {
        let until = Instant::now() + ROOM_WITHIN;
        while room::free_mib().is_some_and(|free| free < self.plan.run.limits.memory_mb.min(FIRST_MIB)) && Instant::now() < until {
            match self.ctx.crews.give_back(0, Why::AnotherAppNeedsMemory) {
                GivesBack::One | GivesBack::OnTheWay => thread::sleep(Duration::from_millis(200)),
                GivesBack::Nobody => return,
            }
        }
    }

    /// Why a worker ended that nobody told to.
    fn ended(&self, spawned: &Spawned, status: Option<ExitStatus>) -> Why {
        let how = spawned.place().how(status);
        self.count_end(how);
        Why::Ended(how)
    }

    /// Why a worker ended that was told to for the reason `why`: the system may have ended it before, because of the memory.
    fn or_for_memory(&self, why: Why, spawned: &Spawned, status: Option<ExitStatus>) -> Why {
        // That one is counted already.
        if matches!(why, Why::Ended(_)) {
            return why;
        }
        let how = spawned.place().how(status);
        self.count_end(how);
        if how.is_for_memory() { Why::Ended(how) } else { why }
    }

    /// The life of one worker, and why it ended.
    fn work(self: &Arc<Instance>, id: u64, port: u16) -> Why {
        let (plan, limits) = (&self.plan, &self.ctx.limits);
        let began = Instant::now();
        let line = match self.line(Some(&self.ctx.callers.listens(port)), &plan.run.command) {
            Ok(line) => line,
            Err(error) => {
                self.note(&format!("worker {id}: cannot start: {error}"));
                return Why::NotStarted;
            }
        };
        // The program is compiled by now: the first process has answered.
        let place = self.place_of_a_process(self.allowance.process_cap);
        let mut spawned = match child::spawn(&line, &self.site.logs, &plan.secret_values(), limits.log_line_bytes, place, &self.ctx.caps) {
            Ok(spawned) => spawned.noted_in(&self.run_dir),
            Err(error) => {
                self.note(&format!("worker {id}: the engine cannot be started: {error}"));
                return Why::NotStarted;
            }
        };
        let pid = spawned.pid();
        if let Err(error) = room::ends_first_of(self.plan.user, pid, room::Mark::OneOfSeveral) {
            self.note(&format!("worker {id} is not marked to end before the first process of an app when the memory runs out: {error}"));
        }
        self.workers.with(id, |worker| worker.pid = Some(pid));
        let leaves = || self.workers.look(id, |worker| worker.leaves.map(|(why, when)| (why, if worker.works { when } else { When::AtOnce }))).flatten();
        let start_by = began + Duration::from_secs(plan.run.limits.start_seconds);
        let never = loop {
            // Before the word to leave: who was told to, and is ended by the system, says so.
            match spawned.try_wait() {
                Ok(None) => {}
                Ok(status) => break Some(self.ended(&spawned, status)),
                Err(_) => break Some(self.ended(&spawned, None)),
            }
            if let Some((why, _)) = leaves() {
                break Some(why);
            }
            let limit = start_by.saturating_duration_since(Instant::now()).min(Duration::from_secs(plan.run.limits.request_seconds));
            if crate::instance::probe_while(&self.ctx.callers, port, &plan.host, &plan.health.path, limit, &|| leaves().is_none()).is_ok_and(|said| plan.health.expect.contains(&said.status)) {
                let warmed = warm(&self.ctx.callers, port, &plan.host, Duration::from_secs(plan.run.limits.request_seconds), &|| leaves().is_none());
                let told = leaves().map(|(why, _)| why);
                if let (Err(error), None) = (warmed, told) {
                    self.note(&format!("worker {id}: the front page gave no answer, its files are compiled at the first request: {error}"));
                }
                break told;
            }
            if Instant::now() >= start_by {
                break Some(Why::NeverHealthy);
            }
            self.workers.nap(LOOK);
        };
        if let Some(why) = never {
            let status = spawned.end(Duration::from_secs(limits.kill_after_seconds));
            return self.or_for_memory(why, &spawned, status);
        }
        self.workers.comes_up(id);
        self.site.gate.add_place();
        self.note(&format!("worker {id} is ready after {:.1} seconds", began.elapsed().as_secs_f32()));
        let memory_kib = plan.run.limits.memory_mb * 1024;
        let (mut next_memory, mut over_since) = (Instant::now(), None::<Instant>);
        let why = loop {
            match spawned.try_wait() {
                Ok(None) => {}
                Ok(status) => break self.ended(&spawned, status),
                Err(_) => break self.ended(&spawned, None),
            }
            if let Some((why, When::AtOnce)) = leaves() {
                break why;
            }
            let now = Instant::now();
            if now >= next_memory {
                next_memory = now + Duration::from_secs(2);
                spawned.place().is_there();
                match spawned.rss_kib().filter(|rss| *rss > memory_kib) {
                    Some(rss) => {
                        let held = now.duration_since(*over_since.get_or_insert(now));
                        if held >= Duration::from_secs(limits.memory_grace_seconds) {
                            // It answers first, but not for longer than a request may take.
                            let when = if held >= Duration::from_secs(limits.memory_grace_seconds + plan.run.limits.request_seconds + 5) { When::AtOnce } else { When::AfterItsAnswer };
                            self.workers.with(id, |worker| worker.leave(Why::OwnMemory { held_mib: rss / 1024, limit_mib: plan.run.limits.memory_mb }, when));
                        }
                    }
                    None => over_since = None,
                }
                // One at a time: the next look asks again.
                if self.allowance.site.is_some_and(|all| self.site.held_mib(self, self.first_kib().unwrap_or(0)) > all) {
                    match self.workers.let_one_go(Why::SiteMemory) {
                        GivesBack::One | GivesBack::OnTheWay | GivesBack::Nobody => {}
                    }
                }
                if room::free_mib().is_some_and(|free| free < limits.room_mb / 2) {
                    match self.ctx.crews.give_back(0, Why::ServerMemory) {
                        GivesBack::One | GivesBack::OnTheWay | GivesBack::Nobody => {}
                    }
                }
                let rested = |worker: &Worker| !worker.works && worker.leaves.is_none() && worker.rested_since.elapsed() >= Duration::from_secs(limits.worker_rest_seconds);
                if self.workers.look(id, rested) == Some(true) {
                    self.workers.with(id, |worker| {
                        // A request may have come between the two.
                        if rested(worker) {
                            worker.leave(Why::NothingToDo, When::AfterItsAnswer);
                        }
                    });
                }
            }
            self.workers.nap(Duration::from_millis(200));
        };
        // It takes no request from here on: the word that it leaves stands in the list, or the process is gone.
        self.workers.with(id, |worker| worker.ready = false);
        self.site.gate.take_place();
        let status = spawned.end(Duration::from_secs(limits.kill_after_seconds));
        self.or_for_memory(why, &spawned, status)
    }
}

#[cfg(test)]
#[path = "workers_test.rs"]
mod tests;
