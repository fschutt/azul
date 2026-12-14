//! What the buttons of a page do on the machines that serve it: deploy a version, roll it out to a
//! share of the visitors, roll back, make a preview link, end the previews, send the current state
//! to a machine that is behind, and look at what the machines hold.
//!
//! The model is the core crate's (`pages_net`): it makes the plans (which network, which site,
//! which numbers) and says what a page knows after the machines answered. The seam is
//! `PagesBackend`. This file decides who acts, what is open and what a form holds, starts the call
//! on a worker (a machine may be slow) and puts the answer into the window. Every call is followed
//! by a look at the machines of the page, so that the page shows what they hold and not what the
//! window hoped for.
//!
//! A preview link opens the page for whoever has it. It is held in memory only, from the answer
//! until its sheet is closed, and it is in no file, no log and no `Debug` output.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    sync::Arc,
};

use azworkspace_core::{
    admin_model::Id,
    checks::Level,
    networks::NetworkSync,
    pages::{PageMode, PagesCtx},
    pages_backend::{Delivery, NetworkRead, PagesBackend},
    pages_net::{DeployPlan, DeploySource, ModePlan, RolloutPlan, SitePlan, PREVIEW_MINUTES},
    secret_stores::Zeroizing,
    words::Words,
};

use crate::{
    ws::{Sheet, Ws},
    ws_actions::{work, Act, Effect},
    ws_jobs::{Next, WsJob},
    ws_lines::{Line, Place},
    ws_notify::Outgoing,
    ws_pages::PageSheet,
};

/// What lies over the Pages section for a call to the machines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DeploySheet {
    /// The form of a new version: the folder or the file, where it goes, whether it waits.
    Deploy { page: String },
    /// The share of the visitors that gets a version.
    Rollout { page: String },
    /// The question before the visitors go back.
    RollBack { page: String },
    /// The form of a preview link.
    Preview { page: String },
    /// The links that were made, shown until the sheet is closed.
    Links { page: String },
}

impl DeploySheet {
    /// The page the sheet is about.
    pub(crate) fn page(&self) -> &str {
        match self {
            DeploySheet::Deploy { page } | DeploySheet::Rollout { page } | DeploySheet::RollBack { page } | DeploySheet::Preview { page } | DeploySheet::Links { page } => page,
        }
    }
}

/// Where the files of a version come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SourceKind {
    Folder,
    Sdt,
}

/// What the buttons of the calls to the machines do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DeployAct {
    /// Opens a form or a question, with its choices at their start.
    Sheet(DeploySheet),
    /// A sheet is left: a phone goes back to the page it was opened from.
    Back(Option<String>),
    Source(SourceKind),
    /// Whether a new version waits until it is rolled out.
    Staged(bool),
    /// The version a rollout or a preview is about.
    Version(String),
    Percent(u8),
    Minutes(u32),
    Deploy,
    Rollout,
    RollBack,
    Preview,
    EndPreviews(String),
    /// Sends the current state of the page to the machines again (for one that is behind).
    Resend(String),
    /// Looks at what the machines hold now.
    Look,
    /// Puts the link with this number on the clipboard.
    CopyLink(usize),
    /// Enter in a field of a sheet: the button of that sheet.
    Enter,
}

/// A button of these sheets as an `Act`.
pub(crate) fn act(a: DeployAct) -> Act {
    Act::Deploy(a)
}

/// A preview link that was made: shown until its sheet is closed. It has no `Debug` output of its address.
#[derive(Clone)]
pub(crate) struct ShownLink {
    pub(crate) network: String,
    pub(crate) url: Zeroizing<String>,
    /// When it ends (seconds since 1970).
    pub(crate) until: u64,
}

impl fmt::Debug for ShownLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ShownLink").field("network", &self.network).field("url", &"(secret)").field("until", &self.until).finish()
    }
}

