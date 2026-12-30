//! The monitor in the window: the history of the numbers, the alerts, and the work that keeps them.
//!
//! The window looks at its sources once a step (60 s unless the settings say otherwise) on a worker
//! and puts the answer into the [`MonitorState`]: [`due`] says when, [`run`] is the worker, [`apply`]
//! puts the answer in. A server with a history timer is asked once per run for what the timer wrote
//! while the window was closed. The pages ([`crate::ws_graphs`], [`crate::ws_alerts`]) only read the
//! state; what a button does is [`reduce`].
//!
//! What is wrong is one list ([`with_alerts`]): the alerts of the rules, one line for each cause, and what a look at a server or a domain found
//! and no rule watches. The bell counts it and the page of the alerts shows it.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::Arc,
};

use azul::prelude::*;
use azworkspace_core::{
    admin_model::Workspace,
    checks::{Fix, Level},
    metrics::{
        alerts::{self, About, Active, Covers, End, Event, EventKind, Incident},
        condition::Subject,
        dashboard::{Dashboard, Panel, PanelKind, Threshold, Title},
        engine::Engine,
        export,
        gather::{self, Env},
        model::CATALOG,
        num::Num,
        saved::{Monitor, Move, Spot},
        source::{collect_parallel, Collected, Context, Source},
        source_domains::{Expiry, NoExpiry, RdapExpiry},
        source_other::NoStorage,
        source_server::{self, Fetched, Sampler},
        Agg, Key, Kind, Query, Range, Time,
    },
    server_orders::watch::Asks,
    ssh::SshTransport,
    words::{Outcome, Words},
};

use crate::{
    ws::Ws,
    ws_actions::Effect,
    ws_jobs::{Next, WsJob},
    ws_keyssh::KeySsh,
    ws_alert_words,
    ws_lines::{Line, Place},
    ws_nav::{Section, View},
    ws_monitor_sources,
    ws_orders::{close_left_shell, keep_looked, Learned, Looks, Told, Way},
    ws_rule_editor::{RuleAct, RuleEditor},
    ws_servers::ServerTab,
};

/// The file of the history, in the workspace folder.
pub(crate) const HISTORY_FILE: &str = "metrics.azm";

/// The shortest step between two looks (a setting below it is raised to it).
pub(crate) const LOOK_MIN: u64 = 10;

/// How often a server's history timer is asked whether it is alive, after the first read.
pub(crate) const CHECK_EVERY: u64 = 600;

/// For how long a line is silenced: what the picker offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HowLong {
    Hour,
    EightHours,
    Day,
    Fixed,
}

impl HowLong {
    pub(crate) const ALL: [HowLong; 4] = [HowLong::Hour, HowLong::EightHours, HowLong::Day, HowLong::Fixed];

    pub(crate) fn end(self, now: Time) -> End {
        match self {
            HowLong::Hour => End::At(now + 3600),
            HowLong::EightHours => End::At(now + 8 * 3600),
            HowLong::Day => End::At(now + 86_400),
            HowLong::Fixed => End::Fixed,
        }
    }

    /// Its name for scenes.
    pub(crate) const fn id(self) -> &'static str {
        match self {
            HowLong::Hour => "hour",
            HowLong::EightHours => "eight-hours",
            HowLong::Day => "day",
            HowLong::Fixed => "fixed",
        }
    }

    /// The key of its words.
    pub(crate) const fn label(self) -> &'static str {
        match self {
            HowLong::Hour => "azworkspace-alerts-hush-hour-label",
            HowLong::EightHours => "azworkspace-alerts-hush-hours-label",
            HowLong::Day => "azworkspace-alerts-hush-day-label",
            HowLong::Fixed => "azworkspace-alerts-hush-fixed-label",
        }
    }
}

/// The panes of the page of the alerts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Pane {
    /// What is wrong now.
    #[default]
    Active,
    /// What is watched.
    Rules,
    /// What this app did since it was started.
    History,
}

/// What can be folded open on the page.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Part {
    /// What is silenced.
    Quiet,
    /// What happened.
    History,
    /// The other alerts of a line, by the id of the line.
    More(String),
}

/// What the page of the alerts shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct AlertsUi {
    pub(crate) pane: Pane,
    pub(crate) opened: BTreeSet<Part>,
    /// The rule that is being made or changed, in its sheet.
    pub(crate) editor: Option<RuleEditor>,
}

/// Seconds since 1970.
pub(crate) fn now() -> Time {
    azul_appkit::update::unix_now()
}

// ---- state ----

/// The point the user picked on a chart.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Picked {
    pub(crate) panel: String,
    pub(crate) series: usize,
    pub(crate) index: usize,
    pub(crate) x: f64,
    pub(crate) y: f64,
}

/// How the lines of a panel are folded together.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum By {
    /// Every series stays a line of its own.
    Every,
    /// One line for all of them.
    One,
    /// One line per value of these labels.
    Labels(Vec<String>),
}

impl By {
    /// What a query says for it.
    pub(crate) fn query(&self) -> Option<Vec<String>> {
        match self {
            By::Every => None,
            By::One => Some(Vec::new()),
            By::Labels(labels) => Some(labels.clone()),
        }
    }

    pub(crate) fn of(query: &Query) -> By {
        match &query.by {
            None => By::Every,
            Some(labels) if labels.is_empty() => By::One,
            Some(labels) => By::Labels(labels.clone()),
        }
    }
}

/// The panel being made or changed.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Editor {
    pub(crate) dashboard: String,
    /// The panel being changed; none for a new one.
    pub(crate) panel: Option<String>,
    pub(crate) title: String,
    /// The index of the metric in the catalog.
    pub(crate) metric: usize,
    pub(crate) kind: PanelKind,
    pub(crate) agg: Agg,
    pub(crate) by: By,
    pub(crate) warn: String,
    pub(crate) fail: String,
    /// The limits count below the value (days left).
    pub(crate) below: bool,
    pub(crate) problem: Option<Words>,
}

