//! The sites of a runner and the versions that run for each of them.
//!
//! The proxy announces a version (`announce`), the runner starts it, and the version becomes live when the proxy says so (`switch`)
//! or, for a version announced as `live`, as soon as it is healthy. A switch runs the `before-switch` jobs of the new version
//! (a snapshot of the database), flips the pointer, and lets the old version drain: no new requests, the requests in flight end, then
//! TERM and KILL. A version whose `[run]` says `overlap = true` leaves the old one running, to be stopped by the proxy later.
//!
//! One housekeeping thread stops previews that nobody asked for, removes the versions that ended, and checks the quotas of the
//! persistent folders of live versions.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::{atomic::{AtomicU64, AtomicUsize, Ordering}, Arc, Condvar, Mutex, MutexGuard, PoisonError},
    thread,
    time::{Duration, Instant},
};

use azlin_sdt::{
    pack::AZPROXY_VERSION,
    sitemeta::{Mode as SdtMode, Options},
    sitemeta_run::When,
};
use serde_json::{json, Value};

use crate::{
    engine::Engine,
    files::Folder,
    functions::{
        direct::Direct,
        host::Sandboxes,
        pool::{Call, Done, Failure, PoolLimits, Pools, Start},
        set::FunctionSet,
    },
    gate::Gate,
    instance::{Context, Entered, Instance, Refusal, SiteShared, State, Wish},
    jobs::{self, Schedule},
    logs::Logs,
    mounts,
    notes::Notes,
    outside::Outside,
    plan::{Announce, Mode, Plan, RelayLink},
    refusals::Refusals,
    setup::Order,
    stands::Stands,
    words::Kept,
    works,
};

/// A call that could not be done: the status and the sentence of the answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApiError {
    pub status: u16,
    pub text: String,
}

impl ApiError {
    #[must_use]
    pub fn new(status: u16, text: impl Into<String>) -> ApiError {
        ApiError { status, text: text.into() }
    }
}

struct Site {
    shared: Arc<SiteShared>,
    live: Option<u64>,
    had_live: bool,
    /// The version that was announced last as `live` and has not been switched to yet.
    wanted_live: Option<u64>,
    /// The versions whose switch runs now: its jobs run once, however many ask for it.
    switching: BTreeSet<u64>,
    /// The versions that stop to start anew, and as what.
    anew: BTreeMap<u64, Plan>,
    /// The previews whose folders are being copied, each with the folder of its version: they start after that.
    copying: BTreeMap<u64, PathBuf>,
    versions: BTreeMap<u64, Arc<Instance>>,
    schedule: Option<(u64, Arc<Schedule>)>,
}

/// How often a call that waits for the end of a switch looks.
const SWITCH_LOOK: Duration = Duration::from_millis(50);

/// The switch to a version runs as long as this is there.
struct Switching<'a> {
    runner: &'a Runner,
    site: &'a str,
    version: u64,
}

impl Drop for Switching<'_> {
    fn drop(&mut self) {
        if let Some(site) = locked(&self.runner.sites).get_mut(self.site) {
            site.switching.remove(&self.version);
        }
    }
}

/// Whether something still works on the folders of a site ([`Runner::leaves`]).
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Left {
    /// All versions, jobs and setup steps have ended.
    Ended,
    /// One of them did not end in time.
    NotInTime,
    /// This one must not be cut in the middle, so nothing was stopped, and the site goes on.
    RunsThrough(String),
}

type Sites = BTreeMap<String, Site>;

/// The folders of a preview are copied as long as this is there. The copy of a large folder takes minutes, and the pages of every site need the lock.
struct Copying<'r, 's> {
    runner: &'r Runner,
    site: &'s str,
    version: u64,
}

impl<'r> Copying<'r, '_> {
    /// The sites, with this copy over: nobody else sees the version between the two.
    fn over(self) -> MutexGuard<'r, Sites> {
        let mut sites = locked(&self.runner.sites);
        self.take(&mut sites);
        std::mem::forget(self);
        sites
    }

    fn take(&self, sites: &mut Sites) {
        if let Some(site) = sites.get_mut(self.site) {
            site.copying.remove(&self.version);
        }
    }
}

impl Drop for Copying<'_, '_> {
    fn drop(&mut self) {
        self.take(&mut locked(&self.runner.sites));
    }
}

/// Whether a word may be the name of a site or of one of its folders, in a path.
fn plain_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 253 && !name.starts_with('.') && name.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'.'))
}

/// The sites of one runner.
pub struct Runner {
    ctx: Arc<Context>,
    sdt_mode: SdtMode,
    /// Numbers for the files that are being written ([`crate::files`]).
    file_numbers: AtomicU64,
    sites: Mutex<Sites>,
    /// The sites that are paused, and until when that holds without another word: known also before a version of the site starts.
    paused: Mutex<BTreeMap<String, Instant>>,
    /// The sites whose files go over to another network, or went: no version of them starts here.
    leaving: Mutex<BTreeSet<String>>,
    /// The log of each site that has an app or server functions: one for both.
    books: Mutex<BTreeMap<String, Arc<Logs>>>,
    /// What the kernel refused the engine of the server functions, for all sites together: they share it.
    refusals: Arc<Refusals>,
    /// The sandboxes of the server functions, made when the first site has some.
    pools: Mutex<Option<Arc<Pools>>>,
    stopped: Mutex<bool>,
    wake: Condvar,
    /// When the runner started: right after that the proxy has not told it every site yet.
    began: Instant,
    /// The same by the clock, in milliseconds since 1970: the state says it.
    began_ms: u64,
    /// The requests that wait for an app that starts.
    waiting: AtomicUsize,
}

/// A place among the requests that wait for an app that starts.
struct Waits<'a>(&'a AtomicUsize);

