//! The workers of an app: more processes of the same version, for the requests that come at the same moment. PHP makes one page at a time, so
//! an app with one process makes its pages one after the other however many processors the server has.
//!
//! The first process is the one of the [`Instance`]; it is always there, and its supervisor looks after the others ([`Instance::tend`]).
//! When requests have waited for a moment, one more worker starts, as long as there are processors and memory for it: it makes the front page
//! once before it takes a request, so no visitor waits for its first page. A worker that had nothing to do for some minutes ends. A worker
//! that ends for any reason is not started again; the queue asks for the next one.
//!
//! The apps of a server share the memory of the service. Each keeps its first process, whatever the others do: when there is no room for one that
//! starts, or for the second process of an app whose visitors wait, the app with the most workers gives one back ([`Crews`]).
//!
//! Only an app whose data is safe with several processes gets workers ([`crate::phpwire::may_have_workers`]): WordPress on the database of the
//! relay. An app on a SQLite file keeps one process, because the engine has no file locks. Every worker belongs to one version of one site and
//! runs in the sandbox, with the memory limit, of its first process.

use std::{
    io::Write,
    net::{Ipv4Addr, SocketAddr, TcpStream},
    sync::{atomic::Ordering, Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak},
    thread,
    time::{Duration, Instant},
};

use crate::{child, engine, http, instance::Instance, phpwire, room};

/// How long requests wait before one more worker starts.
const WAITED: Duration = Duration::from_millis(300);
/// The time after a worker that did not come up, before the next one is tried.
const AFTER_A_FAILURE: Duration = Duration::from_secs(60);
/// The MiB that the first process of an app should find free, and how long it waits for them.
const FIRST_MIB: u64 = 768;
const ROOM_WITHIN: Duration = Duration::from_secs(15);
/// The first process in the list of who works.
const FIRST: u64 = 0;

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
    works: bool,
    rested_since: Instant,
    /// It takes no more requests and ends, for this reason; at once, or when it has answered.
    leaves: Option<(String, bool)>,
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

    /// The app with the most workers gives one back, when it has more than `more_than`. False when none has, or one is on its way out already.
    pub fn give_back(&self, more_than: usize) -> bool {
        let all: Vec<Arc<Workers>> = self.all.lock().unwrap_or_else(PoisonError::into_inner).iter().filter_map(Weak::upgrade).collect();
        all.into_iter().map(|one| (one.count(), one)).filter(|(count, _)| *count > more_than).max_by_key(|(count, _)| *count).is_some_and(|(_, one)| one.let_one_go("another app needs its memory"))
    }
}

impl Workers {
    /// The workers that stay.
    fn count(&self) -> usize {
        self.lock().list.iter().filter(|worker| worker.leaves.is_none()).count()
    }

