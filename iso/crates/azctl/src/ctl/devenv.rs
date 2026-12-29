//! The local environment for the person testing apps against it (`azctl dev`,
//! iso/docs/AZCTL-JSON.md):
//!
//! - `dev up` / `dev down` answer with an action document: their progress goes to stderr line by
//!   line (the AzCtl GUI streams it), the result names the environment's endpoints, processes,
//!   pids and logs; `--dry-run` plans either, `dev down --wipe` asks first;
//! - `dev status --quick` is the GUI's status light: files and pids only, no node asked, and a
//!   stopped, starting or failed environment is a document too (`state`);
//! - `dev keys`: everything a client needs - the token server, the S3 endpoint (the load
//!   balancer) and each node, the relay, the control URL, the test drives;
//! - `dev drive create | delete`: development sign-ups at the local token server (no payment)
//!   with a long-lived S3 key for the bucket, kept in the dev state (`drives.json`);
//! - `dev use-local | use-default`: the shared Azlin config's `endpoints` (azul-appkit's
//!   `azlin_config.rs`: `profile`, `token`, `s3`, `relay`), so every Azlin app on this computer
//!   talks to the local environment, or back; a plan first, a backup of the file, nothing else
//!   touched;
//! - `dev open-azdrive`: AzDrive from the azul checkout's `target/release` with the local
//!   endpoints.
//!
//! Secrets (a drive's S3 secret, its drive token) appear in a document only with
//! `--show-secrets`; otherwise they read [`MASK`]. Everything in the dev state is throwaway.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::dev::{self, DevJson, DevStatusDoc};
use super::out::{self, Action};
use super::target::{Target, TargetKind, Targets};

/// What a hidden secret reads.
pub const MASK: &str = "********";

/// The region the token server names in a drive bundle.
pub const REGION: &str = "us-east-1";

/// The `endpoints` keys `dev use-local` writes (azul-appkit's `EndpointsSection`).
pub const LOCAL_KEYS: [&str; 4] = ["profile", "token", "s3", "relay"];

/// The key of the endpoints section in the shared config.
pub const ENDPOINTS: &str = "endpoints";

/// How long a test drive's S3 key lives.
pub const KEY_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(365 * 86_400);

/// `azctl dev drive ...`.
#[derive(clap::Subcommand, Debug)]
pub enum DriveCmd {
    /// A development sign-up at the local token server (no payment) and a long-lived S3 key for
    /// its bucket; `dev keys` lists the drive.
    Create {
        #[arg(long, default_value = "100GB")]
        tier: String,
        #[arg(long, default_value = "Test drive")]
        name: String,
        /// The S3 secret and the drive token in the answer (else masked).
        #[arg(long)]
        show_secrets: bool,
        #[arg(long)]
        dry_run: bool,
    },
    /// Revokes a test drive and its S3 key, deletes its bucket and forgets it.
    Delete {
        id: String,
        #[arg(long)]
        dry_run: bool,
    },
}

// ---- the start marker ---------------------------------------------------------------------------

/// What `dev up` leaves in the state dir while it runs, and after it failed (`up.json`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UpMarker {
    /// The azctl running `dev up`.
    pub pid: u32,
    pub started_at: i64,
    pub mode: String,
    pub layout: String,
    /// `starting` | `failed`.
    pub state: String,
    #[serde(default)]
    pub failure: Option<String>,
}

pub fn marker_path() -> PathBuf {
    dev::state_dir().join("up.json")
}

fn read_marker() -> Option<UpMarker> {
    serde_json::from_slice(&std::fs::read(marker_path()).ok()?).ok()
}

fn write_marker(m: &UpMarker) {
    let _ = std::fs::create_dir_all(dev::state_dir());
    if let Ok(bytes) = serde_json::to_vec_pretty(m) {
        let _ = std::fs::write(marker_path(), bytes);
    }
}

/// `dev up` begins: the status light says `starting` until it ends.
pub fn mark_starting(mode: &str, layout: &str) {
    write_marker(&UpMarker {
        pid: std::process::id(),
        started_at: azinit::util::now(),
        mode: mode.to_string(),
        layout: layout.to_string(),
        state: "starting".into(),
        failure: None,
    });
}

/// `dev up` ended: no marker when it worked, else `failed` and why.
pub fn mark_done(r: &anyhow::Result<()>) {
    match r {
        Ok(()) => clear_marker(),
        Err(e) => {
            let mut m = read_marker().unwrap_or_default();
            m.state = "failed".into();
            m.failure = Some(format!("{e:#}"));
            write_marker(&m);
        }
    }
}

pub fn clear_marker() {
    let _ = std::fs::remove_file(marker_path());
}

/// What the status light says of a `dev up` that ended before it was done.
pub const INTERRUPTED: &str =
    "the start was interrupted: azctl ended before the environment was up";

/// The state of an environment without `dev.json`: `stopped`, `starting` (a `dev up` runs) or
/// `failed` (the last one failed, or ended before it was done); the failure.
pub fn state_without_env(marker: Option<&UpMarker>, alive: bool) -> (&'static str, Option<String>) {
    match marker {
        None => ("stopped", None),
        Some(m) if m.state == "failed" => ("failed", m.failure.clone()),
        Some(_) if alive => ("starting", None),
        Some(_) => ("failed", Some(INTERRUPTED.into())),
    }
}

// ---- dev status --quick -------------------------------------------------------------------------

/// `dev status --quick`: the processes and their pids, no node asked; a stopped, starting or
/// failed environment answers too.
pub fn quick_status() -> DevStatusDoc {
    let apps = apps_config();
    let marker = read_marker();
    let mut doc = match dev::load_dev() {
        Ok(d) => {
            let (nodes, services) = dev::processes(&d);
            let mut doc = dev::status_doc(&d, nodes, services, true);
            if let Some(m) = marker.as_ref().filter(|m| m.state == "failed") {
                doc.failure = m.failure.clone();
            }
            doc
        }
        Err(_) => {
            let alive = marker
                .as_ref()
                .is_some_and(|m| dev::runs_since(m.pid, m.started_at));
            let (state, failure) = state_without_env(marker.as_ref(), alive);
            let mut doc = DevStatusDoc {
                state: state.to_string(),
                quick: true,
                state_dir: dev::state_dir().display().to_string(),
                failure,
                ..Default::default()
            };
            if let Some(m) = marker.as_ref().filter(|_| state == "starting") {
                doc.mode = m.mode.clone();
                doc.layout = m.layout.clone();
                doc.started_at = Some(m.started_at);
            }
            doc
        }
    };
    doc.apps_config = Some(apps);
    doc
}