impl<'a> Waits<'a> {
    fn take(count: &'a AtomicUsize, most: usize) -> Option<Waits<'a>> {
        count.try_update(Ordering::SeqCst, Ordering::SeqCst, |have| (have < most).then_some(have + 1)).ok().map(|_| Waits(count))
    }
}

impl Drop for Waits<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What a request finds at its app.
#[must_use]
pub enum Entry {
    /// The app lets it in. What happens to the process from now on is no reason to send it away; it still needs a place of the app.
    Entered(Entered),
    /// The app takes no request now, and this is what the visitor is told. Its uploaded files can still be sent.
    Closed(Arc<Instance>, Refusal),
}

/// The proxy tells a runner that has just started of every site within seconds. A site that is still unknown after this is not coming.
const ANNOUNCED_BY: Duration = Duration::from_secs(30);

impl Runner {
    /// Makes the runner and starts its housekeeping thread. `sdt_mode` is how the `sdt.toml` of a version is read: `Built` for the
    /// files the proxy has checked, `Author` for a folder that is not packaged.
    ///
    /// # Errors
    ///
    /// 503 when the system gives no thread for the housekeeping. A runner without it would start apps and never end one that nobody asks for.
    pub fn start(ctx: Arc<Context>, sdt_mode: SdtMode) -> Result<Arc<Runner>, ApiError> {
        let runner = Arc::new(Runner { ctx, sdt_mode, file_numbers: AtomicU64::new(0), sites: Mutex::new(BTreeMap::new()), paused: Mutex::new(BTreeMap::new()), leaving: Mutex::default(), books: Mutex::new(BTreeMap::new()), refusals: Arc::default(), pools: Mutex::new(None), stopped: Mutex::new(false), wake: Condvar::new(), began: Instant::now(), began_ms: crate::logs::now_ms(), waiting: AtomicUsize::new(0) });
        let housekeeping = Arc::clone(&runner);
        let began = thread::Builder::new().name("azrun-housekeeping".to_string()).spawn(move || crate::fault::again("azrun", "the housekeeping", &|| *locked(&housekeeping.stopped), &mut || housekeeping.housekeeping()));
        began.map(|_| runner).map_err(|error| ApiError::new(503, format!("the system gave no thread for the housekeeping of this network: {error}")))
    }

    #[must_use]
    pub fn context(&self) -> &Arc<Context> {
        &self.ctx
    }

    fn book(&self, site: &str) -> Arc<Logs> {
        Arc::clone(locked(&self.books).entry(site.to_string()).or_insert_with(|| Logs::open(Some(self.ctx.home.join("logs").join(site)), &self.ctx.limits)))
    }

    /// What the kernel keeps the apps of this runner to.
    pub fn walls(&self) -> Kept {
        crate::engine::kept(&self.ctx.engine)
    }

    /// Why this runner runs no server functions; `None` when it does. The engine for them is in the program with the feature `sandbox`; without
    /// a sandbox at all none is needed.
    fn why_no_functions(&self) -> Option<String> {
        if self.ctx.engine != Engine::Direct && !cfg!(all(feature = "sandbox", target_os = "linux")) {
            return Some("this azrun was built without the engine for server functions (cargo build --features sandbox)".to_string());
        }
        crate::engine::may_start(self.walls()).err().map(|why| why.to_string())
    }

    /// The sandboxes of the server functions.
    ///
    /// # Errors
    ///
    /// 500 when the engine of the sandboxes cannot be made ready.
    fn pools(&self) -> Result<Arc<Pools>, ApiError> {
        if let Some(why) = self.why_no_functions() {
            return Err(ApiError::new(501, why));
        }
        let mut pools = locked(&self.pools);
        if let Some(pools) = &*pools {
            return Ok(Arc::clone(pools));
        }
        let limits = &self.ctx.limits;
        let starter: Arc<dyn Start> = match &self.ctx.engine {
            Engine::Direct => Arc::new(Direct::new()),
            Engine::Wasmer { tools, cache, kept, .. } => {
                let program = std::env::current_exe().map_err(|error| ApiError::new(500, format!("azrun does not find itself: {error}")))?;
                Arc::new(Sandboxes::new(&self.ctx.home, program, tools.clone(), cache.clone(), Arc::clone(&self.ctx.caps), Arc::clone(&self.refusals), crate::engine::Landlock::of(*kept)).map_err(|why| ApiError::new(500, why))?)
            }
        };
        let made = Pools::start(
            PoolLimits {
                sandboxes: limits.sandboxes,
                running_per_site: limits.sandboxes_per_site,
                ahead: limits.sandboxes_ahead,
                queue: limits.function_queue,
                queue_wait: Duration::from_secs(limits.function_queue_seconds),
                ..PoolLimits::default()
            },
            starter,
            &self.ctx.sandboxes,
        );
        *pools = Some(Arc::clone(&made));
        Ok(made)
    }

    /// Takes the server functions of a version: sandboxes stand by for it from now on.
    ///
    /// # Errors
    ///
    /// 409 when the site has functions of too many versions, 500 when the engine of the sandboxes cannot be made ready.
    pub fn announce_functions(&self, set: FunctionSet) -> Result<Value, ApiError> {
        let logs = self.book(&set.site);
        self.pools()?.announce(set, &logs).map_err(|why| ApiError::new(409, why))
    }

    /// Ends the sandboxes that stand by for a version.
    ///
    /// # Errors
    ///
    /// 404 for a version without functions.
    pub fn stop_functions(&self, site: &str, version: u64) -> Result<Value, ApiError> {
        let pools = locked(&self.pools).clone();
        if pools.is_some_and(|pools| pools.stop(site, version)) {
            return Ok(json!({ "site": site, "version": version, "state": "stopping" }));
        }
        Err(ApiError::new(404, format!("version {version} of {site} has no server functions here")))
    }

