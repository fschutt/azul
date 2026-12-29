//! The Cloudflare Workers of the local stack under `wrangler dev`: in workerd, the runtime
//! Cloudflare runs them in, built from their own wrangler.toml as `wrangler deploy` builds them.
//! Only the bindings differ: the secrets come from a `.dev.vars` beside each wrangler.toml
//! (written at the start, readable by its owner only, ignored by git, removed at the stop), the
//! settings from `--var`.
//!
//! - token: iso/azworker/token, the token server (wasm), on the control plane, selling through
//!   the payment sandbox;
//! - watcher: iso/azworker/watcher, the paging rules (wasm), paging the stack's test webhook;
//! - meet: cf-workers/meet, AzMeet's rendezvous (JS), on the apps' database.
//!
//! wrangler runs as the one on the PATH or in Homebrew's folders, else as Node.js's npx there,
//! fetching the pinned version. Each Worker is its process group's leader, so a stop ends the
//! workerd it started too.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use azlin_run_program::{Time, NETWORK, SYSTEM};
use serde_json::Value;

use super::tools::{self, Program};

/// wrangler, pinned: an older one runs the Workers under an older compatibility date than their
/// wrangler.toml asks for (it says so and falls back), a newer one is not what was tested.
pub const WRANGLER_VERSION: &str = "4.148.0";

/// How long a Worker may take to answer: the Rust Workers compile on their first start
/// (worker-build, wasm-opt), minutes rather than seconds.
pub const START_WAIT: Duration = Duration::from_secs(900);

/// After how long without a heartbeat the watcher counts a node as down (production: 120 s).
const WATCHER_DOWN_SECS: u32 = 60;

/// Where AzMeet's invitations point people without the app.
const MEET_DOWNLOAD_URL: &str = "https://azul.rs/";

/// A Worker of the stack.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Worker {
    Token,
    Watcher,
    Meet,
}

impl Worker {
    pub fn name(self) -> &'static str {
        match self {
            Worker::Token => "token",
            Worker::Watcher => "watcher",
            Worker::Meet => "meet",
        }
    }

    /// Its process's name in the state folder (pid file, log).
    pub fn process(self) -> &'static str {
        match self {
            Worker::Token => "worker-token",
            Worker::Watcher => "worker-watcher",
            Worker::Meet => "worker-meet",
        }
    }

    /// Its folder in the checkout `checkout` (the one holding its wrangler.toml).
    pub fn dir(self, checkout: &Path) -> PathBuf {
        match self {
            Worker::Token => checkout.join("iso").join("azworker").join("token"),
            Worker::Watcher => checkout.join("iso").join("azworker").join("watcher"),
            Worker::Meet => checkout.join("cf-workers").join("meet"),
        }
    }

    /// What answers 200 once it serves: the token server's price list, the watcher's status
    /// page, AzMeet's health.
    pub fn health_path(self) -> &'static str {
        match self {
            Worker::Token => "/v1/tiers",
            Worker::Watcher => "/status.json",
            Worker::Meet => "/health",
        }
    }
}

/// What runs the Workers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Runner {
    /// A wrangler program.
    Wrangler(PathBuf),
    /// Node.js's npx, fetching the pinned wrangler.
    Npx(PathBuf),
}

impl Runner {
    /// The first wrangler in `dirs` (in their order) when it is the pinned version, else the
    /// first npx, which fetches the pinned one, else that wrangler of another version: an older
    /// one's workerd may not run the Rust Workers' wasm at all. `exists` looks at the disk,
    /// `version` asks a wrangler for its version.
    pub fn find_in(
        dirs: &[PathBuf],
        exists: &dyn Fn(&Path) -> bool,
        version: &dyn Fn(&Path) -> Option<String>,
    ) -> Option<Runner> {
        let first = |p: Program| tools::find_in(&p.file_name(), dirs, exists, false);
        let wrangler = first(Program::Wrangler);
        if let Some(w) = wrangler
            .as_ref()
            .filter(|w| version(w).as_deref() == Some(WRANGLER_VERSION))
        {
            return Some(Runner::Wrangler(w.clone()));
        }
        first(Program::Npx)
            .map(Runner::Npx)
            .or_else(|| wrangler.map(Runner::Wrangler))
    }