// ---- dev up / dev down --------------------------------------------------------------------------

/// The text of an action of this module: its plan, or `line` once it ran.
pub fn action_text(a: &Action, line: impl FnOnce(&Action) -> String) -> String {
    out::run_text(a, line)
}

/// The text of an action once it ran: its summary and its result.
pub fn result_text(a: &Action) -> String {
    let result = serde_json::to_string_pretty(&a.result).unwrap_or_default();
    format!("{}\n{result}\n", a.summary)
}

/// The plan of `dev up` for `opts`: `already_up` when `dev.json` exists, `leftovers` the state dir
/// when a previous environment's data is in it (the start wipes it).
pub fn up_plan(
    opts: &dev::UpOpts,
    already_up: bool,
    leftovers: Option<&Path>,
) -> anyhow::Result<Action> {
    let (k, m, n, v1) = dev::block_layout(opts)?;
    let run = dev::starts(&super::localrun::settings().services, opts);
    let mode = if opts.processes { "processes" } else { "vms" };
    let summary = if v1 && n > 1 {
        format!("Start a local environment: {n} servers on the cluster map as {mode}")
    } else {
        format!("Start a local environment: block b1 ({k}+{m}) on {n} nodes as {mode}")
    };
    let mut a = Action::new("dev up", true, summary);
    let db = super::localrun::settings().db;
    a.steps.push(match db.engine() {
        crate::localcfg::DbEngine::Sqld => format!(
            "sqld on 127.0.0.1:{} (the control plane, standing in for Turso)",
            dev::port(dev::SQLD_PORT)
        ),
        crate::localcfg::DbEngine::Builtin => format!(
            "the control plane's database on 127.0.0.1:{} ({})",
            dev::port(dev::SQLD_PORT),
            dev::db_words(&db)
        ),
    });
    a.steps.push(format!(
        "block b1 ({k}+{m}) with nodes n1 to n{n}: S3 on 127.0.0.1:{}-{}, admin on {}-{}",
        dev::port(9001),
        u32::from(dev::port(9000)) + n,
        dev::port(9101),
        u32::from(dev::port(9100)) + n
    ));
    if v1 {
        let (dk, dm) = crate::localcfg::v1_layout();
        let shape = crate::localcfg::Shape {
            servers: n,
            disks_per_server: opts.disks_per_node,
            k: dk,
            m: dm,
        };
        a.steps.push(if n == 1 {
            format!(
                "stage 0: burn in the {} directory disks of n1, then publish a one-server cluster map that places {dk}+{dm} over them",
                opts.disks_per_node
            )
        } else {
            format!(
                "burn in the {} disks of each server, then publish a cluster map of the {n} servers that places {dk}+{dm} over them, at most {} pieces of a chunk on one server",
                opts.disks_per_node,
                shape.rule().max_per_server
            )
        });
    }
    a.steps
        .push("the test buckets d-devtest and d-devcanary, the ops and release buckets".into());
    a.steps.push(if run.lb {
        format!(
            "the load balancer on 127.0.0.1:{} (the S3 endpoint)",
            dev::port(dev::LB_PORT)
        )
    } else {
        format!(
            "no load balancer: the first server is the S3 endpoint ({})",
            dev::endpoint_url(false)
        )
    });
    if run.token {
        a.steps.push(format!(
            "the token server on 127.0.0.1:{} (development sign-ups, no payment)",
            dev::port(dev::TOKEN_PORT)
        ));
    }
    for (on, what) in [
        (run.ca, "the local CA (the servers' certificates)"),
        (
            run.sandbox,
            "the payment sandbox (test cards and accounts only)",
        ),
        (run.proxy, "the fault proxy between the servers"),
        (run.relay, "the local relay"),
    ] {
        if on {
            a.steps.push(what.to_string());
        }
    }
    a.steps.push(if run.lb {
        "wait until every node is healthy behind the load balancer".to_string()
    } else {
        "wait until every node is healthy".to_string()
    });
    if already_up {
        a.warnings
            .push("the local environment is already up: nothing starts".into());
    }
    if let Some(dir) = leftovers {
        a.warnings.push(format!(
            "the previous environment's data in {} is wiped",
            dir.display()
        ));
    }
    a.details = json!({
        "mode": mode,
        "nodes": n,
        "layout": opts.layout,
        "token_server": run.token,
        "load_balancer": run.lb,
        "store": if v1 { "v1" } else { "block" },
        "state_dir": dev::state_dir().display().to_string(),
    });
    Ok(a)
}

/// [`up_plan`] of a start a preset sized (`sizing`), with what it asks of this machine's memory
/// (`fit`): the preset in the summary and the details, the memory as a step, and a warning when
/// it does not fit (the start itself is refused then).
pub fn up_plan_sized(
    opts: &dev::UpOpts,
    sizing: &super::devsim::Sizing,
    fit: &super::devsim::Fit,
    already_up: bool,
    leftovers: Option<&Path>,
) -> anyhow::Result<Action> {
    let mut a = up_plan(opts, already_up, leftovers)?;
    if let Some(p) = sizing.preset {
        a.summary = format!("{} (the {} preset)", a.summary, p.name());
    }
    // after the nodes' step: what they take of the machine
    let at = a.steps.len().min(2);
    a.steps
        .insert(at, super::devsim::fit_step(fit, !opts.processes));
    if let Some(why) = fit.reason.clone().filter(|_| !fit.fits) {
        a.warnings.push(why);
    }
    if let Some(details) = a.details.as_object_mut() {
        details.insert(
            "preset".into(),
            sizing.preset.map_or(Value::Null, |p| Value::from(p.name())),
        );
        details.insert("memory".into(), serde_json::to_value(fit)?);
    }
    Ok(a)
}

/// [`up`] with what a preset sized.
pub async fn up_sized(
    opts: dev::UpOpts,
    sizing: &super::devsim::Sizing,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let kept = dev::dev_json_present()?;
    // a kept environment that does not run (after a restart of the computer) starts again
    let already = kept && quick_status().state == "running";
    let resumed = kept && !already;
    let dir = dev::state_dir();
    let leftovers = (super::look::present(&dir.join("sqld"))?
        || super::look::present(&dir.join("nodes"))?)
        && !kept;
    if dry_run {
        let fit = super::devsim::up_fit(&opts, sizing, super::devsim::host_memory_mb())?;
        return up_plan_sized(
            &opts,
            sizing,
            &fit,
            already,
            leftovers.then_some(dir.as_path()),
        );
    }
    dev::up_sized(opts, sizing).await?;
    let env = quick_status();
    let summary = if already {
        "The local environment is already up".to_string()
    } else if resumed {
        format!(
            "Started the local environment again with its data: {} of {} nodes up",
            env.nodes_up, env.nodes_total
        )
    } else {
        format!(
            "Started the local environment: {} of {} nodes up",
            env.nodes_up, env.nodes_total
        )
    };
    let mut a = Action::new("dev up", false, summary);
    a.finish(json!({ "already_up": already, "resumed": resumed, "environment": env }));
    Ok(a)
}