    /// Runs one call of a server function to its end.
    ///
    /// # Errors
    ///
    /// [`Failure`].
    pub fn call_function(&self, call: &Call<'_>) -> Result<Done, Failure> {
        let pools = locked(&self.pools).clone();
        pools.ok_or(Failure::Gone)?.call(call)
    }

    /// Reads the version folder the call names and starts the version.
    ///
    /// # Errors
    ///
    /// 400 for a version folder that cannot be read, 409 for a version number that runs with other files, 429 when the site or the
    /// runner runs as many versions as the limits allow, 500 for a folder or a process that cannot be made.
    pub fn announce(self: &Arc<Runner>, announce: &Announce) -> Result<Value, ApiError> {
        let plan = Plan::load_as(announce, &Options { mode: self.sdt_mode, program_version: AZPROXY_VERSION.to_string() }).map_err(|text| ApiError::new(400, text))?;
        self.add(plan)
    }

    /// Starts the version of a plan (the call [`Runner::announce`] makes after it has read the folder).
    ///
    /// # Errors
    ///
    /// As [`Runner::announce`].
    pub fn add(self: &Arc<Runner>, plan: Plan) -> Result<Value, ApiError> {
        let limits = &self.ctx.limits;
        let mut sites = self.sites_with(&plan.site, plan.version);
        self.may_start(&plan.site)?;
        let site = match sites.get_mut(&plan.site) {
            Some(site) => site,
            None => {
                let logs = self.book(&plan.site);
                let gate = Gate::new(usize::try_from(plan.run.limits.concurrency).unwrap_or(1));
                sites.entry(plan.site.clone()).or_insert(Site { shared: Arc::new(SiteShared::new(logs, gate)), live: None, had_live: false, wanted_live: None, switching: BTreeSet::new(), anew: BTreeMap::new(), copying: BTreeMap::new(), versions: BTreeMap::new(), schedule: None })
            }
        };
        // Announced as something else than the live version: it does not go live by itself any more when it is ready.
        if plan.mode != Mode::Live && site.wanted_live == Some(plan.version) {
            site.wanted_live = None;
        }
        // After a start of the runner the live version is announced first and is still starting when its preview comes: it counts as live, or
        // the preview would work on its database.
        let has_live = site.had_live || site.live.is_some() || site.wanted_live.is_some() || plan.apart;
        if let Some(existing) = site.versions.get(&plan.version).cloned() {
            if existing.is_running() || existing.state() == State::Draining {
                if existing.plan.dir != plan.dir || existing.plan.relay.as_ref().map(RelayLink::id) != plan.relay.as_ref().map(RelayLink::id) || existing.plan.outside.as_ref().map(Outside::id) != plan.outside.as_ref().map(Outside::id) {
                    return Err(ApiError::new(409, format!("version {} of {} runs from {} and the call names {}: a version number names one set of files", plan.version, plan.site, existing.plan.dir.display(), plan.dir.display())));
                }
                // It is ending to start anew: the last call says as what.
                if let Some(waiting) = site.anew.get_mut(&plan.version).filter(|_| existing.is_stopping()) {
                    *waiting = plan;
                    return Ok(existing.view());
                }
                // What becomes the site, or gets a share of its visitors, works on the folders of the site, and a preview beside a live version
                // never does. The folders of a process do not change, so the version starts anew.
                let own = plan.mode == Mode::Preview && has_live && site.live != Some(plan.version);
                if existing.is_running() && existing.on_own_folders().is_some_and(|have| have != own) {
                    self.start_anew(site, &existing, plan);
                    return Ok(existing.view());
                }
                // One thread waits for it, however often it is announced.
                if plan.mode == Mode::Live && site.live != Some(plan.version) && site.wanted_live.replace(plan.version) != Some(plan.version) {
                    self.activate_when_ready(&plan.site, plan.version, existing.clone());
                }
                return Ok(existing.view());
            }
            if existing.on_own_folders() == Some(true) {
                mounts::drop_preview(&self.ctx.home, &plan.site, plan.version);
            }
            site.versions.remove(&plan.version);
        }
        site.anew.remove(&plan.version);
        let running_here = site.copying.len() + site.versions.values().filter(|instance| instance.is_running()).count();
        if running_here >= limits.instances_per_site {
            return Err(ApiError::new(429, format!("{} already runs {running_here} versions and the most is {}: stop one with azrun stop or wait for a preview to end", plan.site, limits.instances_per_site)));
        }
        if site.shared.gate.base() as u64 != plan.run.limits.concurrency && !site.versions.values().any(|instance| instance.is_running() || instance.state() == State::Draining) {
            site.shared = Arc::new(site.shared.with_gate(Gate::new(usize::try_from(plan.run.limits.concurrency).unwrap_or(1))));
        }
        let (site_name, version, mode) = (plan.site.clone(), plan.version, plan.mode);
        // Its place among the versions of all networks, before anything is copied for it.
        let place = self.ctx.versions.place(limits.instances, |running| ApiError::new(429, format!("this runner already runs {running} versions and the most is {}: stop a preview first", limits.instances)))?;
        let prepare = || mounts::prepare(&self.ctx.home, &plan, has_live, limits.quota_walk_entries).map_err(|text| ApiError::new(500, text));
        let paths = if mode == Mode::Preview && has_live {
            site.copying.insert(version, plan.dir.clone());
            drop(sites);
            let copying = Copying { runner: self, site: &site_name, version };
            let paths = prepare();
            sites = copying.over();
            // The site may have gone to another network since the copy began, or the whole runner may end.
            let may = if *locked(&self.stopped) { Err(ApiError::new(503, "the runner stops")) } else { self.may_start(&site_name) };
            // What a copy left behind that stopped in the middle goes at once: often it stopped because the disk is full.
            match may.and(paths) {
                Ok(paths) => paths,
                Err(why) => {
                    mounts::drop_preview(&self.ctx.home, &site_name, version);
                    return Err(why);
                }
            }
        } else {
            prepare()?
        };
        let site = sites.get_mut(&site_name).ok_or_else(|| ApiError::new(404, format!("{site_name} is not announced")))?;
        let instance = place.start(|| Instance::start(plan, &self.ctx, &site.shared, paths).map_err(|text| ApiError::new(500, text)))?;
        site.shared.logs.line("runner", &format!("v{version} announced as {}", mode.word()));
        site.versions.insert(version, Arc::clone(&instance));
        if mode == Mode::Live {
            site.wanted_live = Some(version);
        }
        let view = instance.view();
        drop(sites);
        if mode == Mode::Live {
            self.activate_when_ready(&site_name, version, instance);
        }
        Ok(view)
    }