    /// The runner of this computer: the run's PATH, then the usual places (Homebrew's folders:
    /// AzCtl started from Finder has a PATH without them), as [`tools::find`] looks.
    #[expect(
        clippy::disallowed_methods,
        reason = "ARCH30-3 B tool discovery: a runner that cannot be looked at is 'not installed', and the command says what to install"
    )]
    pub fn find() -> Option<Runner> {
        // wrangler and npx are looked for in the same places (Node.js's)
        Runner::find_in(
            &tools::search_dirs(Program::Wrangler),
            &|p: &Path| p.is_file(),
            &wrangler_version,
        )
    }

    /// Its folder: node is beside npx (and usually beside wrangler), and wrangler, a Node.js
    /// program, finds it on the PATH.
    pub fn dir(&self) -> Option<&Path> {
        match self {
            Runner::Wrangler(p) | Runner::Npx(p) => p.parent(),
        }
    }

    /// The program and the words before the Worker's own arguments.
    pub fn words(&self) -> (PathBuf, Vec<String>) {
        match self {
            Runner::Wrangler(p) => (p.clone(), vec!["dev".to_string()]),
            Runner::Npx(p) => (
                p.clone(),
                vec![
                    "--yes".to_string(),
                    format!("wrangler@{WRANGLER_VERSION}"),
                    "dev".to_string(),
                ],
            ),
        }
    }
}

/// The version `wrangler --version` says (the last word of its answer that is a version).
pub fn version_in(answer: &str) -> Option<String> {
    let is_version = |w: &&str| {
        let parts: Vec<&str> = w.split('.').collect();
        parts.len() == 3
            && parts
                .iter()
                .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
    };
    answer
        .split_whitespace()
        .rfind(is_version)
        .map(str::to_string)
}

/// The version of the wrangler at `path`, asked with Node.js from beside it on the PATH (a
/// wrangler is a Node.js program); none when it does not answer within half a minute.
pub fn wrangler_version(path: &Path) -> Option<String> {
    let mut dirs: Vec<PathBuf> = path.parent().map(Path::to_path_buf).into_iter().collect();
    if let Some(p) = crate::ctx::var_os("PATH") {
        dirs.extend(std::env::split_paths(&p));
    }
    let half_a_minute = Time::AtMost(Duration::from_secs(30));
    let wrangler = azlin_run_program::Program::file(path);
    let ran = crate::ctx::program(wrangler, ["--version"], &[SYSTEM, NETWORK], half_a_minute)
        .variable("PATH", std::env::join_paths(dirs).ok()?)
        .variable("WRANGLER_SEND_METRICS", "false")
        .run()
        .ok()?;
    version_in(&ran.out.text())
}

/// What the stack hands the Workers: its addresses and its keys. The keys and tokens are
/// [`Secret`](azlin_proto::Secret)s: `Debug` shows none of them (ARCH27 RF10).
#[derive(Debug, Clone, Default)]
pub struct Inputs {
    /// The control plane's database, over HTTP.
    pub control_url: String,
    /// The token Worker's read-write token for it.
    pub control_token: azlin_proto::Secret<String>,
    /// The watcher's token for it: its own tables only (C41).
    pub watcher_token: azlin_proto::Secret<String>,
    /// The token server's own address (its pages and webhooks name it).
    pub token_url: String,
    pub token_master: azlin_proto::Secret<String>,
    /// The blind-RSA issuer keys per tier and year (JSON).
    pub issuer_keys: azlin_proto::Secret<String>,
    pub issuer_year: i64,
    /// The dev provider's webhook secret (x-provider-signature).
    pub webhook_secret: azlin_proto::Secret<String>,
    /// Cash by post: the codes' key and the placeholder address (JSON).
    pub cash: Option<(azlin_proto::Secret<String>, String)>,
    /// The nodes' certificates: the ACME account key and the challenge zone's token.
    pub acme: Option<(azlin_proto::Secret<String>, azlin_proto::Secret<String>)>,
    /// The payment sandbox's own keys (its `/_dev/keys`); none: no sandbox.
    pub sandbox_keys: Option<Value>,
    /// The test webhook the watcher pages.
    pub hook_url: String,
    /// The apps' database and AzMeet's token for it.
    pub apps_db_url: String,
    pub apps_db_token: azlin_proto::Secret<String>,
}