/// The plan of `dev down`: what stops (`running`: each process and its pid) and what goes.
pub fn down_plan(wipe: bool, running: &[(String, u32)], dir: &Path, dry_run: bool) -> Action {
    let wiped = wipe.then(|| {
        Targets::one(Target::new(
            TargetKind::Folder,
            format!("the state folder {} and everything in it", dir.display()),
        ))
    });
    let mut a = Action::destroying(
        "dev down",
        dry_run,
        if wipe {
            "Stop the local environment and wipe its data"
        } else {
            "Stop the local environment (its data stays until the next start)"
        },
        wiped,
    );
    for (name, pid) in running {
        a.steps.push(format!("stop {name} (pid {pid})"));
    }
    if wipe {
        a.steps.push(format!(
            "delete {}: the database, the nodes' data, the test drives, the logs",
            dir.display()
        ));
    } else {
        a.steps.push(format!(
            "keep the data and the logs in {} (the next start wipes them)",
            dir.display()
        ));
    }
    if running.is_empty() {
        a.warnings
            .push("nothing of the local environment runs".into());
    }
    a.details = json!({
        "wipe": wipe,
        "state_dir": dir.display().to_string(),
        "processes": running
            .iter()
            .map(|(name, pid)| json!({ "name": name, "pid": pid }))
            .collect::<Vec<_>>(),
    });
    a
}

/// Every process of the environment that has a pid file, with its pid.
fn running_processes() -> Vec<(String, u32)> {
    let doc = quick_status();
    let nodes = doc
        .nodes
        .iter()
        .filter_map(|n| n.pid.map(|p| (n.name.clone(), p)));
    let services = doc
        .services
        .iter()
        .filter_map(|s| s.pid.map(|p| (s.name.clone(), p)));
    nodes.chain(services).collect()
}

/// `dev down [--wipe] [--dry-run]`: `--wipe` asks first (it deletes the state dir).
pub async fn down(wipe: bool, dry_run: bool, yes: bool) -> anyhow::Result<Action> {
    let dir = dev::state_dir();
    let running = running_processes();
    let mut a = down_plan(wipe, &running, &dir, dry_run);
    if dry_run {
        return Ok(a);
    }
    if wipe {
        let question = format!("stop the local environment and delete {}?", dir.display());
        anyhow::ensure!(super::config::confirm(&question, yes)?, "cancelled");
    }
    dev::down(wipe).await?;
    let stopped: Vec<&String> = running.iter().map(|(name, _)| name).collect();
    a.finish(json!({
        "stopped": stopped,
        "wiped": wipe,
        "state_dir": dir.display().to_string(),
    }));
    Ok(a)
}

// ---- test drives --------------------------------------------------------------------------------

/// A test drive: a development sign-up at the local token server and its long-lived S3 key.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DevDrive {
    pub id: String,
    pub name: String,
    pub tier: String,
    pub bucket: String,
    /// The S3 endpoint the sign-up names (the block's: the load balancer).
    pub endpoint: String,
    pub region: String,
    pub path_style: bool,
    /// A long-lived key (`AZK...`): S3 tools and AzDrive's "S3-compatible storage" take it.
    pub access_key_id: String,
    /// The secret key and the drive token are [`Secret`](azlin_proto::Secret)s: `Debug` shows
    /// neither; the dev state file and the keys document write them (the document [`MASK`]s
    /// them unless asked, ARCH27 RF10).
    #[serde(serialize_with = "azlin_proto::secret::exposed")]
    pub secret_access_key: azlin_proto::Secret<String>,
    pub key_expires_at: i64,
    /// The drive's refresh token as the sign-up answered it (what AzDrive keeps for an Azlin
    /// drive). It rotates on every credentials refresh: whoever refreshes first holds the drive.
    #[serde(serialize_with = "azlin_proto::secret::exposed")]
    pub drive_token: azlin_proto::Secret<String>,
    pub quota_bytes: i64,
    pub created_at: i64,
}

impl DevDrive {
    /// The drive as a document shows it: its secrets [`MASK`]ed unless `show`.
    #[must_use]
    pub fn shown(&self, show: bool) -> DevDrive {
        let mut d = self.clone();
        if !show {
            d.secret_access_key = mask(d.secret_access_key.expose()).into();
            d.drive_token = mask(d.drive_token.expose()).into();
        }
        d
    }
}

/// [`MASK`] for a secret, nothing for nothing.
pub fn mask(secret: &str) -> String {
    if secret.is_empty() {
        String::new()
    } else {
        MASK.to_string()
    }
}

/// The drive the development sign-up (`POST /v1/drives`) answered with (`body`), at `now`; its S3
/// key comes later.
pub fn drive_from_signup(body: &Value, tier: &str, now: i64) -> Result<DevDrive, String> {
    let drive = &body["drive"];
    let location = &drive["location"];
    let text = |v: &Value, what: &str| {
        v.as_str()
            .map(String::from)
            .ok_or_else(|| format!("the sign-up's answer has no {what}"))
    };
    Ok(DevDrive {
        id: text(&drive["id"], "drive id")?,
        name: drive["name"].as_str().unwrap_or("").to_string(),
        tier: body["tier"].as_str().unwrap_or(tier).to_string(),
        bucket: text(&location["bucket"], "bucket")?,
        endpoint: text(&location["endpoint"], "endpoint")?,
        region: location["region"].as_str().unwrap_or(REGION).to_string(),
        path_style: location["path_style"].as_bool().unwrap_or(true),
        access_key_id: String::new(),
        secret_access_key: Default::default(),
        key_expires_at: 0,
        drive_token: text(&body["drive_token"], "drive token")?.into(),
        quota_bytes: body["quota_bytes"].as_i64().unwrap_or(0),
        created_at: now,
    })
}

pub fn drives_path() -> PathBuf {
    dev::state_dir().join("drives.json")
}

