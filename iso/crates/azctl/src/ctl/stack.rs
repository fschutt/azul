//! The whole local stack from one call: `azctl dev stack up | down | wipe | status | restart |
//! check | open-azdrive`, and the AzCtl GUI's Local stack card. A start runs, in order, what its
//! plan ([`crate::localstack`]) turns on:
//!
//! 1. the stack's keys, made once: the apps' database's own key and its token, the Workers' token
//!    for the control plane; and the test values in the local environment's own secrets repo;
//! 2. the mock host (the off-site WebDAV stand-in, the watcher's test webhook and its tick, each
//!    on a thread of it), then `dev up` with the plan's services: the control plane's database,
//!    the relay, the fault proxy, the storage servers, the load balancer, the local CA, the
//!    payment sandbox, azctl's own token server;
//! 3. the apps' database;
//! 4. the Workers: the token server's Worker build, the watcher, AzMeet's server;
//! 5. the operator's first steps: the map key, the seed price drafts and the decided ladder
//!    applied and sold, the secrets repo opened, an encrypted backup exported and drilled;
//! 6. when asked, "Check it works": a purchase through the payment sandbox.
//!
//! Each step says what it does on the run's stderr (a GUI streams it) and waits until its part
//! answers. A part that does not come up stops the start with where its log is; what runs stays,
//! so its log can be read and the part restarted. In the state folder, [`MARKER_FILE`] says a
//! start runs or why the last one failed, [`PLAN_FILE`] is the plan the running stack started
//! with, [`CHECK_FILE`] the last check.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::config::CtlConfig;
use super::dev::{self, DevJson, DEV_ENV};
use super::devsim::UpRequest;
use super::devworkers::{self, Inputs, Runner, Worker};
use super::out::{self, Action};
use crate::localcfg::{
    self, on_base, LocalConfig, OnDisk, Preset, Tool, APPS_DB_PORT, DAV_ADMIN_PORT, DAV_PORT,
    HOOK_PORT,
};
use crate::localstack::{
    self, part_state, stack_state, CheckOutcome, CheckStep, Component, Found, LocalStack, Part,
    PartState, PartStatus, ProcState, StackProblem, StackRequest, StackStatus,
};

/// The plan the running stack started with, in the state folder.
pub const PLAN_FILE: &str = "stack.json";
/// A start under way, or why the last one failed.
pub const MARKER_FILE: &str = "stack-up.json";
/// The last "Check it works".
pub const CHECK_FILE: &str = "stack-check.json";

/// How long the apps' database may take to answer.
const DB_WAIT: Duration = Duration::from_secs(30);

/// The watcher's cron trigger as wrangler's `--test-scheduled` takes it, and how often the stack
/// asks for it: wrangler.toml's `*/5 * * * *`.
const WATCHER_CRON: &str = "/__scheduled?cron=*/5+*+*+*+*";
const WATCHER_EVERY_SECS: u64 = 300;

/// The draft of the seed ladders the start applies and the token server sells.
const LADDER: &str = "decided";

// ---- where the stack keeps its own --------------------------------------------------------------

/// The stack's own files in the state folder, beside `dev up`'s. The keys are where the scripts in
/// local/ find them (`KEYS` in local/lib.sh).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackPaths {
    /// `<state>/stack`.
    pub root: PathBuf,
    pub keys: PathBuf,
    /// The encrypted exports of the first backup drill.
    pub backups: PathBuf,
}

/// A computer AzDrive runs as on the local stack: two, so one buys and fills a drive and the
/// other reads it back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TestProfile {
    A,
    B,
}

impl TestProfile {
    pub fn key(self) -> &'static str {
        match self {
            TestProfile::A => "a",
            TestProfile::B => "b",
        }
    }

    pub fn parse(word: &str) -> Option<TestProfile> {
        match word.trim().to_ascii_lowercase().as_str() {
            "a" => Some(TestProfile::A),
            "b" => Some(TestProfile::B),
            _ => None,
        }
    }
}

impl StackPaths {
    pub fn of(state: &Path) -> StackPaths {
        let root = state.join("stack");
        StackPaths {
            keys: root.join("keys"),
            backups: root.join("backups"),
            root,
        }
    }

    pub fn apps_db_seed(&self) -> PathBuf {
        self.keys.join("apps-db").join("jwt-seed")
    }

    /// The key the apps' database checks tokens with.
    pub fn apps_db_public(&self) -> PathBuf {
        self.keys.join("apps-db").join("jwt.pub.pem")
    }

    /// The Workers' read-write token for the apps' database.
    pub fn apps_db_token(&self) -> PathBuf {
        self.keys.join("apps-db").join("rw.jwt")
    }

    /// The token Worker's read-write token for the control plane.
    pub fn control_rw(&self) -> PathBuf {
        self.keys.join("control-rw.jwt")
    }

    /// The watcher's token for the control plane: its own tables only, as on Turso (C41).
    pub fn control_watcher(&self) -> PathBuf {
        self.keys.join("control-watcher.jwt")
    }

    /// The token Worker's issuer keys.
    pub fn issuer_keys(&self) -> PathBuf {
        self.keys.join("issuer-keys.json")
    }

    /// The apps' database's data.
    pub fn apps_db_data(&self) -> PathBuf {
        self.root.join("apps-db")
    }

    /// AzDrive's folder as test profile `p`.
    pub fn profile(&self, p: TestProfile) -> PathBuf {
        self.root.join("profiles").join(p.key())
    }
}

/// How long the stack's tokens live.
const TOKEN_SECS: i64 = 365 * 86_400;

/// Makes the stack's keys that are not there yet: the apps' database's own key (a Worker's token
/// for it must not open the control plane, as with two Turso databases) and its read-write
/// token, and the Workers' tokens for the control plane (signed by `control`): the token
/// Worker's read-write one, the watcher's of its own tables (ARCH27 C41).
///
/// # Errors
/// A file that cannot be written, or a key file that does not read.
pub fn make_keys(p: &StackPaths, control: &azlin_proto::keys::Seed) -> anyhow::Result<()> {
    use super::config::write_private;
    use super::control::{jwt_public_pem, mint_jwt, mint_scoped_jwt};
    std::fs::create_dir_all(p.keys.join("apps-db"))?;
    let seed_path = p.apps_db_seed();
    // made once: a key or a token the stack's data was made with is never made again over one that
    // cannot be looked at (ARCH30-3)
    if !super::look::entry(&seed_path)? {
        write_private(
            &seed_path,
            azlin_proto::keys::Seed::generate().to_b64().as_bytes(),
        )?;
    }
    let text = std::fs::read_to_string(&seed_path)
        .map_err(|e| anyhow::anyhow!("{}: {e}", seed_path.display()))?;
    let seed = azlin_proto::keys::Seed::from_b64(text.trim())
        .map_err(|_| anyhow::anyhow!("{} holds no key", seed_path.display()))?;
    if !super::look::entry(&p.apps_db_public())? {
        std::fs::write(p.apps_db_public(), jwt_public_pem(&seed))?;
    }
    let until = azinit::util::now() + TOKEN_SECS;
    if !super::look::entry(&p.apps_db_token())? {
        let t = mint_jwt(&seed, "rw", until, Some("workers"))?;
        write_private(&p.apps_db_token(), t.as_bytes())?;
    }
    if !super::look::entry(&p.control_rw())? {
        let t = mint_jwt(control, "rw", until, Some("workers"))?;
        write_private(&p.control_rw(), t.as_bytes())?;
    }
    if !super::look::entry(&p.control_watcher())? {
        let perms = azlin_proto::watcher::watcher_permissions();
        let t = mint_scoped_jwt(control, until, "watcher", &perms)?;
        write_private(&p.control_watcher(), t.as_bytes())?;
    }
    Ok(())
}

// ---- the local environment's secrets repo ---------------------------------------------------------

