//! The updates of the servers: every azproxy, azrun and azci of every network, the version it runs, the newest signed release,
//! and whether the two are the same. An update goes to one server of a network first and takes everything back when one fails;
//! a rollback starts the programs again that ran before. And two ways to take over what is there: the folder of an azproxy
//! command line, and a server that somebody installed.
//!
//! The model is the core crate's (`fleet`), the seam is `FleetBackend`; the machines of azci are the ones of the mesh screen
//! (`ws_mesh`), updated by it one after the other. This file decides who acts and what is open, and asks its host to start
//! the calls on a worker. It reaches nothing but what [`Facts`] and the model give it (`screen`).

use std::{collections::{BTreeMap, BTreeSet}, sync::Arc};

use azlin_update_flow::{flow::{End, Report}, journal::Stage};
use azworkspace_core::{
    admin_model::{Id, Workspace},
    checks::Level,
    fleet::{newer, FleetBackend, FleetError, ListSent, Newest, Reach, ServerSeen, SiteChoice, SiteParts, Step, TakeOver},
    mesh::{Machine, UpdateState},
    networks::{NetworkKind, NotYet, Sent},
    pages::PagesCtx,
    words::Words,
};

use crate::{
    screen::{self, Facts},
    ws_changes_ui::day_and_clock,
    ws_lines::{Line, Place},
    ws_mesh::Named,
    ws_sign_out::{Kind, Left},
};

/// How often the servers and the release are looked at while the app runs, in seconds.
pub(crate) const LOOK_EVERY_SECS: u64 = 3600;

/// What lies over the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FleetSheet {
    /// The question before the servers of a network go back to the programs of before.
    Back { network: Id },
    /// The keys of an imported folder are in the keyring, and still in these files.
    Keys { files: Vec<String> },
}

/// What the buttons do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FleetAct {
    /// Reads the release and asks the servers.
    Look,
    /// Brings the servers of a network to the release (`None`: of every network, and the machines of azci).
    Update(Option<Id>),
    /// Brings these servers of a group to the release, for a page that needs it ([`crate::ws_connect`]).
    UpdateThese { group: Id, proxies: Vec<String> },
    /// Updates these parts of a site (their ids).
    UpdateSite { host: String, parts: Vec<String> },
    /// Takes the last update of a site back, or decides about one that waits.
    ChooseSite { host: String, choice: SiteChoice },
    /// Puts the app runner on the server of this proxy.
    Runner { network: Id, proxy: String },
    /// Opens the question before a rollback.
    AskBack(Id),
    Back(Id),
    /// Whether a network updates by itself.
    Auto { network: Id, on: bool },
    /// Opens the folder dialog of the system.
    PickFolder,
    /// The folder of an azproxy command line that was picked.
    Import(String),
    /// Takes over what runs on this server.
    Adopt(Id),
    /// Signs the server list of a network anew and gives it out.
    Publish(Id),
    /// Deletes the key files of the open sheet.
    DeleteKeys,
    /// The updates of the apps: AzWorkspace is there.
    OpenApps,
    Close,
}

/// An update or a rollback, as the page shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Run {
    pub(crate) network: Id,
    pub(crate) back: bool,
    pub(crate) running: bool,
    /// The proxies that it updates or takes back; none when it only puts an app runner in place.
    pub(crate) proxies: Vec<String>,
    /// The proxies with where each is.
    pub(crate) steps: BTreeMap<String, Step>,
}

impl Run {
    /// Whether it is under way and brings all of `proxies` to the release.
    pub(crate) fn updates(&self, proxies: &[String]) -> bool {
        self.running && !self.back && proxies.iter().all(|proxy| self.proxies.contains(proxy))
    }
}

/// An update of a site that runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SiteRun {
    pub(crate) host: String,
    pub(crate) parts: Vec<String>,
    /// The step that it is at; `None` until the first one begins.
    pub(crate) stage: Option<Stage>,
}

/// An update of a site that ended while the window was open, with the parts that it was about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SiteEnded {
    pub(crate) parts: Vec<String>,
    pub(crate) report: Report,
}

/// What the screen holds.
#[derive(Clone, Debug, Default)]
pub(crate) struct FleetUi {
    /// The newest release, or why it could not be read (`None` until the first look).
    pub(crate) newest: Option<Result<Newest, Words>>,
    /// What each proxy said last, by its name.
    pub(crate) seen: BTreeMap<String, Result<ServerSeen, Words>>,
    /// When the servers were asked last (seconds since 1970; 0: not yet).
    pub(crate) looked_at: u64,
    pub(crate) run: Option<Run>,
    /// The networks that follow the one that runs ("Update all").
    pub(crate) later: Vec<Id>,
    /// The parts of the sites of this computer, or why they could not be read (`None` until the first look).
    pub(crate) sites: Option<Result<Vec<SiteParts>, Words>>,
    pub(crate) site_run: Option<SiteRun>,
    /// How the last update of a site ended.
    pub(crate) site_ended: BTreeMap<String, SiteEnded>,
    /// The sites that follow, with the parts to update.
    pub(crate) later_sites: Vec<(String, Vec<String>)>,
    /// The machines of azci that follow.
    pub(crate) machines: Vec<Named>,
    /// The servers that a server list named and this workspace has no login for.
    pub(crate) others: Vec<(String, String)>,
    /// The servers that were looked at and run neither azproxy nor azci.
    pub(crate) bare: BTreeSet<Id>,
}

