//! The local stack as one thing: the parts a person testing wants running (the two databases,
//! the relay, the storage servers and the services in front of them, the Workers), planned from
//! the local settings and a request, in the order they start, each with its address on the port
//! base; and the state each part and the whole stack is in. No process starts here: the runner
//! (`azctl dev stack`, the GUI's Local stack card) starts and stops what a plan says, and a GUI
//! shows the plan, why a part is left out, and the states it reads back.

use serde::{Deserialize, Serialize};

use crate::localcfg::{
    on_base, DbEngine, DbSettings, LocalConfig, LocalServices, Preset, Role, APPS_DB_PORT,
    HOOK_PORT, MEET_PORT, NODE_S3_PORT, SQLD_PORT, WATCHER_PORT,
};

/// A part of the stack. The order of [`Component::ALL`] is the order they start in.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "kebab-case")]
pub enum Component {
    /// The control plane's database: the servers, the drives, the payments, the books.
    #[default]
    ControlDb,
    /// The iroh relay the servers and AzMeet home on instead of the public ones.
    Relay,
    /// Breaks connections between the servers on purpose, for chaos tests.
    FaultProxy,
    /// The storage servers (processes or VMs, as the preset shapes them).
    Storage,
    /// The S3 endpoint in front of the servers.
    LoadBalancer,
    /// Issues the servers' certificates, as Let's Encrypt does in production.
    LocalCa,
    /// The payment providers' stand-ins: test cards and test accounts only.
    PaymentSandbox,
    /// Sells drives and hands out their keys: azctl's own, or the Worker build.
    TokenServer,
    /// The apps' own database (AzMeet's rooms and chat).
    AppsDb,
    /// The watcher Worker, with the test webhook it pages and its scheduled run.
    Watcher,
    /// AzMeet's rendezvous Worker.
    Meet,
}

/// The process names the stack keeps pid files for beside `dev up`'s own (`sqld`, `lb`, ...):
/// what `dev down` stops too.
pub const STACK_PROCESSES: [&str; 5] = [
    "apps-db",
    "worker-token",
    "worker-watcher",
    "worker-meet",
    "mocks",
];

impl Component {
    /// Every part, in the order they start.
    pub const ALL: [Component; 11] = [
        Component::ControlDb,
        Component::Relay,
        Component::FaultProxy,
        Component::Storage,
        Component::LoadBalancer,
        Component::LocalCa,
        Component::PaymentSandbox,
        Component::TokenServer,
        Component::AppsDb,
        Component::Watcher,
        Component::Meet,
    ];