    /// # Errors
    ///
    /// 409 for a site whose files go over to another network just now, or went.
    fn may_start(&self, site: &str) -> Result<(), ApiError> {
        if locked(&self.leaving).contains(site) {
            return Err(ApiError::new(409, format!("the files of {site} are being copied from one network to another, so none of its versions starts here")));
        }
        Ok(())
    }

    /// The sites, at a moment when the folders of `version` are not being copied: a call about a version waits for its start.
    fn sites_with(&self, site: &str, version: u64) -> MutexGuard<'_, Sites> {
        loop {
            let sites = locked(&self.sites);
            if !sites.get(site).is_some_and(|site| site.copying.contains_key(&version)) {
                return sites;
            }
            drop(sites);
            thread::sleep(SWITCH_LOOK);
        }
    }

    /// Stops `existing`, whose folders do not go with `plan`, and adds `plan` when it has ended. A call that stops the
    /// version meanwhile stops the start, too.
    fn start_anew(self: &Arc<Runner>, site: &mut Site, existing: &Arc<Instance>, plan: Plan) {
        let (name, version) = (plan.site.clone(), plan.version);
        if existing.is_stopping() {
            return;
        }
        existing.logs().line("runner", &format!("v{version} starts anew as {}: a preview and the site do not work on the same folders", plan.mode.word()));
        site.anew.insert(version, plan);
        existing.stop();
        let (runner, existing) = (Arc::clone(self), Arc::clone(existing));
        let wait = Duration::from_secs(self.ctx.limits.kill_after_seconds + 5);
        crate::fault::begun("azrun", "a new start of one version", thread::Builder::new().name(format!("azrun-anew-v{version}")).spawn(move || crate::fault::hold("azrun", &azlin_contain::Wall::new(), "a new start of one version", || {
            if !existing.wait_ended(wait) {
                existing.logs().line("runner", &format!("v{version} did not end within {} seconds: it starts anew when it is announced again", wait.as_secs()));
                return;
            }
            if *locked(&runner.stopped) {
                return;
            }
            let plan = locked(&runner.sites).get_mut(&name).and_then(|site| site.anew.remove(&version));
            let Some(plan) = plan else { return };
            if let Err(error) = runner.add(plan) {
                existing.logs().line("runner", &format!("v{version} did not start anew: {}", error.text));
            }
        })));
    }

    /// A thread that waits for a version announced as live to be healthy, then switches to it.
    fn activate_when_ready(self: &Arc<Runner>, site: &str, version: u64, instance: Arc<Instance>) {
        let runner = Arc::clone(self);
        let site = site.to_string();
        let wait = Duration::from_secs(instance.plan.run.limits.start_seconds + 60);
        crate::fault::begun("azrun", "the switch to one version", thread::Builder::new().name(format!("azrun-activate-v{version}")).spawn(move || crate::fault::hold("azrun", &azlin_contain::Wall::new(), "the switch to one version", || {
            if let Err(why) = instance.wait_ready(wait) {
                instance.logs().line("runner", &format!("v{version} did not become live: {why}"));
                return;
            }
            let still_wanted = locked(&runner.sites).get(&site).is_some_and(|entry| entry.wanted_live == Some(version));
            if still_wanted {
                if let Err(error) = runner.switch(&site, version) {
                    instance.logs().line("runner", &format!("v{version} is healthy and the switch failed: {}", error.text));
                }
            }
        })));
    }