/// The test drives of the running environment (none when the file is missing or unreadable).
pub fn load_drives() -> Vec<DevDrive> {
    std::fs::read(drives_path())
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn save_drives(drives: &[DevDrive]) -> anyhow::Result<()> {
    std::fs::write(drives_path(), serde_json::to_vec_pretty(drives)?)?;
    Ok(())
}

/// The plan of `dev drive create`.
pub fn drive_create_plan(token_url: &str, tier: &str, name: &str, dry_run: bool) -> Action {
    let summary = format!("Create the test drive \"{name}\" ({tier}) at the local token server");
    let mut a = Action::new("dev drive create", dry_run, summary);
    a.steps.push(format!(
        "POST {token_url}/v1/drives: the development sign-up, no payment"
    ));
    a.steps
        .push("a long-lived S3 key for its bucket (read-write, 365 days): S3 tools take it".into());
    a.steps.push(format!(
        "keep the drive in {}: dev keys lists it",
        drives_path().display()
    ));
    a.details = json!({ "tier": tier, "name": name, "token_url": token_url });
    a
}

/// `dev drive create --tier T --name N [--show-secrets] [--dry-run]`.
pub async fn drive_create(
    tier: &str,
    name: &str,
    show: bool,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let d = dev::load_dev()?;
    let (tier, name) = (tier.trim(), name.trim());
    if tier.is_empty() || name.is_empty() {
        return Err(out::err(out::USAGE, "a test drive needs a tier and a name"));
    }
    if dev::read_pid(&dev::state_dir(), "token").is_none() {
        return Err(out::err(
            out::REFUSED,
            "the local environment runs without a token server (dev up --no-token)",
        ));
    }
    let mut a = drive_create_plan(&d.token_url, tier, name, dry_run);
    if dry_run {
        return Ok(a);
    }
    say!("signing up a test drive at {}", d.token_url);
    let http = super::http::client(Duration::from_secs(30))?;
    let reply = http
        .post(format!("{}/v1/drives", d.token_url))
        .json(&json!({ "tier": tier, "name": name }))
        .send()
        .await?;
    let status = reply.status();
    let body: Value = azinit::util::http::json_capped(reply, azinit::util::http::ANSWER_MAX)
        .await
        .unwrap_or(Value::Null);
    if !status.is_success() {
        let why = body["message"].as_str().unwrap_or("no message");
        return Err(out::err(
            out::REFUSED,
            format!("the token server answered {status}: {why}"),
        ));
    }
    let now = azinit::util::now();
    let mut drive =
        drive_from_signup(&body, tier, now).map_err(|why| out::err(out::FAILED, why))?;
    say!("drive {}: bucket {}", drive.id, drive.bucket);
    let ctl = dev::dev_ctl(&d);
    let bucket = ctl
        .buckets(None)
        .await?
        .into_iter()
        .find(|b| b.name == drive.bucket)
        .ok_or_else(|| out::err(out::NOT_FOUND, format!("no bucket {}", drive.bucket)))?;
    let block = ctl
        .blocks()
        .await?
        .into_iter()
        .find(|b| b.id == bucket.block_id)
        .ok_or_else(|| anyhow::anyhow!("the bucket's block is gone"))?;
    let (akid, secret) = ctl
        .key_create(&bucket, &block, azlin_proto::creds::Perms::Rw, KEY_SECS)
        .await?;
    say!("S3 key {akid} for {}", drive.bucket);
    drive.access_key_id = akid;
    drive.secret_access_key = secret.into();
    drive.key_expires_at = now + KEY_SECS.to_i64();
    let mut drives = load_drives();
    drives.push(drive.clone());
    save_drives(&drives)?;
    a.finish(json!({ "drive": drive.shown(show), "secrets_shown": show }));
    Ok(a)
}

/// The plan of `dev drive delete`.
pub fn drive_delete_plan(drive: &DevDrive, dry_run: bool) -> Action {
    let mut a = Action::destructive(
        "dev drive delete",
        dry_run,
        format!("Delete the test drive {} (\"{}\")", drive.id, drive.name),
        Targets::one(Target::own(
            TargetKind::Drive,
            format!(
                "the test drive {} (\"{}\") and its bucket {}",
                drive.id, drive.name, drive.bucket
            ),
        )),
    );
    a.steps.push(format!(
        "revoke drive {}: every device of it loses access",
        drive.id
    ));
    if !drive.access_key_id.is_empty() {
        a.steps
            .push(format!("revoke its S3 key {}", drive.access_key_id));
    }
    a.steps.push(format!(
        "delete its bucket {} and what is in it",
        drive.bucket
    ));
    a.steps
        .push(format!("forget it in {}", drives_path().display()));
    a.details = json!({
        "id": drive.id,
        "name": drive.name,
        "bucket": drive.bucket,
        "access_key_id": drive.access_key_id,
    });
    a
}

/// `dev drive delete <id> [--dry-run]`: asks first.
pub async fn drive_delete(id: &str, dry_run: bool, yes: bool) -> anyhow::Result<Action> {
    let d = dev::load_dev()?;
    let mut drives = load_drives();
    let drive = drives
        .iter()
        .find(|x| x.id == id)
        .cloned()
        .ok_or_else(|| out::err(out::NOT_FOUND, format!("no test drive {id}")))?;
    let mut a = drive_delete_plan(&drive, dry_run);
    if dry_run {
        return Ok(a);
    }
    let question = format!(
        "delete the test drive {id} and its bucket {}?",
        drive.bucket
    );
    anyhow::ensure!(super::config::confirm(&question, yes)?, "cancelled");
    let ctl = dev::dev_ctl(&d);
    ctl.revoke(id, None).await?;
    if !drive.access_key_id.is_empty() {
        ctl.key_revoke(&drive.access_key_id).await?;
    }
    ctl.bucket_delete(&drive.bucket).await?;
    drives.retain(|x| x.id != id);
    save_drives(&drives)?;
    a.finish(json!({ "deleted": id, "bucket": drive.bucket }));
    Ok(a)
}

// ---- dev keys -----------------------------------------------------------------------------------

/// A variable that points a program at the environment.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Variable {
    pub name: String,
    pub value: String,
}

fn var(name: &str, value: &str) -> Variable {
    Variable {
        name: name.to_string(),
        value: value.to_string(),
    }
}

/// The variables that point the Azlin apps and tools at `d` (the names they read; the local
/// stack's `local/mkprofile.py` writes the same).
pub fn variables(d: &DevJson) -> Vec<Variable> {
    let mut v = vec![
        var("AZLIN_PROFILE", "local"),
        var("AZLIN_TOKEN_URL", &d.token_url),
        var("AZLIN_S3_URL", &d.endpoint),
    ];
    if let Some(relay) = &d.iroh_relay {
        v.push(var("AZMEET_RELAY", relay));
    }
    v
}