/// The default way to fold and draw a metric of this kind.
fn defaults_of(kind: Kind) -> (Agg, PanelKind) {
    match kind {
        Kind::Counter => (Agg::Rate, PanelKind::Area),
        Kind::State => (Agg::Max, PanelKind::StateTimeline),
        _ => (Agg::Avg, PanelKind::Line),
    }
}

impl Editor {
    /// A new panel for `dashboard`.
    pub(crate) fn new(dashboard: &str) -> Editor {
        let (agg, kind) = defaults_of(CATALOG[0].kind);
        Editor { dashboard: dashboard.to_string(), panel: None, title: String::new(), metric: 0, kind, agg, by: By::Every, warn: String::new(), fail: String::new(), below: false, problem: None }
    }

    /// The panel `panel` of `dashboard`, to change.
    pub(crate) fn of(dashboard: &str, panel: &Panel) -> Editor {
        let metric = CATALOG.iter().position(|i| i.name == panel.query.name).unwrap_or(0);
        let limit = |level: Level| panel.thresholds.iter().find(|t| t.level == level).map(|t| t.value.get().to_string()).unwrap_or_default();
        let title = match &panel.title {
            Title::Text(text) => text.clone(),
            Title::Key(key) => crate::ws_look::say(&Words::new(key)),
        };
        Editor {
            dashboard: dashboard.to_string(),
            panel: Some(panel.id.clone()),
            title,
            metric,
            kind: panel.kind,
            agg: panel.query.agg,
            by: By::of(&panel.query),
            warn: limit(Level::Warn),
            fail: limit(Level::Fail),
            below: panel.thresholds.iter().any(|t| t.below),
            problem: None,
        }
    }

    /// The metric has changed: how it is folded and drawn starts from what suits it.
    pub(crate) fn pick_metric(&mut self, index: usize) {
        self.metric = index.min(CATALOG.len() - 1);
        let (agg, kind) = defaults_of(CATALOG[self.metric].kind);
        self.agg = agg;
        self.kind = kind;
        self.by = By::Every;
    }

    /// The panel the fields say, or why they do not make one.
    pub(crate) fn build(&self) -> Outcome<Panel> {
        let number = |text: &str| -> Outcome<Option<Num>> {
            let text = text.trim();
            if text.is_empty() {
                return Ok(None);
            }
            text.replace(',', ".").parse::<f64>().ok().and_then(Num::new).map(Some).ok_or_else(|| Words::new("azworkspace-monitor-threshold-invalid"))
        };
        let title = self.title.trim();
        if title.is_empty() {
            return Err(Words::new("azworkspace-monitor-title-empty"));
        }
        let mut thresholds = Vec::new();
        for (text, level) in [(&self.warn, Level::Warn), (&self.fail, Level::Fail)] {
            if let Some(value) = number(text)? {
                thresholds.push(Threshold { value, level, below: self.below });
            }
        }
        let mut query = Query::of(CATALOG[self.metric].name, Range::H24).agg(self.agg);
        query.by = self.by.query();
        Ok(Panel { id: self.panel.clone().unwrap_or_default(), title: Title::Text(title.to_string()), query, kind: self.kind, thresholds, unit: None })
    }
}

/// A text the window shows to copy or save: a panel as CSV, a dashboard as JSON.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Export {
    /// The key of its title.
    pub(crate) title: &'static str,
    pub(crate) text: String,
    /// The name of the file "Save" writes.
    pub(crate) file: String,
    /// What was cut (a CSV past its cap), to say.
    pub(crate) note: Option<Words>,
}

/// Whether the panels of the open dashboard are looked at or put into another order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Arranging {
    #[default]
    Off,
    On,
}

/// What the monitor holds while the window runs.
pub(crate) struct MonitorState {
    pub(crate) engine: Engine,
    /// The id of the dashboard that was chosen; empty while none was ([`open_id`]).
    pub(crate) dashboard: String,
    pub(crate) arranging: Arranging,
    /// The panel that is being dragged.
    pub(crate) dragged: Option<String>,
    pub(crate) range: Range,
    /// The series the user turned off in a legend: (panel, the series' name).
    pub(crate) hidden: BTreeSet<(String, String)>,
    pub(crate) picked: Option<Picked>,
    pub(crate) editor: Option<Editor>,
    pub(crate) export: Option<Export>,
    /// The text pasted to import a dashboard (`Some`: the import card is open).
    pub(crate) import: Option<String>,
    /// The new name typed for the open dashboard (`Some`: the rename card is open).
    pub(crate) rename: Option<String>,
    /// A look is running on a worker.
    pub(crate) busy: bool,
    /// When each source was looked at last (by its id).
    pub(crate) last: BTreeMap<String, Time>,
    /// The servers whose history timer was read in this run.
    pub(crate) fetched: BTreeSet<String>,
    /// When each server's timer was asked last.
    pub(crate) checked: BTreeMap<String, Time>,
    /// The servers the timer is being put on.
    pub(crate) installing: BTreeSet<String>,
    /// When the open page was drawn again by the timer.
    pub(crate) redrawn: Time,
    /// The page of the alerts.
    pub(crate) alerts: AlertsUi,
    /// What the watch of the servers found, as the last look read it.
    pub(crate) boards: crate::ws_watch::Boards,
    /// The alerts that fired and want a notification; the window tells the system and empties it.
    pub(crate) to_notify: Vec<Words>,
    /// The history comes from invented data (a scene or `--sample`): nothing is looked at.
    pub(crate) invented: bool,
    expiry: Arc<dyn Expiry>,
}