impl FleetUi {
    /// Nobody is signed in any more: what runs reaches its end on its worker, and nothing follows it. Until then it counts as running:
    /// a second update, an import or a removal would take the way back away from it.
    pub(crate) fn no_more(&mut self) {
        self.later.clear();
        self.later_sites.clear();
        self.machines.clear();
    }

    /// Whether "Update all" has more to do after the one that runs.
    pub(crate) fn has_more(&self) -> bool {
        !self.later.is_empty() || !self.later_sites.is_empty() || !self.machines.is_empty()
    }

    /// The update that was to follow was thrown away with the other work of somebody who signed out: it never began.
    pub(crate) fn never_began(&mut self) {
        self.run = None;
        self.site_run = None;
        self.no_more();
    }

    /// Whether an update or a rollback is on its way.
    pub(crate) fn running(&self) -> bool {
        self.run.as_ref().is_some_and(|run| run.running) || self.site_run.is_some()
    }

    /// The release, when it was read.
    pub(crate) fn release(&self) -> Option<&Newest> {
        self.newest.as_ref().and_then(|newest| newest.as_ref().ok())
    }

    /// The newer AzWorkspace of the release.
    pub(crate) fn newer_app(&self) -> Option<&str> {
        self.release().and_then(|newest| newest.workspace.as_deref()).filter(|version| newer(version, env!("CARGO_PKG_VERSION")))
    }
}

/// How the servers of a network stand.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Tally {
    pub(crate) all: usize,
    pub(crate) outdated: usize,
    /// The ones that did not answer, or were not asked yet.
    pub(crate) silent: usize,
    /// The ones that keep programs a rollback can start.
    pub(crate) kept: usize,
}

/// The id that stands for a network for the servers that are in none: a server that was found by itself, whose network this workspace
/// has no signed list of. They are updated like a network, one after the other.
pub(crate) const ALONE: &str = "alone";

/// The proxies of the network `id`, or for [`ALONE`] the ones that are in no network.
pub(crate) fn proxies_of(model: &Workspace, id: &str) -> Vec<String> {
    if id != ALONE {
        return model.network_proxies(id);
    }
    let listed: Vec<String> = model.networks_of_kind(NetworkKind::Pages).iter().flat_map(|network| model.network_proxies(&network.id)).collect();
    all_proxies(model).into_iter().filter(|proxy| !listed.contains(proxy)).collect()
}

/// The name a sentence calls a group by: the one of the network, or for [`ALONE`] the names of the servers.
pub(crate) fn group_name(model: &Workspace, id: &str) -> String {
    if id != ALONE {
        return model.network(id).map(|network| network.name.clone()).unwrap_or_default();
    }
    names_of(model, proxies_of(model, ALONE).iter())
}

/// The names of the servers of these proxies.
fn names_of<'a>(model: &Workspace, proxies: impl Iterator<Item = &'a String>) -> String {
    let name = |proxy: &String| model.server_of_program(proxy, azworkspace_core::installs::Program::Azproxy).map_or_else(|| proxy.clone(), |server| server.name.clone());
    proxies.map(name).collect::<Vec<_>>().join(", ")
}

/// Every group that has servers of its own: the networks of pages, then [`ALONE`] when a server is in none.
pub(crate) fn groups(model: &Workspace) -> Vec<Id> {
    let mut ids: Vec<Id> = model.networks_of_kind(NetworkKind::Pages).into_iter().map(|network| network.id.clone()).collect();
    if !proxies_of(model, ALONE).is_empty() {
        ids.push(ALONE.to_string());
    }
    ids
}

/// What the Updates tile of the Overview says of the servers: how many are out of date; `None` when there are servers and nobody looked
/// at one yet.
pub(crate) fn outdated_servers(st: &FleetUi, model: &Workspace) -> Option<usize> {
    let all: Vec<Tally> = groups(model).iter().map(|id| tally(st, model, id)).collect();
    let nobody_looked = all.iter().any(|one| one.all > 0) && all.iter().all(|one| one.silent == one.all);
    (!nobody_looked).then(|| all.iter().map(|one| one.outdated).sum())
}

/// Counts the servers of the group `id`.
pub(crate) fn tally(st: &FleetUi, model: &Workspace, id: &str) -> Tally {
    let mut tally = Tally::default();
    for proxy in proxies_of(model, id) {
        tally.all += 1;
        match st.seen.get(&proxy) {
            Some(Ok(seen)) => {
                tally.outdated += usize::from(seen.outdated());
                tally.kept += usize::from(seen.kept.is_some());
            }
            _ => tally.silent += 1,
        }
    }
    tally
}

/// The machines of azci with an older program.
pub(crate) fn outdated_machines(machines: &[Machine]) -> Vec<Named> {
    machines.iter().filter(|machine| matches!(machine.update, UpdateState::Available(_))).map(Named::of).collect()
}

/// The line for the list of things to look at: servers that run an older program.
pub(crate) fn lines(st: &FleetUi, model: &Workspace) -> Vec<Line> {
    groups(model)
        .into_iter()
        .filter_map(|id| {
            let count = tally(st, model, &id).outdated;
            (count > 0).then(|| Line { id: format!("fleet:{id}"), level: Level::Warn, source: group_name(model, &id), words: Words::new("azworkspace-fleet-line").arg("count", count), fix: None, place: Place::Fleet })
        })
        .collect()
}