    /// Its word (`--with`, `--without`, the documents).
    pub fn key(self) -> &'static str {
        match self {
            Component::ControlDb => "control-db",
            Component::Relay => "relay",
            Component::FaultProxy => "fault-proxy",
            Component::Storage => "storage",
            Component::LoadBalancer => "load-balancer",
            Component::LocalCa => "local-ca",
            Component::PaymentSandbox => "payment-sandbox",
            Component::TokenServer => "token-server",
            Component::AppsDb => "apps-db",
            Component::Watcher => "watcher",
            Component::Meet => "meet",
        }
    }

    /// The part `word` names (case, spaces and `_` for `-` aside).
    pub fn parse(word: &str) -> Option<Component> {
        let w = word.trim().to_ascii_lowercase().replace('_', "-");
        Component::ALL.into_iter().find(|c| c.key() == w)
    }

    /// The parts of a comma-separated list.
    ///
    /// # Errors
    /// A word that names no part, with the words that do.
    pub fn parse_list(text: &str) -> Result<Vec<Component>, String> {
        text.split(',')
            .map(str::trim)
            .filter(|w| !w.is_empty())
            .map(|w| {
                Component::parse(w).ok_or_else(|| {
                    let known: Vec<&str> = Component::ALL.iter().map(|c| c.key()).collect();
                    format!("{w} is no part of the stack: {}", known.join(", "))
                })
            })
            .collect()
    }

    /// What it is, in words (the CLI's lines, the reasons).
    pub fn words(self) -> &'static str {
        match self {
            Component::ControlDb => "the control plane's database",
            Component::Relay => "the relay",
            Component::FaultProxy => "the fault proxy",
            Component::Storage => "the storage servers",
            Component::LoadBalancer => "the load balancer",
            Component::LocalCa => "the local certificate authority",
            Component::PaymentSandbox => "the payment sandbox",
            Component::TokenServer => "the token server",
            Component::AppsDb => "the apps' database",
            Component::Watcher => "the watcher",
            Component::Meet => "AzMeet's server",
        }
    }

    /// The stack does not run without it.
    pub fn required(self) -> bool {
        matches!(self, Component::ControlDb | Component::Storage)
    }

    /// The switch of Local testing it follows by default, if it is one of the services.
    pub fn role(self) -> Option<Role> {
        match self {
            Component::Relay => Some(Role::Relay),
            Component::FaultProxy => Some(Role::FaultProxy),
            Component::LoadBalancer => Some(Role::LoadBalancer),
            Component::LocalCa => Some(Role::LocalCa),
            Component::PaymentSandbox => Some(Role::PaymentSandbox),
            Component::TokenServer => Some(Role::TokenServer),
            Component::ControlDb
            | Component::Storage
            | Component::AppsDb
            | Component::Watcher
            | Component::Meet => None,
        }
    }

    /// The processes it runs, by the names of their pid files in the state folder (the servers
    /// keep theirs in their own folders); `token_worker`: the token server is the Worker build.
    pub fn processes(self, token_worker: bool) -> &'static [&'static str] {
        match self {
            Component::ControlDb => &["sqld"],
            Component::Relay => &["relay"],
            Component::FaultProxy => &["proxy"],
            Component::Storage => &[],
            Component::LoadBalancer => &["lb"],
            Component::LocalCa => &["acme"],
            Component::PaymentSandbox => &["sandbox"],
            Component::TokenServer if token_worker => &["worker-token"],
            Component::TokenServer => &["token"],
            Component::AppsDb => &["apps-db"],
            // its test webhook and its tick run on threads of the mock host
            Component::Watcher => &["worker-watcher", "mocks"],
            Component::Meet => &["worker-meet"],
        }
    }
}

/// What this machine has of what a part may need (the runner looks; a test makes it up).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Found {
    /// The azul-apps checkout: the Workers' sources.
    pub checkout: bool,
    /// What runs the Workers: wrangler, or Node.js to fetch it.
    pub workers_runner: bool,
    /// The relay program.
    pub relay: bool,
    /// sqld, when the settings choose it over the built-in database.
    pub sqld: bool,
}

/// A storage start of one's own instead of a preset (`dev up`'s flags): none of a field is
/// `dev up`'s default.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomStart {
    pub nodes: Option<u32>,
    /// `k+m`.
    pub layout: Option<String>,
    pub disks_per_node: Option<u32>,
}

/// What a start asks for: the shape of the storage, and the parts beyond the settings' choice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StackRequest {
    /// The storage's starting shape.
    pub preset: Preset,
    /// A shape of one's own instead of the preset's.
    pub custom: Option<CustomStart>,
    /// The servers as VMs instead of processes.
    pub vms: bool,
    /// Parts to run whatever the settings say.
    pub with: Vec<Component>,
    /// Parts to leave out whatever the settings say.
    pub without: Vec<Component>,
    /// Buy storage through the sandbox once everything runs ("Check it works").
    pub check: bool,
    /// The token server as the Worker build (true) or azctl's own (false); none: the settings'.
    pub token_worker: Option<bool>,
}

impl Default for StackRequest {
    fn default() -> StackRequest {
        StackRequest {
            preset: Preset::Stage0,
            custom: None,
            vms: false,
            with: Vec::new(),
            without: Vec::new(),
            check: false,
            token_worker: None,
        }
    }
}

/// A part as the plan has it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Part {
    pub component: Component,
    /// It runs in this plan.
    pub on: bool,
    /// Where it answers (the relay's, the CA's directory, the first server's S3).
    pub address: Option<String>,
    /// Why it is left out although the settings turn it on.
    pub why_not: Option<String>,
}

/// Why a plan cannot start: the part, and the reason in a sentence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StackProblem {
    pub component: Component,
    pub message: String,
}

/// The plan of a start: what runs, how, and where.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalStack {
    pub preset: Preset,
    /// A shape of one's own instead of the preset's.
    pub custom: Option<CustomStart>,
    pub vms: bool,
    /// The databases' engine and storage.
    pub db: DbSettings,
    /// The token server is the Worker build.
    pub token_worker: bool,
    pub port_base: u16,
    /// Buy storage through the sandbox once everything runs.
    pub check: bool,
    /// Every part, in the order they start.
    pub parts: Vec<Part>,
}