    /// Makes a ready version the live one of its site.
    ///
    /// # Errors
    ///
    /// 404 for an unknown site or version, 409 for a version that is not ready, 424 when a `before-switch` job of the version does
    /// not end with 0 (the old version stays live).
    pub fn switch(self: &Arc<Runner>, site_name: &str, version: u64) -> Result<Value, ApiError> {
        let (instance, shared) = loop {
            let mut sites = self.sites_with(site_name, version);
            let site = sites.get_mut(site_name).ok_or_else(|| ApiError::new(404, format!("{site_name} is not announced")))?;
            let instance = site.versions.get(&version).ok_or_else(|| ApiError::new(404, format!("{site_name} has no version {version}")))?;
            if site.live == Some(version) {
                return Ok(instance.view());
            }
            if site.switching.contains(&version) {
                // The runner switches by itself when a live version is ready, and the proxy asks for it, too: the second one waits for the first.
                drop(sites);
                thread::sleep(SWITCH_LOOK);
                continue;
            }
            if instance.state() != State::Ready {
                return Err(ApiError::new(409, format!("version {version} of {site_name} is {}, and a version is switched to when it is ready", instance.state().word())));
            }
            // A preview beside a live version works on a copy that is thrown away: as the live version it starts anew on the folders of the site.
            if instance.on_own_folders() == Some(true) {
                let mut plan = instance.plan.clone();
                plan.mode = Mode::Live;
                drop(sites);
                return self.add(plan);
            }
            let found = (Arc::clone(instance), Arc::clone(&site.shared));
            site.switching.insert(version);
            break found;
        };
        let _switching = Switching { runner: self, site: site_name, version };
        // Over all of its jobs: nobody takes the site to another network between two of them, or before the version is live.
        let Some(_work) = shared.works.begin(&format!("the switch to v{version}"), works::Kind::RunsThrough) else {
            return Err(ApiError::new(409, format!("the files of {site_name} are being copied to another network, so version {version} does not go live here")));
        };
        let kill_after = Duration::from_secs(self.ctx.limits.kill_after_seconds);
        let results = jobs::run_all(&instance, &When::BeforeSwitch, kill_after, &|| false);
        if let Some(bad) = results.iter().find(|result| !result.ok()) {
            shared.logs.line("runner", &format!("v{version}: the job {} did not end with 0 ({}); the live version stays", bad.name, bad.note));
            return Err(ApiError::new(424, format!("the job {} before the switch did not end with 0 ({}); the live version of {site_name} stays", bad.name, bad.note)));
        }
        let mut sites = locked(&self.sites);
        let site = sites.get_mut(site_name).ok_or_else(|| ApiError::new(404, format!("{site_name} is not announced")))?;
        if instance.state() != State::Ready {
            return Err(ApiError::new(409, format!("version {version} of {site_name} ended while its jobs ran")));
        }
        let before = site.live.replace(version);
        site.had_live = true;
        if site.wanted_live == Some(version) {
            site.wanted_live = None;
        }
        if let Some((_, old_schedule)) = site.schedule.take() {
            old_schedule.stop();
        }
        site.schedule = Some((version, Schedule::start(&instance, kill_after, locked(&self.paused).get(site_name).copied())));
        shared.logs.line("runner", &format!("v{version} is live"));
        if let Some(old) = before.filter(|number| *number != version).and_then(|number| site.versions.get(&number)).filter(|_| instance.plan.mode != Mode::Preview) {
            if !instance.plan.run.overlap {
                old.drain(old.plan.run.limits.drain_seconds);
            }
        }
        Ok(instance.view())
    }

    /// Stops one version (a version that is live leaves the site without one).
    ///
    /// # Errors
    ///
    /// 404 for an unknown site or version.
    pub fn stop_version(&self, site_name: &str, version: u64) -> Result<Value, ApiError> {
        let mut sites = self.sites_with(site_name, version);
        let site = sites.get_mut(site_name).ok_or_else(|| ApiError::new(404, format!("{site_name} is not announced")))?;
        site.anew.remove(&version);
        let instance = site.versions.get(&version).ok_or_else(|| ApiError::new(404, format!("{site_name} has no version {version}")))?;
        if site.live == Some(version) {
            site.live = None;
            if let Some((_, schedule)) = site.schedule.take() {
                schedule.stop();
            }
        }
        if site.wanted_live == Some(version) {
            site.wanted_live = None;
        }
        // It ends by itself when the requests in it have: a request that is cut off can leave the lock of its database behind.
        if instance.state() == State::Draining {
            return Ok(json!({ "site": site_name, "version": version, "state": "draining" }));
        }
        site.shared.logs.line("runner", &format!("v{version} is stopped by a call"));
        instance.stop();
        Ok(json!({ "site": site_name, "version": version, "state": "stopping" }))
    }

    /// A line of the runner in the log of a site.
    pub(crate) fn say(&self, site: &str, text: &str) {
        self.book(site).line("runner", text);
    }

    /// Ends every version of a site with its jobs and lets none start any more, until [`Runner::stays`]. It waits for the end of each, for `wait` at most.
    pub(crate) fn leaves(&self, site_name: &str, wait: Duration) -> Left {
        let (ending, works): (Vec<Arc<Instance>>, Arc<works::Works>) = {
            let mut sites = locked(&self.sites);
            let Some(site) = sites.get_mut(site_name) else {
                locked(&self.leaving).insert(site_name.to_string());
                return Left::Ended;
            };
            if let Err(name) = site.shared.works.close() {
                return Left::RunsThrough(name);
            }
            locked(&self.leaving).insert(site_name.to_string());
            if let Some((_, schedule)) = site.schedule.take() {
                schedule.stop();
            }
            site.live = None;
            site.wanted_live = None;
            site.anew.clear();
            (site.versions.values().map(Arc::clone).collect(), Arc::clone(&site.shared.works))
        };
        for instance in &ending {
            instance.stop();
        }
        // The jobs last: one of a version that nobody knows any more can still run.
        if ending.iter().all(|instance| instance.wait_ended(wait)) && works.wait_ended(wait) {
            Left::Ended
        } else {
            Left::NotInTime
        }
    }

    /// Lets no version of a site start until [`Runner::stays`]. False, and nothing is changed, when one runs, ends just now, or is a preview that the
    /// folders of the site are copied for, or when a job of the site runs.
    pub(crate) fn keeps_out(&self, site_name: &str) -> bool {
        let sites = locked(&self.sites);
        let has_ended = |site: &Site| site.copying.is_empty() && site.versions.values().all(|version| version.wait_ended(Duration::ZERO));
        // The last question changes something: no job begins from here on.
        let is_empty = sites.get(site_name).is_none_or(|site| has_ended(site) && site.shared.works.close_at_rest());
        if is_empty {
            locked(&self.leaving).insert(site_name.to_string());
        }
        is_empty
    }

    /// The versions of the site may start here again, and their jobs run.
    pub(crate) fn stays(&self, site_name: &str) {
        let sites = locked(&self.sites);
        locked(&self.leaving).remove(site_name);
        if let Some(site) = sites.get(site_name) {
            site.shared.works.open();
        }
    }