/// What the window holds of the calls to the machines.
#[derive(Clone, Debug)]
pub(crate) struct DeployUi {
    pub(crate) source: SourceKind,
    /// A new version waits until it is rolled out.
    pub(crate) staged: bool,
    /// The version a rollout or a preview is about (none: the newest that waits, else the newest).
    pub(crate) version: Option<String>,
    pub(crate) percent: u8,
    pub(crate) minutes: u32,
    /// The links that were made. Never written anywhere.
    pub(crate) shown: Vec<ShownLink>,
    /// When the machines were looked at last (seconds since 1970; 0: not yet).
    pub(crate) looked_at: u64,
    /// Why the last look could not be made.
    pub(crate) look_error: Option<Words>,
    /// Since when a machine did not answer, by the name of its program (seconds since 1970).
    pub(crate) silent: BTreeMap<String, u64>,
    /// The machines that were told as silent.
    pub(crate) notified: BTreeSet<String>,
    /// The folder or file each page was deployed from last in this run (the form starts with it).
    pub(crate) paths: BTreeMap<String, String>,
}

impl Default for DeployUi {
    fn default() -> DeployUi {
        DeployUi {
            source: SourceKind::Folder,
            staged: true,
            version: None,
            percent: 25,
            minutes: DEFAULT_MINUTES,
            shown: Vec::new(),
            looked_at: 0,
            look_error: None,
            silent: BTreeMap::new(),
            notified: BTreeSet::new(),
            paths: BTreeMap::new(),
        }
    }
}

/// The minutes a preview lasts when the person does not say.
pub(crate) const DEFAULT_MINUTES: u32 = 60;

/// The lengths of a preview the form offers, in minutes (all inside what the model takes).
pub(crate) const MINUTE_CHOICES: [u32; 4] = [15, 60, 240, 1440];

/// How often the machines are looked at while the window runs, in seconds. The one look that runs by itself.
pub(crate) const LOOK_EVERY_SECS: u64 = 60;

/// How long a machine is silent before the window tells, in seconds.
pub(crate) const SILENT_SECS: u64 = 120;

// ---- the work ----

/// One piece of work on a worker: calls to the machines of a network, and a look after them.
#[derive(Clone)]
pub(crate) struct Job {
    backend: Arc<dyn PagesBackend>,
    call: Call,
    /// The networks to look at after the call.
    looks: Vec<String>,
}

#[derive(Clone)]
enum Call {
    Deploy { page: Id, source: DeploySource, before: Vec<ModePlan>, deploys: Vec<DeployPlan>, after: Vec<ModePlan> },
    Rollout { page: Id, plans: Vec<RolloutPlan>, rollback: bool },
    Preview { page: Id, plans: Vec<azworkspace_core::pages_net::PreviewPlan> },
    Revoke { page: Id, sites: Vec<SitePlan> },
    Resend { page: Id, plans: Vec<RolloutPlan> },
    Sync { syncs: Vec<NetworkSync> },
    Look,
}

/// What a call was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum What {
    Deploy,
    Rollout,
    RollBack,
    Preview,
    Revoke,
    Resend,
    Sync,
    Look,
}

/// What the work found.
#[derive(Clone, Debug)]
pub(crate) struct Answer {
    pub(crate) what: What,
    pub(crate) page: Option<Id>,
    /// The version the call was about, as the page names it.
    pub(crate) label: Option<String>,
    /// The share it was rolled out to.
    pub(crate) percent: Option<u8>,
    /// What the machines took, or why a call was refused.
    pub(crate) result: Result<Delivery, Words>,
    /// The rollout the machines took (for the history of the page).
    pub(crate) rolled: Option<RolloutPlan>,
    /// The mode the machines took (`true`: new versions wait).
    pub(crate) mode: Option<bool>,
    pub(crate) links: Vec<ShownLink>,
    /// What the machines held when they were looked at after the call.
    pub(crate) reads: Vec<NetworkRead>,
    /// Why a look could not be made.
    pub(crate) look: Result<(), Words>,
    pub(crate) at: u64,
}

impl Answer {
    fn new(what: What, page: Option<Id>, at: u64) -> Answer {
        Answer { what, page, label: None, percent: None, result: Ok(Delivery::default()), rolled: None, mode: None, links: Vec::new(), reads: Vec::new(), look: Ok(()), at }
    }
}