impl MonitorState {
    /// A monitor whose history is in memory only.
    pub(crate) fn new(monitor: &Monitor, real: bool, http: Arc<dyn azul_storage::transport::Transport>) -> MonitorState {
        let (engine, _) = Engine::in_memory(monitor);
        MonitorState::with_engine(engine, real, http)
    }

    fn with_engine(engine: Engine, real: bool, http: Arc<dyn azul_storage::transport::Transport>) -> MonitorState {
        let expiry: Arc<dyn Expiry> = if real { Arc::new(RdapExpiry::new(http)) } else { Arc::new(NoExpiry) };
        MonitorState {
            engine,
            dashboard: String::new(),
            arranging: Arranging::Off,
            dragged: None,
            range: Range::H24,
            hidden: BTreeSet::new(),
            picked: None,
            editor: None,
            export: None,
            import: None,
            rename: None,
            busy: false,
            last: BTreeMap::new(),
            fetched: BTreeSet::new(),
            checked: BTreeMap::new(),
            installing: BTreeSet::new(),
            redrawn: 0,
            alerts: AlertsUi::default(),
            boards: crate::ws_watch::Boards::default(),
            to_notify: Vec::new(),
            invented: !real,
            expiry,
        }
    }

    /// Keeps the history in the file of the workspace folder, reading what is there.
    pub(crate) fn keep_in(&mut self, dir: &Path, monitor: &Monitor) {
        self.engine = Engine::open(&dir.join(HISTORY_FILE), monitor);
    }
}

// ---- looking ----

/// The way to the servers for what the monitor does by itself: a key that the app keeps is read from the keyring that never asks the
/// person, a key file goes where it always went.
pub(crate) fn ssh_of(ws: &Ws) -> Arc<dyn SshTransport> {
    if ws.services.is_real() {
        Arc::new(KeySsh::new(Some(ws.services.timer_keyring.clone())).with_files(ws.services.ssh.clone()))
    } else {
        ws.services.ssh.clone()
    }
}

/// The workspace as the monitor may look at it now. While nobody opened the keyring, a server whose key is in it is left out: a look
/// that has no key would call it dead.
pub(crate) fn readable(ws: &Ws) -> Workspace {
    let mut workspace = ws.workspace.clone();
    if ws.servers_wait_for_keys() {
        workspace.servers.retain(|server| server.key.as_ref().and_then(|key| key.store_name()).is_none());
    }
    workspace
}

/// The world the sources look at.
fn env_of(ws: &Ws, ways: &BTreeMap<String, Way>, now: Time) -> Env {
    let asks = |way: &Way| -> Arc<dyn Asks> { Arc::new(way.clone()) };
    Env {
        servers: ways.iter().map(|(server, way)| (server.clone(), asks(way))).collect(),
        reach: ws.services.reach.clone(),
        dns: Arc::from(ws.services.discovery_dns()),
        expiry: ws.monitor.expiry.clone(),
        pages: Arc::new(ws_monitor_sources::Pages::of(ws, now)),
        runners: Arc::new(ws_monitor_sources::Runners::of(ws, now)),
        watch: Arc::new(ws_monitor_sources::Watched::of(ws)),
        storage: Arc::new(NoStorage),
    }
}

/// The seconds between two looks.
pub(crate) fn step_of(ws: &Ws) -> u64 {
    u64::from(ws.workspace.monitor.settings.look_seconds).max(LOOK_MIN)
}

/// Whether a look is due now: the window looks by itself, once a step, while it runs.
pub(crate) fn due(ws: &Ws, now: Time) -> bool {
    let m = &ws.monitor;
    if m.invented || m.busy || ws.onboarding_open || ws.services.sample_dns.is_some() {
        return false;
    }
    now.saturating_sub(m.engine.looked_at) >= step_of(ws)
}

/// A server whose timer is to be read now.
#[derive(Clone)]
pub(crate) struct Fetch {
    pub(crate) server: String,
    pub(crate) since: Time,
}

/// One piece of work of the monitor.
#[derive(Clone)]
pub(crate) enum Job {
    /// Look at the sources that are due, read the timers that were not read in this run, ask the
    /// ones that were whether they are alive. `ways`: the way to each server that can be asked, by its id. The sources go the same ways, because each
    /// order to a server counts on from the one before.
    Look { sources: Vec<Arc<dyn Source>>, fetches: Vec<Fetch>, checks: Vec<String>, ways: BTreeMap<String, Way>, now: Time },
    /// Put the history timer on a server.
    Install { server: String, way: Way },
}

/// What a job found.
#[derive(Clone, Debug)]
pub(crate) enum Answer {
    Looked {
        collected: Collected,
        /// The ids of the sources that were looked at.
        looked: Vec<String>,
        fetched: Vec<(String, Outcome<Fetched>)>,
        checked: Vec<(String, Outcome<Sampler>)>,
        /// What the servers said of themselves.
        heard: Vec<Told>,
        at: Time,
    },
    Installed { server: String, result: Outcome<()>, heard: Vec<Told> },
}

/// Runs `job`. Blocking.
pub(crate) fn run(job: Job) -> Answer {
    match job {
        Job::Look { sources, fetches, checks, ways, now } => {
            let looked = sources.iter().map(|s| s.id()).collect();
            let collected = collect_parallel(&sources, &Context::at(now));
            let fetched = fetches.into_iter().filter_map(|f| Some((f.server.clone(), source_server::fetch(ways.get(&f.server)?, &f.server, f.since, now)))).collect();
            let checked = checks.into_iter().filter_map(|server| Some((server.clone(), source_server::check(ways.get(&server)?, now)))).collect();
            let heard = ways.values().flat_map(Way::heard).collect();
            Answer::Looked { collected, looked, fetched, checked, heard, at: now }
        }
        Job::Install { server, way } => {
            let result = way.set_timer();
            Answer::Installed { server, result, heard: way.heard() }
        }
    }
}