/// The test values the stack keeps in the local environment's own secrets repo (`file.key`,
/// value), where the Setup page finds them: the off-site copy at the mock host's WebDAV stand-in
/// (it takes any login), the watcher's channels at its test webhook (the addresses the stack's
/// watcher pages, ctl/devworkers.rs), the Workers' access to the control plane's database: the
/// token server's with `control_token`, the watcher's with its own `watcher_token` (each left out
/// when there is none). No Cloudflare, provider or Turso Platform
/// values: the local environment uses none of them.
pub fn dev_secret_values(
    s: &LocalStack,
    control_token: &str,
    watcher_token: &str,
) -> Vec<(String, String)> {
    let hook_url = s.hook_url();
    let hook = hook_url.trim_end_matches('/');
    let control = s.url(Component::ControlDb);
    let mut v: Vec<(&str, String)> = vec![
        (
            "offsite.url",
            format!("http://127.0.0.1:{}/", on_base(s.port_base, DAV_PORT)),
        ),
        ("offsite.user", "azlin-local".to_string()),
        ("offsite.password", "local-test-only".to_string()),
        ("watcher.discord_webhook", format!("{hook}/discord/local")),
        ("watcher.alert_webhook", format!("{hook}/hook/local")),
        ("watcher.healthchecks_ping", format!("{hook}/ping/local")),
        ("token-server.control_url", control.clone()),
        ("watcher.control_url", control),
    ];
    let token = control_token.trim();
    if !token.is_empty() {
        v.push(("token-server.control_token", token.to_string()));
    }
    let watcher = watcher_token.trim();
    if !watcher.is_empty() {
        v.push(("watcher.control_token", watcher.to_string()));
    }
    v.into_iter().map(|(k, x)| (k.to_string(), x)).collect()
}

/// Keeps the stack's test values ([`dev_secret_values`], with the Workers' token for the control
/// plane in `p`) in the local environment's own secrets repo, encrypted like every file of it;
/// a value that differs is replaced. Says where they went, never a value.
///
/// # Errors
/// The repo, or a file of it that does not open or write.
pub fn fill_dev_secrets(cfg: &CtlConfig, s: &LocalStack, p: &StackPaths) -> anyhow::Result<()> {
    dev::dev_secret_env_public();
    let token = text_of(&p.control_rw()).unwrap_or_default();
    let watcher = text_of(&p.control_watcher()).unwrap_or_default();
    let changed = super::secrets::fill(
        cfg,
        DEV_ENV,
        &dev_secret_values(s, &token, &watcher),
        "secrets: the local stack's test values",
    )?;
    let repo = super::secrets::repo(cfg, false)?;
    say!(
        "the test values of the off-site copy, the alert channels and the Workers' database access: {} in the local secrets repo {}",
        if changed { "kept" } else { "already" },
        repo.join(DEV_ENV).display()
    );
    Ok(())
}

// ---- the plan -------------------------------------------------------------------------------------

/// What this machine has of what a part may need, under the settings `local`.
pub fn found_here(local: &LocalConfig) -> Found {
    let places = super::localrun::places();
    let has = |t: Tool| localcfg::resolve(t, local, &places, &OnDisk).is_ok();
    Found {
        checkout: checkout().is_some(),
        workers_runner: Runner::find().is_some(),
        relay: has(Tool::IrohRelay),
        sqld: has(Tool::Sqld),
    }
}

/// The checkout the Workers' sources are in (AzCtl or azctl runs from it).
#[expect(
    clippy::disallowed_methods,
    reason = "ARCH30-3 B the plan refuses: no checkout found is a plan problem that names what to change"
)]
fn checkout() -> Option<PathBuf> {
    dev::workspace_root().filter(|r| Worker::Token.dir(r).join("wrangler.toml").is_file())
}

/// The problems of a plan as the run's error: what to change, part by part.
fn refused(problems: &[StackProblem]) -> anyhow::Error {
    let lines: Vec<String> = problems
        .iter()
        .map(|p| format!("{}: {}", p.component.words(), p.message))
        .collect();
    out::err(out::NOT_CONFIGURED, lines.join("; "))
}

/// The plan of `req` under the run's settings on this machine.
///
/// # Errors
/// Why it cannot start ([`LocalStack::plan`]'s problems), in one sentence per part.
pub fn plan(req: &StackRequest) -> anyhow::Result<LocalStack> {
    let local = super::localrun::settings();
    let s = LocalStack::plan(&local, req, &found_here(&local)).map_err(|p| refused(&p))?;
    super::devsim::vms_ok(!s.vms)?;
    Ok(s)
}

/// The start `dev up` makes for `s`: its preset, or its shape of its own.
pub fn up_request(s: &LocalStack) -> UpRequest {
    match &s.custom {
        Some(c) => UpRequest {
            preset: None,
            vms: s.vms,
            nodes: c.nodes,
            layout: c.layout.clone(),
            disks_per_node: c.disks_per_node,
        },
        None => UpRequest {
            preset: Some(s.preset),
            vms: s.vms,
            ..UpRequest::default()
        },
    }
}

/// The plan of a stack `dev up` alone started: what dev.json and the pid files say runs.
pub fn plan_of_dev(dev: &DevJson, local: &LocalConfig, look: &dyn ProcLook) -> LocalStack {
    let ran = |name: &str| look.ran(name);
    let on = |c: Component| match c {
        Component::ControlDb | Component::Storage => true,
        Component::Relay => ran("relay"),
        Component::FaultProxy => dev.proxy_admin.is_some(),
        Component::LoadBalancer => dev.load_balancer,
        Component::LocalCa => ran("acme"),
        Component::PaymentSandbox => dev.pay_sandbox.is_some(),
        Component::TokenServer => ran("token") || ran("worker-token"),
        Component::AppsDb => ran("apps-db"),
        Component::Watcher => ran("worker-watcher"),
        Component::Meet => ran("worker-meet"),
    };
    let preset = dev.preset.as_deref().and_then(Preset::parse);
    LocalStack {
        preset: preset.unwrap_or(Preset::Stage0),
        custom: preset.is_none().then(|| localstack::CustomStart {
            nodes: u32::try_from(dev.nodes.len()).ok(),
            layout: Some(dev.layout.clone()),
            disks_per_node: Some(dev.disks_per_node),
        }),
        vms: dev.mode == "vms",
        db: dev.db.clone().unwrap_or_else(|| local.db.clone()),
        token_worker: ran("worker-token"),
        port_base: local.services.base(),
        check: false,
        parts: Component::ALL
            .into_iter()
            .map(|c| Part {
                component: c,
                on: on(c),
                address: Some(localstack::address(c, &local.services)),
                why_not: None,
            })
            .collect(),
    }
}

// ---- the marker and the files of a run ------------------------------------------------------------

/// A start under way (`failure` none) or the reason the last one failed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Marker {
    /// The process running the start: a start whose process is gone is no longer under way.
    pub pid: u32,
    pub started_at: i64,
    pub failure: Option<String>,
}

impl Marker {
    pub fn starting(pid: u32, at: i64) -> Marker {
        Marker {
            pid,
            started_at: at,
            failure: None,
        }
    }

    pub fn failed(&self, why: &str) -> Marker {
        Marker {
            failure: Some(why.to_string()),
            ..self.clone()
        }
    }
}

/// Writes the marker in `dir`; a marker that cannot be written is said, never a failed start.
pub fn mark(dir: &Path, m: &Marker) {
    let written = serde_json::to_vec_pretty(m)
        .map_err(anyhow::Error::from)
        .and_then(|b| std::fs::write(dir.join(MARKER_FILE), b).map_err(anyhow::Error::from));
    if let Err(e) = written {
        say!("warning: {}: {e}", dir.join(MARKER_FILE).display());
    }
}

pub fn read_marker(dir: &Path) -> Option<Marker> {
    read_json(&dir.join(MARKER_FILE))
}

pub fn clear_marker(dir: &Path) {
    let _ = std::fs::remove_file(dir.join(MARKER_FILE));
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

fn write_json<T: Serialize>(path: &Path, v: &T) -> anyhow::Result<()> {
    std::fs::write(path, serde_json::to_vec_pretty(v)?)
        .map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))
}

// ---- the state of the parts -----------------------------------------------------------------------

/// What the status looks at: pid files by name, and whether a pid runs.
pub trait ProcLook {
    fn pid(&self, name: &str) -> Option<u32>;
    fn alive(&self, pid: u32) -> bool;
    /// Whether `name` was started at some point (its pid file is there, even one from before a
    /// restart of the computer, which [`ProcLook::pid`] does not read).
    fn ran(&self, name: &str) -> bool {
        self.pid(name).is_some()
    }
}

/// The state folder's pid files and this machine's processes.
struct InDir(PathBuf);

impl ProcLook for InDir {
    fn pid(&self, name: &str) -> Option<u32> {
        dev::read_pid(&self.0, name)
    }
    fn alive(&self, pid: u32) -> bool {
        dev::pid_alive(pid)
    }
    fn ran(&self, name: &str) -> bool {
        dev::pid_file_kept(&self.0, name)
    }
}

