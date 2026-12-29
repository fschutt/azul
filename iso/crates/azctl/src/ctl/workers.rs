//! The cloud services, deployed from azctl itself through Cloudflare's API: the token server and
//! the watcher (their Workers under `iso/azworker/`). A window shows each one's state (deployed
//! or not, which build, which of its secrets are stored and which Cloudflare holds), sends it its
//! secrets from the secrets store, and uploads its build with its settings, its schedule and its
//! address, so nobody needs a terminal or Cloudflare's own tool.
//!
//! A Worker's settings start from its `wrangler.toml` (the environment's section, built into azctl
//! so no checkout is needed), and the environment's own Worker settings in azctl's configuration
//! override them
//! (`envs.<env>.worker_vars`): the challenge zone of the certificates, the payment providers, a
//! domain of the operator's own. The token server's `MAP_ROOT`, when nothing sets it, is the
//! root key that this computer's map key names: without it a production token server sells nothing.
//!
//! Secrets never pass through anything that prints: a dry run lists their names and sizes, a
//! real run sends each one as its own request body and keeps no copy.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::command_spec::Admitted;
use super::config::CtlConfig;
use super::keychain::Read;
use super::out::{self, Action};
use super::providers::{cloudflare, Api};
use super::secrets;

/// A Worker azctl deploys.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Worker {
    /// The token server: access, payments, the servers' certificates and tokens.
    TokenServer,
    /// The watcher: the alerts and the dead man's switch.
    Watcher,
}

impl Worker {
    pub const ALL: [Worker; 2] = [Worker::TokenServer, Worker::Watcher];

    /// Its name in the secrets store and in a window's words (`token-server`, `watcher`).
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Worker::TokenServer => "token-server",
            Worker::Watcher => "watcher",
        }
    }

    /// The Worker `name` names, either way it is written.
    #[must_use]
    pub fn parse(name: &str) -> Option<Worker> {
        match name.trim() {
            "token-server" | "token" => Some(Worker::TokenServer),
            "watcher" => Some(Worker::Watcher),
            _ => None,
        }
    }

    /// Its folder under `iso/azworker/`.
    #[must_use]
    pub fn folder(self) -> &'static str {
        match self {
            Worker::TokenServer => "token",
            Worker::Watcher => "watcher",
        }
    }

    /// The secrets store's file and keys it is sent.
    #[must_use]
    pub fn target(self) -> secrets::PushTarget {
        match self {
            Worker::TokenServer => secrets::PushTarget {
                file: "token-server",
                secrets: secrets::TOKEN_SERVER_SECRETS,
                worker: "token",
            },
            Worker::Watcher => secrets::PushTarget {
                file: super::alerts::WATCHER_FILE,
                secrets: secrets::WATCHER_SECRETS,
                worker: "watcher",
            },
        }
    }
}

/// What a Worker is deployed as in one environment.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkerConfig {
    /// The script's name at Cloudflare (`azlin-token-trial`).
    pub script: String,
    /// The module the Worker starts from, relative to the build folder (`worker/shim.mjs`).
    pub main_module: String,
    pub compatibility_date: String,
    /// Its plain settings (never a secret).
    pub vars: BTreeMap<String, String>,
    /// When its scheduled work runs.
    pub crons: Vec<String>,
    /// The addresses it answers at (custom domains).
    pub domains: Vec<String>,
    /// `wrangler.toml` has a section of this environment: without one its settings are the
    /// top-level ones, which name another environment's script (live's), so nothing is deployed.
    pub own_section: bool,
    /// Its rate-limiting bindings (`[[ratelimits]]`, the environment's own: wrangler does not
    /// inherit them).
    pub rate_limits: Vec<RateLimit>,
}

/// One rate-limiting binding of a Worker (M03): Cloudflare counts `limit` requests per `period`
/// seconds and key in the namespace `namespace_id`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RateLimit {
    pub name: String,
    pub namespace_id: String,
    pub limit: u64,
    pub period: u64,
}

/// The token server's rate-limiting bindings (`azlin_token::limits::Class::binding`): a live
/// deploy without both is refused, since the isolates' own limits alone are per isolate.
pub const TOKEN_RATE_LIMITS: [&str; 2] = ["RATE_STRICT", "RATE_GRANT"];