// ---- the work ----

/// One piece of work on a worker.
#[derive(Clone)]
pub(crate) struct Job {
    backend: Arc<dyn FleetBackend>,
    call: Call,
}

#[derive(Clone)]
enum Call {
    Look { proxies: Vec<String> },
    Update { network: Id, proxies: Vec<String> },
    Back { network: Id, proxies: Vec<String> },
    Site { host: String, parts: Vec<String> },
    ChooseSite { host: String, choice: SiteChoice },
    Runner { network: Id, proxy: String },
    Adopt { reach: Reach },
    /// The look of the window itself, after a sign-in that worked: nobody asked, so nothing found is no news.
    Find { reach: Reach },
    Import { folder: String },
    /// A server left the workspace.
    Forget { proxy: Option<String>, host: String, port: u16 },
    DeleteKeys { files: Vec<String> },
    Publish { network: Id, name: String, proxies: Vec<String> },
}

/// What the servers said.
pub(crate) type Looks = Vec<(String, Result<ServerSeen, FleetError>)>;

/// What the work found.
#[derive(Clone, Debug)]
pub(crate) enum Answer {
    Looked { newest: Result<Newest, FleetError>, seen: Looks, sites: Result<Vec<SiteParts>, FleetError>, at: u64 },
    /// The update of a site is at this step (sent while the job still runs).
    SiteStep { host: String, stage: Stage },
    SiteEnded { host: String, parts: Vec<String>, result: Result<Option<Report>, FleetError>, sites: Result<Vec<SiteParts>, FleetError>, at: u64 },
    /// A server is at this step (sent while the job still runs).
    Step { network: Id, proxy: String, step: Step },
    Ended { network: Id, back: bool, result: Result<Vec<(String, Step)>, FleetError>, seen: Looks, at: u64 },
    /// The app runner is on the server of `proxy`, or is not.
    Prepared { network: Id, proxy: String, result: Result<(), FleetError>, seen: Looks, at: u64 },
    Taken { server: Option<Id>, result: Result<TakeOver, FleetError>, at: u64 },
    Found { server: Id, result: Result<TakeOver, FleetError>, at: u64 },
    KeysDeleted(Result<(), FleetError>),
    Forgot(Result<Vec<String>, FleetError>),
    Listed { network: String, result: Result<ListSent, FleetError>, seen: Looks, at: u64 },
}

impl Job {
    /// Whether it changes the programs of servers: while it runs, or is about to, the screen says so.
    pub(crate) const fn changes(&self) -> bool {
        matches!(self.call, Call::Update { .. } | Call::Back { .. } | Call::Site { .. } | Call::ChooseSite { .. } | Call::Runner { .. })
    }

    /// What it does, as far as a sign-out goes.
    pub(crate) const fn kind(&self) -> Kind {
        match &self.call {
            Call::Look { .. } | Call::Find { .. } => Kind::Looks,
            // it was not on a list of azproxy: only its host key goes, out of a file here
            Call::Forget { proxy: None, .. } => Kind::Writes,
            Call::Update { .. } | Call::Back { .. } | Call::Site { .. } | Call::ChooseSite { .. } | Call::Runner { .. } | Call::Adopt { .. } | Call::Import { .. } | Call::Forget { .. } | Call::DeleteKeys { .. } | Call::Publish { .. } => Kind::Changes,
        }
    }

    /// What is not done when it does not come to run.
    pub(crate) const fn left(&self) -> Left {
        match &self.call {
            Call::Update { .. } | Call::Back { .. } | Call::Site { .. } | Call::ChooseSite { .. } | Call::Runner { .. } => Left::Update,
            Call::Forget { .. } => Left::Listed,
            Call::Look { .. } | Call::Find { .. } | Call::Adopt { .. } | Call::Import { .. } | Call::DeleteKeys { .. } | Call::Publish { .. } => Left::Servers,
        }
    }
}

/// Runs `job`. Blocking: a worker calls it.
pub(crate) fn run(job: Job, emit: &mut dyn FnMut(Answer)) -> Answer {
    let backend = job.backend.as_ref();
    let now = azul_appkit::update::unix_now;
    match job.call {
        Call::Look { proxies } => {
            let newest = backend.newest();
            Answer::Looked { newest, seen: backend.look(&proxies), sites: backend.site_parts(), at: now() }
        }
        Call::Update { network, proxies } => {
            let result = backend.update(&proxies, &mut |proxy, step| emit(Answer::Step { network: network.clone(), proxy: proxy.to_string(), step: step.clone() }));
            Answer::Ended { back: false, result, seen: backend.look(&proxies), at: now(), network }
        }
        Call::Back { network, proxies } => {
            let done = backend.roll_back(&proxies, &mut |proxy, step| emit(Answer::Step { network: network.clone(), proxy: proxy.to_string(), step: step.clone() }));
            Answer::Ended { back: true, result: done, seen: backend.look(&proxies), at: now(), network }
        }
        Call::Site { host, parts } => {
            let result = backend.update_site(&host, &parts, &mut |stage| emit(Answer::SiteStep { host: host.clone(), stage }));
            Answer::SiteEnded { result, sites: backend.site_parts(), at: now(), host, parts }
        }
        Call::ChooseSite { host, choice } => {
            let result = backend.choose_site(&host, choice, &mut |stage| emit(Answer::SiteStep { host: host.clone(), stage }));
            Answer::SiteEnded { result, sites: backend.site_parts(), at: now(), host, parts: Vec::new() }
        }
        Call::Runner { network, proxy } => {
            emit(Answer::Step { network: network.clone(), proxy: proxy.clone(), step: Step::Preparing });
            let result = backend.add_runner(&proxy);
            Answer::Prepared { result, seen: backend.look(std::slice::from_ref(&proxy)), at: now(), network, proxy }
        }
        Call::Adopt { reach } => Answer::Taken { result: backend.adopt(&reach), server: Some(reach.server), at: now() },
        Call::Find { reach } => Answer::Found { result: backend.find(&reach), server: reach.server, at: now() },
        Call::Import { folder } => Answer::Taken { server: None, result: backend.import(&folder), at: now() },
        Call::Forget { proxy, host, port } => Answer::Forgot(backend.forget(proxy.as_deref(), &host, port)),
        Call::DeleteKeys { files } => Answer::KeysDeleted(backend.delete_key_files(&files)),
        Call::Publish { network: _, name, proxies } => Answer::Listed { result: backend.publish_list(&name, &proxies), network: name, seen: backend.look(&proxies), at: now() },
    }
}