/// A storage server's process: its pid file's pid and its log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeProc {
    pub pid: Option<u32>,
    pub log: String,
}

/// Every part of `s` with its state from its processes (`look`, the servers' `nodes`) and, where
/// `healthy` answers, whether it answers; its pids, its logs in `dir`, and why it is left out.
pub fn part_statuses(
    s: &LocalStack,
    dir: &Path,
    look: &dyn ProcLook,
    nodes: &[NodeProc],
    healthy: &dyn Fn(Component) -> Option<bool>,
) -> Vec<PartStatus> {
    let of = |pid: Option<u32>| match pid {
        None => ProcState::Missing,
        Some(p) if look.alive(p) => ProcState::Alive,
        Some(_) => ProcState::Dead,
    };
    s.parts
        .iter()
        .map(|p| {
            let c = p.component;
            let (procs, pids, logs): (Vec<ProcState>, Vec<u32>, Vec<String>) =
                if c == Component::Storage {
                    (
                        nodes.iter().map(|n| of(n.pid)).collect(),
                        nodes.iter().filter_map(|n| n.pid).collect(),
                        nodes.iter().map(|n| n.log.clone()).collect(),
                    )
                } else {
                    let names = c.processes(s.token_worker);
                    let found: Vec<Option<u32>> = names.iter().map(|n| look.pid(n)).collect();
                    (
                        found.iter().map(|x| of(*x)).collect(),
                        found.iter().flatten().copied().collect(),
                        names
                            .iter()
                            .map(|n| dir.join(format!("{n}.log")).display().to_string())
                            .collect(),
                    )
                };
            let state = part_state(p.on, &procs, healthy(c));
            let detail = match state {
                PartState::Off => p.why_not.clone(),
                PartState::Failed => Some("a process of it ended: its log says why".to_string()),
                _ => None,
            };
            PartStatus {
                component: c,
                state,
                address: p.address.clone(),
                pids,
                logs,
                detail,
            }
        })
        .collect()
}

/// The storage servers' processes of `dev`.
fn node_procs(dev: &DevJson) -> Vec<NodeProc> {
    dev.nodes
        .iter()
        .map(|n| NodeProc {
            pid: dev::read_pid(Path::new(&n.dir), "s3d"),
            log: Path::new(&n.dir).join("s3d.log").display().to_string(),
        })
        .collect()
}

/// Where a part answers once it serves, if it has such an address.
fn health_url(s: &LocalStack, c: Component) -> Option<String> {
    let url = s.url(c);
    match c {
        Component::ControlDb | Component::AppsDb | Component::PaymentSandbox | Component::Meet => {
            Some(format!("{url}/health"))
        }
        Component::Relay => Some(format!("{url}/ping")),
        Component::LocalCa => Some(url),
        Component::TokenServer => Some(format!("{url}/v1/tiers")),
        Component::Watcher => Some(format!("{url}/status.json")),
        Component::Storage | Component::LoadBalancer | Component::FaultProxy => None,
    }
}

/// Asks every part of `s` that runs and has a health address whether it answers.
async fn probe(s: &LocalStack) -> BTreeMap<Component, bool> {
    let client = super::http::shared();
    let mut out = BTreeMap::new();
    for c in s.running_order() {
        if let Some(url) = health_url(s, c) {
            let ok = client
                .get(&url)
                .timeout(Duration::from_secs(2))
                .send()
                .await
                .is_ok_and(|r| r.status().is_success());
            out.insert(c, ok);
        }
    }
    out
}

/// The stack's status: its plan (the recorded one, else what `dev up` alone runs), each part's
/// state, whether a start runs or why the last one failed, and the last check. `ask`: each part
/// that runs is asked whether it answers (a Worker that builds runs and does not answer yet).
pub async fn status(ask: bool) -> StackStatus {
    let dir = dev::state_dir();
    let local = super::localrun::settings();
    let look = InDir(dir.clone());
    let devjson = dev::load_dev().ok();
    let plan: Option<LocalStack> = read_json(&dir.join(PLAN_FILE))
        .or_else(|| devjson.as_ref().map(|d| plan_of_dev(d, &local, &look)));
    let marker = read_marker(&dir);
    let starting = marker
        .as_ref()
        .is_some_and(|m| m.failure.is_none() && dev::runs_since(m.pid, m.started_at));
    let failure = marker.as_ref().and_then(|m| m.failure.clone());
    let nodes: Vec<NodeProc> = devjson.as_ref().map(node_procs).unwrap_or_default();
    let parts = match &plan {
        Some(s) => {
            let answers = if ask { probe(s).await } else { BTreeMap::new() };
            part_statuses(s, &dir, &look, &nodes, &|c| answers.get(&c).copied())
        }
        None => Component::ALL
            .into_iter()
            .map(|c| PartStatus {
                component: c,
                address: Some(localstack::address(c, &local.services)),
                ..PartStatus::default()
            })
            .collect(),
    };
    StackStatus {
        state: stack_state(&parts, starting, failure.as_deref()),
        parts,
        plan,
        state_dir: dir.display().to_string(),
        failure,
        started_at: devjson
            .as_ref()
            .map(|d| d.created_at)
            .or_else(|| marker.as_ref().map(|m| m.started_at)),
        check: read_json(&dir.join(CHECK_FILE)),
    }
}

// ---- the start ------------------------------------------------------------------------------------

/// The PATH of a child that needs programs beside its own (wrangler needs node): `dirs` first,
/// then the run's.
fn path_with(dirs: &[PathBuf]) -> OsString {
    let current = crate::ctx::var_os("PATH").unwrap_or_default();
    let mut all: Vec<PathBuf> = dirs.to_vec();
    all.extend(std::env::split_paths(&current));
    std::env::join_paths(all).unwrap_or(current)
}