/// The settings of `worker` for `env` as its `wrangler.toml` text says (the environment's
/// section over the top-level one, as wrangler reads it).
///
/// # Errors
/// A file that does not read as TOML.
pub fn wrangler_config(text: &str, env: &str) -> anyhow::Result<WorkerConfig> {
    let doc: toml::Table = toml::from_str(text)?;
    let section = doc
        .get("env")
        .and_then(|e| e.get(env))
        .and_then(|e| e.as_table());
    let get = |key: &str| section.and_then(|s| s.get(key)).or_else(|| doc.get(key));
    let text_of = |key: &str| {
        get(key)
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string()
    };
    let vars = get("vars")
        .and_then(|v| v.as_table())
        .map(|t| {
            t.iter()
                .map(|(k, v)| {
                    (
                        k.clone(),
                        v.as_str().map_or_else(|| v.to_string(), str::to_string),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    let crons = doc
        .get("triggers")
        .and_then(|t| t.get("crons"))
        .and_then(|c| c.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|c| c.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let domains = section
        .and_then(|s| s.get("routes"))
        .and_then(|r| r.as_array())
        .map(|a| {
            a.iter()
                .filter(|r| r.get("custom_domain").and_then(|c| c.as_bool()) == Some(true))
                .filter_map(|r| {
                    r.get("pattern")
                        .and_then(|p| p.as_str())
                        .map(str::to_string)
                })
                .collect()
        })
        .unwrap_or_default();
    // the environment's own only, as wrangler reads them (they are not inherited)
    let rate_limits = section
        .map_or_else(|| doc.get("ratelimits"), |s| s.get("ratelimits"))
        .and_then(|r| r.as_array())
        .map(|a| {
            a.iter()
                .map(|r| {
                    let text = |k: &str| r.get(k).and_then(|v| v.as_str()).unwrap_or_default();
                    let number = |k: &str| {
                        r.get("simple")
                            .and_then(|s| s.get(k))
                            .and_then(toml::Value::as_integer)
                            .and_then(|n| u64::try_from(n).ok())
                            .unwrap_or_default()
                    };
                    RateLimit {
                        name: text("name").to_string(),
                        namespace_id: text("namespace_id").to_string(),
                        limit: number("limit"),
                        period: number("period"),
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(WorkerConfig {
        own_section: section.is_some(),
        rate_limits,
        script: text_of("name"),
        main_module: text_of("main").trim_start_matches("build/").to_string(),
        compatibility_date: text_of("compatibility_date"),
        vars,
        crons,
        domains,
    })
}

/// The key of the environment's Worker settings that names a domain of the operator's own, in
/// place of the one `wrangler.toml` names.
pub const DOMAIN_KEY: &str = "domain";

/// `base` with the environment's own Worker settings over it: an upper-case name is a setting
/// of the Worker, [`DOMAIN_KEY`] the address it answers at.
#[must_use]
pub fn with_overrides(
    mut base: WorkerConfig,
    overrides: &BTreeMap<String, String>,
) -> WorkerConfig {
    for (k, v) in overrides {
        if k == DOMAIN_KEY {
            let d = v.trim().trim_end_matches('.').to_ascii_lowercase();
            base.domains = if d.is_empty() { Vec::new() } else { vec![d] };
        } else if is_var_name(k) {
            base.vars.insert(k.clone(), v.clone());
        }
    }
    base
}

/// Whether `name` may name a Worker's setting (`CHALLENGE_ZONE`).
#[must_use]
pub fn is_var_name(name: &str) -> bool {
    !name.is_empty()
        && name.starts_with(|c: char| c.is_ascii_uppercase())
        && name
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

/// The settings of `worker` in `env`, for a change: refused for an environment `wrangler.toml`
/// has no section of, whose script would be another environment's.
fn config_for_change(cfg: &CtlConfig, env: &str, worker: Worker) -> anyhow::Result<WorkerConfig> {
    let c = config_of(cfg, env, worker)?;
    if !c.own_section {
        return Err(out::err(
            out::NOT_CONFIGURED,
            format!("the {} has no settings for the environment {env} (a section of its own in its wrangler settings)", worker.name()),
        ));
    }
    Ok(c)
}

/// A Worker's `wrangler.toml` as this azctl was built with it (the secrets push's own).
#[must_use]
pub fn wrangler_text(worker: Worker) -> &'static str {
    super::secrets::wrangler_text(worker.folder()).unwrap_or_default()
}

/// The settings of `worker` in `env`: its `wrangler.toml`, the environment's own settings over
/// them.
///
/// # Errors
/// A file that does not read as TOML (a build of azctl with a broken one).
pub fn config_of(cfg: &CtlConfig, env: &str, worker: Worker) -> anyhow::Result<WorkerConfig> {
    let base = wrangler_config(wrangler_text(worker), env)?;
    Ok(with_overrides(
        base,
        &cfg.env_config(env).worker_settings(worker.name()),
    ))
}

/// The value of the token server's `DRIVE_MAC_REQUIRED` that `golive worker deploy` sends for `env` - the built-in settings with the
/// environment's own (`envs.<env>.worker_vars.token-server`) over them - as the text it is; none where this environment deploys no token
/// server of its own (`wrangler.toml` has no section for it: the local stack's native server holds its flag in its `token.json`). What a
/// drive row's MAC is read against beside the knob's row ([`super::control::Ctl::drive_macs`], X-DELTA-MONEY11-4).
///
/// # Errors
/// A file that does not read as TOML (a build of azctl with a broken one).
pub fn deployed_drive_mac_setting(cfg: &CtlConfig, env: &str) -> anyhow::Result<Option<String>> {
    let c = config_of(cfg, env, Worker::TokenServer)?;
    Ok(c.own_section
        .then(|| c.vars.get(azlin_token::DRIVE_MAC_REQUIRED_VAR).cloned())
        .flatten())
}

/// Where its build lands in a checkout of the source (`worker-build`'s output folder), when
/// AzCtl runs from one; elsewhere the operator picks the folder of a build.
#[expect(
    clippy::disallowed_methods,
    reason = "ARCH30-3 B the operator picks: no default build folder is asked for, and a bundle is never made from a folder that cannot be looked at (bundle_modules)"
)]
pub fn default_bundle(worker: Worker) -> Option<PathBuf> {
    super::build::iso_dir()
        .ok()
        .map(|d| d.join("azworker").join(worker.folder()).join("build"))
        .filter(|d| d.is_dir())
}

// ---- the build -----------------------------------------------------------------------------------------

/// One file of a Worker's build as Cloudflare takes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Module {
    /// Its name relative to the build folder (`worker/shim.mjs`, `index_bg.wasm`): the imports
    /// between the modules name each other this way.
    pub name: String,
    pub content_type: &'static str,
    pub bytes: Vec<u8>,
}

/// The content type of a build's file by its name; none for a file the Worker does not load.
#[must_use]
pub fn module_type(name: &str) -> Option<&'static str> {
    let ext = Path::new(name).extension()?.to_str()?;
    match ext {
        "mjs" | "js" => Some("application/javascript+module"),
        "wasm" => Some("application/wasm"),
        _ => None,
    }
}

/// Every module under `dir`, sorted by name.
///
/// # Errors
/// A folder that does not read, or none holding `main_module`.
pub fn bundle_modules(dir: &Path, main_module: &str) -> anyhow::Result<Vec<Module>> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).map_err(|e| anyhow::anyhow!("{}: {e}", d.display()))? {
            let path = e?.path();
            // a folder that cannot be looked at is an error, not a file that is no module: the bundle would
            // go to Cloudflare without what is in it (ARCH30-3)
            if super::look::dir(&path)? {
                stack.push(path);
                continue;
            }
            let Ok(rel) = path.strip_prefix(dir) else {
                continue;
            };
            let name = rel.to_string_lossy().replace('\\', "/");
            if let Some(content_type) = module_type(&name) {
                out.push(Module {
                    bytes: std::fs::read(&path)?,
                    name,
                    content_type,
                });
            }
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    anyhow::ensure!(
        out.iter().any(|m| m.name == main_module),
        "{} holds no {main_module}: not a build of this Worker",
        dir.display()
    );
    Ok(out)
}

/// A short fingerprint of a build: what the Worker carries as its `AZLIN_BUILD` setting, so the
/// state can tell the deployed build from the one on this computer.
#[must_use]
pub fn build_id(modules: &[Module]) -> String {
    let mut h = blake3::Hasher::new();
    for m in modules {
        h.update(m.name.as_bytes());
        h.update(&(m.bytes.len() as u64).to_le_bytes());
        h.update(&m.bytes);
    }
    h.finalize().to_hex()[..12].to_string()
}

/// The setting a deployed Worker names its build in.
pub const BUILD_VAR: &str = "AZLIN_BUILD";

/// The upload's metadata: the main module, the date, every setting as plain text (and the build's
/// fingerprint), the secrets Cloudflare holds kept as they are.
#[must_use]
pub fn metadata(c: &WorkerConfig, build: &str) -> Value {
    let mut bindings: Vec<Value> = c
        .vars
        .iter()
        .filter(|(k, _)| k.as_str() != BUILD_VAR)
        .map(|(k, v)| json!({ "type": "plain_text", "name": k, "text": v }))
        .collect();
    bindings.push(json!({ "type": "plain_text", "name": BUILD_VAR, "text": build }));
    for r in &c.rate_limits {
        bindings.push(json!({
            "type": "ratelimit", "name": r.name, "namespace_id": r.namespace_id,
            "simple": { "limit": r.limit, "period": r.period },
        }));
    }
    json!({
        "main_module": c.main_module,
        "compatibility_date": c.compatibility_date,
        "bindings": bindings,
        "keep_bindings": ["secret_text", "secret_key"],
    })
}

/// The upload's body: the metadata part, then each module as a file part, between `boundary`s.
#[must_use]
pub fn multipart(boundary: &str, metadata: &Value, modules: &[Module]) -> Vec<u8> {
    let mut b = Vec::new();
    let mut part = |name: &str, filename: Option<&str>, content_type: &str, body: &[u8]| {
        b.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        let disposition = match filename {
            Some(f) => {
                format!("Content-Disposition: form-data; name=\"{name}\"; filename=\"{f}\"\r\n")
            }
            None => format!("Content-Disposition: form-data; name=\"{name}\"\r\n"),
        };
        b.extend_from_slice(disposition.as_bytes());
        b.extend_from_slice(format!("Content-Type: {content_type}\r\n\r\n").as_bytes());
        b.extend_from_slice(body);
        b.extend_from_slice(b"\r\n");
    };
    part(
        "metadata",
        None,
        "application/json",
        metadata.to_string().as_bytes(),
    );
    for m in modules {
        part(&m.name, Some(&m.name), m.content_type, &m.bytes);
    }
    b.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    b
}

// ---- the state -------------------------------------------------------------------------------------------

/// One secret of a Worker: stored in the secrets store, held by Cloudflare.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SecretRow {
    /// Its key in the secrets store's file (`webhook_secret`).
    pub key: String,
    /// The Worker's name for it (`WEBHOOK_SECRET`).
    pub var: String,
    pub stored: bool,
    /// None: Cloudflare could not be asked.
    pub at_cloudflare: Option<bool>,
}

/// One Worker's state.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkerState {
    pub worker: Option<Worker>,
    pub script: String,
    /// None: Cloudflare could not be asked.
    pub deployed: Option<bool>,
    /// When Cloudflare last took an upload of it (its own words for the time).
    pub modified_on: Option<String>,
    /// The build the deployed Worker names, and the one on this computer.
    pub deployed_build: Option<String>,
    pub local_build: Option<String>,
    /// Where the build on this computer is.
    pub bundle: Option<String>,
    pub secrets: Vec<SecretRow>,
    /// Its settings as the next upload sends them.
    pub vars: BTreeMap<String, String>,
    pub domains: Vec<String>,
    /// Why something could not be read.
    pub problem: Option<String>,
}

/// The cloud services of an environment.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkersDoc {
    pub env: String,
    /// The local environment runs its own token server and watcher: nothing is deployed.
    pub local: bool,
    /// Cloudflare's token and account id are in the secrets store.
    pub cloudflare: bool,
    pub workers: Vec<WorkerState>,
}

impl WorkersDoc {
    /// The Worker's state, if it is listed.
    #[must_use]
    pub fn worker(&self, w: Worker) -> Option<&WorkerState> {
        self.workers.iter().find(|s| s.worker == Some(w))
    }
}

/// The plain text of the secrets store's file `<env>/<file>.yaml`, opened once: [`Read::Absent`]
/// when there is no store or no such file; [`Read::Failed`] when the file is there and did not open
/// (the store, the read, the identity, the decryption). Not stored and not read are two states
/// (C6-20: `cash_key` made a new key where the stored one only failed to decrypt).
pub(super) fn stored_file(cfg: &CtlConfig, env: &str, file: &str) -> Read<String> {
    let repo = match secrets::repo(cfg, false) {
        Ok(r) => r,
        // no secrets store is set up at all: nothing is stored in it
        Err(e) if out::kind_of(&e) == out::NOT_CONFIGURED => return Read::Absent,
        Err(e) => return Read::Failed(format!("{e:#}")),
    };
    let path = repo.join(env).join(format!("{file}.yaml.age"));
    let data = match std::fs::read(&path) {
        Ok(d) => d,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Read::Absent,
        Err(e) => return Read::Failed(format!("{}: {e}", path.display())),
    };
    match secrets::decrypt(&data) {
        Ok(p) => Read::Found(String::from_utf8_lossy(&p).to_string()),
        Err(e) => Read::Failed(format!("{}: {e:#}", path.display())),
    }
}

/// The text of a stored file that was read; none for one that is not there and for one that could
/// not be read (the caller shows [`Read::failure`] beside it).
pub(super) fn stored_text(r: &Read<String>) -> Option<&str> {
    match r {
        Read::Found(t) => Some(t.as_str()),
        Read::Absent | Read::Failed(_) => None,
    }
}

/// Adds `msg` to the problem a row or a page already has.
pub(super) fn add_problem(slot: &mut Option<String>, msg: String) {
    *slot = Some(match slot.take() {
        Some(p) => format!("{p}; {msg}"),
        None => msg,
    });
}

/// The secret rows of `worker`: which keys the stored file has a value for, which names
/// Cloudflare holds (`None`: not asked).
#[must_use]
pub fn secret_rows(
    worker: Worker,
    stored: Option<&str>,
    at_cloudflare: Option<&[String]>,
) -> Vec<SecretRow> {
    worker
        .target()
        .secrets
        .iter()
        .map(|&(key, var)| SecretRow {
            key: key.to_string(),
            var: var.to_string(),
            stored: stored
                .and_then(|t| secrets::yaml_get(t, key))
                .is_some_and(|v| !v.trim().is_empty()),
            at_cloudflare: at_cloudflare.map(|names| names.iter().any(|n| n == var)),
        })
        .collect()
}

/// Cloudflare's account id for `env`.
fn account(cfg: &CtlConfig, env: &str) -> Option<String> {
    secrets::provider(cfg, env, "cloudflare", "account_id").filter(|a| !a.trim().is_empty())
}

/// The `result` of a Cloudflare answer.
fn result(v: &Value) -> &Value {
    v.get("result").unwrap_or(v)
}

/// The cloud services' state in `env`. Changes nothing; a part that cannot be read says why.
pub async fn status(cfg: &CtlConfig, env: &str) -> WorkersDoc {
    let mut doc = WorkersDoc {
        env: env.to_string(),
        local: super::env::Env::of(env).is_dev(),
        ..WorkersDoc::default()
    };
    if doc.local {
        return doc;
    }
    let acct = account(cfg, env);
    doc.cloudflare = acct.is_some()
        && secrets::provider(cfg, env, "cloudflare", "token").is_some_and(|t| !t.trim().is_empty());
    let api = Api::new(cfg.clone(), env.to_string(), false);
    let listed: Option<Vec<Value>> = match (&acct, doc.cloudflare) {
        (Some(a), true) => api
            .call(
                &cloudflare(),
                "GET",
                &format!("/accounts/{a}/workers/scripts"),
                None,
            )
            .await
            .ok()
            .and_then(|v| result(&v).as_array().cloned()),
        _ => None,
    };
    for w in Worker::ALL {
        let mut s = WorkerState {
            worker: Some(w),
            ..WorkerState::default()
        };
        match config_of(cfg, env, w) {
            Ok(c) if !c.own_section => {
                s.problem = Some(format!(
                    "no settings for the environment {env}: nothing is deployed for it"
                ));
            }
            Ok(c) => {
                s.script = c.script.clone();
                s.vars = c.vars.clone();
                s.domains = c.domains.clone();
                if let Some(dir) = default_bundle(w) {
                    s.bundle = Some(dir.display().to_string());
                    s.local_build = bundle_modules(&dir, &c.main_module)
                        .ok()
                        .map(|m| build_id(&m));
                }
            }
            Err(e) => s.problem = Some(format!("{e:#}")),
        }
        let stored = stored_file(cfg, env, w.target().file);
        let mut at_cf: Option<Vec<String>> = None;
        if let (Some(list), Some(a)) = (&listed, &acct) {
            let row = list
                .iter()
                .find(|r| r.get("id").and_then(Value::as_str) == Some(s.script.as_str()));
            s.deployed = Some(row.is_some());
            s.modified_on = row
                .and_then(|r| r.get("modified_on"))
                .and_then(Value::as_str)
                .map(str::to_string);
            if row.is_some() {
                let base = format!("/accounts/{a}/workers/scripts/{}", s.script);
                at_cf = api
                    .call(&cloudflare(), "GET", &format!("{base}/secrets"), None)
                    .await
                    .ok()
                    .and_then(|v| result(&v).as_array().cloned())
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| {
                                x.get("name").and_then(Value::as_str).map(str::to_string)
                            })
                            .collect()
                    });
                s.deployed_build = api
                    .call(&cloudflare(), "GET", &format!("{base}/settings"), None)
                    .await
                    .ok()
                    .and_then(|v| deployed_build(result(&v)));
            }
        } else if doc.cloudflare && s.problem.is_none() {
            s.problem = Some("Cloudflare did not list the Workers".to_string());
        }
        // a stored file that did not open is no file with nothing in it: its rows say not stored
        // only because nothing was read, and the row says so
        if let Some(why) = stored.failure() {
            add_problem(
                &mut s.problem,
                format!("the stored secrets of {env} could not be read: {why}"),
            );
        }
        s.secrets = secret_rows(w, stored_text(&stored), at_cf.as_deref());
        doc.workers.push(s);
    }
    doc
}