/// The job of a look at `now`: `all` looks at every source, else only those that are due.
fn look_job(ws: &Ws, now: Time, all: bool) -> Option<Job> {
    let m = &ws.monitor;
    let workspace = readable(ws);
    let reachable = gather::reachable(&workspace, &ws.known_hosts());
    let ways: BTreeMap<String, Way> = reachable.into_iter().filter_map(|(server, _)| Some((server.clone(), Way::quiet(ws, &server)?))).collect();
    let env = env_of(ws, &ways, now);
    let sources = gather::sources(&workspace, &env);
    let mut sources = if all { sources } else { gather::due(sources, &m.last, now, step_of(ws)) };
    // the reputation looks are slow and ask other people's block lists: they keep their own step, also for "look now"
    sources.extend(gather::due(crate::ws_mail_reputation::monitor_sources(ws, &env.servers), &m.last, now, step_of(ws)));
    if sources.is_empty() {
        return None;
    }
    let mut fetches = Vec::new();
    let mut checks = Vec::new();
    for server in ways.keys() {
        if !m.fetched.contains(server) {
            fetches.push(Fetch { server: server.clone(), since: m.engine.since(server) });
        } else if now.saturating_sub(m.checked.get(server).copied().unwrap_or(0)) >= CHECK_EVERY {
            checks.push(server.clone());
        }
    }
    Some(Job::Look { sources, fetches, checks, ways, now })
}

/// Starts a look (when none runs and the history is real).
fn start_look(ws: &mut Ws, now: Time, all: bool, out: &mut Vec<Effect>) {
    if ws.monitor.busy || ws.monitor.invented {
        return;
    }
    if let Some(job) = look_job(ws, now, all) {
        ws.monitor.busy = true;
        // a look is no work the window shows ("running ..."): it has its own place on the pages
        out.push(Effect::Job(Box::new(WsJob::Monitor(Box::new(job)))));
    }
}

/// Which website is on which servers: the numbers do not say it.
fn places_of(ws: &Ws) -> alerts::Places {
    let mut places = alerts::Places::default();
    for page in ws.workspace.pages.list.iter().filter(|page| !page.address.is_empty()) {
        let of_networks = ws.workspace.networks.list.iter().filter(|network| page.networks.contains(&network.id)).flat_map(|network| network.members.iter().cloned());
        let servers: BTreeSet<String> = page.vms.iter().cloned().chain(of_networks).collect();
        places.put("page", &page.address, servers.into_iter().collect());
    }
    places
}

/// Judges the alerts at `at`, with what the window knows and the numbers do not say.
pub(crate) fn judge(ws: &mut Ws, at: Time) -> Vec<Event> {
    let found: BTreeSet<String> = ws.found_lines().into_iter().map(|line| line.id).collect();
    ws.monitor.engine.places = places_of(ws);
    alerts::fix_checks(&mut ws.monitor.engine.alerts, &|id| found.contains(id));
    ws.monitor.engine.judge(at)
}

/// Puts an answer into the window's state.
pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    let mut next = Next::default();
    match answer {
        Answer::Looked { collected, looked, fetched, checked, heard, at } => {
            let answered: BTreeSet<String> = heard.iter().map(|told| told.of.server.clone()).collect();
            next.save = keep_looked(ws, heard) == Learned::More;
            next.jobs.extend(answered.iter().filter_map(|server| close_left_shell(ws, server, Looks::App)));
            let m = &mut ws.monitor;
            m.busy = false;
            for id in &looked {
                m.last.insert(id.clone(), at);
            }
            m.engine.record_from(collected, at, &looked);
            for (server, result) in fetched {
                if let Ok(found) = result {
                    m.engine.absorb(&server, &found, at);
                    m.fetched.insert(server.clone());
                    m.checked.insert(server, at);
                }
            }
            for (server, result) in checked {
                if let Ok(state) = result {
                    m.engine.note_sampler(&server, state);
                }
                m.checked.insert(server, at);
            }
            let quiet = m.engine.alerts.quiet.len();
            let events = judge(ws, at);
            tell(ws, &events);
            if !events.is_empty() || quiet != ws.monitor.engine.alerts.quiet.len() {
                ws.monitor.engine.save_into(&mut ws.workspace.monitor);
                next.save = true;
            }
        }
        Answer::Installed { server, result, heard } => {
            next.save = keep_looked(ws, heard) == Learned::More;
            ws.monitor.installing.remove(&server);
            match result {
                Ok(()) => {
                    ws.notice = Some(Words::new("azworkspace-monitor-installed"));
                    // the next look reads what the timer wrote and asks whether it is alive
                    ws.monitor.fetched.remove(&server);
                    ws.monitor.engine.looked_at = 0;
                }
                Err(words) => ws.notice = Some(words),
            }
        }
    }
    next
}

/// The alerts that fired and may be told are kept for the window to post. What is not wanted as a notification stands on the pages all the same.
fn tell(ws: &mut Ws, events: &[Event]) {
    if !crate::ws_notify::is_wanted(&ws.workspace, crate::ws_notify::About::Trouble) {
        return;
    }
    let is_told = |event: &&Event| match event.kind {
        EventKind::Fired | EventKind::Returned => event.notify,
        EventKind::Resolved => false,
    };
    let words: Vec<Words> = ws_alert_words::with_speech(ws, |speech| {
        events
            .iter()
            .filter(is_told)
            .filter_map(|event| ws.monitor.engine.rules.iter().find(|r| r.id == event.rule).map(|rule| alerts::words_of(rule, &event.key, event.value.get(), speech)))
            .collect()
    });
    ws.monitor.to_notify.extend(words);
}