/// A file of the state folder as text, trimmed; none when it is not there.
fn text_of(path: &Path) -> Option<String> {
    std::fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// The year the issuer keys are for.
fn this_year() -> i64 {
    azlin_proto::time::civil_from_days(azinit::util::now().div_euclid(86_400)).0
}

/// What the Workers of `s` are handed: the stack's addresses, its keys, the sandbox's own keys.
async fn inputs(s: &LocalStack, dir: &Path, p: &StackPaths) -> anyhow::Result<Inputs> {
    let need = |path: &Path| {
        text_of(path).ok_or_else(|| {
            anyhow::anyhow!(
                "{} is missing: the stack's keys were not made",
                path.display()
            )
        })
    };
    let both = |a: &Path, b: &Path| text_of(a).zip(text_of(b));
    let mut issuer_keys = String::new();
    if s.token_worker && s.on(Component::TokenServer) {
        crate::token_native::ensure_keys_file(
            Some(&p.issuer_keys()),
            &azlin_token::tiers::known_tier_ids(),
            this_year(),
        )?;
        issuer_keys = need(&p.issuer_keys())?;
    }
    let sandbox_keys = if s.on(Component::PaymentSandbox) {
        let url = format!("{}/_dev/keys", s.url(Component::PaymentSandbox));
        match super::http::shared()
            .get(&url)
            .timeout(Duration::from_secs(5))
            .send()
            .await
        {
            Ok(r) if r.status().is_success() => {
                azinit::util::http::json_capped::<Value>(r, azinit::util::http::ANSWER_MAX)
                    .await
                    .ok()
            }
            _ => {
                say!("warning: no payment sandbox at {url}: the token Worker sells through no provider");
                None
            }
        }
    } else {
        None
    };
    Ok(Inputs {
        control_url: s.url(Component::ControlDb),
        control_token: need(&p.control_rw())?.into(),
        watcher_token: need(&p.control_watcher())?.into(),
        token_url: s.url(Component::TokenServer),
        token_master: need(&dir.join("token-master"))?.into(),
        issuer_keys: issuer_keys.into(),
        issuer_year: this_year(),
        webhook_secret: need(&dir.join(dev::WEBHOOK_SECRET_FILE))?.into(),
        cash: both(
            &dir.join(dev::CASH_KEY_FILE),
            &dir.join(dev::CASH_MAIL_TO_FILE),
        )
        .map(|(key, mail_to)| (key.into(), mail_to)),
        acme: if s.on(Component::LocalCa) {
            both(
                &dir.join(dev::ACME_ACCOUNT_FILE),
                &dir.join(dev::ACME_ZONE_TOKEN_FILE),
            )
            .map(|(account, zone)| (account.into(), zone.into()))
        } else {
            None
        },
        sandbox_keys,
        hook_url: s.hook_url(),
        apps_db_url: s.url(Component::AppsDb),
        apps_db_token: text_of(&p.apps_db_token()).unwrap_or_default().into(),
    })
}

/// Waits until `url` answers while the process `process` of `dir` runs; else says where its
/// log is. A process that ended is not waited for: a Worker whose runtime does not start leaves
/// wrangler ended and the port silent for good.
async fn wait_for(
    what: &str,
    url: &str,
    wait: Duration,
    dir: &Path,
    process: &str,
) -> anyhow::Result<()> {
    let log = dir.join(format!("{process}.log"));
    match dev::wait_http_while(url, wait, || dev::process_runs(dir, process)).await {
        dev::WaitEnd::Answered => Ok(()),
        // a Stop reaches a start that changes this computer here (OPS-CMD-2): it is the stop of
        // a checkpoint, not a part that failed to come up
        dev::WaitEnd::Cancelled => Err(anyhow::Error::new(crate::ctx::Cancelled)),
        dev::WaitEnd::Ended => Err(anyhow::anyhow!(
            "{what} ended before it answered at {url}; its log says why: {}",
            log.display()
        )),
        dev::WaitEnd::TimedOut => Err(anyhow::anyhow!(
            "{what} did not answer at {url} within {} s; its log: {}",
            wait.as_secs(),
            log.display()
        )),
    }
}

/// Starts the apps' database of `s` and checks its key: the Workers' token gets in, a request
/// without one does not.
async fn start_apps_db(s: &LocalStack, dir: &Path, p: &StackPaths) -> anyhow::Result<()> {
    dev::spawn_db(
        dir,
        "apps-db",
        &s.db,
        &p.apps_db_data(),
        &p.apps_db_public(),
        on_base(s.port_base, APPS_DB_PORT),
    )?;
    let url = s.url(Component::AppsDb);
    wait_for(
        "the apps' database",
        &format!("{url}/health"),
        DB_WAIT,
        dir,
        "apps-db",
    )
    .await?;
    let token = text_of(&p.apps_db_token()).unwrap_or_default();
    let body =
        json!({"requests": [{"type": "execute", "stmt": {"sql": "select 1"}}, {"type": "close"}]});
    let client = super::http::shared();
    let pipeline = format!("{url}/v2/pipeline");
    let with = client
        .post(&pipeline)
        .bearer_auth(&token)
        .json(&body)
        .send()
        .await?
        .status();
    anyhow::ensure!(
        with.is_success(),
        "the apps' database refused its own token ({with})"
    );
    let without = client.post(&pipeline).json(&body).send().await?.status();
    anyhow::ensure!(
        without.as_u16() == 401,
        "the apps' database answered {without} without a token (want 401): its key is not checked"
    );
    say!(
        "the apps' database: {url} (the Workers' token {})",
        p.apps_db_token().display()
    );
    Ok(())
}

/// The Workers `s` runs, in the order they start.
fn workers_of(s: &LocalStack) -> Vec<Worker> {
    let mut v = Vec::new();
    if s.token_worker && s.on(Component::TokenServer) {
        v.push(Worker::Token);
    }
    if s.on(Component::Watcher) {
        v.push(Worker::Watcher);
    }
    if s.on(Component::Meet) {
        v.push(Worker::Meet);
    }
    v
}

/// The port Worker `w` of `s` listens on.
fn worker_port(s: &LocalStack, w: Worker) -> u16 {
    let c = match w {
        Worker::Token => Component::TokenServer,
        Worker::Watcher => Component::Watcher,
        Worker::Meet => Component::Meet,
    };
    s.url(c)
        .rsplit(':')
        .next()
        .and_then(|p| p.parse().ok())
        .unwrap_or_default()
}

/// The mock host's flags for `s`: the off-site WebDAV stand-in always (the stage-0 node copies to
/// it; a block of nodes leaves it idle), the watcher's test webhook and its tick when the watcher
/// runs.
pub fn mocks_args(s: &LocalStack, dir: &Path) -> Vec<String> {
    let mut a = vec!["mock-host".to_string()];
    a.extend(dev::dav_args(
        dir,
        on_base(s.port_base, DAV_PORT),
        on_base(s.port_base, DAV_ADMIN_PORT),
    ));
    if s.on(Component::Watcher) {
        a.extend([
            "--hook-listen".to_string(),
            format!("127.0.0.1:{}", on_base(s.port_base, HOOK_PORT)),
            "--hook-log".to_string(),
            dir.join("hooks.jsonl").display().to_string(),
            "--tick-url".to_string(),
            format!("{}{WATCHER_CRON}", s.url(Component::Watcher)),
            "--tick-every".to_string(),
            WATCHER_EVERY_SECS.to_string(),
        ]);
    }
    a
}

/// Starts the mock host of `s` before `dev up`, which then takes its WebDAV stand-in for the
/// stage-0 node's off-site copy instead of starting one; waits until the stand-in answers.
async fn start_mocks(s: &LocalStack, dir: &Path) -> anyhow::Result<()> {
    let mut cmd = crate::ctx::self_command();
    cmd.args(mocks_args(s, dir));
    dev::stop(dir, dev::MOCKS);
    dev::spawn_named(dir, dev::MOCKS, cmd)?;
    let admin = format!(
        "http://127.0.0.1:{}/_stats",
        on_base(s.port_base, DAV_ADMIN_PORT)
    );
    wait_for(
        "the stack's test stand-ins",
        &admin,
        DB_WAIT,
        dir,
        dev::MOCKS,
    )
    .await?;
    crate::ctx::set_var(
        dev::DEV_DAV_ENV,
        format!("http://127.0.0.1:{}/", on_base(s.port_base, DAV_PORT)),
    );
    Ok(())
}

/// Starts the Workers `ws` of `s`, then waits for each (a Rust Worker compiles on its first
/// start). The watcher's test webhook and its tick run in the mock host already.
async fn start_workers(
    s: &LocalStack,
    dir: &Path,
    p: &StackPaths,
    ws: &[Worker],
) -> anyhow::Result<()> {
    if ws.is_empty() {
        return Ok(());
    }
    let checkout = checkout().ok_or_else(|| {
        out::err(
            out::NOT_CONFIGURED,
            "the Workers' sources are in the azul-apps checkout, and AzCtl does not run from one",
        )
    })?;
    let runner =
        Runner::find().ok_or_else(|| out::err(out::NOT_CONFIGURED, super::tools::NODE_MISSING))?;
    if let Runner::Wrangler(w) = &runner {
        let version = devworkers::wrangler_version(w);
        if version.as_deref() != Some(devworkers::WRANGLER_VERSION) {
            say!(
                "warning: wrangler {} ({}) is not the pinned {}, and no npm is there to install that one: a Worker may not start (install Node.js, whose npm installs it)",
                version.as_deref().unwrap_or("of no known version"),
                w.display(),
                devworkers::WRANGLER_VERSION
            );
        }
    }
    let path = path_with(
        &runner
            .dir()
            .map(Path::to_path_buf)
            .into_iter()
            .collect::<Vec<_>>(),
    );
    let wrangler = runner.wrangler(&checkout, dir)?;
    let i = inputs(s, dir, p).await?;
    for w in ws {
        say!(
            "the {} Worker: starting with {}",
            w.name(),
            wrangler.display()
        );
        devworkers::start(dir, *w, &wrangler, &checkout, worker_port(s, *w), &i, &path)?;
    }
    for w in ws {
        let url = format!("http://127.0.0.1:{}{}", worker_port(s, *w), w.health_path());
        wait_for(
            &format!("the {} Worker", w.name()),
            &url,
            devworkers::START_WAIT,
            dir,
            w.process(),
        )
        .await?;
        say!(
            "the {} Worker: http://127.0.0.1:{}",
            w.name(),
            worker_port(s, *w)
        );
    }
    Ok(())
}

/// The ladder version the token server's price list sells.
pub fn ladder_version(tiers: &Value) -> Option<i64> {
    tiers.pointer("/ladder/version").and_then(Value::as_i64)
}

/// The operator's first steps on the fresh stack: the map key, the seed price drafts and the
/// decided ladder applied, the token server selling it, the secrets repo opened, an encrypted
/// backup exported and drilled.
async fn first_steps(cfg: &CtlConfig, s: &LocalStack, p: &StackPaths) -> anyhow::Result<()> {
    let ctl = dev::dev_ctl(&dev::load_dev()?);
    let (key, made) = super::map::key_init(&ctl, DEV_ENV).await?;
    say!(
        "the map key g{}: {}",
        key.gen,
        if made { "made" } else { "already there" }
    );
    super::prices::draft_seed(&ctl, false, true).await?;
    super::prices::apply(
        cfg, &ctl, DEV_ENV, LADDER, None, None, None, true, false, None,
    )
    .await?;
    if s.on(Component::TokenServer) {
        let token = s.url(Component::TokenServer);
        let client = super::http::shared();
        // the token server reads the new ladder at its next tick
        let tick = client
            .post(format!("{token}/v1/dev/tick"))
            .send()
            .await?
            .status();
        anyhow::ensure!(
            tick.is_success(),
            "the token server did not take the tick ({tick}) at {token}"
        );
        let tiers: Value = azinit::util::http::json_capped(
            client.get(format!("{token}/v1/tiers")).send().await?,
            azinit::util::http::ANSWER_MAX,
        )
        .await?;
        let version = ladder_version(&tiers).unwrap_or(0);
        anyhow::ensure!(
            version >= 1,
            "the token server sells no signed price ladder"
        );
        say!("the price ladder: version {version}, signed with the map key, sold by the token server");
    }
    super::secrets::list_doc(cfg)?;
    let t = azinit::util::now();
    let ex = super::backup::export(&ctl, DEV_ENV, t).await?;
    let repo = super::secrets::repo(cfg, false)?;
    let sealed = super::secrets::encrypt(
        &repo,
        &super::backup::signed(DEV_ENV, &super::backup::encode(&ex)?)?,
    )?;
    std::fs::create_dir_all(&p.backups)?;
    let file = p.backups.join(super::backup::file_name(DEV_ENV, t));
    super::config::write_private(&file, &sealed)?;
    let back = super::backup::open(&super::secrets::decrypt(&std::fs::read(&file)?)?)?;
    let drill = super::backup::drill(&back)?;
    anyhow::ensure!(
        drill.ok,
        "the encrypted backup does not open: {}",
        file.display()
    );
    say!(
        "the secrets repo: {}; an encrypted backup drilled: {}",
        repo.display(),
        file.display()
    );
    Ok(())
}

/// Starts the stack `req` asks for under the run's settings: the plan, each part in order, the
/// operator's first steps, then the check when asked. A recorded stack is not planned again: what
/// of it does not run starts again with its data ([`resume`]), and one that runs is left as it is.
///
/// # Errors
/// The plan's problems before anything starts; else the first part that does not come up, with
/// its log (what runs stays).
pub async fn up(cfg: &CtlConfig, req: &StackRequest) -> anyhow::Result<StackStatus> {
    let s = plan(req)?;
    let dir = dev::state_dir();
    // a folder of the stack's own, before the first file goes into it
    super::statedir::StateDir::locate()?.make()?;
    if dev::dev_json_present()? {
        // the recorded stack, as it was planned: what is down starts again with its data
        match resume().await {
            Ok(_) => {
                let filled =
                    running_plan().and_then(|s| fill_dev_secrets(cfg, &s, &StackPaths::of(&dir)));
                if let Err(e) = filled {
                    say!("warning: the local stack's test values did not reach its secrets repo: {e:#}");
                }
                return Ok(status(false).await);
            }
            // M51: its control database does not fit this build: made again below
            Err(e) if e.downcast_ref::<MadeAgain>().is_some() => {}
            Err(e) => return Err(e),
        }
    }
    write_json(&dir.join(PLAN_FILE), &s)?;
    let marker = Marker::starting(std::process::id(), azinit::util::now());
    mark(&dir, &marker);
    let r = up_parts(cfg, &s, &dir).await;
    match &r {
        Ok(()) => clear_marker(&dir),
        Err(e) => mark(&dir, &marker.failed(&format!("{e:#}"))),
    }
    r?;
    if s.check {
        check().await?;
    }
    Ok(status(false).await)
}

async fn up_parts(cfg: &CtlConfig, s: &LocalStack, dir: &Path) -> anyhow::Result<()> {
    let words: Vec<&str> = s.running_order().iter().map(|c| c.words()).collect();
    say!("the local stack: {}", words.join(", "));
    say!("step 1 of 5: the stack's keys");
    dev::dev_secret_env_public();
    let control = super::control::jwt_seed(DEV_ENV).ok_or_else(|| {
        anyhow::anyhow!(
            "the local environment's control-plane key is missing in {}",
            dir.display()
        )
    })?;
    let p = StackPaths::of(dir);
    make_keys(&p, &control)?;
    if let Err(e) = fill_dev_secrets(cfg, s, &p) {
        say!("warning: the local stack's test values did not reach its secrets repo: {e:#}");
    }

    say!("step 2 of 5: the storage and its services");
    start_mocks(s, dir).await?;
    let local = super::localrun::settings();
    let mut with = local.clone();
    with.services = s.services(&local.services);
    with.db = s.db.clone();
    let choice = up_request(s).choice()?;
    let mut opts = super::devsim::up_opts(&choice, !s.vms, None);
    // the Worker build takes the token server's port
    opts.no_token = s.token_worker;
    dev::up_with(opts, &choice.sizing, &with).await?;

    if s.on(Component::AppsDb) {
        say!("step 3 of 5: the apps' database");
        start_apps_db(s, dir, &p).await?;
    } else {
        say!("step 3 of 5: the apps' database is left out");
    }

    let ws = workers_of(s);
    say!(
        "step 4 of 5: the Workers ({})",
        if ws.is_empty() {
            "none".to_string()
        } else {
            ws.iter().map(|w| w.name()).collect::<Vec<_>>().join(", ")
        }
    );
    start_workers(s, dir, &p, &ws).await?;

    say!("step 5 of 5: the operator's first steps");
    first_steps(cfg, s, &p).await
}

// ---- a part again, the check ----------------------------------------------------------------------

/// The parts of the recorded stack `s` a start resumes: each that is part of it and does not run
/// (`parts`: their states now), in the order a start takes them.
pub fn resume_parts(s: &LocalStack, parts: &[PartStatus]) -> Vec<Component> {
    s.running_order()
        .into_iter()
        .filter(|c| {
            parts
                .iter()
                .find(|p| p.component == *c)
                .is_none_or(|p| matches!(p.state, PartState::Stopped | PartState::Failed))
        })
        .collect()
}

/// Starts again what of the recorded stack does not run (after a restart of the computer, or a
/// crash), keeping its data: the mock host when it ran, then each part that is down in the
/// start's order, the storage servers one by one. What it started.
///
/// # Errors
/// No stack is recorded, or a part does not come back (with its log).
pub async fn resume() -> anyhow::Result<Vec<Component>> {
    let dir = dev::state_dir();
    let devjson = dev::load_dev()?;
    let s = running_plan()?;
    let look = InDir(dir.clone());
    let parts = part_statuses(&s, &dir, &look, &node_procs(&devjson), &|_| None);
    let mut todo = resume_parts(&s, &parts);
    // M51: the control database first, and nothing else connects before its schema fits
    if let Some(at) = todo.iter().position(|c| *c == Component::ControlDb) {
        restart(todo.remove(at)).await?;
    }
    if let Some(why) = control_db_unfit(&devjson).await? {
        say!("the local stack is made again: {why}");
        super::devenv::down(false, false, true).await?;
        return Err(anyhow::Error::new(MadeAgain(why)));
    }
    if todo.is_empty() {
        say!("the local stack runs already ({})", dir.display());
        return Ok(todo);
    }
    let words: Vec<&str> = todo.iter().map(|c| c.words()).collect();
    say!(
        "the local stack is kept in {} and not running: starting again {}, its data stays",
        dir.display(),
        words.join(", ")
    );
    dev::dev_secret_env_public();
    if dev::pid_file_kept(&dir, dev::MOCKS)
        && !dev::read_pid(&dir, dev::MOCKS).is_some_and(dev::pid_alive)
    {
        start_mocks(&s, &dir).await?;
    }
    for c in &todo {
        match c {
            Component::Storage => {
                for nd in &devjson.nodes {
                    let ndir = Path::new(&nd.dir);
                    if !dev::read_pid(ndir, "s3d").is_some_and(dev::pid_alive) {
                        say!("{}: starting", nd.name);
                        dev::spawn_node(&devjson, nd)?;
                    }
                }
            }
            // `dev restart token` leaves a token server alone that has no pid file
            Component::TokenServer if !s.token_worker => {
                dev::spawn_token(&dir, &devjson)?;
                let url = format!("{}/v1/tiers", s.url(Component::TokenServer));
                wait_for("the token server", &url, DB_WAIT, &dir, "token").await?;
            }
            c => restart(*c).await?,
        }
    }
    Ok(todo)
}

/// A recorded stack whose control database does not fit this build (M51): stopped, its data
/// kept, so the start makes it again as a first start does ([`up`], [`dev::up_with`]).
#[derive(Debug)]
pub struct MadeAgain(pub String);

impl std::fmt::Display for MadeAgain {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the local stack is made again: {}", self.0)
    }
}