/// What only this screen asks of its host.
#[derive(Clone)]
pub(crate) enum Out {
    /// A call goes to a worker. `busy` is the key of the words shown while it runs.
    Job { busy: &'static str, job: Job },
    /// The folder dialog of the system.
    PickFolder,
    /// The next machine of azci is updated by the mesh screen.
    Machine(Named),
    /// The Apps view of the updates.
    OpenApps,
}

/// What the screen asks of its host.
pub(crate) type Cmd = screen::Cmd<FleetSheet, Out>;

/// The name a sheet has: for the state op.
pub(crate) fn name(sheet: &FleetSheet) -> &'static str {
    match sheet {
        FleetSheet::Back { .. } => "fleet-back",
        FleetSheet::Keys { .. } => "fleet-keys",
    }
}

fn work(f: &Facts<'_>, busy: &'static str, call: Call) -> Cmd {
    Cmd::Out(Out::Job { busy, job: Job { backend: f.backends.fleet.clone(), call } })
}

/// Every proxy of every network of pages, each once.
fn all_proxies(model: &Workspace) -> Vec<String> {
    let mut all: Vec<String> = model.servers.iter().flat_map(|s| &s.programs).filter(|p| p.program == azworkspace_core::installs::Program::Azproxy).map(|p| p.name.clone()).collect();
    all.sort();
    all.dedup();
    all
}

// ---- the timer ----

/// What the timer does by itself: a look once an hour, and the update of a network whose switch is on once a look found it
/// outdated. Nothing runs while something else does.
pub(crate) fn due(st: &FleetUi, model: &Workspace, f: &Facts<'_>) -> Option<FleetAct> {
    if !f.calm || st.running() || all_proxies(model).is_empty() {
        return None;
    }
    if f.now.saturating_sub(st.looked_at) >= LOOK_EVERY_SECS {
        return Some(FleetAct::Look);
    }
    let newest = st.release()?;
    let ready = |id: &str| {
        let tally = tally(st, model, id);
        tally.outdated > 0 && tally.silent == 0
    };
    model.networks_of_kind(NetworkKind::Pages).into_iter().find(|network| network.updates.takes(newest) && ready(&network.id)).map(|network| FleetAct::Update(Some(network.id.clone())))
}

// ---- the buttons ----

fn allowed(model: &Workspace, f: &Facts<'_>, cmds: &mut Vec<Cmd>) -> bool {
    let may = f.may_manage_servers(model);
    if !may {
        cmds.push(Cmd::Notice(Some(Words::new("azworkspace-networks-not-allowed"))));
    }
    may
}

/// Starts the update or the rollback of one network. Answers whether there was something to do.
fn start(st: &mut FleetUi, model: &Workspace, f: &Facts<'_>, network: &str, back: bool, cmds: &mut Vec<Cmd>) -> bool {
    start_these(st, f, network, proxies_of(model, network), back, cmds)
}

/// As [`start`], for these proxies of the network.
fn start_these(st: &mut FleetUi, f: &Facts<'_>, network: &str, mut proxies: Vec<String>, back: bool, cmds: &mut Vec<Cmd>) -> bool {
    if back {
        // a server that keeps nothing was not changed by the last update: there is nothing to take back
        proxies.retain(|proxy| !matches!(st.seen.get(proxy), Some(Ok(seen)) if seen.kept.is_none()));
    }
    if proxies.is_empty() {
        return false;
    }
    st.run = Some(Run { network: network.to_string(), back, running: true, proxies: proxies.clone(), steps: BTreeMap::new() });
    let network = network.to_string();
    cmds.push(Cmd::Notice(None));
    cmds.push(if back { work(f, "azworkspace-busy-fleet-back", Call::Back { network, proxies }) } else { work(f, "azworkspace-busy-fleet-update", Call::Update { network, proxies }) });
    true
}

/// The parts of the sites that have something newer, by their site.
pub(crate) fn outdated_sites(st: &FleetUi) -> Vec<(String, Vec<String>)> {
    let late = |site: &SiteParts| site.parts.iter().filter(|part| part.newer().is_some()).map(|part| part.id.clone()).collect::<Vec<_>>();
    // a site whose update waits for a person gets its next update after that decision
    let sites = st.sites.iter().flatten().flatten().filter(|site| site.open.is_none());
    sites.map(|site| (site.host.clone(), late(site))).filter(|(_, parts)| !parts.is_empty()).collect()
}