/// Tells the system about the alerts that fired (a notification each, in the window's language).
pub(crate) fn post(info: &mut CallbackInfo, words: &Words) {
    let body = crate::ws_look::say(words);
    let id = format!("azworkspace-alert-{}", words.key);
    println!("AZWORKSPACE_ALERT {}", words.key);
    info.post_notification(azul::notification::Notification::create(id, azul_appkit::l10n::t("azworkspace-title")).with_body(body));
}

/// Whether the open page is a Graphs or an Alerts tab that is due to be drawn again: the setting says
/// how often, 0 for never.
pub(crate) fn redraw_due(ws: &Ws, now: Time) -> bool {
    let seconds = u64::from(ws.workspace.monitor.settings.refresh_seconds);
    seconds > 0 && matches!(ws.view(), View::Graphs | View::Alerts) && !ws.onboarding_open && now.saturating_sub(ws.monitor.redrawn) >= seconds
}

/// The timer of the window (every few seconds): a look when one is due. Says whether the page is to be
/// drawn again.
pub(crate) fn tick(app: &mut RefAny, info: &mut CallbackInfo) -> bool {
    let (look, redraw) = match app.downcast_ref::<crate::Manager>() {
        Some(m) => (due(&m.ws, now()), redraw_due(&m.ws, now())),
        None => return false,
    };
    if look {
        let _updated = crate::ws_actions::run_timed(app, info, crate::ws_actions::Act::Monitor(MonitorAct::Tick));
    }
    if redraw {
        if let Some(mut m) = app.downcast_mut::<crate::Manager>() {
            m.ws.monitor.redrawn = now();
        }
    }
    redraw
}

// ---- the check list ----

/// What is wrong now by the rules, one for each cause.
pub(crate) fn incidents(ws: &Ws) -> Vec<Incident> {
    ws_alert_words::with_speech(ws, |speech| ws.monitor.engine.incidents(now(), speech))
}

/// The page an alert belongs to, and the name of what it is about.
fn home_of(ws: &Ws, key: &Key) -> (String, Place) {
    let subject = Subject::of(&key.name);
    let value = subject.label().and_then(|label| key.label(label)).unwrap_or_default().to_string();
    match subject {
        // the alerts of the mail are about the server that has it: its page has the repairs
        Subject::Server | Subject::Mail => match ws.workspace.server(&value) {
            Some(server) => (server.name.clone(), Place::Server(server.id.clone())),
            None => (value, Place::Alerts),
        },
        Subject::Domain if ws.workspace.domain(&value).is_some() => (value.clone(), Place::Domain(value)),
        Subject::Website => match ws.workspace.pages.list.iter().find(|page| page.address == value) {
            Some(page) => (page.name.clone(), Place::Page(page.id.clone())),
            None => (value, Place::Alerts),
        },
        Subject::Runner => (value, Place::Runners),
        // a network knows a server by its name
        Subject::Watched => match ws.workspace.servers.iter().find(|server| server.name == value) {
            Some(server) => (server.name.clone(), Place::Server(server.id.clone())),
            None => (value, Place::Alerts),
        },
        Subject::Domain | Subject::Storage | Subject::Workspace => (value, Place::Alerts),
    }
}

/// The line of an incident in the one list.
pub(crate) fn line_of(ws: &Ws, incident: &Incident) -> Line {
    let first = &incident.first;
    let (source, place) = home_of(ws, &first.key);
    // the app can start one service again, the mail server
    let restarts_another = first.check.fix == Some(Fix::RestartService) && !first.key.label("unit").is_some_and(|unit| unit.starts_with("stalwart"));
    let fix = first.check.fix.filter(|_| !restarts_another);
    Line { id: first.check.id.clone(), level: first.check.level, source, words: first.check.words.clone(), fix, place }
}

/// Whether the line `id` of a look says what the alert says already.
fn says_the_same(ws: &Ws, alert: &Active, id: &str) -> bool {
    let of_server = |rest: &str| alert.key.label("server").is_some_and(|server| id == format!("server:{server}:{rest}"));
    let of_domain = |rest: &str| alert.key.label("domain").is_some_and(|domain| id == format!("domain:{domain}:{rest}"));
    match alert.key.name.as_str() {
        // what an earlier look found on a server that does not answer now is as old as that look
        alerts::SERVER_DOWN => alert.key.label("server").is_some_and(|server| id.starts_with(&format!("server:{server}:"))) && !of_server("install"),
        "server.disk.used.pct" => of_server("disk"),
        "server.unit.failed" => alert.key.label("unit").is_some_and(|unit| unit.starts_with("stalwart")) && (of_server("service") || of_server("ready")),
        "mail.cert.days" => of_server("certificate"),
        "mail.port.closed" => alert.key.label("port").is_some_and(|port| of_server(&format!("port-{port}"))),
        "mail.dns.drift" if alert.value.get() >= 2.0 => of_domain("required") || of_domain("waiting"),
        "mail.dns.drift" => of_domain("advised"),
        "pages.down" => ws.workspace.pages.list.iter().any(|page| Some(page.address.as_str()) == alert.key.label("page") && id == format!("page:{}", page.id)),
        _ => false,
    }
}

/// The one list of what is wrong: `found` is what the looks found. What an alert says too is there once, as the alert (it knows since when),
/// also while the alert is silenced; and what is silenced is not there.
pub(crate) fn with_alerts(ws: &Ws, found: Vec<Line>) -> Vec<Line> {
    let state = &ws.monitor.engine.alerts;
    let now = now();
    let mut lines: Vec<Line> = found
        .into_iter()
        .filter(|line| !alerts::is_check_silenced(state, &line.id, now) && !alerts::wrong(state).any(|alert| says_the_same(ws, alert, &line.id)))
        .collect();
    lines.extend(incidents(ws).iter().map(|incident| line_of(ws, incident)));
    lines
}