/// A node's own addresses.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct KeyNode {
    pub name: String,
    pub s3_url: String,
    pub admin_url: String,
}

/// `dev keys`: what a person needs to point a client at the running environment.
#[derive(Debug, Clone, Serialize)]
pub struct KeysDoc {
    /// As `dev status --quick` says.
    pub state: String,
    pub secrets_shown: bool,
    /// Null when the environment runs without a token server (`dev up --no-token`).
    pub token_url: Option<String>,
    /// The load balancer: every node behind one address.
    pub s3_endpoint: String,
    pub region: String,
    pub path_style: bool,
    pub control_url: String,
    /// The file holding the control plane's admin JWT (a path, never the token).
    pub control_token_file: String,
    pub relay: Option<String>,
    pub nodes: Vec<KeyNode>,
    pub drives: Vec<DevDrive>,
    pub variables: Vec<Variable>,
    pub apps_config: AppsConfig,
}

/// The keys document of `d` (pure: the caller reads the files).
pub fn keys_doc(
    d: &DevJson,
    state: &str,
    token_running: bool,
    drives: &[DevDrive],
    show: bool,
    apps: AppsConfig,
) -> KeysDoc {
    KeysDoc {
        state: state.to_string(),
        secrets_shown: show,
        token_url: token_running.then(|| d.token_url.clone()),
        s3_endpoint: d.endpoint.clone(),
        region: REGION.to_string(),
        path_style: true,
        control_url: d.control_url.clone(),
        control_token_file: dev::state_dir().join("admin.jwt").display().to_string(),
        relay: d.iroh_relay.clone(),
        nodes: d
            .nodes
            .iter()
            .map(|n| KeyNode {
                name: n.name.clone(),
                s3_url: format!("http://127.0.0.1:{}", n.s3),
                admin_url: format!("https://127.0.0.1:{}", n.admin),
            })
            .collect(),
        drives: drives.iter().map(|x| x.shown(show)).collect(),
        variables: variables(d),
        apps_config: apps,
    }
}

/// `dev keys [--show-secrets]`.
pub fn keys(show: bool) -> anyhow::Result<KeysDoc> {
    let d = dev::load_dev()?;
    let token_running = dev::read_pid(&dev::state_dir(), "token").is_some();
    let state = quick_status().state;
    Ok(keys_doc(
        &d,
        &state,
        token_running,
        &load_drives(),
        show,
        apps_config(),
    ))
}

pub fn keys_text(k: &KeysDoc) -> String {
    let mut out = format!("local environment: {}\n", k.state);
    out.push_str(&format!(
        "token server   {}\n",
        k.token_url.as_deref().unwrap_or("- (dev up --no-token)")
    ));
    out.push_str(&format!(
        "S3 endpoint    {} (the load balancer; region {}, path-style)\n",
        k.s3_endpoint, k.region
    ));
    for n in &k.nodes {
        out.push_str(&format!(
            "  {:<12} {} (admin {})\n",
            n.name, n.s3_url, n.admin_url
        ));
    }
    out.push_str(&format!(
        "control        {} (JWT in {})\n",
        k.control_url, k.control_token_file
    ));
    out.push_str(&format!(
        "relay          {}\n",
        k.relay.as_deref().unwrap_or("- (the public iroh relays)")
    ));
    out.push_str(&format!("test drives    {}\n", k.drives.len()));
    for x in &k.drives {
        out.push_str(&format!(
            "  {} \"{}\" {} bucket {}\n",
            x.id, x.name, x.tier, x.bucket
        ));
        out.push_str(&format!("    access key  {}\n", x.access_key_id));
        out.push_str(&format!(
            "    secret      {}\n",
            x.secret_access_key.expose()
        ));
        out.push_str(&format!("    drive token {}\n", x.drive_token.expose()));
    }
    out.push_str("for a shell:\n");
    for v in &k.variables {
        out.push_str(&format!("  export {}={}\n", v.name, v.value));
    }
    out.push_str(&apps_config_text(&k.apps_config));
    out
}

// ---- the shared Azlin config --------------------------------------------------------------------

/// The shared Azlin config: `$AZLIN_CONFIG` (`None` when it says `off` or nothing), else
/// `<home>/.azlin/config.json` (azul-appkit's `config_path`).
pub fn config_path(var: Option<&str>, home: Option<&Path>) -> Option<PathBuf> {
    match var.map(str::trim) {
        Some(v) if v.is_empty() || v.eq_ignore_ascii_case("off") => None,
        Some(v) => Some(PathBuf::from(v)),
        None => home
            .filter(|h| !h.as_os_str().is_empty())
            .map(|h| h.join(".azlin").join("config.json")),
    }
}

/// [`config_path`] on this machine.
pub fn config_path_now() -> Option<PathBuf> {
    let var = crate::ctx::var("AZLIN_CONFIG").ok();
    let home = crate::ctx::var_os("HOME").map(PathBuf::from);
    config_path(var.as_deref(), home.as_deref())
}

/// Where `dev use-local` keeps the file as it was before.
pub fn backup_path(config: &Path) -> PathBuf {
    let mut p = config.as_os_str().to_owned();
    p.push(".before-local");
    PathBuf::from(p)
}

/// The config file's object: an empty file is an empty config; anything but a JSON object is
/// refused (azctl leaves it alone).
pub fn parse_config(text: &str) -> Result<Map<String, Value>, String> {
    if text.trim().is_empty() {
        return Ok(Map::new());
    }
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(m)) => Ok(m),
        Ok(_) => Err("its top level is not a JSON object".into()),
        Err(e) => Err(format!("it is not JSON ({e})")),
    }
}

/// The file's text as the apps write it: pretty JSON and a final newline.
pub fn config_text(config: &Map<String, Value>) -> String {
    let mut text = serde_json::to_string_pretty(&Value::Object(config.clone()))
        .unwrap_or_else(|_| "{}".into());
    text.push('\n');
    text
}

/// `config` with its endpoints section replaced by `section` (`None`: removed); nothing else
/// changes.
pub fn with_section(config: &Map<String, Value>, section: Option<Value>) -> Map<String, Value> {
    let mut c = config.clone();
    match section {
        Some(s) => {
            c.insert(ENDPOINTS.into(), s);
        }
        None => {
            c.remove(ENDPOINTS);
        }
    }
    c
}