impl std::error::Error for MadeAgain {}

/// Why the recorded stack's control database does not fit this build, if it does not: another
/// schema (an older one is kept as a copy first; a newer one is refused), or none of the stack's
/// own rows (a database in memory starts empty; a rebuilt one has none).
async fn control_db_unfit(devjson: &DevJson) -> anyhow::Result<Option<String>> {
    use super::schema::{self, Found, Verdict};
    let ctl = dev::dev_ctl(devjson);
    let found = schema::found(&ctl).await?;
    match schema::verdict(found, (schema::EPOCH, schema::VERSION)) {
        Verdict::Newer { .. } => {
            // refused as every connect refuses it
            schema::gate(&ctl).await?;
            Ok(None)
        }
        // a database from before a squash is one no step brings up either: made again, a copy kept
        Verdict::Older(v) | Verdict::BeforeSquash { version: v, .. } => {
            let kept = schema::keep_copy(&ctl, v).await?;
            Ok(Some(format!(
                "its control database is from an older AzCtl (schema {v}, this one {}); the old one is kept as {}",
                schema::VERSION,
                kept.display()
            )))
        }
        Verdict::Go if found == Found::Empty => {
            Ok(Some("its control database has no tables".to_string()))
        }
        Verdict::Go => {
            let rows = ctl
                .client
                .query(
                    // gate:rows-of-servers allow: the local stack asks whether its own database still has its cluster
                    "select count(*) as n from blocks where id = ?",
                    azlin_proto::args![devjson.block_id],
                )
                .await?;
            let n = rows.first().map(|r| r.i64("n")).unwrap_or(0);
            Ok((n == 0).then(|| "its control database holds none of its servers".to_string()))
        }
    }
}