/// The build a deployed Worker's settings name.
#[must_use]
pub fn deployed_build(settings: &Value) -> Option<String> {
    settings
        .get("bindings")?
        .as_array()?
        .iter()
        .find(|b| b.get("name").and_then(Value::as_str) == Some(BUILD_VAR))
        .and_then(|b| b.get("text").and_then(Value::as_str))
        .map(str::to_string)
}

// ---- the changes --------------------------------------------------------------------------------------------

/// What a change needs from the secrets store: Cloudflare's account id (the token comes with
/// each call).
fn need_account(cfg: &CtlConfig, env: &str) -> anyhow::Result<String> {
    if super::env::Env::of(env).is_dev() {
        return Err(out::err(
            out::REFUSED,
            "the local environment runs its own token server and watcher: nothing to deploy",
        ));
    }
    account(cfg, env).ok_or_else(|| {
        out::err(
            out::NOT_CONFIGURED,
            format!(
                "Cloudflare's account id is not in the secrets store ({env}/cloudflare.account_id)"
            ),
        )
    })
}

/// Sends `worker` every secret the secrets store holds for it ([`secrets::push`], the CLI's
/// `secrets push`: one request each, never printed); the plan names them, never a value, and is
/// refused before the Worker's first deploy (Cloudflare keeps secrets only for a script it has).
pub async fn push_secrets(
    _admitted: &Admitted,
    cfg: &CtlConfig,
    env: &str,
    worker: Worker,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let acct = need_account(cfg, env)?;
    let c = config_for_change(cfg, env, worker)?;
    let stored = stored_file(cfg, env, worker.target().file);
    if let Some(why) = stored.failure() {
        return Err(out::err(
            out::FAILED,
            format!("the stored secrets of {env} could not be read ({why}): nothing was sent"),
        ));
    }
    let rows = secret_rows(worker, stored_text(&stored), None);
    let mut a = Action::new(
        "golive worker push",
        dry_run,
        format!("send {} its secrets from the secrets store", c.script),
    );
    for r in rows.iter().filter(|r| r.stored) {
        a.steps.push(format!("send {}", r.var));
    }
    let missing: Vec<&str> = rows
        .iter()
        .filter(|r| !r.stored)
        .map(|r| r.var.as_str())
        .collect();
    if !missing.is_empty() {
        a.warnings
            .push(format!("not stored, not sent: {}", missing.join(", ")));
    }
    let api = Api::new(cfg.clone(), env.to_string(), false);
    let listed = api
        .call(
            &cloudflare(),
            "GET",
            &format!("/accounts/{acct}/workers/scripts"),
            None,
        )
        .await
        .ok()
        .and_then(|v| result(&v).as_array().cloned());
    let exists = listed.map(|l| {
        l.iter()
            .any(|r| r.get("id").and_then(Value::as_str) == Some(c.script.as_str()))
    });
    if exists == Some(false) {
        return Err(out::err(
            out::REFUSED,
            format!(
                "{} is not deployed yet: deploy it first, then send its secrets",
                c.script
            ),
        ));
    }
    a.details = json!({ "worker": worker.name(), "script": c.script });
    if dry_run {
        return Ok(a);
    }
    anyhow::ensure!(
        !a.steps.is_empty(),
        "the secrets store holds no secret for {}",
        worker.name()
    );
    let pushed = secrets::push(cfg, env, worker.target(), false).await?;
    a.finish(json!({ "sent": a.steps.len() }));
    // a push that skipped a secret finished, but not whole: the same decision as `secrets push`
    Ok(if pushed.whole() { a } else { a.degraded() })
}