/// Why `c` cannot run on this machine, if it cannot.
fn unavailable(
    c: Component,
    cfg: &LocalConfig,
    token_worker: bool,
    found: &Found,
) -> Option<String> {
    let workers = |what: &str| {
        if !found.checkout {
            Some(format!(
                "{what} needs the azul-apps checkout (the Workers' sources), and AzCtl does not run from one"
            ))
        } else if !found.workers_runner {
            Some(format!(
                "{what} needs Node.js, which runs the Workers: get it from nodejs.org or with Homebrew (brew install node)"
            ))
        } else {
            None
        }
    };
    match c {
        Component::ControlDb | Component::AppsDb
            if cfg.db.engine() == DbEngine::Sqld && !found.sqld =>
        {
            Some(
                "sqld is chosen for the databases and not found: choose it under Local testing, or use the built-in database"
                    .to_string(),
            )
        }
        Component::Relay if !found.relay => Some(
            "the relay program (iroh-relay) is not found: choose it under Local testing".to_string(),
        ),
        Component::TokenServer if token_worker => workers("the token server's Worker build"),
        Component::Watcher => workers("the watcher"),
        Component::Meet => workers("AzMeet's server"),
        _ => None,
    }
}

/// Where `c` answers under the services `s`: every port keeps its distance to the base, a
/// service with a port of its own keeps that one.
pub fn address(c: Component, s: &LocalServices) -> String {
    let base = s.base();
    let url = |p: u16| format!("http://127.0.0.1:{p}");
    match c {
        Component::ControlDb => url(on_base(base, SQLD_PORT)),
        Component::AppsDb => url(on_base(base, APPS_DB_PORT)),
        Component::Relay => url(s.port_of(Role::Relay)),
        Component::FaultProxy => url(s.port_of(Role::FaultProxy)),
        Component::Storage => url(on_base(base, NODE_S3_PORT)),
        Component::LoadBalancer => url(s.port_of(Role::LoadBalancer)),
        Component::LocalCa => format!("{}/acme/directory", url(s.port_of(Role::LocalCa))),
        Component::PaymentSandbox => url(s.port_of(Role::PaymentSandbox)),
        Component::TokenServer => url(s.port_of(Role::TokenServer)),
        Component::Watcher => url(on_base(base, WATCHER_PORT)),
        Component::Meet => url(on_base(base, MEET_PORT)),
    }
}