/// What the calls of one action gave: the merged delivery, or the first refusal.
struct Collected {
    deliveries: Vec<Delivery>,
    failure: Option<Words>,
}

impl Collected {
    fn new() -> Collected {
        Collected { deliveries: Vec::new(), failure: None }
    }

    /// Keeps the answer of a call; after a refusal the rest of the calls are not made.
    fn take(&mut self, result: Result<Delivery, azworkspace_core::pages_backend::PagesError>) -> bool {
        match result {
            Ok(delivery) => {
                self.deliveries.push(delivery);
                true
            }
            Err(error) => {
                self.failure.get_or_insert_with(|| error.words());
                false
            }
        }
    }

    fn finish(self) -> Result<Delivery, Words> {
        match self.failure {
            Some(words) => Err(words),
            None => Ok(Delivery::merged(&self.deliveries)),
        }
    }
}

/// Runs `job`. Blocking: a worker calls it.
pub(crate) fn run(job: Job) -> Answer {
    let backend = job.backend.as_ref();
    let at = azul_appkit::update::unix_now();
    let mut got = Collected::new();
    let mut answer = match job.call {
        Call::Deploy { page, source, before, deploys, after } => {
            let mut answer = Answer::new(What::Deploy, Some(page), at);
            let mut go = true;
            for plan in &before {
                go = go && got.take(backend.set_mode(plan));
                if go {
                    answer.mode = Some(plan.staged);
                }
            }
            for plan in &deploys {
                go = go && got.take(backend.deploy(plan, &source));
            }
            for plan in &after {
                go = go && got.take(backend.set_mode(plan));
                if go {
                    answer.mode = Some(plan.staged);
                }
            }
            answer
        }
        Call::Rollout { page, plans, rollback } => {
            let mut answer = Answer::new(if rollback { What::RollBack } else { What::Rollout }, Some(page), at);
            answer.label = plans.first().map(|p| p.label.clone());
            answer.percent = plans.first().map(|p| p.percent);
            let mut go = true;
            for plan in &plans {
                go = go && got.take(backend.rollout(plan));
            }
            if go {
                answer.rolled = plans.first().cloned();
            }
            answer
        }
        Call::Resend { page, plans } => {
            let mut answer = Answer::new(What::Resend, Some(page), at);
            let mut go = true;
            for plan in &plans {
                go = go && got.take(backend.rollout(plan));
            }
            if go {
                answer.rolled = plans.first().cloned();
            }
            answer
        }
        Call::Preview { page, plans } => {
            let mut answer = Answer::new(What::Preview, Some(page), at);
            answer.label = plans.first().map(|p| p.label.clone());
            let mut go = true;
            for plan in &plans {
                if !go {
                    break;
                }
                match backend.preview(plan) {
                    Ok(link) => {
                        got.deliveries.push(link.delivery.clone());
                        answer.links.push(ShownLink { network: plan.site.network.clone(), url: link.url.clone(), until: link.until });
                    }
                    Err(error) => {
                        got.failure.get_or_insert_with(|| error.words());
                        go = false;
                    }
                }
            }
            answer
        }
        Call::Revoke { page, sites } => {
            let answer = Answer::new(What::Revoke, Some(page), at);
            let mut go = true;
            for site in &sites {
                go = go && got.take(backend.revoke_previews(site));
            }
            answer
        }
        Call::Sync { syncs } => {
            let answer = Answer::new(What::Sync, None, at);
            let mut go = true;
            for sync in &syncs {
                go = go && got.take(backend.sync_network(sync));
            }
            answer
        }
        Call::Look => Answer::new(What::Look, None, at),
    };
    answer.result = got.finish();
    let mut first_error: Option<Words> = None;
    for name in &job.looks {
        match backend.read_sites(name) {
            Ok(sites) => answer.reads.push(NetworkRead { network: name.clone(), sites }),
            Err(error) => {
                first_error.get_or_insert_with(|| error.words());
            }
        }
    }
    answer.look = first_error.map_or(Ok(()), Err);
    answer
}