    /// Takes an order of the owner for the setup of a version ([`crate::setup`]). The state of the version says how it went.
    ///
    /// # Errors
    ///
    /// 404 for an unknown site or version; otherwise as [`Instance::order`].
    pub fn set_up(&self, order: Order) -> Result<Value, ApiError> {
        let instance = {
            let sites = self.sites_with(&order.site, order.version);
            let site = sites.get(&order.site).ok_or_else(|| ApiError::new(404, format!("{} is not announced", order.site)))?;
            Arc::clone(site.versions.get(&order.version).ok_or_else(|| ApiError::new(404, format!("{} has no version {}", order.site, order.version)))?)
        };
        instance.order(order).map_err(|(status, text)| ApiError::new(status, text))?;
        Ok(instance.view())
    }

    /// Ends the process of a version and starts it again.
    ///
    /// # Errors
    ///
    /// 404 for an unknown site or version.
    pub fn restart_version(&self, site_name: &str, version: u64) -> Result<Value, ApiError> {
        let sites = self.sites_with(site_name, version);
        let site = sites.get(site_name).ok_or_else(|| ApiError::new(404, format!("{site_name} is not announced")))?;
        let instance = site.versions.get(&version).ok_or_else(|| ApiError::new(404, format!("{site_name} has no version {version}")))?;
        site.shared.logs.line("runner", &format!("v{version} restarts by a call"));
        instance.restart(Wish::Ordered);
        Ok(instance.view())
    }

    /// The instance a request is for: the live version, or the version the proxy names (a preview). Whether the app takes the request is not
    /// asked here: [`Runner::enter`] does both in one step.
    fn find(&self, site_name: &str, version: Option<u64>) -> Result<Arc<Instance>, Refusal> {
        let sites = locked(&self.sites);
        let Some(site) = sites.get(site_name) else {
            return Err(Refusal { status: 503, retry_after: Some(5), text: format!("{site_name} is not announced to the runner yet: try again in a moment"), app: Stands::NotKnown });
        };
        match version {
            Some(number) if site.copying.contains_key(&number) => Err(Refusal { status: 503, retry_after: Some(5), text: "the app is starting: try again in a moment".to_string(), app: Stands::Starting }),
            Some(number) => site.versions.get(&number).map(Arc::clone).ok_or_else(|| Refusal { status: 404, retry_after: None, text: format!("{site_name} has no version {number}"), app: Stands::NotKnown }),
            None => match site.live.and_then(|number| site.versions.get(&number)) {
                Some(instance) => Ok(Arc::clone(instance)),
                None => {
                    let has = |stands: Stands| site.versions.values().any(|instance| instance.stands() == stands);
                    let (app, text) = if has(Stands::Starting) {
                        (Stands::Starting, format!("the app of {site_name} is starting: try again in a moment"))
                    } else if has(Stands::Unset) {
                        (Stands::Unset, format!("{site_name} is not set up yet"))
                    } else if has(Stands::Failed) {
                        (Stands::Failed, format!("no version of {site_name} is live: its first start failed"))
                    } else {
                        (Stands::Stopped, format!("no version of {site_name} is live yet"))
                    };
                    Err(Refusal { status: 503, retry_after: Some(5), text, app })
                }
            },
        }
    }

    /// [`Runner::find`] for a test, which looks at an instance and sends no request.
    #[cfg(test)]
    pub(crate) fn lookup(&self, site_name: &str, version: Option<u64>) -> Result<Arc<Instance>, Refusal> {
        self.find(site_name, version)
    }

    /// Finds the app of a request and has the request let in, in one step: an app whose process ends a moment later still owes this request its
    /// next process. While the app starts the request waits, `patience` at most: a visitor gets the page a moment later instead of a sentence that
    /// asks to try again. An app that failed is not waited for.
    ///
    /// # Errors
    ///
    /// A [`Refusal`] with the status, the `Retry-After` and the sentence for the visitor, when there is no such app.
    pub fn enter(&self, site_name: &str, version: Option<u64>, patience: Duration) -> Result<Entry, Refusal> {
        let until = Instant::now() + patience;
        let mut place = None;
        loop {
            let entry = self.find(site_name, version).map(|instance| match instance.enter() {
                Ok(entered) => Entry::Entered(entered),
                Err(refusal) => Entry::Closed(instance, refusal),
            });
            let coming = match &entry {
                Ok(Entry::Entered(_)) => false,
                Ok(Entry::Closed(_, refusal)) | Err(refusal) => self.is_coming(site_name, refusal.app),
            };
            if !coming || Instant::now() >= until {
                return entry;
            }
            if place.is_none() {
                place = Waits::take(&self.waiting, self.ctx.limits.start_waiting);
            }
            if place.is_none() {
                return entry;
            }
            thread::sleep(Duration::from_millis(50));
        }
    }

    /// Whether an app that stands like this will soon be one that answers.
    fn is_coming(&self, site_name: &str, stands: Stands) -> bool {
        match stands {
            Stands::Starting => true,
            // A runner that has just started is told of its sites one after the other.
            Stands::NotKnown => self.began.elapsed() < ANNOUNCED_BY && !locked(&self.sites).contains_key(site_name),
            Stands::Started | Stands::Unset | Stands::Stopped | Stands::Failed => false,
        }
    }

