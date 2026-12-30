//! One app that runs: a version of a site under its engine.
//!
//! A supervisor thread owns the process. It starts the engine on a loopback port, asks the health path until it answers (or the
//! start time runs out), then watches: the process may end, the health check may fail `fail_after` times in a row, the resident
//! memory may stay over its limit for ten seconds, or a request may have run over its time (the forwarder asks for a restart,
//! because one thread of PHP cannot be interrupted). Each of these ends the process and starts a new one after 1, 2, 4, 8, 16 and
//! then 60 seconds; five starts within ten minutes that did not come up set the state to failed, and it stays there until the runner
//! starts the version again. An app that came up and ended later is no failed start: a visitor who opens a page that ends the app five
//! times would close the site. It starts again after 1, 2 and then 4 seconds, however often. A restart that a person ordered ([`Wish::Ordered`]) is no failure: the new process starts at once, however often.
//!
//! A request is let in only while the state is ready. A draining instance lets none in, waits for the requests in flight (at
//! most the drain time of the site), then ends the process with TERM and, ten seconds later, KILL.

use std::{
    collections::{BTreeMap, VecDeque},
    io::Write,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError},
        Arc, Condvar, Mutex, Once, PoisonError, Weak,
    },
    thread,
    time::{Duration, Instant},
};

use azlin_sdt::sitemeta_run::When;
use serde_json::json;

use crate::{
    bodies::{Bodies, OnDisk},
    callers::{Callers, Listens},
    cap::{Allowance, AppGroup, Caps, End, Narrowed, Place},
    child::{self, Spawned},
    compiled::Compiled,
    dbdoor::{Connections, DbDoor},
    engine::{self, Engine, Line, NoLine},
    functions::pool::Together,
    gate::Gate,
    http,
    jobs::JobStand,
    limits::Limits,
    logs::Logs,
    mounts::{self, MountPath},
    outside::Outside,
    people::People,
    phpwire::{self, FULL_HEADER, PROBE_HEADER},
    plan::Plan,
    ports::PortPool,
    setup::Desk,
    stands::Stands,
    words::LastRun,
    workers::{Closed, Crews, Hold, WhileItStays, Workers},
    works::Works,
};

/// What every instance of a runner shares.
pub struct Context {
    /// The folder of the runner, or the one of a network in it ([`Context::in_the_home`]).
    pub home: PathBuf,
    pub engine: Engine,
    pub limits: Limits,
    pub ports: Arc<PortPool>,
    /// The ports that the apps are called from.
    pub callers: Arc<Callers>,
    /// The runtimes that are compiled for all sites.
    pub compiled: Arc<Compiled>,
    /// The workers of every app of the runner, which share its memory.
    pub crews: Arc<Crews>,
    /// The hard caps on the memory of the apps.
    pub caps: Arc<Caps>,
    /// The bodies of the visitors of all sites that lie on the disk.
    pub on_disk: Arc<OnDisk>,
    /// The versions of all sites, for the limit on how many run at once.
    pub versions: Arc<Census>,
    /// The sandboxes of the server functions of all networks, for the limit on how many there are at once.
    pub sandboxes: Arc<Together>,
}

impl Context {
    /// The same machine for another network, whose files lie in `home`.
    #[must_use]
    pub fn in_the_home(&self, home: PathBuf) -> Context {
        Context {
            home,
            engine: self.engine.clone(),
            limits: self.limits.clone(),
            ports: Arc::clone(&self.ports),
            callers: Arc::clone(&self.callers),
            compiled: Arc::clone(&self.compiled),
            crews: Arc::clone(&self.crews),
            caps: Arc::clone(&self.caps),
            on_disk: Arc::clone(&self.on_disk),
            versions: Arc::clone(&self.versions),
            sandboxes: Arc::clone(&self.sandboxes),
        }
    }
}

/// The versions that a runner has started and that are still there, of the sites of all networks, and the ones that are about to start.
#[derive(Debug, Default)]
pub struct Census(Mutex<Counted>);

#[derive(Debug, Default)]
struct Counted {
    there: Vec<Weak<Instance>>,
    /// The places that are taken, whose version has not started yet.
    coming: usize,
}

/// The place of a version that starts soon. It is free again when this is dropped.
#[derive(Debug)]
pub struct Reserved<'a>(&'a Census);

impl Census {
    fn counted(&self) -> std::sync::MutexGuard<'_, Counted> {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Takes a place for one more version when fewer than `most` run or are about to. So two networks do not both take the last one, and no folder is
    /// copied for a version that has none.
    ///
    /// # Errors
    ///
    /// What `full` makes of the number of versions.
    pub fn place<E>(&self, most: usize, full: impl FnOnce(usize) -> E) -> Result<Reserved<'_>, E> {
        let mut counted = self.counted();
        counted.there.retain(|one| one.strong_count() > 0);
        let running = counted.there.iter().filter_map(Weak::upgrade).filter(|one| one.is_running()).count();
        let taken = running.saturating_add(counted.coming);
        if taken >= most {
            return Err(full(taken));
        }
        counted.coming = counted.coming.saturating_add(1);
        Ok(Reserved(self))
    }
}

impl Reserved<'_> {
    /// Starts the version. Until it stands in the list the place counts for it, and never both do.
    ///
    /// # Errors
    ///
    /// What `start` says.
    pub fn start<E>(self, start: impl FnOnce() -> Result<Arc<Instance>, E>) -> Result<Arc<Instance>, E> {
        let started = start()?;
        self.give_back(Some(&started));
        std::mem::forget(self);
        Ok(started)
    }

    fn give_back(&self, started: Option<&Arc<Instance>>) {
        let mut counted = self.0.counted();
        counted.coming = counted.coming.saturating_sub(1);
        counted.there.extend(started.map(Arc::downgrade));
    }
}

impl Drop for Reserved<'_> {
    fn drop(&mut self) {
        self.give_back(None);
    }
}

/// What every version of one site shares: its log, its gate and the memory of the site.
pub struct SiteShared {
    pub logs: Arc<Logs>,
    pub gate: Arc<Gate>,
    /// The connections of its visitors that are open.
    connections: Arc<AtomicUsize>,
    /// The bodies of its visitors that still come.
    pub bodies: Arc<Bodies>,
    /// What works on its folders beside its app.
    pub works: Arc<Works>,
    versions: Arc<Mutex<Vec<Weak<Instance>>>>,
}

impl SiteShared {
    #[must_use]
    pub fn new(logs: Arc<Logs>, gate: Arc<Gate>) -> SiteShared {
        SiteShared { logs, gate, connections: Arc::default(), bodies: Arc::default(), works: Arc::default(), versions: Arc::default() }
    }

    /// The same site with another gate.
    #[must_use]
    pub fn with_gate(&self, gate: Arc<Gate>) -> SiteShared {
        SiteShared { logs: Arc::clone(&self.logs), gate, connections: Arc::clone(&self.connections), bodies: Arc::clone(&self.bodies), works: Arc::clone(&self.works), versions: Arc::clone(&self.versions) }
    }