impl LocalStack {
    /// The plan of `req` under the settings `cfg` on a machine that has `found`: a part runs
    /// when the request asks for it, else when the settings turn it on; one the request does not
    /// ask for and this machine cannot run is left out with the reason.
    ///
    /// # Errors
    /// Every reason the start cannot go ahead: a required part left out, a part asked for that
    /// this machine cannot run, AzMeet's server without the apps' database, a check without
    /// the token server or the payment sandbox.
    pub fn plan(
        cfg: &LocalConfig,
        req: &StackRequest,
        found: &Found,
    ) -> Result<LocalStack, Vec<StackProblem>> {
        let token_worker = req.token_worker.unwrap_or_else(|| cfg.stack.token_worker());
        let asked = |c: Component| {
            if req.with.contains(&c) {
                Some(true)
            } else if req.without.contains(&c) {
                Some(false)
            } else {
                None
            }
        };
        let mut problems: Vec<StackProblem> = Vec::new();
        let mut problem = |component: Component, message: String| {
            problems.push(StackProblem { component, message });
        };
        let mut parts: Vec<Part> = Vec::with_capacity(Component::ALL.len());
        for c in Component::ALL {
            let by_settings = match (c.role(), c) {
                (Some(r), _) => cfg.services.on(r),
                (None, Component::AppsDb) => cfg.stack.apps_db_on(),
                (None, Component::Watcher) => cfg.stack.watcher_on(),
                (None, Component::Meet) => cfg.stack.meet_on(),
                (None, _) => true,
            };
            if c.required() && asked(c) == Some(false) {
                problem(
                    c,
                    format!(
                        "{} cannot be left out: the stack does not run without it",
                        c.words()
                    ),
                );
            }
            let mut on = c.required() || asked(c).unwrap_or(by_settings);
            let mut why_not = None;
            if on {
                if let Some(why) = unavailable(c, cfg, token_worker, found) {
                    // the Worker build is the settings' own choice: said, never silently swapped
                    let insisted = c.required()
                        || asked(c) == Some(true)
                        || (c == Component::TokenServer && token_worker);
                    if insisted {
                        problem(c, why);
                    } else {
                        on = false;
                        why_not = Some(why);
                    }
                }
            }
            parts.push(Part {
                component: c,
                on,
                address: Some(address(c, &cfg.services)),
                why_not,
            });
        }
        let is_on = |parts: &[Part], c: Component| parts.iter().any(|p| p.component == c && p.on);
        if is_on(&parts, Component::Meet) && !is_on(&parts, Component::AppsDb) {
            if asked(Component::Meet) == Some(true) {
                problem(
                    Component::Meet,
                    "AzMeet's server keeps its rooms in the apps' database: start that too"
                        .to_string(),
                );
            } else if let Some(m) = parts.iter_mut().find(|p| p.component == Component::Meet) {
                m.on = false;
                m.why_not =
                    Some("it keeps its rooms in the apps' database, which is left out".to_string());
            }
        }
        if req.check {
            for c in [Component::TokenServer, Component::PaymentSandbox] {
                if !is_on(&parts, c) {
                    problem(
                        c,
                        format!(
                            "the check buys storage through the token server and the payment sandbox: start {} too",
                            c.words()
                        ),
                    );
                }
            }
        }
        if !problems.is_empty() {
            return Err(problems);
        }
        Ok(LocalStack {
            preset: req.preset,
            custom: req.custom.clone(),
            vms: req.vms,
            db: cfg.db.clone(),
            token_worker,
            port_base: cfg.services.base(),
            check: req.check,
            parts,
        })
    }

    pub fn part(&self, c: Component) -> Option<&Part> {
        self.parts.iter().find(|p| p.component == c)
    }

    /// Whether `c` runs in this plan.
    pub fn on(&self, c: Component) -> bool {
        self.part(c).is_some_and(|p| p.on)
    }

    /// The parts that run, in the order they start.
    pub fn running_order(&self) -> Vec<Component> {
        Component::ALL.into_iter().filter(|c| self.on(*c)).collect()
    }

    /// The parts that run, in the order they stop: the start's, backwards.
    pub fn stop_order(&self) -> Vec<Component> {
        let mut v = self.running_order();
        v.reverse();
        v
    }

    /// The settings' services with this plan's switches: what `dev up` starts.
    pub fn services(&self, base: &LocalServices) -> LocalServices {
        let mut s = base.clone();
        for p in &self.parts {
            if let Some(r) = p.component.role() {
                s.get_mut(r).enabled = Some(p.on);
            }
        }
        s
    }

    /// The test webhook the watcher pages.
    pub fn hook_url(&self) -> String {
        format!("http://127.0.0.1:{}", on_base(self.port_base, HOOK_PORT))
    }

    /// Where `c` answers.
    pub fn url(&self, c: Component) -> String {
        self.part(c)
            .and_then(|p| p.address.clone())
            .unwrap_or_default()
    }
}

// ---- the state of a running stack -----------------------------------------------------------------

/// A process of a part, by its pid file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProcState {
    /// No pid file: never started, or stopped.
    Missing,
    Alive,
    /// A pid file whose process is gone.
    Dead,
}

/// What a part is doing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PartState {
    /// Not part of the stack that runs.
    #[default]
    Off,
    Stopped,
    /// Its processes run and it does not answer yet.
    Starting,
    Running,
    /// A process of it ended, or half of it is gone.
    Failed,
}

impl PartState {
    pub fn word(self) -> &'static str {
        match self {
            PartState::Off => "off",
            PartState::Stopped => "stopped",
            PartState::Starting => "starting",
            PartState::Running => "running",
            PartState::Failed => "failed",
        }
    }
}

/// The state of a part that is `on`, from its processes and, when asked, whether it answers.
pub fn part_state(on: bool, procs: &[ProcState], healthy: Option<bool>) -> PartState {
    if !on {
        return PartState::Off;
    }
    if procs.iter().all(|p| *p == ProcState::Missing) {
        return PartState::Stopped;
    }
    if procs.iter().any(|p| *p != ProcState::Alive) {
        return PartState::Failed;
    }
    match healthy {
        Some(false) => PartState::Starting,
        _ => PartState::Running,
    }
}