    /// The state of the runner and of one site or all.
    ///
    /// # Errors
    ///
    /// 404 when `only` names a site that is not announced.
    pub fn state(&self, only: Option<&str>) -> Result<Value, ApiError> {
        let functions = locked(&self.pools).clone().map(|pools| pools.view(only));
        let sites = locked(&self.sites);
        if let Some(name) = only {
            if !sites.contains_key(name) && functions.as_ref().is_none_or(|functions| functions["sites"].get(name).is_none()) {
                return Err(ApiError::new(404, format!("{name} is not announced")));
            }
        }
        let mut list = serde_json::Map::new();
        for (name, site) in sites.iter().filter(|(name, _)| only.is_none_or(|wanted| wanted == name.as_str())) {
            let copying = site.copying.iter().map(|(version, dir)| json!({ "version": version, "mode": Mode::Preview.word(), "state": State::Starting.word(), "own_folders": true, "dir": dir.display().to_string() }));
            let versions: Vec<Value> = site.versions.values().map(|instance| instance.view()).chain(copying).collect();
            let folders: Vec<Value> = site
                .versions
                .get(&site.live.unwrap_or(0))
                .map(|instance| {
                    instance
                        .mounts()
                        .iter()
                        .filter_map(|path| path.persist.as_ref().map(|persist| json!({ "name": persist.name, "path": path.host.display().to_string(), "quota_mb": persist.quota_mb, "exclusive": persist.exclusive })))
                        .collect()
                })
                .unwrap_or_default();
            // A version with workers has a gate of its own.
            let gate = site.live.and_then(|number| site.versions.get(&number)).map_or(&site.shared.gate, |instance| instance.gate());
            let site_json = json!({
                "live": site.live,
                "wanted_live": site.wanted_live,
                "versions": versions,
                "folders": folders,
                // What the kernel refused the engines of its apps ([`crate::refusals`]).
                "refused": site.shared.logs.refusals.view(),
                "gate": { "places": gate.total(), "free": gate.free(), "waiting": gate.waiting() },
            });
            list.insert(name.clone(), site_json);
        }
        Ok(json!({
            "program": "azrun",
            // All counts below begin with the runner. The watch of azproxy adds up what was refused, and knows a new runner by this.
            "began_ms": self.began_ms,
            // The proxy asks before it sends an app with a database here: a runner that does not say it starts the app without one.
            "relay_links": true,
            // The same for server functions: the calls /v1/functions and /v1/call.
            "server_functions": self.why_no_functions().is_none(),
            "no_functions": self.why_no_functions(),
            "functions": functions,
            "functions_refused": self.refusals.view(),
            "version": crate::VERSION,
            // What the kernel keeps the apps to ([`Kept::word`]).
            "walls": self.walls().word(),
            // Whether an app that takes too much ends alone ([`crate::words::Standing::word`]).
            "memory_cap": self.ctx.caps.standing().word(),
            // What the runner and its apps hold and may hold, in MiB; null for a runner that is no service.
            "memory": crate::room::of_the_service().map(|(held, most)| json!({ "held": held, "most": most })),
            "ports": { "first": self.ctx.limits.port_first, "last": self.ctx.limits.port_last, "leased": self.ctx.ports.leased() },
            "sites": list,
        }))
    }

    /// The numbers for the files that are being written.
    #[must_use]
    pub fn file_numbers(&self) -> &AtomicU64 {
        &self.file_numbers
    }

    /// A folder of a site for the calls of [`crate::files`]. The site need not be announced: a server that joins has its files before its app
    /// starts.
    ///
    /// # Errors
    ///
    /// 400 for a name that is no folder of a site.
    pub fn folder(&self, site_name: &str, folder: &str) -> Result<Folder, ApiError> {
        if !plain_name(site_name) || !plain_name(folder) {
            return Err(ApiError::new(400, "the call names no folder of a site"));
        }
        Ok(Folder { path: mounts::live_folder(&self.ctx.home, site_name, folder, 0, false), old: mounts::old_folder(&self.ctx.home, site_name, folder), notes: Notes::of(&self.ctx.home, site_name, folder), keep_free: crate::files::KEEP_FREE })
    }

    /// Whether a persistent folder of a site holds a file. The site need not be announced: a server that joins a network says so of the
    /// apps it ran before.
    ///
    /// # Errors
    ///
    /// 400 for a name that is no folder of a site, 500 for a folder that cannot be read.
    pub fn has_files(&self, site_name: &str, folder: &str) -> Result<Value, ApiError> {
        if !plain_name(site_name) || !plain_name(folder) {
            return Err(ApiError::new(400, "the call names no folder of a site"));
        }
        let path = mounts::live_folder(&self.ctx.home, site_name, folder, 0, false);
        let files = mounts::has_files(&path, self.ctx.limits.quota_walk_entries).map_err(|error| ApiError::new(500, format!("{}: {error}", path.display())))?;
        Ok(json!({ "site": site_name, "folder": folder, "files": files }))
    }

    /// Pauses every job of a site for `seconds` (0 ends it; at most ten minutes are taken), whether it is announced yet or not.
    pub fn pause_jobs(&self, site_name: &str, seconds: u64) -> Value {
        let until = (seconds > 0).then(|| Instant::now() + Duration::from_secs(seconds.min(600)));
        let mut paused = locked(&self.paused);
        paused.retain(|_, until| *until > Instant::now());
        match until {
            Some(until) => paused.insert(site_name.to_string(), until),
            None => paused.remove(site_name),
        };
        drop(paused);
        if let Some((_, schedule)) = locked(&self.sites).get(site_name).and_then(|site| site.schedule.as_ref()) {
            schedule.pause(until);
        }
        json!({ "site": site_name, "paused_seconds": seconds.min(600) })
    }

    /// Leaves the jobs on a clock of a site to another server for `seconds` (0 takes them back; at most ten minutes are taken).
    ///
    /// # Errors
    ///
    /// 404 for a site that is not announced.
    pub fn hold_jobs(&self, site_name: &str, seconds: u64) -> Result<Value, ApiError> {
        let sites = locked(&self.sites);
        let site = sites.get(site_name).ok_or_else(|| ApiError::new(404, format!("{site_name} is not announced")))?;
        if let Some((_, schedule)) = &site.schedule {
            schedule.hold(Duration::from_secs(seconds.min(600)));
        }
        Ok(json!({ "site": site_name, "held_seconds": seconds.min(600) }))
    }