/// Starts the update of a site.
fn start_site(st: &mut FleetUi, f: &Facts<'_>, host: String, parts: Vec<String>, call: Call, cmds: &mut Vec<Cmd>) {
    st.site_ended.remove(&host);
    st.site_run = Some(SiteRun { host, parts, stage: None });
    cmds.push(Cmd::Notice(None));
    cmds.push(work(f, "azworkspace-busy-fleet-update", call));
}

/// The next network of "Update all", then the next site, then the next machine of azci.
fn follow(st: &mut FleetUi, model: &Workspace, f: &Facts<'_>, cmds: &mut Vec<Cmd>) {
    while !st.later.is_empty() {
        let network = st.later.remove(0);
        if start(st, model, f, &network, false, cmds) {
            return;
        }
    }
    if !st.later_sites.is_empty() {
        let (host, parts) = st.later_sites.remove(0);
        start_site(st, f, host.clone(), parts.clone(), Call::Site { host, parts }, cmds);
        return;
    }
    if !st.machines.is_empty() {
        cmds.push(Cmd::Out(Out::Machine(st.machines.remove(0))));
    }
}

/// What the buttons do. `machines` are the machines of azci as the mesh screen holds them.
pub(crate) fn update(st: &mut FleetUi, model: &mut Workspace, f: &Facts<'_>, machines: &[Machine], sheet: Option<&FleetSheet>, act: FleetAct) -> Vec<Cmd> {
    let mut cmds = Vec::new();
    match act {
        FleetAct::Look => {
            st.looked_at = f.now;
            cmds.push(work(f, "azworkspace-busy-fleet-look", Call::Look { proxies: all_proxies(model) }));
        }
        FleetAct::Update(which) => {
            if !allowed(model, f, &mut cmds) || st.running() {
                return cmds;
            }
            if st.release().is_some_and(|newest| newest.needs_newer) {
                cmds.push(Cmd::Notice(Some(FleetError::NeedsNewer.words())));
                return cmds;
            }
            match which {
                Some(network) => {
                    st.no_more();
                    start(st, model, f, &network, false, &mut cmds);
                }
                None => {
                    st.later = groups(model).into_iter().filter(|id| tally(st, model, id).outdated > 0).collect();
                    st.later_sites = outdated_sites(st);
                    st.machines = outdated_machines(machines);
                    follow(st, model, f, &mut cmds);
                }
            }
        }
        FleetAct::UpdateThese { group, proxies } => {
            if !allowed(model, f, &mut cmds) || st.running() {
                return cmds;
            }
            if st.release().is_some_and(|newest| newest.needs_newer) {
                cmds.push(Cmd::Notice(Some(FleetError::NeedsNewer.words())));
                return cmds;
            }
            st.no_more();
            if !start_these(st, f, &group, proxies, false, &mut cmds) {
                cmds.push(Cmd::Notice(Some(Words::new("azworkspace-fleet-nothing-there"))));
            }
        }
        FleetAct::UpdateSite { host, parts } => {
            if allowed(model, f, &mut cmds) && !st.running() {
                st.no_more();
                start_site(st, f, host.clone(), parts.clone(), Call::Site { host, parts }, &mut cmds);
            }
        }
        FleetAct::ChooseSite { host, choice } => {
            if allowed(model, f, &mut cmds) && !st.running() {
                st.no_more();
                start_site(st, f, host.clone(), Vec::new(), Call::ChooseSite { host, choice }, &mut cmds);
            }
        }
        FleetAct::Runner { network, proxy } => {
            if allowed(model, f, &mut cmds) && !st.running() {
                st.no_more();
                st.run = Some(Run { network: network.clone(), back: false, running: true, proxies: Vec::new(), steps: BTreeMap::new() });
                cmds.push(Cmd::Notice(None));
                cmds.push(work(f, "azworkspace-busy-fleet-runner", Call::Runner { network, proxy }));
            }
        }
        FleetAct::AskBack(network) => {
            if allowed(model, f, &mut cmds) {
                cmds.push(Cmd::Notice(None));
                cmds.push(Cmd::Open(FleetSheet::Back { network }));
            }
        }
        FleetAct::Back(network) => {
            if allowed(model, f, &mut cmds) && !st.running() {
                st.no_more();
                cmds.push(Cmd::Close);
                start(st, model, f, &network, true, &mut cmds);
            }
        }
        FleetAct::Auto { network, on } => {
            let c = PagesCtx { actor: f.actor, today: f.today, limits: f.limits };
            screen::done(model.set_auto_update(&c, &network, on), |()| Vec::new(), &mut cmds);
        }
        // an import gives a proxy the name of its folder, and the update that runs looks for it by the old one
        FleetAct::PickFolder | FleetAct::Import(_) if st.running() => cmds.push(Cmd::Notice(Some(Words::new("azworkspace-busy")))),
        FleetAct::PickFolder => {
            if allowed(model, f, &mut cmds) {
                cmds.push(Cmd::Out(Out::PickFolder));
            }
        }
        FleetAct::Import(folder) => {
            if allowed(model, f, &mut cmds) {
                cmds.push(Cmd::Notice(None));
                cmds.push(work(f, "azworkspace-busy-fleet-import", Call::Import { folder }));
            }
        }
        FleetAct::Adopt(server) => {
            if allowed(model, f, &mut cmds) {
                match model.reach_of(&server) {
                    Some(reach) => {
                        cmds.push(Cmd::Notice(None));
                        cmds.push(work(f, "azworkspace-busy-fleet-adopt", Call::Adopt { reach }));
                    }
                    None => cmds.push(Cmd::Notice(Some(Words::new("azworkspace-program-host-key-first")))),
                }
            }
        }
        FleetAct::Publish(network) => {
            if allowed(model, f, &mut cmds) {
                if let Some(name) = model.network(&network).map(|n| n.name.clone()) {
                    let proxies = model.network_proxies(&network);
                    cmds.push(Cmd::Notice(None));
                    cmds.push(work(f, "azworkspace-busy-fleet-list", Call::Publish { network, name, proxies }));
                }
            }
        }
        FleetAct::DeleteKeys => {
            if let Some(FleetSheet::Keys { files }) = sheet {
                cmds.push(Cmd::Close);
                cmds.push(work(f, "azworkspace-busy-fleet-import", Call::DeleteKeys { files: files.clone() }));
            }
        }
        FleetAct::OpenApps => cmds.push(Cmd::Out(Out::OpenApps)),
        FleetAct::Close => cmds.push(Cmd::Close),
    }
    cmds
}