    /// The worker that came last ends when it has answered. False when one is ending already.
    fn let_one_go(&self, why: &str) -> bool {
        let mut team = self.lock();
        if team.list.iter().any(|worker| worker.leaves.is_some()) {
            return false;
        }
        let Some(last) = team.list.last_mut() else { return false };
        last.leaves = Some((why.to_string(), false));
        team.not_before = Some(Instant::now() + AFTER_A_FAILURE);
        drop(team);
        self.changed.notify_all();
        true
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
        loop {
            if !team.first_works {
                if let Some(port) = first() {
                    team.first_works = true;
                    return Some(Hold { workers: Arc::clone(self), id: FIRST, port });
                }
            }
            if let Some(worker) = team.list.iter_mut().find(|worker| worker.ready && !worker.works && worker.leaves.is_none()) {
                worker.works = true;
                return Some(Hold { workers: Arc::clone(self), id: worker.id, port: worker.port });
            }
            let left = deadline.checked_duration_since(Instant::now()).filter(|left| !left.is_zero())?;
            // The first process gets ready without a word to this list, so nobody sleeps for long.
            team = self.changed.wait_timeout(team, left.min(Duration::from_millis(100))).unwrap_or_else(PoisonError::into_inner).0;
        }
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
    pub fn end_now(&self, hold: &Hold, why: &str) {
        if let Some(worker) = self.lock().list.iter_mut().find(|worker| worker.id == hold.id) {
            worker.leaves = Some((why.to_string(), true));
        }
        self.changed.notify_all();
    }

    /// The workers that started with a smaller cache of compiled files than the first process has now end when they have answered.
    pub fn renew_below(&self, cache_mb: u64) {
        for worker in self.lock().list.iter_mut().filter(|worker| worker.cache_mb < cache_mb && worker.leaves.is_none()) {
            worker.leaves = Some(("it gets a larger cache of compiled files".to_string(), false));
        }
        self.changed.notify_all();
    }

    /// Ends every worker at once and lets no other start. Waits until they are gone, at most `wait`.
    pub fn close(&self, wait: Duration) {
        let deadline = Instant::now() + wait;
        let mut team = self.lock();
        team.closed = true;
        for worker in &mut team.list {
            worker.leaves = Some(("the version stops".to_string(), true));
        }
        self.changed.notify_all();
        while !team.list.is_empty() {
            let Some(left) = deadline.checked_duration_since(Instant::now()).filter(|left| !left.is_zero()) else { break };
            team = self.changed.wait_timeout(team, left).unwrap_or_else(PoisonError::into_inner).0;
        }
    }

    /// The workers for the state: port, process, whether each is ready and works.
    #[must_use]
    pub fn view(&self) -> Vec<serde_json::Value> {
        self.lock().list.iter().map(|worker| serde_json::json!({ "port": worker.port, "pid": worker.pid, "ready": worker.ready, "works": worker.works, "rss_kib": worker.pid.and_then(child::rss_kib) })).collect()
    }

    /// The place for one more worker, when requests have waited long enough and there is none that is starting.
    fn wants_more(&self, waiting: usize, most: usize) -> bool {
        let mut team = self.lock();
        if waiting == 0 {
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
        team.list.push(Worker { id, port, cache_mb, pid: None, ready: false, works: false, rested_since: Instant::now(), leaves: None });
        Some(id)
    }

    fn with<T>(&self, id: u64, change: impl FnOnce(&mut Worker) -> T) -> Option<T> {
        let mut team = self.lock();
        let result = team.list.iter_mut().find(|worker| worker.id == id).map(change);
        drop(team);
        self.changed.notify_all();
        result
    }

    fn gone(&self, id: u64, failed: bool) {
        let mut team = self.lock();
        team.list.retain(|worker| worker.id != id);
        if failed {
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

/// The front page once, as the proxy asks for a page that everybody gets, so that the files of the app are compiled. What it answers does not
/// matter.
fn warm(port: u16, host: &str, limit: Duration) -> Result<(), String> {
    let mut stream = TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, port)), Duration::from_secs(5)).map_err(|error| error.to_string())?;
    stream.set_read_timeout(Some(limit)).map_err(|error| error.to_string())?;
    write!(stream, "GET / HTTP/1.1\r\nHost: {host}\r\nX-Forwarded-Proto: https\r\n{}: 1\r\nConnection: close\r\n\r\n", crate::bridge::EVERYBODY).map_err(|error| error.to_string())?;
    let mut reader = std::io::BufReader::new(stream);
    http::read_answer(&mut reader, 64 * 1024).map_err(|error| format!("{error:?}"))?;
    // At most 16 MiB: a front page is far below, and an endless answer ends here.
    std::io::copy(&mut std::io::Read::take(&mut reader, 16 * 1024 * 1024), &mut std::io::sink()).map_err(|error| error.to_string())?;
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
        if self.plan.run.limits.site_memory_mb.is_some_and(|all| self.held_mib(Some(first_kib)) + one > all) {
            return;
        }
        let needs = one + limits.room_mb;
        // Where nobody can say what is free, the first process stays alone.
        if room::free_mib().is_none_or(|free| free < needs) {
            // Whoever has two more than this app gives one back, so that the apps get equal parts of what there is.
            self.ctx.crews.give_back(self.workers.count() + 1);
            if !self.no_room.swap(true, Ordering::Relaxed) {
                self.note(&format!("requests wait, and there is no memory for one more worker (it needs {needs} MiB)"));
            }
            return;
        }
        self.no_room.store(false, Ordering::Relaxed);
        let Some(lease) = self.ctx.ports.lease() else { return };
        let Some(id) = self.workers.enter(lease.port(), phpwire::cache_mb(&self.plan, &self.run_dir)) else { return };
        let this = Arc::clone(self);
        let started = thread::Builder::new().name(format!("azrun-worker-v{}-{id}", self.plan.version)).spawn(move || {
            let failed = this.work(id, lease.port());
            drop(lease);
            this.workers.gone(id, failed);
        });
        if started.is_err() {
            self.workers.gone(id, true);
        }
    }

    /// The MiB that all processes of the app hold; `first_kib` is the first one.
    pub(crate) fn held_mib(&self, first_kib: Option<u64>) -> u64 {
        let pids: Vec<u32> = self.workers.lock().list.iter().filter_map(|worker| worker.pid).collect();
        (first_kib.unwrap_or(0) + pids.into_iter().filter_map(child::rss_kib).sum::<u64>()) / 1024
    }

    /// Before the first process starts: when there is no room for it, workers of other apps end, one after the other, for some seconds at most.
    pub(crate) fn room_for_the_first(&self) {
        let until = Instant::now() + ROOM_WITHIN;
        while room::free_mib().is_some_and(|free| free < self.plan.run.limits.memory_mb.min(FIRST_MIB)) && Instant::now() < until {
            if !self.ctx.crews.give_back(0) && !self.ctx.crews.any_leaves() {
                return;
            }
            thread::sleep(Duration::from_millis(200));
        }
    }

    /// The life of one worker. True when it did not come up.
    fn work(self: &Arc<Instance>, id: u64, port: u16) -> bool {
        let (plan, limits) = (&self.plan, &self.ctx.limits);
        let began = Instant::now();
        let line = match engine::line(&self.ctx.engine, plan, &self.mounts, &self.secrets_dir, &self.run_dir, Some(port), &plan.run.command) {
            Ok(line) => line,
            Err(error) => {
                self.note(&format!("worker {id}: cannot start: {error}"));
                return true;
            }
        };
        let mut spawned = match child::spawn(&line, &self.site.logs, &plan.secret_values(), limits.log_line_bytes) {
            Ok(spawned) => spawned.noted_in(&self.run_dir),
            Err(error) => {
                self.note(&format!("worker {id}: the engine cannot be started: {error}"));
                return true;
            }
        };
        let pid = spawned.pid();
        self.workers.with(id, |worker| worker.pid = Some(pid));
        let leaves = || self.workers.with(id, |worker| worker.leaves.clone().map(|(why, now)| (why, now || !worker.works))).flatten();
        let start_by = began + Duration::from_secs(plan.run.limits.start_seconds);
        let mut failed = true;
        let why = loop {
            if let Some((why, _)) = leaves() {
                failed = false;
                break why;
            }
            if !matches!(spawned.try_wait(), Ok(None)) {
                break "the process ended on its own".to_string();
            }
            if crate::instance::probe(port, &plan.host, &plan.health.path, Duration::from_secs(5)).is_ok_and(|said| plan.health.expect.contains(&said.status)) {
                if let Err(error) = warm(port, &plan.host, Duration::from_secs(plan.run.limits.request_seconds)) {
                    self.note(&format!("worker {id}: the front page gave no answer, its files are compiled at the first request: {error}"));
                }
                failed = false;
                break String::new();
            }
            if Instant::now() >= start_by {
                break "it did not get healthy".to_string();
            }
            self.workers.nap(Duration::from_millis(250));
        };
        if !why.is_empty() {
            spawned.end(Duration::from_secs(limits.kill_after_seconds));
            self.note(&format!("worker {id}: {why}"));
            return failed;
        }
        self.workers.with(id, |worker| {
            worker.ready = true;
            worker.rested_since = Instant::now();
        });
        self.site.gate.add_place();
        self.note(&format!("worker {id} is ready after {:.1} seconds", began.elapsed().as_secs_f32()));
        let memory_kib = plan.run.limits.memory_mb * 1024;
        let (mut next_memory, mut over_since) = (Instant::now(), None::<Instant>);
        let why = loop {
            if let Some((why, true)) = leaves() {
                break why;
            }
            if !matches!(spawned.try_wait(), Ok(None)) {
                break "the process ended on its own".to_string();
            }
            let now = Instant::now();
            if now >= next_memory {
                next_memory = now + Duration::from_secs(2);
                match spawned.rss_kib().filter(|rss| *rss > memory_kib) {
                    Some(rss) => {
                        let held = now.duration_since(*over_since.get_or_insert(now));
                        if held >= Duration::from_secs(limits.memory_grace_seconds) {
                            // It answers first, but not for longer than a request may take.
                            let at_once = held >= Duration::from_secs(limits.memory_grace_seconds + plan.run.limits.request_seconds + 5);
                            self.workers.with(id, |worker| worker.leaves = Some((format!("it held {} MiB and the limit is {}", rss / 1024, plan.run.limits.memory_mb), at_once)));
                        }
                    }
                    None => over_since = None,
                }
                let first = self.first_kib();
                if plan.run.limits.site_memory_mb.is_some_and(|all| self.held_mib(first) > all) {
                    self.workers.let_one_go("the site is over its site_memory_mb");
                }
                self.workers.with(id, |worker| {
                    if !worker.works && worker.leaves.is_none() && worker.rested_since.elapsed() >= Duration::from_secs(limits.worker_rest_seconds) {
                        worker.leaves = Some(("it had nothing to do".to_string(), false));
                    }
                });
            }
            self.workers.nap(Duration::from_millis(200));
        };
        // It takes no request from here on: the word that it leaves stands in the list, or the process is gone.
        self.workers.with(id, |worker| worker.ready = false);
        self.site.gate.take_place();
        spawned.end(Duration::from_secs(limits.kill_after_seconds));
        self.note(&format!("worker {id} ended: {why}"));
        false
    }
}

#[cfg(test)]
#[path = "workers_test.rs"]
mod tests;