/// The job that makes the machines of a Pages network match the model, then looks at them.
pub(crate) fn sync_job(ws: &Ws, network: &str) -> Option<WsJob> {
    let sync = ws.workspace.network_sync(network).ok().filter(|s| s.kind == azworkspace_core::networks::NetworkKind::Pages)?;
    let looks = vec![sync.name.clone()];
    Some(WsJob::Pages(Box::new(Job { backend: ws.services.backends.pages.clone(), call: Call::Sync { syncs: vec![sync] }, looks })))
}

/// The names of the Pages networks that have a machine: what a look asks about.
fn network_names(ws: &Ws) -> Vec<String> {
    ws.workspace.networks_of_kind(azworkspace_core::networks::NetworkKind::Pages).iter().filter(|n| !n.members.is_empty()).map(|n| n.name.clone()).collect()
}

/// The names of the networks of one page.
fn page_networks(ws: &Ws, page: &str) -> Vec<String> {
    ws.workspace.page(page).map(|p| ws.workspace.networks_of_page(p).iter().map(|n| n.name.clone()).collect()).unwrap_or_default()
}

/// The job that looks at the machines of every network that has one.
pub(crate) fn look_job(ws: &Ws) -> Option<WsJob> {
    let looks = network_names(ws);
    (!looks.is_empty()).then(|| WsJob::Pages(Box::new(Job { backend: ws.services.backends.pages.clone(), call: Call::Look, looks })))
}

// ---- the timer ----

/// The look that runs by itself, once a minute while the window runs: nothing else opens a connection to a machine on its
/// own. A sample run never looks by itself, and nothing looks while the keys of the servers wait for the person.
pub(crate) fn due(ws: &Ws, now: u64) -> Option<DeployAct> {
    if ws.services.sample_dns.is_some() || ws.running > 0 || ws.onboarding_open || ws.servers_wait_for_keys() {
        return None;
    }
    if network_names(ws).is_empty() {
        return None;
    }
    (now.saturating_sub(ws.deploy_ui.looked_at) >= LOOK_EVERY_SECS).then_some(DeployAct::Look)
}

/// The lines of the machines that do not answer: after two minutes, red.
pub(crate) fn lines(ws: &Ws) -> Vec<Line> {
    let now = ws.deploy_ui.looked_at;
    ws.deploy_ui
        .silent
        .iter()
        .filter(|(_, since)| now.saturating_sub(**since) >= SILENT_SECS)
        .filter_map(|(proxy, since)| {
            let server = ws.workspace.server_of_program(proxy, azworkspace_core::installs::Program::Azproxy)?;
            let minutes = now.saturating_sub(*since) / 60;
            Some(Line {
                id: format!("silent:{proxy}"),
                level: Level::Fail,
                source: server.name.clone(),
                words: Words::new("azworkspace-pages-silent").arg("minutes", minutes),
                fix: None,
                place: Place::Server(server.id.clone()),
            })
        })
        .collect()
}


// ---- the sheets ----

/// A sheet of this kind was closed: the links that were made are gone.
pub(crate) fn closed(ws: &mut Ws) {
    ws.deploy_ui.shown.clear();
}

/// The name a sheet of the calls to the machines has: for the state op.
pub(crate) fn name(sheet: &DeploySheet) -> &'static str {
    match sheet {
        DeploySheet::Deploy { .. } => "deploy",
        DeploySheet::Rollout { .. } => "rollout",
        DeploySheet::RollBack { .. } => "rollback",
        DeploySheet::Preview { .. } => "preview",
        DeploySheet::Links { .. } => "preview-links",
    }
}

/// Where the window goes after a sheet is done: a phone back to the page, a desktop to the list.
fn leave(ws: &mut Ws, page: &str) {
    closed(ws);
    ws.sheet = if ws.phone { Sheet::Pages(PageSheet::Page { id: page.to_string() }) } else { Sheet::None };
}

/// The version a form starts with: the newest that waits, else the newest that is not the live one, else the newest.
pub(crate) fn default_version(ws: &Ws, page: &str) -> Option<String> {
    let found = ws.workspace.page(page)?;
    found
        .staged_versions()
        .last()
        .map(|v| v.label.clone())
        .or_else(|| found.versions.iter().rev().find(|v| found.live.as_deref() != Some(v.label.as_str())).map(|v| v.label.clone()))
        .or_else(|| found.versions.last().map(|v| v.label.clone()))
}