/// A part as the status shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartStatus {
    pub component: Component,
    pub state: PartState,
    pub address: Option<String>,
    /// Its processes' pids (the servers': one each).
    pub pids: Vec<u32>,
    /// Its log files.
    pub logs: Vec<String>,
    /// Why it is left out, or what is wrong with it.
    pub detail: Option<String>,
}

/// What the whole stack is doing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StackState {
    #[default]
    Stopped,
    Starting,
    Running,
    /// It runs, and a part of it does not.
    Degraded,
    /// The last start failed and nothing runs.
    Failed,
}

impl StackState {
    pub fn word(self) -> &'static str {
        match self {
            StackState::Stopped => "stopped",
            StackState::Starting => "starting",
            StackState::Running => "running",
            StackState::Degraded => "degraded",
            StackState::Failed => "failed",
        }
    }
}

/// The stack's state from its parts', whether a start runs now (`starting`) and why the last
/// start failed (`failure`).
pub fn stack_state(parts: &[PartStatus], starting: bool, failure: Option<&str>) -> StackState {
    if starting {
        return StackState::Starting;
    }
    let on: Vec<PartState> = parts
        .iter()
        .map(|p| p.state)
        .filter(|s| *s != PartState::Off)
        .collect();
    let any = |s: PartState| on.contains(&s);
    if !on.is_empty() && on.iter().all(|s| *s == PartState::Running) {
        return StackState::Running;
    }
    if any(PartState::Running) || any(PartState::Starting) {
        return if any(PartState::Failed) || any(PartState::Stopped) {
            StackState::Degraded
        } else {
            StackState::Starting
        };
    }
    if failure.is_some() || any(PartState::Failed) {
        StackState::Failed
    } else {
        StackState::Stopped
    }
}

/// One step of "Check it works".
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckStep {
    pub name: String,
    pub ok: bool,
    pub detail: String,
    pub ms: u64,
}

/// What "Check it works" found: a purchase through the sandbox, step by step.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckOutcome {
    pub ok: bool,
    /// When it ran (Unix seconds).
    pub at: i64,
    pub steps: Vec<CheckStep>,
}

impl CheckOutcome {
    /// The first step that failed.
    pub fn first_failure(&self) -> Option<&CheckStep> {
        self.steps.iter().find(|s| !s.ok)
    }
}

/// The stack as `dev stack status` and the GUI's card show it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StackStatus {
    pub state: StackState,
    /// Every part in the order they start, the ones left out too.
    pub parts: Vec<PartStatus>,
    /// The plan the running stack started with; none: no stack was started here.
    pub plan: Option<LocalStack>,
    pub state_dir: String,
    /// Why the last start failed.
    pub failure: Option<String>,
    /// When the stack was started (Unix seconds).
    pub started_at: Option<i64>,
    /// The last "Check it works".
    pub check: Option<CheckOutcome>,
}

/// The status as a person at a terminal reads it: the state, then a line per part.
pub fn status_text(s: &StackStatus) -> String {
    let mut t = format!("local stack: {}\n", s.state.word());
    if let Some(f) = &s.failure {
        t.push_str(&format!("the last start failed: {f}\n"));
    }
    for p in &s.parts {
        let pids: Vec<String> = p.pids.iter().map(u32::to_string).collect();
        t.push_str(&format!(
            "  {:<32} {:<9} {}{}{}\n",
            p.component.words(),
            p.state.word(),
            p.address.as_deref().unwrap_or("-"),
            if pids.is_empty() {
                String::new()
            } else {
                format!("  pid {}", pids.join(","))
            },
            p.logs
                .first()
                .map(|l| format!("  log {l}"))
                .unwrap_or_default()
        ));
        if let Some(d) = &p.detail {
            t.push_str(&format!("  {:<32} {d}\n", ""));
        }
    }
    if let Some(c) = &s.check {
        t.push_str(&match c.first_failure() {
            None => format!("check: it works ({} steps passed)\n", c.steps.len()),
            Some(f) => format!("check: it does not work: {} ({})\n", f.name, f.detail),
        });
    }
    t
}

#[cfg(test)]
#[path = "localstack_tests.rs"]
mod tests;