/// The plan of the stack that runs.
fn running_plan() -> anyhow::Result<LocalStack> {
    let dir = dev::state_dir();
    let devjson = dev::load_dev()?;
    Ok(read_json(&dir.join(PLAN_FILE))
        .unwrap_or_else(|| plan_of_dev(&devjson, &super::localrun::settings(), &InDir(dir))))
}

/// Starts `c` of the running stack again, with what it started with; once it answers.
///
/// # Errors
/// No stack runs, `c` is not part of it, or it does not come back (with its log).
pub async fn restart(c: Component) -> anyhow::Result<()> {
    let s = running_plan()?;
    anyhow::ensure!(s.on(c), "{} is not part of the running stack", c.words());
    let dir = dev::state_dir();
    let devjson = dev::load_dev()?;
    dev::dev_secret_env_public();
    let p = StackPaths::of(&dir);
    let wait = |what: &'static str, process: &'static str| {
        let dir = dir.clone();
        let s = s.clone();
        async move {
            match health_url(&s, c) {
                Some(url) => wait_for(what, &url, DB_WAIT, &dir, process).await,
                None => Ok(()),
            }
        }
    };
    match c {
        Component::ControlDb => {
            dev::stop(&dir, "sqld");
            dev::spawn_sqld(&dir)?;
            wait("the control plane's database", "sqld").await?;
        }
        Component::Storage => {
            dev::restart(&[dev::Part::Nodes]).await?;
        }
        Component::PaymentSandbox => {
            dev::restart(&[dev::Part::Sandbox]).await?;
        }
        Component::TokenServer if !s.token_worker => {
            dev::restart(&[dev::Part::Token]).await?;
        }
        Component::TokenServer | Component::Watcher | Component::Meet => {
            let w = match c {
                Component::TokenServer => Worker::Token,
                Component::Watcher => Worker::Watcher,
                _ => Worker::Meet,
            };
            devworkers::stop(&dir, w, checkout().as_deref());
            start_workers(&s, &dir, &p, &[w]).await?;
        }
        Component::AppsDb => {
            dev::stop(&dir, "apps-db");
            start_apps_db(&s, &dir, &p).await?;
        }
        Component::LoadBalancer => {
            dev::spawn_lb(&dir, &devjson.nodes)?;
        }
        Component::LocalCa => {
            dev::spawn_acme(&dir)?;
            wait("the local certificate authority", "acme").await?;
        }
        Component::FaultProxy => {
            dev::stop(&dir, "proxy");
            dev::spawn_proxy(&dir, &devjson)?;
        }
        Component::Relay => {
            dev::spawn_relay(&dir)?;
            wait("the relay", "relay").await?;
        }
    }
    say!("{}: started again", c.words());
    Ok(())
}

/// The purchase suite's checks as the check's steps.
pub fn outcome_of(suite: &super::testing::Suite, at: i64) -> CheckOutcome {
    let steps: Vec<CheckStep> = suite
        .checks
        .iter()
        .map(|c| CheckStep {
            name: c.name.clone(),
            ok: c.ok,
            detail: c.detail.clone(),
            ms: c.ms.get(),
        })
        .collect();
    CheckOutcome {
        ok: !steps.is_empty() && steps.iter().all(|s| s.ok),
        at,
        steps,
    }
}

/// "Check it works": the first purchase through the payment sandbox on the running stack (a
/// signed ladder, a card paid on the sandbox's page, the webhook, the period tokens, a file in and
/// out of the new drive), kept as the stack's last check.
///
/// # Errors
/// No stack runs.
pub async fn check() -> anyhow::Result<CheckOutcome> {
    // the stack's secrets are in its files, never the OS keychain
    dev::dev_secret_env_public();
    let view = super::testing::dev_helpers::DevView::load().map_err(|_| {
        out::err(
            out::NO_ENVIRONMENT,
            "the local stack does not run: start it first",
        )
    })?;
    let suite = super::testing::purchase::run(&view, true).await;
    let c = outcome_of(&suite, azinit::util::now());
    write_json(&dev::state_dir().join(CHECK_FILE), &c)?;
    Ok(c)
}

// ---- AzDrive on a test profile --------------------------------------------------------------------

/// The stack's addresses an app uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoints {
    pub token: String,
    pub s3: String,
    pub relay: Option<String>,
    pub meet: Option<String>,
}

/// How AzDrive starts as a test profile: its arguments, its environment, its log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launch {
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub dir: PathBuf,
    pub log: PathBuf,
}

/// The shared Azlin config a test profile reads (and writes its look into): the stack's
/// endpoints, nothing of the person's own config.
#[cfg(test)]
pub fn profile_config(ends: &Endpoints) -> Value {
    json!({ "endpoints": endpoints_section(ends) })
}

fn endpoints_section(ends: &Endpoints) -> Value {
    let mut e = json!({ "profile": "local", "token": ends.token, "s3": ends.s3 });
    if let Some(r) = &ends.relay {
        e["relay"] = Value::String(r.clone());
    }
    if let Some(m) = &ends.meet {
        e["meet"] = Value::String(m.clone());
    }
    e
}