    /// One more connection of a visitor; `None` when the site has `most` already.
    #[must_use]
    pub fn connect(&self, most: usize) -> Option<Connected> {
        let connected = Connected(Arc::clone(&self.connections));
        (self.connections.fetch_add(1, Ordering::SeqCst) < most).then_some(connected)
    }

    fn join(&self, instance: &Arc<Instance>) {
        let mut versions = self.versions.lock().unwrap_or_else(PoisonError::into_inner);
        versions.retain(|one| one.strong_count() > 0);
        versions.push(Arc::downgrade(instance));
    }

    /// The MiB that all processes of all versions of the site hold. `first_kib` is the first process of `one`.
    pub(crate) fn held_mib(&self, one: &Instance, first_kib: u64) -> u64 {
        let versions: Vec<Arc<Instance>> = self.versions.lock().unwrap_or_else(PoisonError::into_inner).iter().filter_map(Weak::upgrade).collect();
        versions.iter().map(|version| version.held_mib(if std::ptr::eq(&**version, one) { Some(first_kib) } else { version.first_kib() })).sum()
    }
}

/// A connection of a visitor of a site; it counts until this is dropped.
#[derive(Debug)]
pub struct Connected(Arc<AtomicUsize>);

impl Drop for Connected {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// The state of an instance.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Starting,
    /// The site is not set up yet ([`crate::setup`]): no process runs, and no request is taken.
    Unset,
    Ready,
    Draining,
    Stopped,
    Failed(String),
}

impl State {
    #[must_use]
    pub fn word(&self) -> &'static str {
        match self {
            State::Starting => "starting",
            State::Unset => "unset",
            State::Ready => "ready",
            State::Draining => "draining",
            State::Stopped => "stopped",
            State::Failed(_) => "failed",
        }
    }

    /// The same for the one whose request was turned away.
    pub const fn stands(&self) -> Stands {
        match self {
            State::Starting => Stands::Starting,
            State::Unset => Stands::Unset,
            State::Ready => Stands::Started,
            State::Draining | State::Stopped => Stands::Stopped,
            State::Failed(_) => Stands::Failed,
        }
    }
}

/// Why a request was not passed to the app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub status: u16,
    pub retry_after: Option<u64>,
    pub text: String,
    pub app: Stands,
}

struct Live {
    state: State,
    port: Option<u16>,
    pid: Option<u32>,
    restarts: u64,
    /// The memory cap of the process in MiB; `None` for one without.
    cap_mib: Option<u64>,
    /// How often the system ended a process of this version, or a job of it, because of the memory.
    ends_for_memory: u64,
    /// The process that is there has answered its health path.
    healthy: bool,
    /// Whether this process has answered the health check once.
    came_up: bool,
    /// [`Instance::start_anew`] is on: the process is about to be another one, and its caller holds the gate until that one is ready.
    anew: bool,
    last_end: String,
    since: Instant,
    last_request: Instant,
    health_misses: u64,
    restart_wanted: Option<Wish>,
    stopping: bool,
}

/// One version of a site that runs.
pub struct Instance {
    pub plan: Plan,
    pub(crate) ctx: Arc<Context>,
    pub(crate) site: Arc<SiteShared>,
    pub(crate) mounts: Vec<MountPath>,
    /// What the version may hold.
    pub(crate) allowance: Allowance,
    /// The control group of its processes, from the first one on; `None` where the caps are not in force, or while the system refuses it.
    group: Mutex<Option<AppGroup>>,
    pub(crate) run_dir: PathBuf,
    pub(crate) secrets_dir: PathBuf,
    /// Whether more processes of this version may work beside the first one, and the ones that do.
    pub(crate) many: bool,
    pub(crate) workers: Arc<Workers>,
    /// Whom the app knows.
    pub(crate) people: People,
    /// The log has the word that there is no memory for one more.
    pub(crate) no_room: AtomicBool,
    /// Somebody waits for a moment without a request to have the process started anew.
    waits_for_rest: AtomicBool,
    /// The ports to the database of the site and to its other ways out; they close with the instance. The jobs of the version use them too.
    _doors: Vec<DbDoor>,
    desk: Desk,
    inner: Mutex<Live>,
    changed: Condvar,
    inflight: Mutex<usize>,
    drained: Condvar,
    /// How the last run of each job ended, by its name; a job that did not run yet has no entry.
    jobs: Mutex<BTreeMap<String, JobStand>>,
    /// The runtime has its links in the folder for compiled code. That is once, before the first process, because the app writes to that folder.
    linked: Once,
}

impl std::fmt::Debug for Instance {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "Instance({} v{}: {})", self.plan.site, self.plan.version, self.state().word())
    }
}

/// The process that a request goes to.
#[derive(Debug)]
pub enum Reached {
    /// The one process of an app that has no workers.
    Only(u16),
    /// One of several; no other request goes to it until this is dropped.
    Worker(Hold),
}

impl Reached {
    #[must_use]
    pub fn port(&self) -> u16 {
        match self {
            Reached::Only(port) => *port,
            Reached::Worker(hold) => hold.port(),
        }
    }
}

/// A request that the instance has let in. It holds the version until this is dropped, for as long as the version waits for its last answers, and
/// takes no place of the app: that comes when the body is there ([`crate::forward`]).
#[must_use]
pub struct Entered {
    instance: Arc<Instance>,
}

impl Entered {
    /// The instance that let it in.
    #[must_use]
    pub fn instance(&self) -> &Arc<Instance> {
        &self.instance
    }
}

impl Drop for Entered {
    fn drop(&mut self) {
        let mut count = self.instance.inflight.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        *count = count.saturating_sub(1);
        drop(count);
        self.instance.drained.notify_all();
    }
}

/// What the app said to a health check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Probed {
    pub status: u16,
    /// Its cache of compiled files has no room ([`crate::phpwire::grow`]).
    pub cache_full: bool,
}

/// Asks `path` of the app on `port`, from a port of the runner.
///
/// # Errors
///
/// A sentence when the app does not answer in `timeout` or answers something that is no HTTP.
pub fn probe(callers: &Callers, port: u16, host: &str, path: &str, timeout: Duration) -> Result<Probed, String> {
    probe_while(callers, port, host, path, timeout, &|| true)
}