// ---- what a button does ----

/// What a button of the Graphs and Alerts tabs does.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum MonitorAct {
    /// The timer of the window: a look when one is due.
    Tick,
    /// "Refresh": look at everything now.
    Refresh,
    Range(Range),
    /// The seconds between two redraws of the page (0: off).
    AutoRefresh(u32),
    /// Whether an alert is a notification of the system too.
    Tell(bool),
    Dashboard(String),
    NewDashboard,
    CopyDashboard,
    DeleteDashboard,
    RenameOpen,
    RenameSave,
    RenameCancel,
    PanelNew,
    PanelEdit(String),
    PanelCopy(String),
    PanelDelete(String),
    PanelMove(String, Move),
    /// A panel was dragged to another place.
    PanelPlace(String, Spot),
    Arrange(Arranging),
    EditorSave,
    EditorCancel,
    /// The values of one panel as CSV.
    Csv(String),
    /// The values of every panel of the open dashboard as CSV.
    CsvAll,
    /// The open dashboard as JSON.
    ExportDashboard,
    ImportOpen,
    ImportApply,
    ImportCancel,
    ExportCopy,
    ExportSave,
    ExportClose,
    RuleOn(String, bool),
    /// A button of the form of a rule, or of its menu.
    Rule(RuleAct),
    /// A pane of the page of the alerts.
    Alerts(Pane),
    /// Folds a part of that page open or shut.
    Fold(Part),
    /// A button of the list of the watch.
    Watch(azlin_watch_ui::Wish),
    /// Opens the page of what an alert is about.
    Go(Place),
    Silence { about: Box<About>, covers: Covers, how_long: HowLong },
    /// Ends the silence over this.
    Unsilence(Covers),
    /// Put the history timer on a server.
    InstallTimer(String),
}

/// Every dashboard there is: the graphs stand in one place, the Overview.
pub(crate) fn dashboard_ids(ws: &Ws) -> Vec<String> {
    ws.workspace.monitor.all_dashboards().into_iter().map(|d| d.id).collect()
}

/// The id of the dashboard that is open: the one that was chosen while there is one of that id, else
/// the first.
pub(crate) fn open_id(ws: &Ws) -> String {
    let ids = dashboard_ids(ws);
    if ids.contains(&ws.monitor.dashboard) {
        return ws.monitor.dashboard.clone();
    }
    let first = ids.into_iter().next().unwrap_or_else(|| "overview".to_string());
    let own = ws.workspace.monitor.dashboards.iter().rev().find(|dashboard| dashboard.from.as_deref() == Some(first.as_str()));
    own.map_or(first, |dashboard| dashboard.id.clone())
}

/// The dashboard that is open (a shipped one, or one of the user's).
pub(crate) fn open_dashboard(ws: &Ws) -> Option<Dashboard> {
    ws.workspace.monitor.dashboard(&open_id(ws))
}

/// The text of the title of a dashboard or a panel.
pub(crate) fn title_text(title: &Title) -> String {
    match title {
        Title::Key(key) => crate::ws_look::say(&Words::new(key)),
        Title::Text(text) => text.clone(),
    }
}

/// The dashboard that a change goes to: the open one when it is the user's, else a copy of it, which is open then.
fn own_dashboard(ws: &mut Ws) -> Outcome<String> {
    let open = open_dashboard(ws).ok_or_else(|| Words::new("azworkspace-monitor-no-dashboard"))?;
    let title = crate::ws_look::say(&Words::new("azworkspace-graphs-own-title").arg("name", title_text(&open.title)));
    let id = ws.workspace.monitor.own_copy(&open.id, &title)?;
    ws.monitor.dashboard = id.clone();
    Ok(id)
}

/// Changes the open dashboard, or the copy the user gets of it.
fn change(ws: &mut Ws, out: &mut Vec<Effect>, how: impl FnOnce(&mut Monitor, &str) -> Outcome<()>) {
    match own_dashboard(ws).and_then(|dashboard| how(&mut ws.workspace.monitor, &dashboard)) {
        Ok(()) => {
            ws.monitor.picked = None;
            kept(ws, out);
        }
        Err(words) => failed(ws, words),
    }
}

fn kept(ws: &mut Ws, out: &mut Vec<Effect>) {
    ws.monitor.engine.save_into(&mut ws.workspace.monitor);
    out.push(Effect::Save);
}

fn say(ws: &mut Ws, key: &str) {
    ws.notice = Some(Words::new(key));
}

pub(crate) fn failed(ws: &mut Ws, words: Words) {
    ws.notice = Some(words);
}

/// The first row of the open dashboard that has room for one more panel (two to a row).
fn room_row(dashboard: &Dashboard) -> Option<usize> {
    dashboard.rows.len().checked_sub(1).filter(|last| dashboard.rows[*last].panels.len() < 2)
}

/// The tab of the open section that shows `view`, if it has one.
pub(crate) fn tab_of(section: Section, view: View) -> Option<usize> {
    section.views().iter().position(|v| *v == view)
}