/// AzDrive as test profile `profile` on the stack at `ends`: its own data, drives, home,
/// downloads and cache in the profile's folder, its secrets in the profile's keyring file
/// (`AZ_KEYRING=file`: never the login keychain, whose prompts flood a person testing), the
/// stack's endpoints, and the sandbox's pages allowed over plain http on this computer.
pub fn azdrive_launch(p: &StackPaths, profile: TestProfile, ends: &Endpoints) -> Launch {
    let dir = p.profile(profile);
    let at = |name: &str| dir.join(name).display().to_string();
    let args: Vec<String> = [
        ("--data-dir", at("data")),
        ("--drives", at("drives.json")),
        ("--home", at("home")),
        ("--downloads", at("downloads")),
        ("--cache-dir", at("cache")),
        ("--token-url", ends.token.clone()),
    ]
    .into_iter()
    .flat_map(|(k, v)| [k.to_string(), v])
    .collect();
    let mut env: Vec<(String, String)> = vec![
        ("AZ_KEYRING".into(), "file".into()),
        ("AZ_KEYRING_FILE".into(), at("keyring.json")),
        ("AZLIN_CONFIG".into(), at("azlin-config.json")),
        ("AZLIN_DATA".into(), at("data")),
        ("AZCLOUD_HOME".into(), at("azcloud")),
        ("AZLIN_PROFILE".into(), "local".into()),
        ("AZLIN_TOKEN_URL".into(), ends.token.clone()),
        ("AZLIN_S3_URL".into(), ends.s3.clone()),
        (
            "AZ_E2E_ALLOW_HTTP".into(),
            "http://127.0.0.1:*,http://localhost:*".into(),
        ),
    ];
    if let Some(r) = &ends.relay {
        env.push(("AZMEET_RELAY".into(), r.clone()));
    }
    if let Some(m) = &ends.meet {
        env.push(("AZMEET_WORKER".into(), m.clone()));
    }
    Launch {
        args,
        env,
        log: dir.join("azdrive.log"),
        dir,
    }
}