// ---- the answers ----

fn keep_looks(st: &mut FleetUi, model: &mut Workspace, looks: Looks, at: u64) {
    st.looked_at = at;
    for (proxy, look) in looks {
        match &look {
            Ok(_) => model.note_answer(&proxy, true, at),
            Err(FleetError::Unreachable) => model.note_answer(&proxy, false, at),
            // a key or a host key that is wrong says nothing about the server
            Err(_) => {}
        }
        if let Ok(seen) = &look {
            let server = model.server_of_program(&proxy, azworkspace_core::installs::Program::Azproxy).map(|s| s.id.clone());
            for node in &seen.nodes {
                if let (Some(server), azworkspace_core::fleet::Node::Azproxy) = (&server, node.node) {
                    model.note_program(server, azworkspace_core::installs::Program::Azproxy, &proxy, &format!("azproxy {}", node.version), at);
                }
            }
        }
        st.seen.insert(proxy, look.map_err(|error| error.words()));
    }
}

/// The sites that the servers serve and no page of the list has the address of, each with its servers: what was put there from a
/// command line or by another person.
pub(crate) fn sites_beside(st: &FleetUi, model: &Workspace) -> Vec<(String, Vec<String>)> {
    let mut found: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (proxy, seen) in &st.seen {
        let Ok(seen) = seen else { continue };
        let name = model.server_of_program(proxy, azworkspace_core::installs::Program::Azproxy).map_or(proxy.as_str(), |server| server.name.as_str());
        for host in seen.sites.iter().filter(|host| !model.pages.list.iter().any(|page| page.address.eq_ignore_ascii_case(host))) {
            found.entry(host.clone()).or_default().push(name.to_string());
        }
    }
    found.into_iter().collect()
}

fn failed(error: &FleetError, at: u64, cmds: &mut Vec<Cmd>) {
    if let Some(why) = error.log_text() {
        cmds.push(Cmd::Log(at, Words::new("azworkspace-log-why").arg("why", why)));
    }
    cmds.push(Cmd::Notice(Some(error.words())));
}

/// Why an update of a site failed, in the words of the program: for the activity list.
fn why_of(end: &End) -> Option<String> {
    match end {
        End::Done { .. } => None,
        End::StayedOld { why } => Some(why.to_string()),
        End::WentBack { why, .. } | End::Undecided { why, .. } => Some(why.to_string()),
        End::Broken { why, back, .. } => Some(format!("{why}; {back}")),
    }
}

/// How the update of a site ended, in one line.
pub(crate) fn site_words(host: &str, report: &Report) -> Words {
    let of = |key: &str| Words::new(key).arg("site", host).arg("from", &report.from).arg("to", &report.to);
    match &report.end {
        End::Done { tests, .. } => of("azworkspace-site-update-done").arg("count", tests.good),
        End::StayedOld { .. } => of("azworkspace-site-update-stayed"),
        End::WentBack { .. } => of("azworkspace-site-update-back"),
        End::Undecided { .. } => of("azworkspace-site-update-waits"),
        End::Broken { .. } => of("azworkspace-site-update-broken"),
    }
}

/// The sentence at the end of an update or a rollback.
fn end_words(name: &str, back: bool, steps: &[(String, Step)]) -> Words {
    let version_count = steps.len();
    let first = |wanted: fn(&Step) -> bool| steps.iter().find(|(_, step)| wanted(step)).map(|(server, _)| server);
    // the worst first: a sentence about all the servers is only said when it is true for each of them
    if let Some(server) = first(|step| matches!(step, Step::Unknown(_))) {
        return Words::new("azworkspace-fleet-not-known").arg("server", server);
    }
    if let Some(server) = first(|step| matches!(step, Step::Broken(_))) {
        return Words::new("azworkspace-fleet-broken").arg("server", server);
    }
    if back {
        return match first(|step| !matches!(step, Step::TakenBack)) {
            Some(server) => Words::new("azworkspace-fleet-back-failed").arg("server", server),
            None => Words::new("azworkspace-fleet-back-done").arg("network", name),
        };
    }
    if let Some(server) = first(|step| matches!(step, Step::RolledBack(_) | Step::Failed(_))) {
        return Words::new("azworkspace-fleet-stopped").arg("server", server);
    }
    match first(|step| matches!(step, Step::NoProgram)) {
        Some(server) => Words::new("azworkspace-fleet-no-program").arg("server", server),
        None => Words::new("azworkspace-fleet-done").arg("network", name).arg("count", version_count),
    }
}