    /// The last lines of the log of a site.
    ///
    /// # Errors
    ///
    /// 404 for a site that is not announced.
    pub fn logs(&self, site_name: &str, lines: usize) -> Result<Vec<String>, ApiError> {
        let logs = locked(&self.books).get(site_name).map(Arc::clone);
        logs.map(|logs| logs.tail(lines)).ok_or_else(|| ApiError::new(404, format!("{site_name} is not announced")))
    }

    /// Stops every version and waits for the processes (TERM, then KILL after the grace).
    pub fn shutdown(&self) {
        *locked(&self.stopped) = true;
        self.wake.notify_all();
        if let Some(pools) = &*locked(&self.pools) {
            pools.shutdown();
        }
        let instances: Vec<Arc<Instance>> = {
            let mut sites = locked(&self.sites);
            for site in sites.values_mut() {
                if let Some((_, schedule)) = site.schedule.take() {
                    schedule.stop();
                }
            }
            sites.values().flat_map(|site| site.versions.values().map(Arc::clone)).collect()
        };
        for instance in &instances {
            instance.stop();
        }
        let wait = Duration::from_secs(self.ctx.limits.kill_after_seconds + 5);
        for instance in &instances {
            let _ = instance.wait_ended(wait);
        }
    }

    fn housekeeping(self: &Arc<Runner>) {
        let mut next_quota = Instant::now() + Duration::from_secs(60);
        let mut next_look = Instant::now();
        loop {
            {
                let stopped = locked(&self.stopped);
                if *stopped {
                    return;
                }
                let (stopped, _) = self.wake.wait_timeout(stopped, Duration::from_secs(1)).unwrap_or_else(PoisonError::into_inner);
                if *stopped {
                    return;
                }
            }
            let check_quotas = Instant::now() >= next_quota;
            if check_quotas {
                next_quota = Instant::now() + Duration::from_secs(60);
            }
            self.sweep(check_quotas, Duration::from_secs(self.ctx.limits.idle_minutes * 60));
            let began = Instant::now();
            if began >= next_look {
                self.keep_the_disk_free();
                // Counting many files is work for a disk that is busy already.
                next_look = Instant::now() + began.elapsed() * 10;
            }
        }
    }

    /// Ends the apps that hold more in a folder than their quota, when the disk has less than twice of what stays free on it
    /// ([`crate::limits::Limits::stay_free_bytes`]). A full disk stops the database of every site. Example: a plugin writes its log without an end; the
    /// app was told a minute ago that its folder is full and goes on. Its state is failed, and the reason names the folder. An app within its quota
    /// goes on, however full the disk is. The proxy starts the version again after some minutes, and by then there is room or it ends again.
    pub fn keep_the_disk_free(&self) {
        let limits = &self.ctx.limits;
        if crate::files::free(&self.ctx.home).is_none_or(|free| free >= limits.stay_free_bytes.saturating_mul(2)) {
            return;
        }
        // Counted without the lock: every request needs the sites.
        let running: Vec<Arc<Instance>> = locked(&self.sites).values().flat_map(|site| site.versions.values()).filter(|instance| matches!(instance.state(), State::Ready | State::Starting)).map(Arc::clone).collect();
        for instance in running {
            if let Some((folder, mib, quota)) = mounts::over_its_quota(instance.mounts(), limits.quota_walk_entries) {
                instance.restart(Wish::FillsTheDisk(format!("the folder {folder} holds {mib} MiB, its quota is {quota} MiB, and the disk of the server is nearly full: delete files, or raise quota_mb and make room on the disk")));
            }
        }
    }

    /// One round of housekeeping: a preview that nobody asked for in `idle` ends, ended versions are forgotten, quotas are checked. What takes long with
    /// many files, counting them and deleting them, is done after the sites are free again: every request needs them.
    pub fn sweep(&self, check_quotas: bool, idle: Duration) {
        let mut to_count: Vec<(String, Arc<SiteShared>, Arc<Instance>)> = Vec::new();
        let mut sites = locked(&self.sites);
        for (name, site) in sites.iter_mut() {
            let live = site.live;
            for (number, instance) in &site.versions {
                if instance.plan.mode == Mode::Preview && Some(*number) != live && instance.state() == State::Ready && instance.idle_for() >= idle && instance.in_flight() == 0 {
                    site.shared.logs.line("runner", &format!("v{number} is a preview that nobody asked for in {} minutes: it stops", idle.as_secs() / 60));
                    instance.stop();
                }
            }
            let ended: Vec<u64> = site.versions.iter().filter(|(number, instance)| instance.state() == State::Stopped && Some(**number) != live).map(|(number, _)| *number).collect();
            for number in ended {
                if let Some(instance) = site.versions.remove(&number) {
                    crate::engine::forget(&self.ctx.home, instance.run_dir());
                    if instance.plan.mode == Mode::Preview {
                        mounts::drop_preview(&self.ctx.home, name, number);
                    }
                }
            }
            if site.live.is_some_and(|number| site.versions.get(&number).is_some_and(|instance| instance.state() == State::Stopped)) {
                site.live = None;
            }
            if check_quotas {
                to_count.extend(site.live.and_then(|number| site.versions.get(&number)).map(|instance| (name.clone(), Arc::clone(&site.shared), Arc::clone(instance))));
            }
        }
        drop(sites);
        for (name, shared, instance) in to_count {
            for (folder, check) in mounts::check_quotas(&self.ctx.home, &name, instance.mounts(), self.ctx.limits.quota_walk_entries) {
                if check.over {
                    shared.logs.line("runner", &format!("the folder {folder} holds {} MiB and its quota is over: writes to it are refused until it is below", check.usage.bytes / (1024 * 1024)));
                }
                if let Err(error) = check.told {
                    shared.logs.line("runner", &format!("the app does not hear whether the folder {folder} is full: {error}"));
                }
            }
        }
        crate::gone::empty(&self.ctx.home);
    }
}

#[cfg(test)]
#[path = "runner_test.rs"]
mod tests;