/// The endpoints section that points the apps at the local environment: `current`'s other keys
/// kept, `profile` local, `token` and `s3` the environment's, `relay` its relay when it has one.
pub fn local_section(current: Option<&Value>, token: &str, s3: &str, relay: Option<&str>) -> Value {
    let mut map = match current {
        Some(Value::Object(m)) => m.clone(),
        _ => Map::new(),
    };
    map.insert("profile".into(), json!("local"));
    map.insert("token".into(), json!(token));
    map.insert("s3".into(), json!(s3));
    if let Some(r) = relay {
        map.insert("relay".into(), json!(r));
    }
    Value::Object(map)
}

/// The apps' profiles (azul-appkit's `Profile::default_for`) by their names, and the token server
/// each names. AzDrive's names, not azctl's environments ([`super::env`]).
const PROFILE_TOKENS: [(&[&str], &str); 3] = [
    (&["local", "dev"], "http://127.0.0.1:8081"),
    (&["trial"], "https://token-trial.azlin.io"),
    (&["production", "prod", "live"], "https://token.azlin.io"),
];

/// The token server a profile names (azul-appkit's `Profile::default_for`); `None`: no profile of
/// that name.
pub fn profile_token(profile: &str) -> Option<&'static str> {
    let name = profile.trim().to_ascii_lowercase();
    PROFILE_TOKENS
        .iter()
        .find(|(names, _)| names.contains(&name.as_str()))
        .map(|(_, token)| *token)
}

/// The token server the apps use after the file's `section` (its `token`, else its profile's, else
/// the built-in `local` profile's), without their environment variables.
pub fn apps_token(section: Option<&Value>) -> String {
    let map = section.and_then(Value::as_object);
    let token = map
        .and_then(|m| m.get("token"))
        .and_then(Value::as_str)
        .map(|t| t.trim().trim_end_matches('/'))
        .filter(|t| !t.is_empty());
    if let Some(t) = token {
        return t.to_string();
    }
    let profile = map
        .and_then(|m| m.get("profile"))
        .and_then(Value::as_str)
        .unwrap_or("local");
    profile_token(profile)
        .or_else(|| profile_token("local"))
        .unwrap_or_default()
        .to_string()
}

/// The endpoints section `dev use-default` writes: the one in `saved` (the file before
/// `dev use-local`; none in it: none), else `current` without the local profile's keys when its
/// token is still `token` (what `dev use-local` wrote), else `current` as it is.
pub fn default_section(
    current: Option<&Value>,
    saved: Option<&Map<String, Value>>,
    token: &str,
) -> Option<Value> {
    if let Some(saved) = saved {
        return saved.get(ENDPOINTS).cloned();
    }
    match current {
        Some(Value::Object(m)) if m.get("token").and_then(Value::as_str) == Some(token) => {
            let mut m = m.clone();
            for key in LOCAL_KEYS {
                m.remove(key);
            }
            (!m.is_empty()).then_some(Value::Object(m))
        }
        other => other.cloned(),
    }
}

/// What the status light and `dev keys` say about the shared Azlin config.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct AppsConfig {
    /// The shared Azlin config; null when `AZLIN_CONFIG` is `off`.
    pub path: Option<String>,
    pub exists: bool,
    /// The file's `endpoints.profile` (null: none, the apps' built-in `local`).
    pub profile: Option<String>,
    /// The token server the apps use after the file.
    pub token: String,
    /// They use the local environment's token server (with no `endpoints` section too: the apps'
    /// built-in profile is `local`).
    pub uses_local: bool,
    /// The file itself names the local environment's token server (what `dev use-local` writes):
    /// "use local everywhere" is on.
    pub names_local: bool,
    /// `dev use-local`'s copy of the file before it (what `dev use-default` puts back).
    pub backup: Option<String>,
    /// Why the file could not be read.
    pub problem: Option<String>,
}

/// [`AppsConfig`] of the file at `path` holding `text` (`None`: no file), against the local token
/// server `local_token`.
pub fn apps_config_of(
    path: Option<&Path>,
    text: Option<&str>,
    backup: bool,
    local_token: &str,
) -> AppsConfig {
    let mut a = AppsConfig {
        path: path.map(|p| p.display().to_string()),
        exists: text.is_some(),
        backup: path
            .filter(|_| backup)
            .map(|p| backup_path(p).display().to_string()),
        ..AppsConfig::default()
    };
    let config = match text.map(parse_config) {
        Some(Ok(c)) => c,
        Some(Err(why)) => {
            a.problem = Some(why);
            Map::new()
        }
        None => Map::new(),
    };
    let section = config.get(ENDPOINTS);
    a.profile = section
        .and_then(|s| s.get("profile"))
        .and_then(Value::as_str)
        .map(String::from);
    a.token = apps_token(section);
    let local = local_token.trim_end_matches('/');
    a.uses_local = a.token == local;
    a.names_local = section
        .and_then(|s| s.get("token"))
        .and_then(Value::as_str)
        .is_some_and(|t| t.trim().trim_end_matches('/') == local);
    a
}

/// [`AppsConfig`] on this machine, against the running environment's token server (else the
/// default port).
pub fn apps_config() -> AppsConfig {
    let path = config_path_now();
    let text = path.as_ref().and_then(|p| std::fs::read_to_string(p).ok());
    #[expect(
        clippy::disallowed_methods,
        reason = "ARCH30-3 C display only: the apps-config document says whether `dev use-local` kept a copy; `use-default` reads the copy itself (NotFound alone is 'none')"
    )]
    let backup = path.as_ref().is_some_and(|p| backup_path(p).exists());
    apps_config_of(path.as_deref(), text.as_deref(), backup, &local_token_url())
}

fn local_token_url() -> String {
    dev::load_dev()
        .map(|d| d.token_url)
        .unwrap_or_else(|_| format!("http://127.0.0.1:{}", dev::port(dev::TOKEN_PORT)))
}

fn apps_config_text(a: &AppsConfig) -> String {
    match &a.path {
        None => "the apps' shared config: none (AZLIN_CONFIG=off)\n".into(),
        Some(p) => format!(
            "the apps' shared config {p}: token server {}{}\n",
            a.token,
            if a.uses_local {
                " (this environment)"
            } else {
                ""
            }
        ),
    }
}

/// Reads the config at `path`: a missing file is an empty config; one azctl cannot read is refused.
fn read_config(path: &Path) -> anyhow::Result<(Map<String, Value>, bool)> {
    match std::fs::read_to_string(path) {
        Ok(text) => parse_config(&text)
            .map(|c| (c, true))
            .map_err(|why| unreadable(path, &why)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((Map::new(), false)),
        Err(e) => Err(e.into()),
    }
}

/// Writes through a temporary file and a rename, as the apps do.
fn write_config(path: &Path, config: &Map<String, Value>) -> anyhow::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, config_text(config))?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