/// `dev stack open-azdrive [--profile a|b] [--dry-run]`: AzDrive (the Local testing setting, else
/// the one found) as test profile `profile` on the running stack.
///
/// # Errors
/// No stack runs, no AzDrive is found, it does not start.
pub fn open_azdrive(profile: TestProfile, dry_run: bool) -> anyhow::Result<Action> {
    let d = dev::load_dev()?;
    let s = running_plan().ok();
    let bin = super::localrun::path(Tool::AzDrive)?;
    let p = StackPaths::of(&dev::state_dir());
    let ends = Endpoints {
        token: d.token_url.clone(),
        s3: d.endpoint.clone(),
        relay: d.iroh_relay.clone(),
        meet: s
            .as_ref()
            .filter(|s| s.on(Component::Meet))
            .map(|s| s.url(Component::Meet)),
    };
    let l = azdrive_launch(&p, profile, &ends);
    let mut a = Action::new(
        "dev stack open-azdrive",
        dry_run,
        format!(
            "Open AzDrive as test profile {} on the local stack",
            profile.key().to_uppercase()
        ),
    );
    a.steps
        .push(format!("start {} {}", bin.display(), l.args.join(" ")));
    a.steps.push(format!(
        "its own data, drives and keyring file in {}: the login keychain is never asked",
        l.dir.display()
    ));
    a.details = json!({
        "binary": bin.display().to_string(),
        "profile": profile.key(),
        "dir": l.dir.display().to_string(),
        "log": l.log.display().to_string(),
    });
    if dry_run {
        return Ok(a);
    }
    for sub in ["data", "home", "downloads", "cache", "azcloud"] {
        std::fs::create_dir_all(l.dir.join(sub))?;
    }
    // the endpoints are the stack's now; whatever look AzDrive wrote into the file stays
    let config_path = l.dir.join("azlin-config.json");
    let config = std::fs::read_to_string(&config_path)
        .ok()
        .and_then(|t| super::devenv::parse_config(&t).ok())
        .unwrap_or_default();
    let merged = super::devenv::with_section(&config, Some(endpoints_section(&ends)));
    std::fs::write(&config_path, super::devenv::config_text(&merged))?;
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&l.log)?;
    // a build in the azul checkout (`<azul>/target/release/AzDrive`) runs from the checkout with
    // its dylib; an installed app carries its own
    let azul = super::devenv::azdrive_checkout(&bin)?;
    let mut cmd = crate::ctx::command(&bin);
    cmd.args(&l.args)
        .current_dir(azul.as_ref().unwrap_or(&l.dir))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::from(log.try_clone()?))
        .stderr(std::process::Stdio::from(log));
    for (k, v) in &l.env {
        cmd.env(k, v);
    }
    if let (Some(azul), None) = (&azul, crate::ctx::var_os("DYLD_LIBRARY_PATH")) {
        cmd.env("DYLD_LIBRARY_PATH", azul.join("target").join("azul-lib"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // its own process group: a Ctrl-C at azctl's terminal does not close it
        cmd.process_group(0);
    }
    let child = cmd
        .spawn()
        .map_err(|e| anyhow::anyhow!("AzDrive ({}) does not start: {e}", bin.display()))?;
    let pid = child.id();
    // AzDrive outlives azctl; the pid is the handle
    std::mem::forget(child);
    say!(
        "AzDrive started as test profile {} (pid {pid}); its log: {}",
        profile.key().to_uppercase(),
        l.log.display()
    );
    a.finish(json!({
        "pid": pid,
        "binary": bin.display().to_string(),
        "profile": profile.key(),
        "log": l.log.display().to_string(),
        "dir": l.dir.display().to_string(),
    }));
    Ok(a)
}

// ---- the command line -----------------------------------------------------------------------------

/// `azctl dev stack ...`.
#[derive(clap::Subcommand, Debug)]
pub enum StackCmd {
    /// Starts the whole local stack in order (the databases, the relay, the storage servers and
    /// their services, the Workers), then the operator's first steps (the map key, the price
    /// ladder, the secrets repo, a backup drill); `--check` buys storage through the payment
    /// sandbox once everything runs. The parts are what Local testing turns on (the CLI: its
    /// variables), with `--with` and `--without` on top.
    Up {
        #[command(flatten)]
        args: UpArgs,
    },
    /// Stops every part of the stack; its data stays until the next start.
    Down {
        #[arg(long)]
        dry_run: bool,
    },
    /// Stops every part of the stack and deletes its state: the databases, the servers' data,
    /// the keys, the drives, the logs (asks first; --yes does not).
    Wipe {
        #[arg(long)]
        dry_run: bool,
    },
    /// Each part: running, stopped, starting or failed, its address, its pids, its log.
    Status {
        /// Ask each part that runs whether it answers (a Worker that builds runs and does not).
        #[arg(long)]
        ask: bool,
    },
    /// Starts one part of the running stack again, with what it started with: control-db,
    /// relay, fault-proxy, storage, load-balancer, local-ca, payment-sandbox, token-server,
    /// apps-db, watcher, meet.
    Restart { part: String },
    /// "Check it works": a purchase through the payment sandbox on the running stack (a card on
    /// the sandbox's page, the webhook, the period tokens, a file in and out of the new drive).
    Check,
    /// Starts AzDrive (the Local testing setting, else the one found) as test profile a or b on
    /// the running stack: its own data and its secrets in the profile's keyring file, never the
    /// login keychain.
    OpenAzdrive {
        #[arg(long, default_value = "a")]
        profile: String,
        #[arg(long)]
        dry_run: bool,
    },
}

/// `dev stack up`'s flags.
#[derive(clap::Args, Debug, Clone, Default, PartialEq, Eq)]
pub struct UpArgs {
    /// The storage's starting shape: single, stage0 (the default), cluster; Local testing may
    /// change their numbers.
    #[arg(long)]
    pub preset: Option<String>,
    /// A shape of one's own instead of a preset: the servers.
    #[arg(long)]
    pub nodes: Option<u32>,
    /// A shape of one's own: k+m.
    #[arg(long)]
    pub layout: Option<String>,
    /// A shape of one's own: the data disks per server.
    #[arg(long)]
    pub disks_per_node: Option<u32>,
    #[arg(long)]
    pub processes: bool,
    /// The servers as VMs (QEMU) instead of processes.
    #[arg(long)]
    pub vms: bool,
    /// Parts to run whatever the settings say, comma-separated (relay,fault-proxy,...).
    #[arg(long)]
    pub with: Option<String>,
    /// Parts to leave out whatever the settings say, comma-separated.
    #[arg(long)]
    pub without: Option<String>,
    /// Every port keeps its distance to this one (the control plane's database's), so a second
    /// stack with its own state folder runs beside the first.
    #[arg(long)]
    pub port_base: Option<u16>,
    /// The token server as the Worker build (in workerd, through wrangler).
    #[arg(long, conflicts_with = "token_native")]
    pub token_worker: bool,
    /// The token server as azctl's own, which starts at once.
    #[arg(long)]
    pub token_native: bool,
    /// Buy storage through the payment sandbox once everything runs.
    #[arg(long)]
    pub check: bool,
    /// The plan: each part in order on its port, what is left out and why (nothing starts).
    #[arg(long)]
    pub dry_run: bool,
}

/// The request `dev stack up`'s flags make.
///
/// # Errors
/// An unknown preset, a preset with a shape of one's own beside it, a word that names no part
/// (`usage`).
pub fn request_of(a: &UpArgs) -> anyhow::Result<StackRequest> {
    let usage = |m: String| out::err(out::USAGE, m);
    let custom =
        (a.nodes.is_some() || a.layout.is_some() || a.disks_per_node.is_some()).then(|| {
            localstack::CustomStart {
                nodes: a.nodes,
                layout: a.layout.clone(),
                disks_per_node: a.disks_per_node,
            }
        });
    let preset = match a.preset.as_deref() {
        Some(w) => {
            let p = Preset::parse(w)
                .ok_or_else(|| usage(format!("no preset {w:?}: single, stage0, cluster")))?;
            if custom.is_some() {
                return Err(usage(format!(
                    "the preset {} sets the servers, the layout and the disks: leave out --nodes, --layout and --disks-per-node, or the preset",
                    p.name()
                )));
            }
            p
        }
        None => Preset::Stage0,
    };
    let parts = |t: &Option<String>| -> anyhow::Result<Vec<Component>> {
        t.as_deref()
            .map(Component::parse_list)
            .transpose()
            .map_err(usage)
            .map(Option::unwrap_or_default)
    };
    Ok(StackRequest {
        preset,
        custom,
        vms: a.vms && !a.processes,
        with: parts(&a.with)?,
        without: parts(&a.without)?,
        check: a.check,
        token_worker: if a.token_worker {
            Some(true)
        } else if a.token_native {
            Some(false)
        } else {
            None
        },
    })
}

/// A start with a shape of its own, as `dev up` takes it: what the operator left out has the number that
/// the start will use, for example `3 servers with 2 disks each as processes, layout 4+2`.
fn custom_words(s: &LocalStack, how: &str) -> String {
    let start = up_request(s)
        .choice()
        .map(|choice| super::devsim::up_opts(&choice, !s.vms, None))
        .and_then(|opts| Ok((dev::block_layout(&opts)?, opts)));
    match start {
        Ok(((_, _, servers, _), opts)) => format!(
            "{servers} servers with {} disks each as {how}, layout {}",
            opts.disks_per_node, opts.layout
        ),
        Err(e) => format!("a shape that will be refused: {e}"),
    }
}

/// The plan of `s` as `--dry-run` shows it: each part in order with its address, the operator's
/// first steps, the check; what is left out, and why, as warnings.
pub fn plan_action(s: &LocalStack) -> Action {
    let how = if s.vms { "VMs" } else { "processes" };
    let shape = match &s.custom {
        Some(_) => custom_words(s, how),
        None => format!("the {} preset as {how}", s.preset.name()),
    };
    let mut a = Action::new(
        "dev stack up",
        true,
        format!("Start the local stack: {shape}"),
    );
    for c in s.running_order() {
        a.steps.push(match c {
            Component::Storage => format!("{} ({shape}), the first on {}", c.words(), s.url(c)),
            Component::TokenServer if s.token_worker => {
                format!("{} (the Worker build) on {}", c.words(), s.url(c))
            }
            _ => format!("{} on {}", c.words(), s.url(c)),
        });
    }
    a.steps.push(
        "the operator's first steps: the map key, the decided price ladder applied and sold, the secrets repo opened, an encrypted backup drilled"
            .to_string(),
    );
    if s.check {
        a.steps.push(
            "check it works: a purchase through the payment sandbox, a file in and out of the new drive"
                .to_string(),
        );
    }
    for p in s.parts.iter().filter(|p| !p.on) {
        if let Some(why) = &p.why_not {
            a.warnings
                .push(format!("{} is left out: {why}", p.component.words()));
        }
    }
    a.details = serde_json::to_value(s).unwrap_or(Value::Null);
    a
}

/// A start's outcome in a sentence: how many of its parts run.
fn up_summary(st: &StackStatus) -> String {
    let on: Vec<&PartStatus> = st
        .parts
        .iter()
        .filter(|p| p.state != PartState::Off)
        .collect();
    let running = on.iter().filter(|p| p.state == PartState::Running).count();
    format!(
        "The local stack is {}: {running} of {} parts run",
        st.state.word(),
        on.len()
    )
}

/// The check in a sentence.
fn check_summary(c: &CheckOutcome) -> String {
    match c.first_failure() {
        None => format!("It works: {} steps passed", c.steps.len()),
        Some(f) => check_summary_of(f),
    }
}

fn check_summary_of(f: &CheckStep) -> String {
    format!("It does not work: {}: {}", f.name, f.detail)
}

/// The check as a person at a terminal reads it.
pub fn check_text(c: &CheckOutcome) -> String {
    let mut t = match c.first_failure() {
        None => format!("it works: {} steps passed\n", c.steps.len()),
        Some(f) => format!("it does not work: {}: {}\n", f.name, f.detail),
    };
    for s in &c.steps {
        t.push_str(&format!(
            "  {} {}  ({} ms)\n",
            if s.ok { "ok  " } else { "FAIL" },
            s.name,
            s.ms
        ));
    }
    t
}

/// `azctl dev stack ...` at a terminal: its document (`--json`) or its text, and its exit code (a
/// check that fails is 1).
///
/// # Errors
/// What the command refuses or what fails.
pub async fn run(cmd: StackCmd, cfg: &CtlConfig, yes: bool) -> anyhow::Result<i32> {
    match cmd {
        StackCmd::Up { args } => {
            if let Some(b) = args.port_base {
                localcfg::port_base_ok(b).map_err(|e| out::err(out::USAGE, e))?;
                crate::ctx::set_var(dev::PORT_BASE_ENV, b.to_string());
            }
            let req = request_of(&args)?;
            if args.dry_run {
                out::emit(&plan_action(&plan(&req)?), Action::text)?;
                return Ok(0);
            }
            let st = up(cfg, &req).await?;
            let mut a = Action::new("dev stack up", false, up_summary(&st));
            if let Some(c) = st.check.as_ref().filter(|_| req.check) {
                a.warnings.extend(c.first_failure().map(check_summary_of));
            }
            a.finish(json!({ "stack": st }));
            out::emit(&a, |a| {
                format!("{}\n{}", a.summary, localstack::status_text(&st))
            })?;
            let failed = req.check && st.check.as_ref().is_some_and(|c| !c.ok);
            Ok(i32::from(failed))
        }
        StackCmd::Down { dry_run } => {
            let a = super::devenv::down(false, dry_run, yes).await?;
            out::emit(&a, |a| {
                super::devenv::action_text(a, |a| format!("{}\n", a.summary))
            })?;
            Ok(0)
        }
        StackCmd::Wipe { dry_run } => {
            let a = super::devenv::down(true, dry_run, yes).await?;
            out::emit(&a, |a| {
                super::devenv::action_text(a, |a| format!("{}\n", a.summary))
            })?;
            Ok(0)
        }
        StackCmd::Status { ask } => {
            out::emit(&status(ask).await, localstack::status_text)?;
            Ok(0)
        }
        StackCmd::Restart { part } => {
            let c = Component::parse(&part).ok_or_else(|| {
                let known: Vec<&str> = Component::ALL.iter().map(|c| c.key()).collect();
                out::err(
                    out::USAGE,
                    format!("{part} is no part of the stack: {}", known.join(", ")),
                )
            })?;
            restart(c).await?;
            let st = status(false).await;
            let mut a = Action::new(
                "dev stack restart",
                false,
                format!("{} started again", c.words()),
            );
            a.finish(json!({ "part": c.key(), "stack": st }));
            out::emit(&a, |a| format!("{}\n", a.summary))?;
            Ok(0)
        }
        StackCmd::Check => {
            let c = check().await?;
            let mut a = Action::new("dev stack check", false, check_summary(&c));
            a.finish(json!({ "check": c }));
            out::emit(&a, |_| check_text(&c))?;
            Ok(i32::from(!c.ok))
        }
        StackCmd::OpenAzdrive { profile, dry_run } => {
            let p = TestProfile::parse(&profile).ok_or_else(|| {
                out::err(out::USAGE, format!("test profile a or b, not {profile}"))
            })?;
            let a = open_azdrive(p, dry_run)?;
            out::emit(&a, |a| {
                super::devenv::action_text(a, super::devenv::result_text)
            })?;
            Ok(0)
        }
    }
}

#[cfg(test)]
#[path = "stack_tests.rs"]
mod tests;