#[allow(clippy::too_many_lines)] // one match: a button, its effect
pub(crate) fn reduce(ws: &mut Ws, act: MonitorAct, out: &mut Vec<Effect>) {
    match act {
        MonitorAct::Tick => start_look(ws, now(), false, out),
        MonitorAct::Refresh => {
            ws.monitor.picked = None;
            start_look(ws, now(), true, out);
        }
        MonitorAct::Range(range) => {
            ws.monitor.range = range;
            ws.monitor.picked = None;
        }
        MonitorAct::AutoRefresh(seconds) => {
            ws.workspace.monitor.settings.refresh_seconds = seconds;
            out.push(Effect::Save);
        }
        MonitorAct::Tell(on) => {
            ws.workspace.monitor.settings.tell = on;
            out.push(Effect::Save);
        }
        MonitorAct::Dashboard(id) => {
            if ws.workspace.monitor.dashboard(&id).is_some() {
                ws.monitor.dashboard = id;
                ws.monitor.arranging = Arranging::Off;
                ws.monitor.picked = None;
                ws.monitor.editor = None;
                ws.monitor.rename = None;
            }
        }
        MonitorAct::NewDashboard => {
            let title = crate::ws_look::say(&Words::new("azworkspace-graphs-new-title").arg("number", ws.workspace.monitor.dashboards.len() + 1));
            match ws.workspace.monitor.add_dashboard(&title) {
                Ok(id) => {
                    ws.monitor.dashboard = id;
                    // it is empty: what comes next is a panel
                    ws.monitor.arranging = Arranging::On;
                    kept(ws, out);
                }
                Err(words) => failed(ws, words),
            }
        }
        MonitorAct::CopyDashboard => {
            let Some(open) = open_dashboard(ws) else { return };
            let title = crate::ws_look::say(&Words::new("azworkspace-graphs-copy-title").arg("name", title_text(&open.title)));
            match ws.workspace.monitor.duplicate(&open.id, &title) {
                Ok(id) => {
                    ws.monitor.dashboard = id;
                    kept(ws, out);
                }
                Err(words) => failed(ws, words),
            }
        }
        MonitorAct::DeleteDashboard => {
            let id = open_id(ws);
            match ws.workspace.monitor.delete(&id) {
                Ok(()) => {
                    ws.monitor.dashboard = String::new();
                    ws.monitor.arranging = Arranging::Off;
                    ws.monitor.editor = None;
                    kept(ws, out);
                }
                Err(words) => failed(ws, words),
            }
        }
        MonitorAct::RenameOpen => {
            ws.monitor.rename = open_dashboard(ws).map(|dashboard| title_text(&dashboard.title));
        }
        MonitorAct::RenameCancel => ws.monitor.rename = None,
        MonitorAct::RenameSave => {
            let text = ws.monitor.rename.clone().unwrap_or_default();
            let id = open_id(ws);
            match ws.workspace.monitor.rename(&id, &text) {
                Ok(()) => {
                    ws.monitor.rename = None;
                    kept(ws, out);
                }
                Err(words) => failed(ws, words),
            }
        }
        MonitorAct::PanelNew => {
            ws.monitor.export = None;
            ws.monitor.editor = Some(Editor::new(&open_id(ws)));
        }
        MonitorAct::PanelEdit(id) => {
            let found = open_dashboard(ws).and_then(|d| d.panel(&id).cloned());
            if let Some(panel) = found {
                ws.monitor.editor = Some(Editor::of(&open_id(ws), &panel));
            }
        }
        MonitorAct::PanelCopy(id) => {
            change(ws, out, |monitor, dashboard| monitor.duplicate_panel(dashboard, &id).map(|_| ()));
        }
        MonitorAct::PanelDelete(id) => change(ws, out, |monitor, dashboard| monitor.delete_panel(dashboard, &id)),
        MonitorAct::PanelMove(id, way) => change(ws, out, |monitor, dashboard| monitor.move_panel(dashboard, &id, way)),
        MonitorAct::PanelPlace(id, spot) => {
            ws.monitor.dragged = None;
            change(ws, out, |monitor, dashboard| monitor.place_panel(dashboard, &id, &spot));
        }
        MonitorAct::Arrange(arranging) => {
            ws.monitor.arranging = arranging;
            ws.monitor.dragged = None;
        }
        MonitorAct::EditorCancel => ws.monitor.editor = None,
        MonitorAct::EditorSave => {
            let Some(mut editor) = ws.monitor.editor.take() else { return };
            // the copy of a built-in dashboard is made when there is something to keep, not when the form opens
            let made = editor.build().and_then(|panel| {
                let dashboard = own_dashboard(ws)?;
                match &editor.panel {
                    Some(_) => ws.workspace.monitor.edit_panel(&dashboard, panel),
                    None => {
                        let row = ws.workspace.monitor.dashboard(&dashboard).as_ref().and_then(room_row);
                        ws.workspace.monitor.add_panel(&dashboard, row, panel).map(|_| ())
                    }
                }
            });
            match made {
                Ok(()) => kept(ws, out),
                Err(words) => {
                    // the form stays open with what was typed, and says what is wrong
                    editor.problem = Some(words);
                    ws.monitor.editor = Some(editor);
                }
            }
        }
        MonitorAct::Csv(id) => csv(ws, &id),
        MonitorAct::CsvAll => csv_all(ws),
        MonitorAct::ExportDashboard => {
            if let Some(open) = open_dashboard(ws) {
                ws.monitor.export = Some(Export { title: "azworkspace-graphs-export-dashboard", text: export::dashboard_json(&open), file: format!("dashboard-{}.json", open.id), note: None });
            }
        }
        MonitorAct::ImportOpen => {
            ws.monitor.editor = None;
            ws.monitor.import = Some(String::new());
        }
        MonitorAct::ImportCancel => ws.monitor.import = None,
        MonitorAct::ImportApply => {
            let text = ws.monitor.import.clone().unwrap_or_default();
            match export::import_dashboard(&text).and_then(|dashboard| ws.workspace.monitor.add_imported(dashboard)) {
                Ok(id) => {
                    ws.monitor.import = None;
                    ws.monitor.dashboard = id;
                    kept(ws, out);
                    say(ws, "azworkspace-graphs-imported");
                }
                Err(words) => failed(ws, words),
            }
        }
        MonitorAct::ExportCopy => {
            if let Some(shown) = &ws.monitor.export {
                out.push(Effect::CopySays(shown.text.clone(), Words::new("azworkspace-graphs-copied")));
            }
        }
        MonitorAct::ExportSave => {
            if let Some(shown) = &ws.monitor.export {
                out.push(Effect::SaveAs { name: shown.file.clone(), text: shown.text.clone() });
            }
        }
        MonitorAct::ExportClose => ws.monitor.export = None,
        MonitorAct::RuleOn(id, on) => {
            change_rules(ws, out, |monitor| {
                monitor.set_rule_enabled(&id, on);
                Ok(())
            });
        }
        MonitorAct::Rule(act) => crate::ws_rule_editor::reduce(ws, act, out),
        MonitorAct::Alerts(pane) => ws.monitor.alerts.pane = pane,
        MonitorAct::Fold(part) => {
            if !ws.monitor.alerts.opened.remove(&part) {
                ws.monitor.alerts.opened.insert(part);
            }
        }
        MonitorAct::Watch(wish) => crate::ws_watch::reduce(ws, wish, out),
        MonitorAct::Go(place) => go(ws, &place),
        MonitorAct::Silence { about, covers, how_long } => {
            let at = now();
            match alerts::silence(&mut ws.monitor.engine.alerts, *about, covers, how_long.end(at), at) {
                Ok(()) => kept(ws, out),
                Err(words) => failed(ws, words),
            }
        }
        MonitorAct::Unsilence(covers) => {
            alerts::unsilence(&mut ws.monitor.engine.alerts, &covers, now());
            kept(ws, out);
        }
        MonitorAct::InstallTimer(server) => install(ws, &server, out),
    }
}