/// Opens a sheet with its choices at their start.
fn open_sheet(ws: &mut Ws, sheet: DeploySheet) {
    if !ws.may_change_pages() {
        ws.notice = Some(Words::new("azworkspace-pages-not-allowed"));
        return;
    }
    closed(ws);
    ws.drafts.deploy_path.clear();
    ws.field = crate::ws::Field::None;
    ws.notice = None;
    let page = sheet.page().to_string();
    match &sheet {
        DeploySheet::Deploy { .. } => {
            ws.deploy_ui.source = SourceKind::Folder;
            ws.deploy_ui.staged = true;
            ws.drafts.deploy_path = ws.deploy_ui.paths.get(&page).cloned().unwrap_or_default();
        }
        DeploySheet::Rollout { .. } | DeploySheet::Preview { .. } => {
            ws.deploy_ui.version = default_version(ws, &page);
            ws.deploy_ui.percent = 25;
            ws.deploy_ui.minutes = DEFAULT_MINUTES;
        }
        DeploySheet::RollBack { .. } | DeploySheet::Links { .. } => {}
    }
    ws.sheet = Sheet::Deploy(sheet);
}

// ---- the plans: what the model makes of a button ----

/// A call with the networks to look at after it.
type Planned = Result<(Call, Vec<String>), Words>;

fn plan_deploy(ws: &Ws, page: &str) -> Planned {
    let path = ws.drafts.deploy_path.trim().to_string();
    if path.is_empty() {
        return Err(Words::new("azworkspace-pages-deploy-path-empty"));
    }
    let (actor, today) = (ws.actor(), ws.today());
    let c = PagesCtx { actor: &actor, today, limits: &ws.limits };
    let deploys = ws.workspace.plan_page_deploy(&c, page)?;
    let found = ws.workspace.page(page).ok_or_else(|| Words::new("azworkspace-pages-unknown"))?;
    // the first version goes live at once, so the mode that holds the next ones back is set after it; later ones wait from the start
    let first = found.versions.is_empty();
    let waiting_now = !found.follow_newest;
    let modes = if ws.deploy_ui.staged == waiting_now { Vec::new() } else { ws.workspace.plan_page_mode(&c, page, ws.deploy_ui.staged)? };
    let source = match ws.deploy_ui.source {
        SourceKind::Folder => DeploySource::Folder(path),
        SourceKind::Sdt => DeploySource::Sdt(path),
    };
    let (before, after) = if first { (Vec::new(), modes) } else { (modes, Vec::new()) };
    Ok((Call::Deploy { page: page.to_string(), source, before, deploys, after }, page_networks(ws, page)))
}

fn plan_rollout(ws: &Ws, page: &str) -> Planned {
    let label = ws.deploy_ui.version.clone().or_else(|| default_version(ws, page)).ok_or_else(|| Words::new("azworkspace-pages-versions-none"))?;
    let (actor, today) = (ws.actor(), ws.today());
    let c = PagesCtx { actor: &actor, today, limits: &ws.limits };
    let plans = ws.workspace.plan_page_rollout(&c, page, &label, ws.deploy_ui.percent)?;
    Ok((Call::Rollout { page: page.to_string(), plans, rollback: false }, page_networks(ws, page)))
}

fn plan_roll_back(ws: &Ws, page: &str) -> Planned {
    let (actor, today) = (ws.actor(), ws.today());
    let c = PagesCtx { actor: &actor, today, limits: &ws.limits };
    let plans = ws.workspace.plan_page_rollback(&c, page)?;
    Ok((Call::Rollout { page: page.to_string(), plans, rollback: true }, page_networks(ws, page)))
}

fn plan_preview(ws: &Ws, page: &str) -> Planned {
    let label = ws.deploy_ui.version.clone().or_else(|| default_version(ws, page)).ok_or_else(|| Words::new("azworkspace-pages-versions-none"))?;
    let (actor, today) = (ws.actor(), ws.today());
    let c = PagesCtx { actor: &actor, today, limits: &ws.limits };
    let plans = ws.workspace.plan_page_preview(&c, page, &label, ws.deploy_ui.minutes)?;
    Ok((Call::Preview { page: page.to_string(), plans }, page_networks(ws, page)))
}