/// Uploads the build in `bundle` (else the checkout's own) as `worker` of `env` with its settings,
/// then its schedule and its addresses. The plan (`dry_run`) names the script, the build, the
/// settings and the addresses; nothing is sent.
pub async fn deploy(
    _admitted: &Admitted,
    cfg: &CtlConfig,
    env: &str,
    worker: Worker,
    bundle: Option<PathBuf>,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let acct = need_account(cfg, env)?;
    let mut c = config_for_change(cfg, env, worker)?;
    let dir = bundle.or_else(|| default_bundle(worker)).ok_or_else(|| {
        out::err(
            out::NOT_FOUND,
            format!(
                "no build of the {} on this computer: choose the folder of one",
                worker.name()
            ),
        )
    })?;
    // the token server's limits across isolates (M03): live is not deployed without them
    let missing = missing_rate_limits(worker, &c);
    if super::env::Env::of(env).is_live() && !missing.is_empty() {
        return Err(out::err(
            out::NOT_CONFIGURED,
            format!(
                "the {} has no rate-limiting binding {} for live ([[env.live.ratelimits]] in its wrangler settings)",
                worker.name(),
                missing.join(", ")
            ),
        ));
    }
    // the token server's MAC requirement (X-DELTA-MONEY11-2, D-MONEY11 point 3): live is not deployed without it on
    refuse_live_without_mac_requirement(env, worker, &c)?;
    let mac = mac_requirement_problem(worker, &c);
    let modules = bundle_modules(&dir, &c.main_module)?;
    let build = build_id(&modules);
    // the token server sells only what the operator's map key signed: the root key of this computer's map key, unless one is set
    if lacks_map_root(worker, &c) {
        if let Some(card) = super::map::own_card(env) {
            c.vars.insert(MAP_ROOT.to_string(), card.root.to_string());
        }
    }
    let mut a = Action::new(
        "golive worker deploy",
        dry_run,
        format!("upload build {build} as {}", c.script),
    );
    a.steps.push(format!(
        "upload {} files of {} as the Worker {}",
        modules.len(),
        dir.display(),
        c.script
    ));
    a.steps.push(format!(
        "with {} settings; the secrets Cloudflare holds stay",
        c.vars.len()
    ));
    if !c.crons.is_empty() {
        a.steps
            .push(format!("its schedule: {}", c.crons.join(", ")));
    }
    for d in &c.domains {
        a.steps.push(format!("it answers at {d}"));
    }
    if !missing.is_empty() {
        a.warnings.push(format!(
            "no rate-limiting binding {}: the limits are each isolate's only",
            missing.join(", ")
        ));
    }
    if let Some(why) = &mac {
        a.warnings
            .push(format!("the token server's MAC requirement: {why}"));
    }
    if lacks_map_root(worker, &c) {
        a.warnings.push(
            "no root key of the cluster map (MAP_ROOT): the token server sells nothing until it has one"
                .to_string(),
        );
    }
    a.details = json!({ "worker": worker.name(), "script": c.script, "build": build, "domains": c.domains });
    if dry_run {
        return Ok(a);
    }
    // ARCH27 C44 (M51): the database first. The Workers read the control database without the
    // schema check (an older one runs while a rollout moves through), so this build's Worker goes
    // up only once azctl brought an older database to this build's schema (or refused a newer
    // one: update first)
    let ctl = super::control::Ctl::connect(cfg, env)?;
    super::schema::gate(&ctl).await?;
    // one transport for the upload and the calls after it: the recordings, a stand-in or
    // Cloudflare (REVIEW28 C2-11), and what was done before a failure lists the upload too
    let api = Api::new(cfg.clone(), env.to_string(), false);
    upload(&api, &acct, &c, &modules, &build).await?;
    say!("{}: uploaded build {build}", c.script);
    let base = format!("/accounts/{acct}/workers/scripts/{}", c.script);
    let crons: Vec<Value> = c.crons.iter().map(|x| json!({ "cron": x })).collect();
    api.call(
        &cloudflare(),
        "PUT",
        &format!("{base}/schedules"),
        Some(Value::Array(crons)),
    )
    .await
    .map_err(|e| api.halfway(e, "deploy it again"))?;
    // only the custom domains answer, not a workers.dev address
    api.call(
        &cloudflare(),
        "POST",
        &format!("{base}/subdomain"),
        Some(json!({ "enabled": false })),
    )
    .await
    .map_err(|e| api.halfway(e, "deploy it again"))?;
    let zone = secrets::provider(cfg, env, "cloudflare", "zone_id");
    for d in &c.domains {
        let mut body = json!({ "environment": "production", "hostname": d, "service": c.script });
        if let Some(z) = &zone {
            body["zone_id"] = json!(z);
        }
        api.call(
            &cloudflare(),
            "PUT",
            &format!("/accounts/{acct}/workers/domains"),
            Some(body),
        )
        .await
        .map_err(|e| api.halfway(e, "deploy it again"))?;
        say!("{}: answers at {d}", c.script);
    }
    a.finish(json!({ "build": build, "script": c.script }));
    Ok(a)
}

