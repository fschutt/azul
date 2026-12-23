//! What a proxy does before its ports open, in this order: the live versions are loaded, the other servers are known and where each app
//! runs, the plans and the pauses are applied. Each step takes what the one before it gives, and only the last one gives [`Ready`],
//! which [`super::open_ports`] asks for. So a port that opens too early does not compile.
//!
//! Too early means: a request goes to the runner of this server although the app runs on another one, and writes into old files; or a
//! visitor gets a version that is held back, or the page of a paused site from one that is not paused.

use std::{
    collections::BTreeSet,
    io::Write as _,
    sync::{mpsc, Arc, PoisonError},
    thread,
    time::{Duration, Instant},
};

use super::{load_current, load_current_with_pool, Fleet, SiteRun};
use crate::{
    limits::Limits,
    memory::MemoryPool,
    peers::hub::Hub,
    plan::Plan,
    rollout,
    server::{Clock, Shared},
    site::Site,
    store::Store,
};

/// How long the ports stay closed after a start while the live versions are loaded. A closed port sends a browser to the next address of
/// the name, which is another server of the network; a 503 does not.
pub const CLOSED_AT_MOST: Duration = Duration::from_secs(20);

/// The live versions are loaded, or their time was up.
pub struct Loaded(Fleet);

/// The other servers are known, and where each app runs.
pub struct Placed(Fleet);

/// The ports may open. Only [`Placed::plan`] makes one.
pub struct Ready(Fleet);

/// The first step. `patience` is the time for the live versions: without one they are there already ([`Fleet::open`] loaded them).
pub fn load(fleet: Fleet, patience: Option<Duration>, log: &mut dyn FnMut(&str)) -> Loaded {
    if let Some(patience) = patience.filter(|patience| !patience.is_zero()) {
        load_all(&fleet, patience, log);
    }
    Loaded(fleet)
}

impl Loaded {
    /// What the runner has and where the apps run: those that run already go on without a pause.
    pub fn place(self, clock: &Clock, log: &mut dyn FnMut(&str)) -> Placed {
        let Loaded(fleet) = self;
        match Hub::new(&fleet.proxy, &fleet.sites, clock) {
            Ok(hub) => {
                let hub = Arc::new(hub);
                hub.look_at_runner();
                hub.settle_seats();
                for run in fleet.runs.values() {
                    run.shared.set_hub(Arc::clone(&hub));
                }
                fleet.sites.set_hub(hub);
            }
            // A proxy with no key yet is in no network.
            Err(failure) => log(&format!("network: not started: {}", failure.message)),
        }
        Placed(fleet)
    }
}

impl Placed {
    /// The shares of the rollouts and the previews of the sites that are loaded, and which of them are paused: until its version was there,
    /// a site was taken for paused when any was. One that comes later takes its plan with its version ([`load_first`]), and the next look
    /// at the folders says whether it is paused.
    pub fn plan(self, log: &mut dyn FnMut(&str)) -> Ready {
        let Placed(fleet) = self;
        for run in fleet.runs.values().filter(|run| run.shared.get().is_some()) {
            if let Some(note) = take_plan(&run.store, &fleet.limits, &run.shared, Some(fleet.sites.memory())) {
                log(&format!("{}: {note}", run.host));
            }
        }
        fleet.settle_pauses(&mut |_| {});
        for run in fleet.runs.values().filter(|run| run.shared.get().is_some() && run.shared.is_paused()) {
            log(&format!("{}: paused: visitors get a short page and 503", run.host));
        }
        Ready(fleet)
    }
}

impl Ready {
    /// The sites, for the ports that open now.
    pub(super) fn into_fleet(self) -> Fleet {
        self.0
    }
}

/// Applies the plan of a site ([`rollout::take_with_memory`]) and the owner's word to its browsers. Gives a sentence while something waits.
#[must_use]
pub fn take_plan(store: &Store, limits: &Limits, shared: &Shared, memory: Option<&MemoryPool>) -> Option<String> {
    let note = rollout::take_with_memory(store, limits, shared, memory);
    shared.desk.set_switch(crate::webclient::switch::load(store));
    note
}

/// What the plan says about the version that `state/current` names, before a visitor sees it.
enum Named {
    /// It may be shown.
    Open,
    /// A share of the visitors gets the new version: the plan says which of the two is the live one.
    Shared,
    /// The new version of the plan is held back.
    Held { new: [u8; 32] },
    /// The plan cannot be read, so nobody can say it: the site goes on with the version that was named last, and tells the owner.
    NotKnown,
}

fn named(store: &Store) -> Named {
    match Plan::load(store).map(|plan| plan.rollout) {
        Ok(Some(rollout)) if rollout.old.is_some() => match rollout.percent {
            0 => Named::Held { new: rollout.new },
            1..=99 => Named::Shared,
            _ => Named::Open,
        },
        Ok(_) => Named::Open,
        Err(_) => Named::NotKnown,
    }
}

/// Loads the live version of a site that has none in memory yet, together with its plan: `state/current` may name a version that is held
/// back, and nobody gets that one, not for a moment. A second caller waits for the first and finds it done.
pub fn load_first(store: &Store, limits: &Limits, shared: &Shared, memory: Option<&MemoryPool>, log: &mut dyn FnMut(&str)) {
    let _loads = shared.loads.lock().unwrap_or_else(PoisonError::into_inner);
    if shared.get().is_some() {
        return;
    }
    let named = named(store);
    match named {
        Named::Held { .. } | Named::Shared => {
            if let Some(note) = take_plan(store, limits, shared, memory) {
                log(&note);
            }
            if let Some(site) = shared.get() {
                say_live(&site, log);
                return;
            }
        }
        Named::NotKnown => log("the plan of this site cannot be read: visitors get the version that was named last, which may be one that you held back"),
        Named::Open => {}
    }
    let loaded = match memory {
        Some(pool) => load_current_with_pool(store, limits, &store.site_name().unwrap_or_default(), shared.is_pinned(), pool, log),
        None => load_current(store, limits, log),
    };
    let Some(site) = loaded else { return };
    if matches!(named, Named::Held { new } if new == site.root) {
        log(&format!("version {} is held back and the one before it cannot be loaded: the site waits for a version", site.version));
        return;
    }
    shared.desk.set_switch(crate::webclient::switch::load(store));
    say_live(&site, log);
    shared.set(site);
}

fn say_live(site: &Site, log: &mut dyn FnMut(&str)) {
    log(&format!("live at the start: version {} ({} files)", site.version, site.files().len()));
}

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
        let (tx, run, limits, memory): (_, Arc<SiteRun>, _, _) = (tx.clone(), Arc::clone(run), fleet.limits.clone(), Arc::clone(fleet.sites.memory()));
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
        if let Err(error) = started {
            log(&format!("{host}: no thread to load it before the ports open: {error}"));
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