/// Whether nothing was found.
fn nothing_in(taken: &TakeOver) -> bool {
    taken.proxies.is_empty() && taken.azci.is_none()
}

/// The work that follows when `server` leaves the workspace: azproxy keeps a list of its own, and sends a page to every server on it.
pub(crate) fn forget(model: &Workspace, f: &Facts<'_>, server: &str) -> Option<Job> {
    let found = model.server(server)?;
    let proxy = model.program_record(server, azworkspace_core::installs::Program::Azproxy).map(|record| record.name.clone());
    Some(Job { backend: f.backends.fleet.clone(), call: Call::Forget { proxy, host: found.host.clone(), port: found.port } })
}

/// Puts what was taken over into the workspace, and asks what it runs.
fn take_over(st: &mut FleetUi, model: &mut Workspace, f: &Facts<'_>, server: Option<&str>, taken: TakeOver, at: u64, cmds: &mut Vec<Cmd>) {
    let c = PagesCtx { actor: f.actor, today: f.today, limits: f.limits };
    match model.take_over(&c, server, &taken, at) {
        Ok((servers, networks)) => {
            if let Some(server) = server {
                st.bare.remove(server);
            }
            let words = if taken.other_owner { Words::new("azworkspace-fleet-other-owner") } else { Words::new("azworkspace-fleet-taken").arg("servers", servers).arg("networks", networks) };
            cmds.push(Cmd::Notice(Some(words)));
            cmds.push(Cmd::Save);
            let known = |address: &str| model.servers.iter().any(|s| s.host == address || s.ipv4.as_deref() == Some(address));
            st.others = taken.others.into_iter().filter(|(_, address)| !known(address)).collect();
            if !taken.key_files.is_empty() {
                cmds.push(Cmd::Open(FleetSheet::Keys { files: taken.key_files }));
            }
            // what they run is the next question
            cmds.push(work(f, "azworkspace-busy-fleet-look", Call::Look { proxies: all_proxies(model) }));
        }
        Err(words) => cmds.push(Cmd::Notice(Some(words))),
    }
}

/// The look for the programs of a server that nobody looked at: none when one is known there, or when this person may not add it.
pub(crate) fn find(model: &Workspace, f: &Facts<'_>, server: &str) -> Option<Job> {
    let known = azworkspace_core::installs::Program::ALL.iter().any(|program| model.has_program(server, *program));
    if known || !f.may_manage_servers(model) {
        return None;
    }
    Some(Job { backend: f.backends.fleet.clone(), call: Call::Find { reach: model.reach_of(server)? } })
}