/// A `.dev.vars` line with a literal value: single quotes, so JSON and keys pass as they are.
fn dotenv(out: &mut String, name: &str, value: &str) -> Result<(), String> {
    if value.contains('\'') {
        return Err(format!(
            "{name}: a value with a single quote cannot go into .dev.vars"
        ));
    }
    out.push_str(&format!("{name}='{value}'\n"));
    Ok(())
}

/// A provider of the sandbox's keys as a Worker's names say it: `fake-stripe` is `FAKE_STRIPE`.
fn provider_name(id: &str) -> String {
    id.to_ascii_uppercase().replace('-', "_")
}

/// The sandbox's providers, sorted by id.
fn providers(keys: Option<&Value>) -> Vec<(String, Value)> {
    let mut v: Vec<(String, Value)> = keys
        .and_then(|k| k.get("providers"))
        .and_then(Value::as_object)
        .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
        .unwrap_or_default();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

/// The text of `w`'s `.dev.vars`: its secrets.
///
/// # Errors
/// A value that cannot go into the file (a single quote), by its name.
pub fn dev_vars(w: Worker, i: &Inputs) -> Result<String, String> {
    let mut out = String::new();
    match w {
        Worker::Token => {
            dotenv(&mut out, "CONTROL_URL", &i.control_url)?;
            dotenv(&mut out, "CONTROL_TOKEN", i.control_token.expose())?;
            dotenv(&mut out, "TOKEN_MASTER", i.token_master.expose().trim())?;
            dotenv(&mut out, "ISSUER_KEYS", i.issuer_keys.expose().trim())?;
            dotenv(&mut out, "WEBHOOK_SECRET", i.webhook_secret.expose().trim())?;
            if let Some((key, mail_to)) = &i.cash {
                dotenv(&mut out, "CASH_KEY", key.expose().trim())?;
                dotenv(&mut out, "CASH_MAIL_TO", mail_to.trim())?;
            }
            for (id, k) in providers(i.sandbox_keys.as_ref()) {
                let name = provider_name(&id);
                for (what, key) in [
                    ("SECRET_KEY", "secret_key"),
                    ("WEBHOOK_SECRET", "webhook_secret"),
                    ("LOGIN", "login"),
                    ("TRANS_KEY", "trans_key"),
                    ("JWS_KEY", "jws_key"),
                ] {
                    if let Some(v) = k.get(key).and_then(Value::as_str).filter(|v| !v.is_empty()) {
                        dotenv(&mut out, &format!("PROVIDER_{name}_{what}"), v)?;
                    }
                }
            }
            if let Some((account, zone)) = &i.acme {
                dotenv(&mut out, "ACME_ACCOUNT_KEY", account.expose().trim())?;
                dotenv(&mut out, "CHALLENGE_ZONE_TOKEN", zone.expose().trim())?;
            }
        }
        Worker::Watcher => {
            let hook = i.hook_url.trim_end_matches('/');
            dotenv(&mut out, "CONTROL_URL", &i.control_url)?;
            dotenv(&mut out, "CONTROL_TOKEN", i.watcher_token.expose())?;
            dotenv(
                &mut out,
                "DISCORD_WEBHOOK",
                &format!("{hook}/discord/local"),
            )?;
            // the second channel gets every notice, so a test sees both
            dotenv(&mut out, "ALERT_WEBHOOK", &format!("{hook}/hook/local"))?;
            dotenv(&mut out, "ALERT_SECOND", "always")?;
            dotenv(&mut out, "HEALTHCHECKS_PING", &format!("{hook}/ping/local"))?;
        }
        Worker::Meet => {
            dotenv(&mut out, "LIBSQL_URL", &i.apps_db_url)?;
            dotenv(&mut out, "LIBSQL_AUTH_TOKEN", i.apps_db_token.expose())?;
        }
    }
    Ok(out)
}

/// `w`'s settings (`--var NAME:VALUE`).
pub fn worker_vars(w: Worker, i: &Inputs) -> Vec<(String, String)> {
    let var = |n: &str, v: &str| (n.to_string(), v.to_string());
    match w {
        Worker::Token => {
            let mut v = vec![
                var("BASE_URL", &i.token_url),
                var("DEV", "1"),
                var("LONG_LIVED", "0"),
                var("ISSUER_YEAR", &i.issuer_year.to_string()),
            ];
            let ps = providers(i.sandbox_keys.as_ref());
            if !ps.is_empty() {
                let list: Vec<String> = ps.iter().map(|(id, _)| format!("{id}:test")).collect();
                v.push(var("PROVIDERS", &list.join(",")));
            }
            for (id, k) in &ps {
                let name = provider_name(id);
                let text = |key: &str| k.get(key).and_then(Value::as_str).filter(|s| !s.is_empty());
                if let Some(api) = text("api") {
                    v.push(var(&format!("PROVIDER_{name}_API"), api));
                }
                if let Some(p) = text("publishable_key") {
                    v.push(var(&format!("PROVIDER_{name}_PUBLIC"), p));
                }
                if let Some(p) = text("fields_page") {
                    v.push(var(&format!("PROVIDER_{name}_FIELDS_PAGE"), p));
                }
                // a provider by contract offers only the methods named (dLocal, EBANX)
                let methods: Vec<&str> = k
                    .get("methods")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_str).collect())
                    .unwrap_or_default();
                if !methods.is_empty() {
                    v.push(var(&format!("PROVIDER_{name}_METHODS"), &methods.join(",")));
                }
                for (what, key) in [
                    ("JWS_KID", "jws_kid"),
                    ("NOTIFY_KEY", "notify_key"),
                    ("NOTIFY_FINGERPRINT", "notify_fingerprint"),
                ] {
                    if let Some(x) = text(key) {
                        v.push(var(&format!("PROVIDER_{name}_{what}"), x));
                    }
                }
            }
            v
        }
        Worker::Watcher => vec![var("DOWN_SECS", &WATCHER_DOWN_SECS.to_string())],
        Worker::Meet => vec![var("DOWNLOAD_URL", MEET_DOWNLOAD_URL)],
    }
}