fn shown_section(s: Option<&Value>) -> String {
    match s {
        Some(v) => v.to_string(),
        None => "none".into(),
    }
}

/// The plan of `dev use-local` for the file at `path` (`config`, `existed`; `saved`: a copy from
/// before the local environment exists already, and stays) and the environment `d`; the section
/// it writes; whether anything changes.
pub fn use_local_plan(
    path: &Path,
    config: &Map<String, Value>,
    existed: bool,
    saved: bool,
    d: &DevJson,
    dry_run: bool,
) -> (Action, Value, bool) {
    let before = config.get(ENDPOINTS).cloned();
    let after = local_section(
        before.as_ref(),
        &d.token_url,
        &d.endpoint,
        d.iroh_relay.as_deref(),
    );
    let changed = before.as_ref() != Some(&after);
    let backup = backup_path(path);
    let mut a = Action::new(
        "dev use-local",
        dry_run,
        "Point every Azlin app on this computer at the local environment",
    );
    a.details = json!({
        "path": path.display().to_string(),
        "existed": existed,
        "backup": backup.display().to_string(),
        "before": before,
        "after": after,
        "variables": variables(d),
    });
    if !changed {
        a.summary = "Every Azlin app on this computer uses the local environment already".into();
        return (a, after, false);
    }
    let (p, b) = (path.display(), backup.display());
    let keep = if saved {
        format!("keep the copy of the file from before the local environment ({b})")
    } else if existed {
        format!("keep a copy of {p} as {b}")
    } else {
        format!("note in {b} that there was no config file")
    };
    a.steps.push(keep);
    a.steps.push(format!(
        "endpoints before: {}",
        shown_section(before.as_ref())
    ));
    a.steps.push(format!("endpoints after: {after}"));
    a.steps.push(
        "every other setting of the file stays as it is (the look, the other endpoints)".into(),
    );
    a.steps
        .push("AzDrive, AzMail and the other Azlin apps use it from their next start".into());
    let profile = before
        .as_ref()
        .and_then(|s| s.get("profile"))
        .and_then(Value::as_str)
        .unwrap_or("local");
    if profile_token(profile) != profile_token("local") {
        a.warnings.push(format!(
            "the apps use the {profile} profile now: its drives are out of reach until you go \
             back to the default"
        ));
    }
    (a, after, true)
}

/// The shared config this run writes, or why there is none.
fn shared_config() -> anyhow::Result<PathBuf> {
    config_path_now().ok_or_else(|| {
        out::err(
            out::NOT_CONFIGURED,
            "AZLIN_CONFIG is off: there is no shared Azlin config to write",
        )
    })
}

/// A config file azctl cannot read: refused, and left alone.
fn unreadable(path: &Path, why: &str) -> anyhow::Error {
    out::err(
        out::REFUSED,
        format!("{}: {why}; azctl leaves it alone", path.display()),
    )
}