fn plan_revoke(ws: &Ws, page: &str) -> Planned {
    let (actor, today) = (ws.actor(), ws.today());
    let c = PagesCtx { actor: &actor, today, limits: &ws.limits };
    let sites = ws.workspace.plan_page_sites(&c, page)?;
    Ok((Call::Revoke { page: page.to_string(), sites }, page_networks(ws, page)))
}

/// The state the machines should hold, said again: the rollout that runs, else the live version for everybody.
fn plan_resend(ws: &Ws, page: &str) -> Planned {
    let found = ws.workspace.page(page).ok_or_else(|| Words::new("azworkspace-pages-unknown"))?;
    let (label, percent) = match (&found.rollout, &found.live) {
        (Some(rollout), _) => (rollout.version.clone(), rollout.percent),
        (None, Some(live)) => (live.clone(), 100),
        (None, None) => return Err(Words::new("azworkspace-pages-rollout-no-live")),
    };
    let (actor, today) = (ws.actor(), ws.today());
    let c = PagesCtx { actor: &actor, today, limits: &ws.limits };
    let plans = ws.workspace.plan_page_rollout(&c, page, &label, percent)?;
    Ok((Call::Resend { page: page.to_string(), plans }, page_networks(ws, page)))
}

/// What a button of a page cannot do now, as the key of the words that say why. None: it can.
pub(crate) fn why_not(ws: &Ws, page: &str) -> Option<&'static str> {
    if !ws.may_change_pages() {
        return Some("azworkspace-pages-not-allowed");
    }
    let found = ws.workspace.page(page)?;
    if found.mode != PageMode::Proxy {
        return Some("azworkspace-pages-rollout-needs-proxy");
    }
    if ws.workspace.networks_of_page(found).iter().all(|n| n.members.is_empty()) {
        return Some("azworkspace-pages-rollout-needs-network");
    }
    None
}

/// Whether the visitors can go back now, and the reason when not.
pub(crate) fn why_not_roll_back(ws: &Ws, page: &str) -> Option<&'static str> {
    if let Some(reason) = why_not(ws, page) {
        return Some(reason);
    }
    let (actor, today) = (ws.actor(), ws.today());
    let c = PagesCtx { actor: &actor, today, limits: &ws.limits };
    ws.workspace.plan_page_rollback(&c, page).is_err().then_some("azworkspace-pages-no-older")
}

/// The commands a terminal types for what the open sheet is about: one line for each network of the page. A form that is not
/// filled yet shows its placeholder (`FOLDER`, or `FILE` for a file).
pub(crate) fn commands(ws: &Ws, sheet: &DeploySheet) -> Vec<String> {
    let (actor, today) = (ws.actor(), ws.today());
    let c = PagesCtx { actor: &actor, today, limits: &ws.limits };
    let page = sheet.page();
    let version = || ws.deploy_ui.version.clone().or_else(|| default_version(ws, page));
    match sheet {
        DeploySheet::Deploy { .. } => {
            let typed = ws.drafts.deploy_path.trim();
            let source = match ws.deploy_ui.source {
                SourceKind::Folder => DeploySource::Folder(if typed.is_empty() { "FOLDER".to_string() } else { typed.to_string() }),
                SourceKind::Sdt => DeploySource::Sdt(if typed.is_empty() { "FILE".to_string() } else { typed.to_string() }),
            };
            ws.workspace.plan_page_deploy(&c, page).map(|plans| plans.iter().map(|p| p.command(&source)).collect()).unwrap_or_default()
        }
        DeploySheet::Rollout { .. } => version()
            .and_then(|label| ws.workspace.plan_page_rollout(&c, page, &label, ws.deploy_ui.percent).ok())
            .map(|plans| plans.iter().map(RolloutPlan::command).collect())
            .unwrap_or_default(),
        DeploySheet::RollBack { .. } => ws.workspace.plan_page_rollback(&c, page).map(|plans| plans.iter().map(RolloutPlan::command).collect()).unwrap_or_default(),
        DeploySheet::Preview { .. } => version()
            .and_then(|label| ws.workspace.plan_page_preview(&c, page, &label, ws.deploy_ui.minutes).ok())
            .map(|plans| plans.iter().map(azworkspace_core::pages_net::PreviewPlan::command).collect())
            .unwrap_or_default(),
        DeploySheet::Links { .. } => Vec::new(),
    }
}