/// The setting of the token server that names the operator's root key.
const MAP_ROOT: &str = "MAP_ROOT";

/// Whether `c` is the token server without a root key: it would sell nothing.
fn lacks_map_root(worker: Worker, c: &WorkerConfig) -> bool {
    worker == Worker::TokenServer && c.vars.get(MAP_ROOT).is_none_or(|v| v.trim().is_empty())
}

/// The token server's rate-limiting bindings `c` lacks (none for another Worker): a binding counts
/// with a limit and a period.
#[must_use]
pub fn missing_rate_limits(worker: Worker, c: &WorkerConfig) -> Vec<&'static str> {
    if worker != Worker::TokenServer {
        return Vec::new();
    }
    TOKEN_RATE_LIMITS
        .into_iter()
        .filter(|name| {
            !c.rate_limits.iter().any(|r| {
                r.name == *name && r.limit > 0 && r.period > 0 && !r.namespace_id.is_empty()
            })
        })
        .collect()
}

/// What keeps the token server's MAC requirement from being on in `c` (X-DELTA-MONEY11-2): its `DRIVE_MAC_REQUIRED` as the Worker would read
/// it ([`azlin_token::money_switch`]) is off, absent or mistyped - the last two never start a Worker. None for another Worker and for a token
/// server whose requirement is on. A live deploy without it is refused: the drive row's MAC is what keeps a lapsed drive held, and whoever can
/// write the control database plants a row without one (wrangler.toml ships `1` in every environment).
#[must_use]
pub fn mac_requirement_problem(worker: Worker, c: &WorkerConfig) -> Option<String> {
    if worker != Worker::TokenServer {
        return None;
    }
    let name = azlin_token::DRIVE_MAC_REQUIRED_VAR;
    match azlin_token::money_switch(name, c.vars.get(name).map(String::as_str)) {
        Ok(true) => None,
        Ok(false) => Some(format!(
            "{name} is off: a drive row without its MAC is believed again, so whoever can write the database keeps a lapsed drive writable"
        )),
        Err(why) => Some(why),
    }
}