/// Changes the rules, and judges at once by the new ones.
pub(crate) fn change_rules(ws: &mut Ws, out: &mut Vec<Effect>, change: impl FnOnce(&mut Monitor) -> Outcome<()>) {
    // the state of the alerts goes along: a rule that asks something else starts anew
    ws.monitor.engine.save_into(&mut ws.workspace.monitor);
    match change(&mut ws.workspace.monitor) {
        Ok(()) => {
            ws.monitor.engine.set_rules(&ws.workspace.monitor);
            let events = judge(ws, now());
            tell(ws, &events);
            kept(ws, out);
        }
        Err(words) => failed(ws, words),
    }
}

/// Opens the page of what an alert is about.
fn go(ws: &mut Ws, place: &Place) {
    ws.open_section(place.section());
    match place {
        Place::Server(id) => ws.show_server(id, ServerTab::State),
        Place::Domain(name) => {
            ws.tab = 1;
            crate::ws_cloudflare::open(ws, Some(name.clone()));
        }
        Place::Page(id) => ws.pages_ui.page = Some(id.clone()),
        Place::Alerts => ws.open_view(Section::Overview, View::Alerts),
        Place::Runners => ws.open_view(Section::Runners, View::Runners),
        Place::Programs(id) => ws.show_server(id, ServerTab::Programs),
        Place::Group(id) => crate::ws_groups::show(ws, id),
        Place::Mail | Place::Updates | Place::Fleet | Place::People | Place::Network(_) | Place::Backup | Place::Recovery(_) | Place::NewKey | Place::OldKeys => {}
    }
}

/// The values of the panel `id` of the open dashboard as CSV, to copy or save.
fn csv(ws: &mut Ws, id: &str) {
    let Some(panel) = open_dashboard(ws).and_then(|d| d.panel(id).cloned()) else { return };
    let mut query = panel.query.clone();
    query.range = ws.monitor.range;
    let answer = ws.monitor.engine.answer(&query, now());
    let made = export::csv(&answer, panel.unit());
    let note = made.cut.then(|| Words::new("azworkspace-graphs-csv-cut").arg("rows", made.rows));
    let file = format!("{}-{}.csv", query.name, query.range.code());
    ws.monitor.export = Some(Export { title: "azworkspace-graphs-export-csv", text: made.text, file, note });
}

/// The values of every panel of the open dashboard as one CSV. A series that two panels show is in it once.
fn csv_all(ws: &mut Ws) {
    let Some(open) = open_dashboard(ws) else { return };
    let mut text = String::new();
    let mut seen = BTreeSet::new();
    let mut cut = false;
    for panel in open.rows.iter().flat_map(|row| &row.panels) {
        let mut query = panel.query.clone();
        query.range = ws.monitor.range;
        let made = export::csv(&ws.monitor.engine.answer(&query, now()), panel.unit());
        cut |= made.cut;
        for (at, line) in made.text.lines().enumerate() {
            // the head stands once
            let is_new = if at == 0 { text.is_empty() } else { seen.insert(line.to_string()) };
            if is_new {
                text.push_str(line);
                text.push_str("\r\n");
            }
        }
    }
    let note = cut.then(|| Words::new("azworkspace-graphs-csv-cut").arg("rows", seen.len()));
    let file = format!("dashboard-{}-{}.csv", open.id, ws.monitor.range.code());
    ws.monitor.export = Some(Export { title: "azworkspace-graphs-export-csv", text, file, note });
}

/// Puts the history timer on `server`.
fn install(ws: &mut Ws, server: &str, out: &mut Vec<Effect>) {
    // a server whose code nobody confirmed is not signed in to
    let confirmed = ws.workspace.server(server).and_then(|entry| gather::target_of(entry, &ws.known_hosts()));
    let Some(way) = confirmed.and_then(|_| Way::to(ws, server)) else {
        say(ws, "azworkspace-monitor-install-needs-key");
        return;
    };
    if !ws.monitor.installing.insert(server.to_string()) {
        return;
    }
    let job = Job::Install { server: server.to_string(), way };
    out.push(Effect::Job(Box::new(WsJob::Monitor(Box::new(job)))));
}

#[cfg(test)]
#[path = "ws_monitor_test.rs"]
mod ws_monitor_test;