// ---- the buttons ----

/// Starts a call.
fn start(ws: &mut Ws, planned: Planned, busy: &str, out: &mut Vec<Effect>) -> bool {
    match planned {
        Ok((call, looks)) => {
            let job = Job { backend: ws.services.backends.pages.clone(), call, looks };
            ws.notice = None;
            work(ws, busy, WsJob::Pages(Box::new(job)), out);
            true
        }
        Err(words) => {
            ws.notice = Some(words);
            false
        }
    }
}

/// What the buttons of the calls to the machines do.
pub(crate) fn reduce(ws: &mut Ws, act: DeployAct, out: &mut Vec<Effect>) {
    match act {
        DeployAct::Sheet(sheet) => open_sheet(ws, sheet),
        DeployAct::Back(page) => match page {
            Some(page) => leave(ws, &page),
            None => {
                closed(ws);
                ws.sheet = Sheet::None;
            }
        },
        DeployAct::Source(kind) => ws.deploy_ui.source = kind,
        DeployAct::Staged(on) => ws.deploy_ui.staged = on,
        DeployAct::Version(label) => ws.deploy_ui.version = Some(label),
        DeployAct::Percent(percent) => ws.deploy_ui.percent = percent.clamp(1, 100),
        DeployAct::Minutes(minutes) => ws.deploy_ui.minutes = minutes.clamp(PREVIEW_MINUTES.0, PREVIEW_MINUTES.1),
        DeployAct::Deploy | DeployAct::Enter => {
            if let Sheet::Deploy(DeploySheet::Deploy { page }) = ws.sheet.clone() {
                let planned = plan_deploy(ws, &page);
                if planned.is_ok() {
                    let path = ws.drafts.deploy_path.trim().to_string();
                    ws.deploy_ui.paths.insert(page.clone(), path);
                }
                if start(ws, planned, "azworkspace-busy-pages-deploy", out) {
                    leave(ws, &page);
                }
            }
        }
        DeployAct::Rollout => {
            if let Sheet::Deploy(DeploySheet::Rollout { page }) = ws.sheet.clone() {
                let planned = plan_rollout(ws, &page);
                if start(ws, planned, "azworkspace-busy-pages-rollout", out) {
                    leave(ws, &page);
                }
            }
        }
        DeployAct::RollBack => {
            if let Sheet::Deploy(DeploySheet::RollBack { page }) = ws.sheet.clone() {
                let planned = plan_roll_back(ws, &page);
                if start(ws, planned, "azworkspace-busy-pages-rollout", out) {
                    leave(ws, &page);
                }
            }
        }
        DeployAct::Preview => {
            if let Sheet::Deploy(DeploySheet::Preview { page }) = ws.sheet.clone() {
                let planned = plan_preview(ws, &page);
                start(ws, planned, "azworkspace-busy-pages-preview", out);
            }
        }
        DeployAct::EndPreviews(page) => {
            let planned = plan_revoke(ws, &page);
            start(ws, planned, "azworkspace-busy-pages-rollout", out);
        }
        DeployAct::Resend(page) => {
            let planned = plan_resend(ws, &page);
            start(ws, planned, "azworkspace-busy-pages-rollout", out);
        }
        DeployAct::Look => match look_job(ws) {
            Some(WsJob::Pages(job)) => {
                ws.deploy_ui.looked_at = azul_appkit::update::unix_now();
                work(ws, "azworkspace-busy-pages-look", WsJob::Pages(job), out);
            }
            _ => ws.notice = Some(Words::new("azworkspace-pages-look-none")),
        },
        DeployAct::CopyLink(index) => {
            if let Some(link) = ws.deploy_ui.shown.get(index) {
                out.push(Effect::Copy(link.url.to_string()));
            }
        }
    }
}