/// The config `dev use-local` saved at `backup`, if any.
fn read_saved(backup: &Path) -> anyhow::Result<Option<Map<String, Value>>> {
    match std::fs::read_to_string(backup) {
        Ok(text) => parse_config(&text)
            .map(Some)
            .map_err(|why| unreadable(backup, &why)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// `dev use-local [--dry-run]`: asks first (it changes the user's own config).
pub fn use_local(dry_run: bool, yes: bool) -> anyhow::Result<Action> {
    let path = shared_config()?;
    let d = dev::load_dev()?;
    let (config, existed) = read_config(&path)?;
    let backup = backup_path(&path);
    // a copy from before the local environment stays: a second run must not save the local one. A copy
    // that cannot be looked at is neither: it would be written over with the local config (ARCH30-3)
    let saved = super::look::entry(&backup)?;
    let (mut a, after, changed) = use_local_plan(&path, &config, existed, saved, &d, dry_run);
    if dry_run {
        return Ok(a);
    }
    if !changed {
        a.finish(json!({ "changed": false, "path": path.display().to_string() }));
        return Ok(a);
    }
    let question = format!(
        "point every Azlin app on this computer at the local environment ({})?",
        path.display()
    );
    anyhow::ensure!(super::config::confirm(&question, yes)?, "cancelled");
    if !saved && existed {
        std::fs::copy(&path, &backup)?;
    } else if !saved {
        if let Some(dir) = backup.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&backup, "{}\n")?;
    }
    write_config(&path, &with_section(&config, Some(after)))?;
    a.finish(json!({
        "changed": true,
        "path": path.display().to_string(),
        "backup": backup.display().to_string(),
    }));
    Ok(a)
}

/// The plan of `dev use-default` for the file at `path` (`config`), the saved copy (`saved`) and
/// the local token server `token`; the section it writes; whether anything changes.
pub fn use_default_plan(
    path: &Path,
    config: &Map<String, Value>,
    saved: Option<&Map<String, Value>>,
    token: &str,
    dry_run: bool,
) -> (Action, Option<Value>, bool) {
    let before = config.get(ENDPOINTS).cloned();
    let after = default_section(before.as_ref(), saved, token);
    let changed = before != after;
    let backup = backup_path(path);
    let mut a = Action::new(
        "dev use-default",
        dry_run,
        "Point the Azlin apps on this computer back where they were before the local environment",
    );
    a.details = json!({
        "path": path.display().to_string(),
        "backup": saved.map(|_| backup.display().to_string()),
        "before": before,
        "after": after,
    });
    if !changed && saved.is_none() {
        a.summary =
            "Nothing to change: the shared config does not name the local environment".into();
        return (a, after, false);
    }
    a.steps.push(match saved {
        Some(_) => format!(
            "put back the endpoints section saved in {} (the file before the local environment)",
            backup.display()
        ),
        None => "remove profile, token, s3 and relay: the apps take their built-in profile".into(),
    });
    a.steps.push(format!(
        "endpoints before: {}",
        shown_section(before.as_ref())
    ));
    a.steps.push(format!(
        "endpoints after: {}",
        shown_section(after.as_ref())
    ));
    a.steps.push(
        "every other setting of the file stays as it is (the look, the other endpoints)".into(),
    );
    if saved.is_some() {
        a.steps.push(format!("delete {}", backup.display()));
    }
    a.steps
        .push("AzDrive, AzMail and the other Azlin apps use it from their next start".into());
    (a, after, true)
}

/// `dev use-default [--dry-run]`: asks first.
pub fn use_default(dry_run: bool, yes: bool) -> anyhow::Result<Action> {
    let path = shared_config()?;
    let (config, _) = read_config(&path)?;
    let backup = backup_path(&path);
    let saved = read_saved(&backup)?;
    let token = local_token_url();
    let plan = use_default_plan(&path, &config, saved.as_ref(), &token, dry_run);
    let (mut a, after, changed) = plan;
    if dry_run {
        return Ok(a);
    }
    if !changed && saved.is_none() {
        a.finish(json!({ "changed": false, "path": path.display().to_string() }));
        return Ok(a);
    }
    let question = format!(
        "point the Azlin apps on this computer back to their default ({})?",
        path.display()
    );
    anyhow::ensure!(super::config::confirm(&question, yes)?, "cancelled");
    write_config(&path, &with_section(&config, after))?;
    if saved.is_some() {
        std::fs::remove_file(&backup)?;
    }
    a.finish(json!({ "changed": changed, "path": path.display().to_string() }));
    Ok(a)
}

// ---- dev open-azdrive ---------------------------------------------------------------------------

/// The azul checkout an AzDrive build runs from: a build in the checkout (`<azul>/target/release/AzDrive`)
/// needs the checkout's folder of dylibs, an installed app carries its own (none). A folder that cannot be
/// looked at is the error and not "an installed app": the app would start from the wrong folder and fail to
/// load its library (ARCH30-3; the two copies of this expression are one now).
///
/// # Errors
/// The folder cannot be looked at.
pub fn azdrive_checkout(bin: &Path) -> anyhow::Result<Option<PathBuf>> {
    let Some(azul) = bin.parent().and_then(Path::parent).and_then(Path::parent) else {
        return Ok(None);
    };
    Ok(super::look::dir(&azul.join("target").join("release"))?.then(|| azul.to_path_buf()))
}

/// AzDrive's binary in the azul checkout `azul`.
pub fn azdrive_binary(azul: &Path) -> PathBuf {
    let name = if cfg!(windows) {
        "AzDrive.exe"
    } else {
        "AzDrive"
    };
    azul.join("target").join("release").join(name)
}

/// The plan of `dev open-azdrive`: `bin` with `vars` and its own data folder `data`.
pub fn open_azdrive_plan(bin: &Path, vars: &[Variable], data: &Path, dry_run: bool) -> Action {
    let mut a = Action::new(
        "dev open-azdrive",
        dry_run,
        "Open AzDrive on the local environment",
    );
    let shown: Vec<String> = vars
        .iter()
        .map(|v| format!("{}={}", v.name, v.value))
        .collect();
    a.steps
        .push(format!("start {} with {}", bin.display(), shown.join(" ")));
    a.steps.push(format!(
        "its own data folder {}: the drives you use every day stay out of it",
        data.display()
    ));
    a.steps
        .push("AzDrive's Add drive, Buy storage, Create test drive signs up here".into());
    a.steps
        .push("its Connect data source, S3-compatible storage takes a test drive's key".into());
    a.details = json!({
        "binary": bin.display().to_string(),
        "data_dir": data.display().to_string(),
        "variables": vars,
    });
    a
}

/// `dev open-azdrive [--azul <dir>] [--dry-run]`: AzDrive on its own, with the local endpoints.
/// From the GUI it is the AzDrive of the Local testing settings (or the one found: an installed
/// app, a build in the azul checkout beside this one); at a terminal the azul checkout's (found
/// as `azctl test gui` finds it).
pub fn open_azdrive(azul: Option<&str>, dry_run: bool) -> anyhow::Result<Action> {
    let d = dev::load_dev()?;
    let bin = if azul.is_none() && super::localrun::from_gui() {
        super::localrun::path(crate::localcfg::Tool::AzDrive)?
    } else {
        let azul = super::testing::gui::azul_dir(azul).ok_or_else(|| {
            out::err(
                out::NOT_FOUND,
                "no azul checkout: pass --azul, set AZUL_DIR, or keep it next to this repository",
            )
        })?;
        let bin = azdrive_binary(&azul);
        if !super::look::file(&bin)? {
            return Err(out::err(
                out::NOT_FOUND,
                format!(
                    "no AzDrive in {}: build it in the azul checkout first",
                    bin.parent().unwrap_or(&azul).display()
                ),
            ));
        }
        bin
    };
    // a build in a checkout (`<azul>/target/release/AzDrive`) runs from the checkout with its
    // dylib; an installed app carries its own
    let azul = azdrive_checkout(&bin)?;
    let data = dev::state_dir().join("apps-data");
    let mut vars = variables(&d);
    vars.push(var("AZLIN_DATA", &data.display().to_string()));
    let mut a = open_azdrive_plan(&bin, &vars, &data, dry_run);
    if dry_run {
        return Ok(a);
    }
    std::fs::create_dir_all(&data)?;
    let log_path = dev::state_dir().join("azdrive.log");
    let set = vars.iter().map(|v| (v.name.as_str(), v.value.as_str()));
    let pid = start_azdrive(&bin, &[], set, azul.as_deref(), &data, &log_path)?;
    say!(
        "AzDrive started (pid {pid}); its log: {}",
        log_path.display()
    );
    a.finish(json!({
        "pid": pid,
        "binary": bin.display().to_string(),
        "log": log_path.display().to_string(),
        "data_dir": data.display().to_string(),
    }));
    Ok(a)
}

/// Starts AzDrive with `words` and the variables in `set`, and gives its number. It outlives azctl,
/// also when Ctrl+C ends azctl at the terminal, and writes to the end of `log`. A build in a
/// checkout (`azul`) runs there and links the dylib of that checkout; any other runs in `folder`.
pub(crate) fn start_azdrive<'a>(
    bin: &Path,
    words: &[String],
    set: impl Iterator<Item = (&'a str, &'a str)>,
    azul: Option<&Path>,
    folder: &Path,
    log: &Path,
) -> anyhow::Result<u32> {
    use azlin_run_program::{Output, Program, Time};
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log)?;
    let no_limit = Time::NoLimit {
        because: "the window belongs to the person from here on",
    };
    let mut run = crate::ctx::program_of_the_person(
        Program::named(bin),
        words,
        "an app that the person opens, as from their own shell",
        no_limit,
    )
    .folder(azul.unwrap_or(folder))
    .out(Output::File(log.try_clone()?))
    .err(Output::File(log));
    for (name, value) in set {
        run = run.variable(name, value);
    }
    if let (Some(azul), None) = (azul, crate::ctx::var_os("DYLD_LIBRARY_PATH")) {
        run = run.variable("DYLD_LIBRARY_PATH", azul.join("target").join("azul-lib"));
    }
    Ok(run.leave(|_| {})?)
}

#[cfg(test)]
#[path = "devenv_tests.rs"]
mod tests;