/// Puts an answer into the screen.
pub(crate) fn apply(st: &mut FleetUi, model: &mut Workspace, f: &Facts<'_>, answer: Answer) -> Vec<Cmd> {
    let mut cmds = Vec::new();
    match answer {
        Answer::Looked { newest, seen, sites, at } => {
            st.sites = Some(sites.map_err(|error| error.words()));
            if let Err(error) = &newest {
                if let Some(why) = error.log_text() {
                    cmds.push(Cmd::Log(at, Words::new("azworkspace-log-why").arg("why", why)));
                }
            }
            st.newest = Some(newest.map_err(|error| error.words()));
            keep_looks(st, model, seen, at);
            cmds.push(Cmd::Save);
        }
        Answer::Step { network, proxy, step } => {
            if let Some(run) = st.run.as_mut().filter(|run| run.network == network && run.running) {
                run.steps.insert(proxy, step);
            }
        }
        Answer::Ended { network, back, result, seen, at } => {
            keep_looks(st, model, seen, at);
            let name = match &result {
                // of the servers in no network, the ones that were updated
                Ok(steps) if network == ALONE => names_of(model, steps.iter().map(|(proxy, _)| proxy)),
                Ok(_) | Err(_) => group_name(model, &network),
            };
            if let Some(run) = st.run.as_mut().filter(|run| run.network == network) {
                run.running = false;
            }
            match result {
                Ok(steps) => {
                    let good = steps.iter().all(|(_, step)| step.good());
                    let words = end_words(&name, back, &steps);
                    for (server, why) in steps.iter().filter_map(|(server, step)| Some((server, step.log_text()?))) {
                        cmds.push(Cmd::Log(at, Words::new("azworkspace-log-why").arg("why", format!("{server}: {why}"))));
                    }
                    if let Some(run) = st.run.as_mut().filter(|run| run.network == network) {
                        run.steps = steps.into_iter().collect();
                    }
                    // a release that failed here, or was taken back, does not come again by itself
                    let serial = st.release().map(|newest| newest.serial.clone());
                    model.hold_release(&network, if back || !good { serial.as_deref() } else { None });
                    cmds.push(Cmd::Log(at, words.clone()));
                    cmds.push(Cmd::Notice(Some(words)));
                    if good && !back {
                        follow(st, model, f, &mut cmds);
                    } else {
                        // the other networks do not get a release that failed
                        st.no_more();
                    }
                }
                Err(error) => {
                    st.run = None;
                    st.no_more();
                    failed(&error, at, &mut cmds);
                }
            }
            cmds.push(Cmd::Save);
        }
        Answer::SiteStep { host, stage } => {
            if let Some(run) = st.site_run.as_mut().filter(|run| run.host == host) {
                run.stage = Some(stage);
            }
        }
        Answer::SiteEnded { host, parts, result, sites, at } => {
            st.site_run = None;
            st.sites = Some(sites.map_err(|error| error.words()));
            match result {
                Ok(Some(report)) => {
                    let is_good = matches!(report.end, End::Done { .. });
                    cmds.push(Cmd::Log(at, site_words(&host, &report)));
                    if let Some(why) = why_of(&report.end) {
                        cmds.push(Cmd::Log(at, Words::new("azworkspace-log-why").arg("why", format!("{host}: {why}"))));
                    }
                    st.site_ended.insert(host, SiteEnded { parts, report });
                    if is_good {
                        follow(st, model, f, &mut cmds);
                    } else {
                        st.no_more();
                    }
                }
                Ok(None) => follow(st, model, f, &mut cmds),
                Err(error) => {
                    st.no_more();
                    failed(&error, at, &mut cmds);
                }
            }
            cmds.push(Cmd::Save);
        }
        Answer::Prepared { network, proxy, result, seen, at } => {
            keep_looks(st, model, seen, at);
            if st.run.as_ref().is_some_and(|run| run.network == network) {
                st.run = None;
            }
            match result {
                Ok(()) => {
                    let server = model.server_of_program(&proxy, azworkspace_core::installs::Program::Azproxy).map_or(proxy, |server| server.name.clone());
                    let words = Words::new("azworkspace-fleet-runner-done").arg("server", server);
                    cmds.push(Cmd::Log(at, words.clone()));
                    cmds.push(Cmd::Notice(Some(words)));
                }
                Err(error) => failed(&error, at, &mut cmds),
            }
            cmds.push(Cmd::Save);
        }
        Answer::Taken { server, result, at } => match result {
            Ok(taken) if nothing_in(&taken) => {
                st.bare.extend(server);
                cmds.push(Cmd::Notice(Some(Words::new("azworkspace-fleet-nothing-there"))));
            }
            Ok(taken) => take_over(st, model, f, server.as_deref(), taken, at, &mut cmds),
            Err(error) => failed(&error, at, &mut cmds),
        },
        Answer::Found { server, result, at } => match result {
            Ok(taken) if nothing_in(&taken) => {
                st.bare.insert(server);
            }
            Ok(taken) => take_over(st, model, f, Some(&server), taken, at, &mut cmds),
            Err(FleetError::Refused(words)) => cmds.push(Cmd::Notice(Some(words))),
            // the card goes on saying that nobody looked, and its button asks aloud
            Err(error) => cmds.extend(error.log_text().map(|why| Cmd::Log(at, Words::new("azworkspace-log-why").arg("why", why)))),
        },
        Answer::Forgot(result) => match result {
            Ok(missed) if missed.is_empty() => {}
            Ok(missed) => cmds.push(Cmd::Notice(Some(Words::new("azworkspace-fleet-left-missed").arg("servers", missed.join(", "))))),
            // it is out of the list here, and azproxy still sends it the pages: that is said, and not only in Activity
            Err(error) => {
                cmds.extend(error.log_text().map(|why| Cmd::Log(f.now, Words::new("azworkspace-log-why").arg("why", why))));
                cmds.push(Cmd::Notice(Some(Words::new("azworkspace-fleet-left-failed"))));
            }
        },
        Answer::KeysDeleted(result) => match result {
            Ok(()) => cmds.push(Cmd::Notice(Some(Words::new("azworkspace-fleet-keys-deleted")))),
            Err(error) => failed(&error, f.now, &mut cmds),
        },
        Answer::Listed { network, result, seen, at } => {
            keep_looks(st, model, seen, at);
            match result {
                Ok(ListSent { signed, missed, sent, learned }) => {
                    model.note_sent(NetworkKind::Pages, &network, sent);
                    let learned = model.learn(NetworkKind::Pages, &network, &learned, f.limits);
                    if let Some(words) = &learned {
                        cmds.push(Cmd::Save);
                        cmds.push(Cmd::Log(at, words.clone()));
                    }
                    let (day, clock) = day_and_clock(signed);
                    let date = format!("{day} {clock}");
                    cmds.push(Cmd::Notice(Some(if missed.is_empty() {
                        learned.unwrap_or_else(|| Words::new("azworkspace-fleet-list-done").arg("network", network).arg("date", date))
                    } else {
                        Words::new("azworkspace-fleet-list-missed").arg("date", date).arg("servers", missed.join(", "))
                    })));
                }
                Err(error) => {
                    if error == FleetError::NobodyAnswers {
                        model.note_sent(NetworkKind::Pages, &network, Sent::NotYet(NotYet::Silent));
                    }
                    failed(&error, at, &mut cmds);
                }
            }
        }
    }
    cmds
}

/// A machine of azci was updated, or was not: the next one follows only after one that worked.
pub(crate) fn machine_done(st: &mut FleetUi, worked: bool) -> Option<Cmd> {
    if !worked {
        st.machines.clear();
    }
    (!st.machines.is_empty()).then(|| Cmd::Out(Out::Machine(st.machines.remove(0))))
}

#[cfg(test)]
#[path = "ws_fleet_test.rs"]
mod ws_fleet_test;