// ---- the answers ----

/// The sentence for a call that worked and reached every machine.
fn done_words(answer: &Answer) -> Option<Words> {
    match answer.what {
        What::Deploy => Some(Words::new("azworkspace-pages-done-deploy")),
        What::Rollout => {
            let (label, percent) = (answer.label.clone()?, answer.percent?);
            Some(if percent >= 100 {
                Words::new("azworkspace-pages-done-live").arg("version", label)
            } else {
                Words::new("azworkspace-pages-done-rollout").arg("version", label).arg("percent", percent)
            })
        }
        What::RollBack => Some(Words::new("azworkspace-pages-done-rollback").arg("version", answer.label.clone()?)),
        What::Revoke => Some(Words::new("azworkspace-pages-done-revoke")),
        What::Resend => Some(Words::new("azworkspace-pages-done-resend")),
        What::Preview | What::Sync | What::Look => None,
    }
}

/// Which machines did not answer, from what a look found; the ones that did are not silent any more. A machine that is silent
/// for two minutes is told to the person once.
fn update_silence(ws: &mut Ws, reads: &[NetworkRead], at: u64) {
    for proxy in reads.iter().flat_map(|r| r.sites.iter()).flat_map(|s| s.proxies.iter()) {
        if proxy.reachable {
            ws.deploy_ui.silent.remove(&proxy.proxy);
            ws.deploy_ui.notified.remove(&proxy.proxy);
        } else {
            ws.deploy_ui.silent.entry(proxy.proxy.clone()).or_insert(at);
        }
    }
    let due: Vec<String> = ws
        .deploy_ui
        .silent
        .iter()
        .filter(|(proxy, since)| at.saturating_sub(**since) >= SILENT_SECS && !ws.deploy_ui.notified.contains(*proxy))
        .map(|(proxy, _)| proxy.clone())
        .collect();
    for proxy in due {
        ws.deploy_ui.notified.insert(proxy.clone());
        let name = ws.workspace.proxy_label(&proxy);
        ws.outbox.push(Outgoing {
            id: format!("azworkspace-silent-{proxy}"),
            title: Words::new("azworkspace-pages-silent-title"),
            body: Words::new("azworkspace-pages-silent-body").arg("name", name).arg("minutes", SILENT_SECS / 60),
        });
    }
}

/// Puts an answer into the window: the words for the person, what the model notes, what the machines hold.
pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    let (today, limits) = (ws.today(), ws.limits.clone());
    ws.deploy_ui.looked_at = answer.at;
    match &answer.result {
        Err(words) => {
            ws.log(answer.at, words.clone());
            ws.notice = Some(words.clone());
        }
        Ok(delivery) => {
            let missed = {
                let name_of = |proxy: &str| ws.workspace.proxy_label(proxy);
                delivery.words(&name_of)
            };
            if let Some(words) = missed.or_else(|| done_words(&answer)) {
                ws.notice = Some(words);
            }
        }
    }
    if let Some(page) = &answer.page {
        if let Some(plan) = &answer.rolled {
            let _noted = ws.workspace.note_page_rollout(page, plan, today, &limits);
        }
        if let Some(staged) = answer.mode {
            let _noted = ws.workspace.note_page_mode(page, staged);
        }
    }
    if !answer.reads.is_empty() {
        let _unlisted = ws.workspace.note_sites(&answer.reads, answer.at, today, &limits);
        update_silence(ws, &answer.reads, answer.at);
    }
    ws.deploy_ui.look_error = answer.look.clone().err();
    if let (Some(page), false) = (&answer.page, answer.links.is_empty()) {
        ws.deploy_ui.shown = answer.links.clone();
        ws.sheet = Sheet::Deploy(DeploySheet::Links { page: page.clone() });
    }
    // a look that found nothing to note leaves the file alone
    Next { save: !answer.reads.is_empty() || answer.rolled.is_some() || answer.mode.is_some(), jobs: Vec::new() }
}

#[cfg(test)]
#[path = "ws_deploy_test.rs"]
mod ws_deploy_test;