/// `wrangler dev`'s arguments after the runner's words: the Worker on `port` of this computer,
/// its local state in `persist`, its scheduled handler reachable, its settings.
pub fn worker_args(port: u16, persist: &Path, vars: &[(String, String)]) -> Vec<String> {
    let mut a: Vec<String> = [
        "--ip",
        "127.0.0.1",
        "--port",
        &port.to_string(),
        "--persist-to",
        &persist.display().to_string(),
        "--test-scheduled",
        "--log-level",
        "info",
    ]
    .iter()
    .map(|s| (*s).to_string())
    .collect();
    for (n, v) in vars {
        a.push("--var".to_string());
        a.push(format!("{n}:{v}"));
    }
    a
}

/// Starts `w` from the checkout `checkout` on `port` as a process of the state folder `dir`: its
/// `.dev.vars` written, its local state in `dir/stack/workers/<name>`, wrangler with `path` as
/// its PATH (node must be on it: wrangler is a Node.js program).
///
/// # Errors
/// No wrangler.toml where the Worker should be, a secret that cannot go into the file, the
/// process does not start.
pub fn start(
    dir: &Path,
    w: Worker,
    runner: &Runner,
    checkout: &Path,
    port: u16,
    i: &Inputs,
    path: &OsString,
) -> anyhow::Result<()> {
    let wdir = w.dir(checkout);
    anyhow::ensure!(
        super::look::file(&wdir.join("wrangler.toml"))?,
        "the {} Worker is not in {} (no wrangler.toml)",
        w.name(),
        wdir.display()
    );
    let vars = dev_vars(w, i).map_err(anyhow::Error::msg)?;
    super::config::write_private(&wdir.join(".dev.vars"), vars.as_bytes())?;
    let persist = dir.join("stack").join("workers").join(w.name());
    std::fs::create_dir_all(&persist)?;
    let (program, lead) = runner.words();
    let mut cmd = crate::ctx::command(&program);
    cmd.args(lead)
        .args(worker_args(port, &persist, &worker_vars(w, i)))
        .current_dir(&wdir)
        .env("PATH", path)
        // no telemetry to Cloudflare from a local run
        .env("WRANGLER_SEND_METRICS", "false");
    super::dev::spawn_group(dir, w.process(), cmd)
}

/// Stops `w` with the workerd it started, and removes its `.dev.vars` (its secrets) from the
/// checkout `checkout`, when there is one.
pub fn stop(dir: &Path, w: Worker, checkout: Option<&Path>) {
    super::dev::stop_group(dir, w.process());
    if let Some(c) = checkout {
        let _ = std::fs::remove_file(w.dir(c).join(".dev.vars"));
    }
}

#[cfg(test)]
#[path = "devworkers_tests.rs"]
mod tests;