/// The refusal of a live deploy of a token server whose MAC requirement is not on ([`mac_requirement_problem`]); nothing else is refused here,
/// and another environment is warned in the plan instead (X-DELTA-MONEY11-2, D-MONEY11 point 3).
fn refuse_live_without_mac_requirement(
    env: &str,
    worker: Worker,
    c: &WorkerConfig,
) -> anyhow::Result<()> {
    if !super::env::Env::of(env).is_live() {
        return Ok(());
    }
    match mac_requirement_problem(worker, c) {
        None => Ok(()),
        Some(why) => Err(out::err(
            out::NOT_CONFIGURED,
            format!(
                "the {} would go live without its MAC requirement: {why} (wrangler.toml ships 1; set it with `azctl config set envs.live.worker_vars.token-server.DRIVE_MAC_REQUIRED 1`)",
                worker.name()
            ),
        )),
    }
}

/// The script upload itself: a multipart PUT (the provider calls speak JSON only) through `api`,
/// so the transport the run was given decides where it goes and with what credentials.
async fn upload(
    api: &Api,
    acct: &str,
    c: &WorkerConfig,
    modules: &[Module],
    build: &str,
) -> anyhow::Result<()> {
    let path = format!("/accounts/{acct}/workers/scripts/{}", c.script);
    let boundary = format!("azctl-{build}");
    let body = multipart(&boundary, &metadata(c, build), modules);
    api.call_raw(
        &cloudflare(),
        "PUT",
        &path,
        &format!("multipart/form-data; boundary={boundary}"),
        body,
    )
    .await
    .map(|_| ())
    .map_err(|e| e.context(format!("the upload of {}", c.script)))
}

#[cfg(test)]
#[path = "workers_tests.rs"]
mod tests;