/// [`probe`] that ends as soon as `stays` says no.
pub(crate) fn probe_while(callers: &Callers, port: u16, host: &str, path: &str, timeout: Duration, stays: &dyn Fn() -> bool) -> Result<Probed, String> {
    let until = Instant::now() + timeout;
    let mut stream = callers.call(port, timeout).map_err(|error| format!("connect: {error}"))?;
    let _ = stream.set_write_timeout(Some(timeout));
    let request = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nX-Forwarded-Proto: https\r\nAccept: */*\r\n{PROBE_HEADER}: 1\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).map_err(|error| format!("write: {error}"))?;
    let mut reader = std::io::BufReader::new(WhileItStays { stream, until, stays });
    let answer = http::read_answer(&mut reader, 64 * 1024).map_err(|error| format!("read: {error:?}"))?;
    let cache_full = answer.headers.iter().any(|(name, value)| name.eq_ignore_ascii_case(FULL_HEADER) && value == "full");
    Ok(Probed { status: answer.status, cache_full })
}

impl Instance {
    /// Makes the run folder and the secret files, and starts the supervisor.
    ///
    /// # Errors
    ///
    /// A sentence when a folder or a file cannot be made.
    pub fn start(plan: Plan, ctx: &Arc<Context>, site: &Arc<SiteShared>, mounts: Vec<MountPath>) -> Result<Arc<Instance>, String> {
        let many = phpwire::may_have_workers(&plan);
        Instance::start_as(plan, ctx, site, mounts, many)
    }

    /// [`Instance::start`] for an app that may have workers, or not.
    pub(crate) fn start_as(plan: Plan, ctx: &Arc<Context>, site: &Arc<SiteShared>, mounts: Vec<MountPath>, many: bool) -> Result<Arc<Instance>, String> {
        Instance::start_with(plan, ctx, site, mounts, many, Instance::supervise)
    }

    /// [`Instance::start_as`] with `supervise` as the work of the supervisor.
    fn start_with(mut plan: Plan, ctx: &Arc<Context>, site: &Arc<SiteShared>, mounts: Vec<MountPath>, many: bool, supervise: impl Fn(Arc<Instance>) + Send + 'static) -> Result<Arc<Instance>, String> {
        let (mut doors, connections) = (Vec::new(), Connections::default());
        let ways = plan.relay.iter_mut().map(|relay| (&relay.socket, &mut relay.port)).chain(plan.outside.iter_mut().flat_map(Outside::doors).map(|door| (&door.socket, &mut door.port)));
        for (socket, port) in ways {
            let door = DbDoor::open(&ctx.ports, socket, &connections)?;
            *port = Some(door.port());
            doors.push(door);
        }
        let run_dir = mounts::run_dir(&ctx.home, &plan.site, plan.version);
        let own = mounts::made_for_app(&mounts::own(&run_dir)).map_err(|error| format!("{}: {error}", mounts::own(&run_dir).display()))?;
        for name in ["tmp", "sessions"] {
            own.folder_made(name, mounts::PRIVATE).map_err(|error| format!("{}: {error}", mounts::own(&run_dir).join(name).display()))?;
        }
        // What this version compiled when it ran before is not taken over: it may be of somebody who broke into it.
        engine::clear_code(&ctx.home, &run_dir).map_err(|error| format!("{}: {error}", run_dir.display()))?;
        let secrets_dir = mounts::write_secrets(&run_dir, &plan)?;
        // The visitors of a version with workers wait for its own processes.
        let site = if many { Arc::new(site.with_gate(Gate::new(usize::try_from(plan.run.limits.concurrency).unwrap_or(1)))) } else { Arc::clone(site) };
        let allowance = ctx.caps.allowance(&plan.run.limits);
        let now = Instant::now();
        let live = Live { state: State::Starting, port: None, pid: None, restarts: 0, cap_mib: None, ends_for_memory: 0, healthy: false, came_up: false, anew: false, last_end: String::new(), since: now, last_request: now, health_misses: 0, restart_wanted: None, stopping: false };
        let people = People::new(&plan.run.cookies);
        let instance = Arc::new(Instance {
            plan,
            ctx: Arc::clone(ctx),
            site,
            mounts,
            allowance,
            group: Mutex::new(None),
            run_dir,
            secrets_dir,
            many,
            workers: Arc::default(),
            people,
            no_room: AtomicBool::new(false),
            waits_for_rest: AtomicBool::new(false),
            _doors: doors,
            desk: Desk::default(),
            inner: Mutex::new(live),
            changed: Condvar::new(),
            inflight: Mutex::new(0),
            drained: Condvar::new(),
            jobs: Mutex::new(BTreeMap::new()),
            linked: Once::new(),
        });
        ctx.crews.join(&instance.workers);
        instance.site.join(&instance);
        let supervised = Arc::clone(&instance);
        thread::Builder::new().name(format!("azrun-{}-v{}", instance.plan.site, instance.plan.version)).spawn(move || supervised.keep(&supervise)).map_err(|error| format!("cannot start a thread: {error}"))?;
        Ok(instance)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Live> {
        self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The process answers its health path: the version is ready, or it still drains.
    fn is_healthy(self: &Arc<Instance>) {
        let mut live = self.lock();
        live.healthy = true;
        live.came_up = true;
        if live.state == State::Starting {
            live.state = State::Ready;
            live.since = Instant::now();
        }
        drop(live);
        self.changed.notify_all();
        self.take_what_is_left();
    }

    #[must_use]
    pub fn state(&self) -> State {
        self.lock().state.clone()
    }

    /// How the app stands for a request. While the first process is exchanged, the workers take the requests, or they wait at the gate: that is no
    /// app that starts.
    pub fn stands(&self) -> Stands {
        let others = self.many && self.workers.any_ready();
        let live = self.lock();
        if live.state == State::Starting && (live.anew || others) { Stands::Started } else { live.state.stands() }
    }

    /// The loopback port of the app while it answers and nobody asked for a new start. A version with workers that drains answers the requests that
    /// wait at its gate, too. One on a SQLite file does not: the next version has the file open by then, and a process does not see that another one
    /// made it longer.
    #[must_use]
    pub fn port(&self) -> Option<u16> {
        self.port_of(&self.lock())
    }

    fn port_of(&self, live: &Live) -> Option<u16> {
        let answers = match live.state {
            State::Ready => true,
            State::Draining => self.many,
            State::Starting | State::Unset | State::Stopped | State::Failed(_) => false,
        };
        live.port.filter(|_| answers && live.healthy && !live.stopping && live.restart_wanted.is_none())
    }

    /// The process that makes the page of a request that has its place at the gate; waits until `deadline` for one.
    #[must_use]
    pub fn reach(&self, deadline: Instant) -> Option<Reached> {
        if self.many {
            self.workers.take(&|| self.port(), deadline).map(Reached::Worker)
        } else {
            self.port().map(Reached::Only)
        }
    }

    /// The process that held a request over its time ends and is started again: a thread of PHP cannot be interrupted.
    pub fn over_time(&self, reached: &Reached) {
        let why = crate::workers::Why::RequestOverTime;
        match reached {
            Reached::Worker(hold) if !hold.is_first() => self.workers.end_now(hold, why),
            Reached::Worker(_) | Reached::Only(_) => self.restart(Wish::OverTime),
        }
    }

    /// The process that a request was to go to refuses the connection: it has ended, and nobody has looked yet. It gets no other request.
    pub fn refuses(&self, reached: &Reached) {
        let why = crate::workers::Why::NoConnection;
        match reached {
            Reached::Worker(hold) if !hold.is_first() => self.workers.end_now(hold, why),
            Reached::Worker(_) | Reached::Only(_) => {
                let live = self.lock();
                // Another request may have found it before, and the next process may be there already.
                if self.port_of(&live) == Some(reached.port()) {
                    self.restart_as(live, Wish::Broken(why.to_string()));
                }
            }
        }
    }

    /// The folder of the processes of this version.
    #[must_use]
    pub fn run_dir(&self) -> &std::path::Path {
        &self.run_dir
    }

    /// Whether the version works on folders of its own, which are thrown away with it (a preview beside a live version), and not on the ones of
    /// the site. `None` for an app that keeps no files.
    #[must_use]
    pub fn on_own_folders(&self) -> Option<bool> {
        self.mounts.iter().filter_map(|mount| mount.persist.as_ref()).map(|persist| !persist.live).max()
    }

    #[must_use]
    pub fn mounts(&self) -> &[MountPath] {
        &self.mounts
    }

    #[must_use]
    pub fn logs(&self) -> &Arc<Logs> {
        &self.site.logs
    }

    #[must_use]
    pub fn gate(&self) -> &Arc<Gate> {
        &self.site.gate
    }

    /// [`SiteShared::connect`] of its site.
    #[must_use]
    pub fn connect(&self, most: usize) -> Option<Connected> {
        self.site.connect(most)
    }

    /// The bodies that come to its site.
    #[must_use]
    pub fn bodies(&self) -> &Arc<Bodies> {
        &self.site.bodies
    }

    /// The time since the last request was let in.
    #[must_use]
    pub fn idle_for(&self) -> Duration {
        self.lock().last_request.elapsed()
    }

    /// Waits until the state is ready.
    ///
    /// # Errors
    ///
    /// A sentence when the instance failed or stopped, or is told to stop, or the time ran out.
    pub fn wait_ready(&self, timeout: Duration) -> Result<(), String> {
        let deadline = Instant::now() + timeout;
        let mut live = self.lock();
        loop {
            match &live.state {
                State::Failed(why) => return Err(why.clone()),
                State::Ready if !live.stopping => return Ok(()),
                State::Starting | State::Unset if !live.stopping => {}
                State::Starting | State::Unset | State::Ready | State::Stopped | State::Draining => return Err("the version was stopped".to_string()),
            }
            let Some(left) = deadline.checked_duration_since(Instant::now()).filter(|left| !left.is_zero()) else {
                return Err(format!("the app was not healthy after {} seconds", timeout.as_secs()));
            };
            live = self.changed.wait_timeout(live, left).unwrap_or_else(std::sync::PoisonError::into_inner).0;
        }
    }

    /// Waits until the state is stopped or failed.
    #[must_use]
    pub fn wait_ended(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut live = self.lock();
        loop {
            if matches!(live.state, State::Stopped | State::Failed(_)) {
                return true;
            }
            let Some(left) = deadline.checked_duration_since(Instant::now()).filter(|left| !left.is_zero()) else { return false };
            live = self.changed.wait_timeout(live, left).unwrap_or_else(std::sync::PoisonError::into_inner).0;
        }
    }

    /// Lets a request in, or says why not. A request comes here through [`crate::runner::Runner::enter`].
    ///
    /// # Errors
    ///
    /// A [`Refusal`] with the status, the `Retry-After` and the sentence of the answer.
    pub(crate) fn enter(self: &Arc<Instance>) -> Result<Entered, Refusal> {
        let others = self.many && self.workers.any_ready();
        let mut live = self.lock();
        match &live.state {
            State::Starting if !live.anew && !others => Err(Refusal { status: 503, retry_after: Some(5), text: "the app is starting: try again in a moment".to_string(), app: Stands::Starting }),
            // One that comes while the process is exchanged waits at the gate.
            State::Ready | State::Starting => {
                live.last_request = Instant::now();
                let mut count = self.inflight.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                *count += 1;
                Ok(Entered { instance: Arc::clone(self) })
            }
            State::Unset => Err(Refusal { status: 503, retry_after: Some(30), text: "this site is not set up yet".to_string(), app: Stands::Unset }),
            State::Draining | State::Stopped => Err(Refusal { status: 503, retry_after: Some(5), text: "this version of the app is not serving".to_string(), app: Stands::Stopped }),
            // Why is for the owner and not for a visitor: it can name a folder of the server.
            State::Failed(_) => Err(Refusal { status: 503, retry_after: Some(30), text: "the app failed to start: the log of the site says why".to_string(), app: Stands::Failed }),
        }
    }

    /// The requests that are in flight.
    #[must_use]
    pub fn in_flight(&self) -> usize {
        *self.inflight.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Asks for the process to be ended and started again. From this moment on no request goes to the old process: it may hang, and what it was
    /// given then would be lost with it.
    pub fn restart(&self, wish: Wish) {
        self.restart_as(self.lock(), wish);
    }

    fn restart_as(&self, mut live: std::sync::MutexGuard<'_, Live>, wish: Wish) {
        if live.restart_wanted.is_none() {
            live.restart_wanted = Some(wish);
        }
        if live.state == State::Ready {
            live.state = State::Starting;
        }
        drop(live);
        self.changed.notify_all();
    }

    /// The process has ended, or it is about to be ended: it gets no request from now on.
    fn is_out_of_work(&self) {
        let mut live = self.lock();
        live.healthy = false;
        if live.state == State::Ready {
            live.state = State::Starting;
        }
        drop(live);
        self.changed.notify_all();
    }

    /// Has the process started again, and waits until the new one is ready or `timeout` is over. For a caller that holds every place of the gate:
    /// no request meets the old process then, and one that waits at the gate goes to the new one. It counts as no failed start, and a version that
    /// is on its way out stays so.
    pub fn start_anew(&self, why: &str, timeout: Duration) {
        let before = {
            let mut live = self.lock();
            if !matches!(live.state, State::Ready | State::Starting) {
                return;
            }
            live.anew = true;
            live.restarts
        };
        self.restart(Wish::Broken(why.to_string()));
        let deadline = Instant::now() + timeout;
        let mut live = self.lock();
        while !live.stopping && !matches!(live.state, State::Stopped | State::Failed(_)) && (live.restarts == before || live.state == State::Starting) {
            let Some(left) = deadline.checked_duration_since(Instant::now()).filter(|left| !left.is_zero()) else { break };
            live = self.changed.wait_timeout(live, left).unwrap_or_else(std::sync::PoisonError::into_inner).0;
        }
        live.anew = false;
    }

    /// [`Instance::start_anew`] at the next moment in which no request and no job is on. Those that come meanwhile wait at the gate. While one
    /// call waits for that moment the next ones do nothing; when it gave up, the next one tries again.
    fn start_anew_at_rest(self: &Arc<Instance>, why: &str, wait: Duration) {
        if self.waits_for_rest.swap(true, Ordering::SeqCst) {
            return;
        }
        let (this, before, text) = (Arc::clone(self), self.lock().restarts, why.to_string());
        let rest = move || {
            crate::fault::hold("azrun", &azlin_contain::Wall::new(), "the new start of one app", || {
            // The other workers go on while the first process is exchanged.
            let (first, permit) = if this.many { (this.workers.rest_first(wait), None) } else { (None, this.site.gate.acquire(usize::MAX, usize::MAX, wait).ok()) };
            // Somebody else may have had it started anew by now.
            if (first.is_some() || permit.is_some()) && this.lock().restarts == before {
                this.start_anew(&text, crate::jobs::NEW_START);
            }
            drop((first, permit));
            });
            this.waits_for_rest.store(false, Ordering::SeqCst);
        };
        if thread::Builder::new().name(format!("azrun-rest-v{}", self.plan.version)).spawn(rest).is_err() {
            self.waits_for_rest.store(false, Ordering::SeqCst);
            self.restart(Wish::Broken(why.to_string()));
        }
    }

    /// Whether it has a process or gets one: such a version counts against the limits of the runner.
    #[must_use]
    pub fn is_running(&self) -> bool {
        matches!(self.state(), State::Starting | State::Unset | State::Ready)
    }

    /// Ends the process now (TERM, KILL after the grace) and stops the supervisor.
    pub fn stop(&self) {
        let mut live = self.lock();
        live.stopping = true;
        drop(live);
        self.changed.notify_all();
        // They end while the first process does, not after it.
        self.workers.shut();
    }

    /// Lets nobody in any more, waits for the requests in flight (at most `seconds`), then stops.
    pub fn drain(self: &Arc<Instance>, seconds: u64) {
        {
            let mut live = self.lock();
            if matches!(live.state, State::Stopped | State::Failed(_)) {
                return;
            }
            live.state = State::Draining;
            live.since = Instant::now();
        }
        self.changed.notify_all();
        self.site.logs.line("runner", &format!("v{} drains: no new requests, {} seconds for the ones in flight", self.plan.version, seconds));
        let this = Arc::clone(self);
        let _ = thread::Builder::new().name(format!("azrun-drain-v{}", self.plan.version)).spawn(move || {
            crate::fault::hold("azrun", &azlin_contain::Wall::new(), "the wait for the last answers of one version", || {
            let deadline = Instant::now() + Duration::from_secs(seconds);
            let mut count = this.inflight.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            while *count > 0 {
                let Some(left) = deadline.checked_duration_since(Instant::now()).filter(|left| !left.is_zero()) else { break };
                count = this.drained.wait_timeout(count, left).unwrap_or_else(std::sync::PoisonError::into_inner).0;
            }
            drop(count);
            });
            this.stop();
        });
    }

    /// The place for one more process of this version, with its memory cap.
    pub(crate) fn place_of_a_process(&self, cap_mib: u64) -> Place {
        self.ctx.caps.process(&mut self.app_group(), &self.allowance, cap_mib, &|refused| self.note(refused))
    }

    fn app_group(&self) -> std::sync::MutexGuard<'_, Option<AppGroup>> {
        self.group.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Counts the end of a process or a job, when the memory was the reason.
    pub(crate) fn count_end(&self, how: End) {
        if how.is_for_memory() {
            self.lock().ends_for_memory += 1;
        }
    }

    /// The line that starts `command` for a job of this version (no port).
    ///
    /// # Errors
    ///
    /// A sentence from the engine line.
    pub fn job_line(&self, command: &[String]) -> Result<Line, NoLine> {
        self.line(None, command)
    }

    /// The line that starts `command`, with the compiled code of its runtime in the folder of the site.
    ///
    /// # Errors
    ///
    /// Those of [`engine::line`], and what the server lacks to keep an app to its files.
    pub(crate) fn line(&self, listens: Option<&Listens>, command: &[String]) -> Result<Line, NoLine> {
        engine::may_start(engine::kept(&self.ctx.engine))?;
        self.linked.call_once(|| {
            if let Some((line, store)) = engine::compile_line(&self.ctx.engine, &self.plan) {
                self.ctx.compiled.give(&self.ctx, &line, &store, &self.run_dir, &self.site.logs, &self.allowance, &|| self.is_stopping());
            }
        });
        engine::line(&self.ctx.engine, &self.plan, &self.mounts, &self.secrets_dir, &self.run_dir, listens, command)
    }

    /// The KiB that the first process holds.
    pub(crate) fn first_kib(&self) -> Option<u64> {
        let pid = self.lock().pid;
        pid.and_then(child::rss_kib)
    }

    #[must_use]
    pub fn desk(&self) -> &Desk {
        &self.desk
    }

    pub(crate) fn kill_after(&self) -> Duration {
        Duration::from_secs(self.ctx.limits.kill_after_seconds)
    }

    /// Whoever waits for a change of this version looks again.
    pub(crate) fn wake(&self) {
        // Under the lock, so that it falls into no gap between a look and the wait after it.
        drop(self.lock());
        self.changed.notify_all();
    }

    /// Goes from one state to the next, when it is in the first one: a version that drains meanwhile stays so.
    fn turn(&self, from: &State, to: State) {
        let mut live = self.lock();
        if live.state == *from {
            live.state = to;
            live.since = Instant::now();
        }
        drop(live);
        self.changed.notify_all();
    }

    /// The version is closed until its site is set up.
    pub(crate) fn close_until_set_up(&self) {
        self.turn(&State::Starting, State::Unset);
    }

    /// Rests as `unset` until the time is over, an order comes or the version is to stop; true for the last.
    pub(crate) fn rest_unset(&self, how_long: Duration) -> bool {
        self.close_until_set_up();
        let deadline = Instant::now() + how_long;
        let mut live = self.lock();
        while !live.stopping && !self.desk.has_new_order() {
            let Some(left) = deadline.checked_duration_since(Instant::now()).filter(|left| !left.is_zero()) else { break };
            live = self.changed.wait_timeout(live, left).unwrap_or_else(std::sync::PoisonError::into_inner).0;
        }
        live.stopping
    }

    /// The state as JSON, for `GET /v1/state`.
    #[must_use]
    pub fn view(&self) -> serde_json::Value {
        let workers = self.many.then(|| self.workers.view());
        let first = self.first_kib();
        let held = self.held_mib(first);
        let live = self.lock();
        let rss = live.pid.and_then(child::rss_kib);
        let mut value = json!({
            "version": self.plan.version,
            "mode": self.plan.mode.word(),
            "state": live.state.word(),
            "port": live.port,
            "pid": live.pid,
            "restarts": live.restarts,
            "last_end": live.last_end,
            "seconds_in_state": live.since.elapsed().as_secs(),
            "idle_seconds": live.last_request.elapsed().as_secs(),
            "health_misses": live.health_misses,
            "rss_kib": rss,
            "held_mib": held,
            "cap_mib": live.cap_mib,
            "app_cap_mib": self.app_group().as_ref().and(self.allowance.app_cap),
            "ends_for_memory": live.ends_for_memory,
            "site_memory_mb": self.plan.run.limits.site_memory_mb,
            "in_flight": self.in_flight(),
            "own_folders": self.on_own_folders(),
            "dir": self.plan.dir.display().to_string(),
        });
        if let Some(workers) = workers {
            value["workers"] = json!(workers);
        }
        if let Some(relay) = &self.plan.relay {
            value["relay"] = json!(relay.id());
        }
        // Null for an app without them: the proxy knows then that this runner passes them on.
        value["outside"] = json!(self.plan.outside.as_ref().map(Outside::id));
        if self.plan.run.setup.is_some() {
            value["setup"] = self.desk.progress().view();
        }
        if let State::Failed(why) = &live.state {
            value["reason"] = json!(why);
        }
        drop(live);
        value["jobs"] = self.view_jobs();
        value
    }

    /// The jobs of the version that run while it is live, each with how its last run ended ([`LastRun::word`]).
    fn view_jobs(&self) -> serde_json::Value {
        let stands = self.jobs.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let rows = self.plan.run.jobs.iter().filter(|job| job.when != When::BeforeSwitch).map(|job| match stands.get(&job.name) {
            Some(stand) => json!({ "name": job.name, "last": stand.last.word(), "note": stand.note, "seconds": stand.since.elapsed().as_secs() }),
            None => json!({ "name": job.name, "last": LastRun::NotYet.word(), "note": "", "seconds": 0 }),
        });
        rows.collect()
    }

    /// Notes how a run of the job `name` ended. `since` stays at the first of the runs that ended alike.
    pub(crate) fn job_stands(&self, name: &str, last: LastRun, note: &str) {
        let mut stands = self.jobs.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let since = stands.get(name).filter(|stand| stand.last == last).map_or_else(Instant::now, |stand| stand.since);
        stands.insert(name.to_string(), JobStand { last, note: note.to_string(), since });
    }

    /// Whether the version was told to end; its process may still be there.
    #[must_use]
    pub fn is_stopping(&self) -> bool {
        self.lock().stopping
    }

    /// Sleeps `how_long` or until something changes; true when the instance is to stop.
    fn pause(&self, how_long: Duration) -> bool {
        let mut live = self.lock();
        if live.stopping {
            return true;
        }
        if live.restart_wanted.is_some() {
            return false;
        }
        live = self.changed.wait_timeout(live, how_long).unwrap_or_else(std::sync::PoisonError::into_inner).0;
        live.stopping
    }

    pub(crate) fn note(&self, text: &str) {
        self.site.logs.line("runner", &format!("v{}: {text}", self.plan.version));
    }

    /// Before each start of the app: a lock that an ended process left on a database is removed, when every place of the gate is free for a
    /// moment (a start that finds the site busy leaves the locks to the next job).
    fn clear_stale_locks(&self) {
        // A version with workers has its database outside, and its own gate says nothing about the other versions.
        if self.many || crate::jobs::places_of(self) != self.site.gate.total() {
            return;
        }
        // Whoever asked for a new start holds every place already.
        let held = self.lock().anew;
        let permit = if held { None } else { self.site.gate.acquire(self.site.gate.total(), 1000, Duration::from_secs(2)).ok() };
        if held || permit.is_some() {
            let cleared = mounts::clear_stale_locks(&self.mounts);
            drop(permit);
            if cleared > 0 {
                self.note(&format!("{cleared} lock(s) that an ended process left on a database removed"));
            }
        }
    }

    /// Supervises, and again after a fault of this program: it costs this version its process, and the other sites notice nothing.
    fn keep(self: Arc<Instance>, supervise: &dyn Fn(Arc<Instance>)) {
        let limits = &self.ctx.limits;
        let mut faults = 0;
        loop {
            let began = Instant::now();
            let Err(fault) = azlin_contain::on_this_thread(|| supervise(Arc::clone(&self))) else { return };
            let place = crate::fault::place(&fault);
            faults = if began.elapsed() > Duration::from_secs(limits.failed_window_seconds) { 1 } else { faults + 1 };
            if faults >= limits.failed_starts {
                return self.fail(format!("azrun has a fault at {place}, {faults} times"));
            }
            let wait = limits.restart_wait(faults);
            self.note(&format!("azrun has a fault at {place}: the app starts again in {wait} seconds"));
            {
                // Its process went with the thread that had it.
                let mut live = self.lock();
                (live.port, live.pid, live.cap_mib, live.healthy, live.restart_wanted) = (None, None, None, false, None);
                live.last_end = format!("a fault of azrun at {place}");
                live.restarts += 1;
            }
            self.turn(&State::Ready, State::Starting);
            let until = Instant::now() + Duration::from_secs(wait);
            while Instant::now() < until {
                if self.pause(Duration::from_millis(100)) {
                    return self.finish(State::Stopped);
                }
            }
        }
    }

    fn supervise(self: Arc<Instance>) {
        let limits = self.ctx.limits.clone();
        let mut failures: VecDeque<Instant> = VecDeque::new();
        let mut in_a_row = 0usize;
        // Whatever ended the app may have changed its database too: it is looked at before each start but one that the runner wants for itself.
        let mut look = true;
        loop {
            if self.lock().stopping {
                break;
            }
            if look && !self.wait_until_set_up() {
                self.note("stopped");
                self.finish(State::Stopped);
                return;
            }
            self.turn(&State::Unset, State::Starting);
            let Some(lease) = self.ctx.ports.lease() else {
                self.fail(format!("no free port between {} and {}", limits.port_first, limits.port_last));
                return;
            };
            let port = lease.port();
            let line = match self.line(Some(&self.ctx.callers.listens(port)), &self.plan.run.command) {
                Ok(line) => Ok(line),
                Err(NoLine::Wrong(why)) => {
                    self.fail(format!("cannot start: {why}"));
                    return;
                }
                // A full disk is a failed start like another one: it is tried again.
                Err(NoLine::Unwritten(why)) => Err(format!("cannot start: {why}")),
            };
            self.clear_stale_locks();
            if let Ok(line) = &line {
                self.room_for_the_first();
                self.note(&format!("starting {} on port {port}", line.argv.first().map_or("", String::as_str)));
                if phpwire::has_guest_folder(&self.ctx.engine) {
                    phpwire::left_out(&self.plan).iter().for_each(|what| self.note(what));
                }
            }
            let started = Instant::now();
            let spawned = line.and_then(|line| {
                let place = self.place_of_a_process(self.allowance.start_cap);
                child::spawn(&line, &self.site.logs, &self.plan.secret_values(), limits.log_line_bytes, place, &self.ctx.caps).map_err(|error| format!("the engine cannot be started: {error}"))
            });
            let was_spawned = spawned.is_ok();
            let mut ordered = false;
            let mut over_time = false;
            let mut fills_the_disk = None;
            let outcome = match spawned {
                Ok(spawned) => {
                    let mut spawned = spawned.noted_in(&self.run_dir);
                    {
                        let mut live = self.lock();
                        live.port = Some(port);
                        live.pid = Some(spawned.pid());
                        live.cap_mib = spawned.place().cap_mib();
                        live.healthy = false;
                        live.came_up = false;
                        live.health_misses = 0;
                    }
                    let outcome = self.watch(&mut spawned, port);
                    ordered = matches!(outcome, Outcome::Restart(Wish::Ordered));
                    over_time = matches!(outcome, Outcome::Restart(Wish::OverTime));
                    if let Outcome::Restart(Wish::FillsTheDisk(why)) = &outcome {
                        fills_the_disk = Some(why.clone());
                    }
                    match outcome {
                        Outcome::Exited(_) | Outcome::Restart(_) => self.is_out_of_work(),
                        Outcome::Stop => {}
                    }
                    let status = spawned.end(Duration::from_secs(limits.kill_after_seconds));
                    match outcome {
                        Outcome::Stop => {
                            drop(lease);
                            self.note("stopped");
                            self.finish(State::Stopped);
                            return;
                        }
                        Outcome::Exited(text) => {
                            let how = spawned.place().how(status);
                            self.count_end(how);
                            match how {
                                End::OwnCap { .. } | End::AppCap { .. } | End::FunctionsCap { .. } | End::AllAppsCap { .. } | End::ServerMemory => how.to_string(),
                                End::Status(_) | End::NotKnown | End::CauseNotRead(_) => format!("{text} ({how})"),
                            }
                        }
                        // It may have been ended by the system before anybody saw more than that it answers no more.
                        Outcome::Restart(wish) => {
                            let how = spawned.place().how(status);
                            self.count_end(how);
                            if how.is_for_memory() { how.to_string() } else { wish.to_string() }
                        }
                    }
                }
                Err(why) => why,
            };
            drop(lease);
            let was_ready_long = started.elapsed() > Duration::from_secs(limits.ran_well_seconds);
            self.note(&format!("ended: {outcome}"));
            let (anew, came_up) = {
                let mut live = self.lock();
                let came_up = std::mem::take(&mut live.came_up);
                live.port = None;
                live.pid = None;
                live.cap_mib = None;
                live.last_end = outcome.clone();
                live.restarts += 1;
                live.restart_wanted = None;
                live.healthy = false;
                if live.state != State::Draining {
                    live.state = State::Starting;
                    live.since = Instant::now();
                }
                (live.anew, came_up)
            };
            self.changed.notify_all();
            if let Some(why) = fills_the_disk {
                self.fail(why);
                return;
            }
            look = !anew;
            if anew {
                // The app did nothing wrong, and somebody waits for it. What cannot even be started (a full disk) is not tried without a pause.
                if !was_spawned && self.pause(Duration::from_millis(500)) {
                    self.finish(State::Stopped);
                    return;
                }
                continue;
            }
            if ordered {
                continue;
            }
            let now = Instant::now();
            // Only a start after which the app never answered counts as a failed start; an app that ran well and was restarted once
            // (a request over its time, a memory limit) begins again with a clean list.
            if was_ready_long {
                failures.clear();
            } else if !over_time && !came_up {
                failures.push_back(now);
            }
            while failures.front().is_some_and(|at| now.duration_since(*at) > Duration::from_secs(limits.failed_window_seconds)) {
                failures.pop_front();
            }
            if failures.len() >= limits.failed_starts {
                self.fail(format!("the app ended {} times in {} minutes; the last time: {outcome}", failures.len(), limits.failed_window_seconds / 60));
                return;
            }
            in_a_row = if was_ready_long || over_time { 1 } else { in_a_row + 1 };
            if came_up {
                // Whoever ends the app again and again with one page keeps the others out for a few seconds each time, and not for a minute.
                in_a_row = in_a_row.min(LONGEST_AFTER_IT_CAME_UP);
            }
            let wait = limits.restart_wait(in_a_row);
            self.note(&format!("starts again in {wait} seconds"));
            let until = Instant::now() + Duration::from_secs(wait);
            while Instant::now() < until {
                if self.pause(Duration::from_millis(100)) {
                    self.finish(State::Stopped);
                    return;
                }
                let mut live = self.lock();
                match &live.restart_wanted {
                    // The next process is the one that he wants.
                    Some(Wish::Ordered) => {
                        live.restart_wanted = None;
                        break;
                    }
                    Some(Wish::FillsTheDisk(why)) => {
                        let why = why.clone();
                        drop(live);
                        self.fail(why);
                        return;
                    }
                    Some(Wish::Broken(_) | Wish::OverTime) => {
                        drop(live);
                        thread::sleep(Duration::from_millis(100));
                    }
                    None => {}
                }
            }
        }
        self.finish(State::Stopped);
    }

    fn finish(&self, state: State) {
        // A version that has ended has no process left.
        match self.workers.close(Duration::from_secs(self.ctx.limits.kill_after_seconds + 5)) {
            Closed::All => {}
            Closed::Left(count) => self.note(&format!("{count} worker(s) did not end in time")),
        }
        let mut live = self.lock();
        live.port = None;
        live.pid = None;
        live.cap_mib = None;
        live.state = state;
        live.since = Instant::now();
        drop(live);
        // Its group goes with its last process, and not while the lock is held: the state of the runner waits for that.
        let gone = self.app_group().take();
        drop(gone);
        self.changed.notify_all();
    }

    fn fail(&self, why: String) {
        self.note(&format!("failed: {why}"));
        phpwire::forget_size(&self.run_dir);
        self.finish(State::Failed(why));
    }

    /// Asks for the health page in a thread of its own, which ends with the answer, with the process or after `limit`.
    fn ask_beside(&self, port: u16, limit: Duration) -> Receiver<Result<Probed, String>> {
        let (tell, answer) = mpsc::channel();
        let (ctx, host, path) = (Arc::clone(&self.ctx), self.plan.host.clone(), self.plan.health.path.clone());
        // drop: without a thread nobody tells, and `watch` takes that for no answer
        let _ = thread::Builder::new().name("azrun-health".to_string()).spawn(move || {
            crate::fault::hold("azrun", &azlin_contain::Wall::new(), "one question for the health of an app", || {
                // drop: nobody listens any more when the process was ended first
                let _ = tell.send(probe(&ctx.callers, port, &host, &path, limit));
            });
        });
        answer
    }

    /// Watches the process until it must end.
    fn watch(self: &Arc<Instance>, spawned: &mut Spawned, port: u16) -> Outcome {
        let plan = &self.plan;
        let began = Instant::now();
        let start_by = began + Duration::from_secs(plan.run.limits.start_seconds);
        let interval = Duration::from_secs(plan.health.interval_seconds);
        let mut ready = false;
        // The page that says that the app is up may be the slowest that it ever makes: it gets the time of a request, and the watch goes on beside it.
        let mut asked: Option<(Instant, Receiver<Result<Probed, String>>)> = None;
        let mut patience = PROBE;
        let mut next_probe = Instant::now();
        let mut misses = 0u64;
        let mut over_since: Option<Instant> = None;
        // The size with which this process has started.
        let cache_mb = phpwire::cache_mb(plan, &self.run_dir);
        let mut next_memory = Instant::now() + Duration::from_secs(2);
        let memory_kib = plan.run.limits.memory_mb * 1024;
        let mut first_kib = None;
        let mut wide = spawned.place().cap_mib().is_some_and(|cap| cap > self.allowance.process_cap);
        loop {
            if self.lock().stopping {
                return Outcome::Stop;
            }
            // Before the word of somebody who wants another process: he may have found that this one has ended.
            match spawned.try_wait() {
                Ok(Some(_)) => return Outcome::Exited("the process ended on its own".to_string()),
                Ok(None) => {}
                Err(error) => return Outcome::Exited(format!("the process cannot be watched: {error}")),
            }
            // The word stays until the next process: nobody is sent to this one while it ends.
            if let Some(wish) = self.lock().restart_wanted.clone() {
                return Outcome::Restart(wish);
            }
            let now = Instant::now();
            if !ready {
                if asked.is_none() && now >= next_probe {
                    asked = Some((now, self.ask_beside(port, start_by.saturating_duration_since(now).min(Duration::from_secs(plan.run.limits.request_seconds)))));
                }
                let answer = asked.as_ref().and_then(|(since, answer)| match answer.recv_timeout(Duration::from_millis(50)) {
                    Ok(said) => Some((*since, said)),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => Some((*since, Err("the health check ended without an answer".to_string()))),
                });
                if let Some((since, answer)) = answer {
                    asked = None;
                    match answer {
                        Ok(said) if plan.health.expect.contains(&said.status) => {
                            ready = true;
                            patience = patience_after(since.elapsed(), Duration::from_secs(plan.run.limits.request_seconds));
                            // The other workers answered while this one started.
                            self.workers.renew_below(cache_mb);
                            self.note(&format!("healthy after {:.1} seconds", began.elapsed().as_secs_f32()));
                            self.is_healthy();
                            next_probe = Instant::now() + interval;
                        }
                        _ => next_probe = now + Duration::from_millis(250),
                    }
                }
                if !ready && now >= start_by {
                    return Outcome::Restart(Wish::Broken(format!("the health path {} did not answer {:?} within {} seconds", plan.health.path, plan.health.expect, plan.run.limits.start_seconds)));
                }
            } else if now >= next_probe {
                // A probe waits for its place in the gate, so it never runs beside a job on the database; a busy app is a live app.
                let wait = Duration::from_secs(2);
                let (first, permit) = if self.many { (self.workers.rest_first(wait), None) } else { (None, self.site.gate.acquire(1, 1000, wait).ok()) };
                if first.is_some() || permit.is_some() {
                    // Somebody asked for a new process while the probe waited for its place: the old one, which may hang, is not asked first.
                    if self.lock().restart_wanted.is_some() {
                        continue;
                    }
                    let answer = probe(&self.ctx.callers, port, &plan.host, &plan.health.path, patience);
                    drop((first, permit));
                    match answer {
                        Ok(said) if plan.health.expect.contains(&said.status) => {
                            misses = 0;
                            if said.cache_full {
                                if let Some(size) = phpwire::grow(plan, &self.run_dir, cache_mb) {
                                    self.start_anew_at_rest(&format!("the cache of compiled files is full: it gets {size} MiB"), Duration::from_secs(plan.run.limits.request_seconds));
                                }
                            }
                        }
                        other => {
                            misses += 1;
                            self.note(&format!("health check {misses} of {}: {}", plan.health.fail_after, other.map_or_else(|error| error, |said| format!("status {}", said.status))));
                        }
                    }
                    self.lock().health_misses = misses;
                    if misses >= plan.health.fail_after {
                        return Outcome::Restart(Wish::Broken(format!("the health check failed {misses} times in a row")));
                    }
                }
                // From the start of this check: one without an answer takes ten seconds or more, and three of them are to tell soon that the app hangs.
                next_probe = now + interval;
            }
            if ready && self.state() == State::Ready {
                self.tend(first_kib);
            }
            if now >= next_memory {
                next_memory = now + Duration::from_secs(2);
                spawned.place().is_there();
                if ready && wide {
                    // The process has started: from now on the usual cap counts. While it holds more than that, from its start, the gentle limit has the word.
                    wide = match spawned.place().narrow(self.allowance.process_cap) {
                        Ok(Narrowed::Done) => {
                            self.lock().cap_mib = spawned.place().cap_mib();
                            false
                        }
                        Ok(Narrowed::HoldsMore) => true,
                        Err(error) => {
                            self.note(&format!("the memory cap stays the one of the start: {error}"));
                            false
                        }
                    };
                }
                first_kib = spawned.rss_kib();
                match first_kib {
                    Some(rss) if rss > memory_kib => {
                        let since = *over_since.get_or_insert(now);
                        let (held, grace, longest) = (now.duration_since(since), Duration::from_secs(self.ctx.limits.memory_grace_seconds), Duration::from_secs(plan.run.limits.request_seconds));
                        if held >= grace {
                            let why = format!("the app held {} MiB for {} seconds and its limit is {} MiB", rss / 1024, self.ctx.limits.memory_grace_seconds, plan.run.limits.memory_mb);
                            // An app that ran well gives way between two requests, so nobody loses an answer: large pictures fill its memory,
                            // and what it took once it keeps. It is ended at once when it fills up right after its start, or finds no rest.
                            if began.elapsed() < Duration::from_secs(self.ctx.limits.ran_well_seconds) || held >= grace + longest + Duration::from_secs(5) {
                                return Outcome::Restart(Wish::Broken(why));
                            }
                            self.start_anew_at_rest(&why, longest);
                        }
                    }
                    _ => over_since = None,
                }
            }
            // The answer of an app that starts is waited for above.
            if self.pause(Duration::from_millis(if asked.is_some() { 1 } else { 50 })) {
                return Outcome::Stop;
            }
        }
    }
}

/// Which of the pauses between two starts is the longest one for an app that had come up: the third, of 4 seconds.
const LONGEST_AFTER_IT_CAME_UP: usize = 3;

/// How long an app that is up may take for its health page.
static PROBE: Duration = Duration::from_secs(10);

/// [`PROBE`], and twice the time of the first answer where that one was slow, at most the time of a request.
fn patience_after(first: Duration, request: Duration) -> Duration {
    (first * 2).min(request).max(PROBE)
}

/// Why another process is wanted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wish {
    /// Something is wrong with this one; what.
    Broken(String),
    /// A request took longer than `request_seconds`. Any visitor can cause that by opening a slow page, so it does not count as a failed start: five
    /// failed starts in ten minutes close the app.
    OverTime,
    /// A person ordered it.
    Ordered,
    /// No other one: the app writes more than its folder may hold, and the disk is nearly full for all sites. The state is failed then, with these
    /// words for the owner.
    FillsTheDisk(String),
}

impl std::fmt::Display for Wish {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Wish::Broken(why) | Wish::FillsTheDisk(why) => f.write_str(why),
            Wish::OverTime => crate::workers::Why::RequestOverTime.fmt(f),
            Wish::Ordered => f.write_str("a restart was ordered"),
        }
    }
}

enum Outcome {
    Stop,
    Exited(String),
    Restart(Wish),
}

#[cfg(test)]
#[path = "instance_test.rs"]
mod tests;
