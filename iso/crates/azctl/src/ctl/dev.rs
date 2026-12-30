//! `azctl dev up | down | status | logs` (§10): servers of a cluster map as `s3d` processes (three of them
//! when nothing else is asked for), a local database standing in for Turso with JWT auth, the token
//! server and the load balancer. State lives in `iso/dev/state/` (or `$AZLIN_DEV_STATE`), never committed.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use azlin_proto::creds::Perms;
use azlin_proto::node_toml::{AnchorsToml, Dev, ListenAddress, NativeToml, Ports};
use azlin_proto::placement::map::{AccountKind, FreeAccount, SignUp};
use azlin_proto::placement::names::RootId;
use azlin_proto::units::ByteSize;
use serde::{Deserialize, Serialize};

use super::control::{self, Ctl};

pub const DEV_ENV: &str = super::env::DEV;

/// How often a dev node polls the control database (`[dev] poll_interval_secs`): what the dev
/// environment's waits on a poll count with (a bucket move's write freeze).
pub const DEV_POLL_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(2);
/// How long a dev node drains before it hands over to a new release (`[dev] drain_secs`); the drain
/// adds 2 s to it. A server's maintenance flag stands that long before it ends for the update, and the other
/// servers' liveness look (`Intervals::liveness`) has to fall inside it.
pub const DEV_DRAIN_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(1);
// The stack's ports on the default base: their one table is `crate::localcfg`.
pub use crate::localcfg::{
    on_base, DEFAULT_PORT_BASE, LB_ADMIN_PORT, LB_PORT, PROXY_ADMIN_PORT, PROXY_BASE_PORT,
    RELAY_PORT, SANDBOX_PORT, SQLD_PORT, TOKEN_PORT,
};

/// The variable naming the port base. `dev up` records the base in the state dir, so later
/// commands on that state dir find it without the variable.
pub const PORT_BASE_ENV: &str = "AZLIN_DEV_PORT_BASE";
const PORT_BASE_FILE: &str = "port-base";
/// The ports of the services that had one of their own at `up` (`{"8081": 18081}`, by their
/// default port): later commands on the state dir find them without the settings.
const OWN_PORTS_FILE: &str = "own-ports.json";

/// A port base as given (`AZLIN_DEV_PORT_BASE`, the state dir's record): a number that leaves
/// every port of the stack between 1024 and 65535.
pub fn port_base_of(text: &str) -> anyhow::Result<u16> {
    let base = text.trim().parse::<u16>().map_err(|_| {
        anyhow::anyhow!(
            "a port base is a number, so every port of the stack keeps its distance to it: not {:?}",
            text.trim()
        )
    })?;
    crate::localcfg::port_base_ok(base).map_err(anyhow::Error::msg)
}

/// Records `base` as the port base of the environment in `dir`.
pub fn record_port_base(dir: &Path, base: u16) -> anyhow::Result<()> {
    std::fs::create_dir_all(dir)?;
    std::fs::write(dir.join(PORT_BASE_FILE), format!("{base}\n"))?;
    Ok(())
}

/// The port base recorded for the environment in `dir`, if any.
pub fn recorded_port_base(dir: &Path) -> anyhow::Result<Option<u16>> {
    let path = dir.join(PORT_BASE_FILE);
    match std::fs::read_to_string(&path) {
        Ok(text) => port_base_of(&text)
            .map(Some)
            .map_err(|e| anyhow::anyhow!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(anyhow::anyhow!("{}: {e}", path.display())),
    }
}

/// The port base of this environment: `AZLIN_DEV_PORT_BASE`, else the base its state dir
/// recorded, else the default. A running environment keeps the base it started on: a variable
/// asking for another one is refused rather than pointing the commands at another stack's ports.
fn current_port_base() -> anyhow::Result<u16> {
    let dir = state_dir();
    let recorded = recorded_port_base(&dir)?;
    if super::localrun::from_gui() {
        // a GUI's base applies at the next start: a running environment keeps its own
        return match (recorded, super::localrun::settings().services.port_base) {
            (Some(r), _) if dev_json_present()? => Ok(r),
            (_, Some(asked)) => crate::localcfg::port_base_ok(asked).map_err(anyhow::Error::msg),
            (Some(r), None) => Ok(r),
            (None, None) => Ok(DEFAULT_PORT_BASE),
        };
    }
    let asked = match crate::ctx::var(PORT_BASE_ENV) {
        Ok(v) if !v.trim().is_empty() => {
            Some(port_base_of(&v).map_err(|e| anyhow::anyhow!("{PORT_BASE_ENV}: {e}"))?)
        }
        _ => None,
    };
    match (asked, recorded) {
        (Some(a), Some(r)) if a != r && dev_json_present()? => anyhow::bail!(
            "the dev environment in {} runs on port base {r}, {PORT_BASE_ENV} asks for {a}: unset it, or `azctl dev down` first",
            dir.display()
        ),
        (Some(a), _) => Ok(a),
        (None, Some(r)) => Ok(r),
        (None, None) => Ok(DEFAULT_PORT_BASE),
    }
}

/// Refuses a port base that is out of range or not the running environment's, before a command
/// talks to a stack on the wrong ports.
pub fn check_port_base() -> anyhow::Result<()> {
    current_port_base().map(|_| ())
}

/// The port base of this environment ([`check_port_base`] refused a bad one before any command ran).
pub fn port_base() -> u16 {
    current_port_base().unwrap_or(DEFAULT_PORT_BASE)
}

/// `default`, a port of the default environment, as this environment has it: the port of its
/// own a service was given (a running environment keeps the ones it started with), else on the
/// environment's base.
pub fn port(default: u16) -> u16 {
    own_port(default).unwrap_or_else(|| on_base(port_base(), default))
}

/// The port of its own the service whose default is `default` has.
fn own_port(default: u16) -> Option<u16> {
    // in doubt an environment is recorded: its own ports, not the settings' (a stat that fails is not
    // "no environment", and the settings' port is another service's)
    if super::look::present(&dev_json_path()).unwrap_or(true) {
        if let Some(recorded) = recorded_own_ports(&state_dir()) {
            return recorded.get(&default).copied();
        }
    }
    super::localrun::settings().services.own_port(default)
}

/// Records the services' own ports for the environment in `dir`.
fn record_own_ports(dir: &Path, services: &crate::localcfg::LocalServices) -> anyhow::Result<()> {
    let own: std::collections::BTreeMap<String, u16> = crate::localcfg::Role::ALL
        .into_iter()
        .filter_map(|r| Some((r.default_port().to_string(), services.get(r).port?)))
        .collect();
    std::fs::write(dir.join(OWN_PORTS_FILE), serde_json::to_vec(&own)?)?;
    Ok(())
}

/// The own ports recorded in `dir`, by default port (none: no record).
fn recorded_own_ports(dir: &Path) -> Option<std::collections::BTreeMap<u16, u16>> {
    let text = std::fs::read(dir.join(OWN_PORTS_FILE)).ok()?;
    let m: std::collections::BTreeMap<String, u16> = serde_json::from_slice(&text).ok()?;
    Some(
        m.into_iter()
            .filter_map(|(k, v)| Some((k.parse().ok()?, v)))
            .collect(),
    )
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DevJson {
    pub mode: String,
    /// VM mode: the kernel target.
    #[serde(default)]
    pub target: Option<String>,
    pub nodes: Vec<DevNode>,
    pub layout: String,
    pub block: String,
    pub block_id: i64,
    pub endpoint: String,
    pub control_url: String,
    pub token_url: String,
    pub test_bucket: String,
    pub canary_bucket: String,
    pub created_at: i64,
    #[serde(default)]
    pub fast_raft: bool,
    #[serde(default)]
    pub extra_node_args: Vec<String>,
    /// The fault proxy's admin address when `dev up --fault-proxy` started one.
    #[serde(default)]
    pub proxy_admin: Option<String>,
    /// The release the last node reports when `dev up --canary-release` set one.
    #[serde(default)]
    pub canary_release: Option<String>,
    #[serde(default = "two")]
    pub disks_per_node: u32,
    /// VM mode: each machine's memory and cores (`AZLIN_VM_MEMORY_MB`, `AZLIN_VM_CPUS` at `up`), kept
    /// for the restarts.
    #[serde(default)]
    pub vm_memory_mb: Option<u32>,
    #[serde(default)]
    pub vm_cpus: Option<u32>,
    /// The iroh relay the nodes home on (`AZLIN_DEV_IROH_RELAY` at `up`), as the host reaches it.
    #[serde(default)]
    pub iroh_relay: Option<String>,
    /// The payment sandbox (`azctl pay-sandbox`) the dev token server sells through; none: the
    /// v1 checkout only.
    #[serde(default)]
    pub pay_sandbox: Option<String>,
    /// The preset `dev up --preset` started (`single`, `stage0`, `cluster`); none: the nodes and
    /// the layout as given. The status and the GUI name it.
    #[serde(default)]
    pub preset: Option<String>,
    /// The store: `block`, or `v1` (stage 0 and the servers added to it). Empty in a dev.json
    /// from before the field: [`DevJson::store_kind`] tells it from the environment's shape.
    #[serde(default)]
    pub store: String,
    /// VM mode: the data disks hang off the SCSI controller that takes a new disk while the VM
    /// runs (`dev disk add`). Kept for the restarts, so a VM comes back with the same controller.
    #[serde(default)]
    pub hotplug: bool,
    /// Process mode: what each directory disk reports as its size when the preset chose one; the
    /// nodes added later (`dev node add`) get it too (`<node dir>/disk-total`).
    #[serde(default)]
    pub disk_bytes: Option<u64>,
    /// The load balancer runs (the local settings may turn it off; then `endpoint` is the first
    /// server's address and nothing follows the node list). True in a dev.json from before.
    #[serde(default = "yes")]
    pub load_balancer: bool,
    /// The engine the control plane's database started with, so a restart serves it the same
    /// way whatever the settings say now; none in a dev.json from before (the settings then).
    #[serde(default)]
    pub db: Option<crate::localcfg::DbSettings>,
    /// The root key that vouches for the cluster's map, by its name. Each node has it in its node.toml, and
    /// a client needs it to believe the map. None: the block store, which has no map.
    #[serde(default)]
    pub map_root: Option<RootId>,
}

fn yes() -> bool {
    true
}

impl DevJson {
    /// The ways this environment differs from production, by the ids of
    /// [`azlin_proto::shape::OVERRIDES`], in the table's order (REVIEW28 X-AR4-9, X-AR4-13): what
    /// its nodes' node.toml set, the flags and variables the nodes were started with, and the
    /// stack's own rows - the dev Intervals and the control plane's engine, which no node can
    /// report. A result obtained here was obtained under these.
    #[must_use]
    pub fn shape(&self) -> Vec<&'static str> {
        use azlin_proto::shape::{Source, OVERRIDES};
        OVERRIDES
            .iter()
            .filter(|o| match o.source {
                Source::Stack(_) => true,
                Source::Arg("--fast-raft") => self.fast_raft,
                Source::Arg(flag) => self.extra_node_args.iter().any(|a| a == flag),
                Source::Dev("disk_total_bytes") => self.disk_bytes.is_some(),
                Source::Dev(_) | Source::Toml(_) => {
                    self.nodes.iter().any(|n| n.shape.iter().any(|s| s == o.id))
                }
            })
            .map(|o| o.id)
            .collect()
    }

    /// The store the environment runs: the recorded one, else (a dev.json from before the
    /// field) stage 0's shape, one node with a larger layout, is the v1 store.
    pub fn store_kind(&self) -> super::devsim::StoreKind {
        use super::devsim::StoreKind;
        match self.store.as_str() {
            "v1" => StoreKind::V1,
            "block" => StoreKind::Block,
            _ => {
                let larger = control::parse_layout(&self.layout).is_ok_and(|(k, m)| k + m > 1);
                if self.nodes.len() == 1 && larger {
                    StoreKind::V1
                } else {
                    StoreKind::Block
                }
            }
        }
    }
}

fn two() -> u32 {
    2
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DevNode {
    pub id: i64,
    pub name: String,
    pub slot: u32,
    pub s3: u16,
    pub cluster: u16,
    pub admin: u16,
    pub dir: String,
    /// The node's admin token: a [`Secret`](azlin_proto::Secret), written only to the dev state
    /// file (ARCH27 RF10).
    #[serde(serialize_with = "azlin_proto::secret::exposed")]
    pub admin_token: azlin_proto::Secret<String>,
    /// A second admin token while `secrets rotate node-admin` runs (or an interrupted run left it).
    #[serde(default, serialize_with = "azlin_proto::secret::exposed")]
    pub admin_token_next: Option<azlin_proto::Secret<String>>,
    /// The proxy listener in front of this node's cluster port (`--fault-proxy`).
    #[serde(default)]
    pub proxy_port: Option<u16>,
    /// The ids of the rows of [`azlin_proto::shape::OVERRIDES`] this node's node.toml sets
    /// (REVIEW28 X-AR4-9): the ways it differs from a production node, written when it was made.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shape: Vec<String>,
    /// Where the node answers `azlin/1`, and with which key. None for a node in a VM, whose network
    /// passes TCP only, and for one from before the field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native: Option<NativeDoor>,
}

/// What a client has to know of a node before it speaks `azlin/1` with it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeDoor {
    /// Its UDP address. A node that starts again has the same one.
    pub address: SocketAddr,
    /// The id of the key that the node proves on each connection: 96 hexadecimal digits, made from its
    /// public keys, as the node's row has it (`mesh_id`).
    pub node: String,
}

/// How long the dev nodes keep a superseded token-master generation (their node.toml `[dev]
/// generation_overlap_secs`): `AZLIN_DEV_GENERATION_OVERLAP_SECS` at `dev up`, else 30 s, so the
/// chaos suite's `master-rotation` sees the old generation stop (production: 13 h, §4.9).
pub fn dev_generation_overlap() -> i64 {
    crate::ctx::var("AZLIN_DEV_GENERATION_OVERLAP_SECS")
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(30)
}

/// How long the dev nodes' admin tokens live (node.toml `[dev] admin_token_lifetime_secs`):
/// `AZLIN_DEV_ADMIN_TOKEN_LIFETIME_SECS` at `dev up` (the chaos scenario of an expired token,
/// ENTERPRISE27 B01), else the release's 90 days.
pub fn dev_admin_token_lifetime() -> Option<i64> {
    crate::ctx::var("AZLIN_DEV_ADMIN_TOKEN_LIFETIME_SECS")
        .ok()
        .and_then(|v| v.trim().parse().ok())
}

/// The stage-0 node's `[offsite] url` in dev: the WebDAV stand-in (on a thread of the mock host,
/// which [`start_dav`] starts); unset, the node keeps no off-site copy.
pub const DEV_DAV_ENV: &str = "AZLIN_DEV_DAV";
/// `1`: each dev node gets a directory standing in for the metadata group's SSD (node.toml
/// `[meta] dir`), so its Raft log is mirrored onto its first data disk as at stage 0.
pub const DEV_META_SSD_ENV: &str = "AZLIN_DEV_META_SSD";

/// Where the state lives: the local settings' folder (the CLI: `$AZLIN_DEV_STATE`), else the
/// checkout's `iso/dev/state`, else `~/.local/share/azlin/dev` (`localcfg::discover`). When no
/// folder can be found: a path nothing can be read from or created under, never `.` (REVIEW28
/// X-AR4-22). What creates or removes the folder ([`up`], [`down`], the kernel test) asks
/// [`super::statedir::StateDir::locate`] itself and stops with its error.
pub fn state_dir() -> PathBuf {
    // collapse-ok: a reader of a folder nobody found reads nothing; creating or removing it
    // locates it with the error
    super::statedir::StateDir::locate()
        .map_or_else(|_| super::statedir::nowhere(), |d| d.path().to_path_buf())
}

/// The repository root (the directory holding `iso/Cargo.toml`), found from the current dir or the binary.
pub fn workspace_root() -> Option<PathBuf> {
    let mut candidates = vec![std::env::current_dir().ok()?];
    // the tree this binary was built from, while it is there: an AzCtl started from the Finder
    // (cwd /) whose binary sits in a shared target directory found the main checkout through its
    // own path, a tree that need not match it (INTEGRATE27: the Workers then failed to build)
    candidates.push(build_tree());
    if let Ok(exe) = std::env::current_exe() {
        candidates.push(exe);
    }
    root_of(&candidates)
}

/// The checkout this azctl was compiled from (`iso/crates/azctl` is its manifest's folder).
pub fn build_tree() -> PathBuf {
    let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    manifest
        .ancestors()
        .nth(3)
        .unwrap_or(manifest)
        .to_path_buf()
}

/// The first checkout (a folder with `iso/PLAN.md`) at or above one of `candidates`, in their
/// order.
#[expect(
    clippy::disallowed_methods,
    reason = "ARCH30-3 B the next step refuses: a checkout that cannot be looked at is 'no checkout', and the command that needs one says so"
)]
pub fn root_of(candidates: &[PathBuf]) -> Option<PathBuf> {
    for start in candidates {
        let mut p = Some(start.as_path());
        while let Some(d) = p {
            if d.join("iso").join("Cargo.toml").is_file() {
                return Some(d.to_path_buf());
            }
            p = d.parent();
        }
    }
    None
}

pub fn dev_json_path() -> PathBuf {
    state_dir().join("dev.json")
}

/// Whether the dev environment's record (dev.json) is there, asked three-way: a stat that fails is
/// not "no environment" (ARCH30-3). A command that took it for that started a stack over one that
/// runs, and a test command took the stack down and wiped it when it was done.
///
/// # Errors
/// The record cannot be looked at.
pub fn dev_json_present() -> anyhow::Result<bool> {
    super::look::present(&dev_json_path())
}

/// Whether a test command brings the stack up itself - and takes it down and wipes it when it is
/// done: no `--no-up`, and no environment recorded. In doubt it is not its stack to take down.
///
/// # Errors
/// The record cannot be looked at.
pub fn started_here(no_up: bool) -> anyhow::Result<bool> {
    Ok(!no_up && !dev_json_present()?)
}

pub fn load_dev() -> anyhow::Result<DevJson> {
    let p = dev_json_path();
    if !super::look::present(&p)? {
        return Err(super::out::err(
            super::out::NO_ENVIRONMENT,
            "no running dev environment: run `azctl dev up` first",
        ));
    }
    Ok(serde_json::from_slice(&std::fs::read(p)?)?)
}

pub fn control_url() -> String {
    format!("libsql://127.0.0.1:{}?tls=0", port(SQLD_PORT))
}

/// The sqld binary, when the settings choose sqld over the built-in database: the local
/// settings' (the CLI: `$AZLIN_SQLD`), else the first found in PATH, Homebrew or azctl's
/// download (`ctl build fetch`, x86-64 Linux only).
///
/// # Errors
/// None chosen and none found, or the chosen one gone (`not_configured`).
pub fn sqld_binary() -> anyhow::Result<PathBuf> {
    super::localrun::path(crate::localcfg::Tool::Sqld)
}

fn pid_path(dir: &Path, what: &str) -> PathBuf {
    dir.join(format!("{what}.pid"))
}

fn spawn(dir: &Path, what: &str, mut cmd: Command) -> anyhow::Result<u32> {
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(format!("{what}.log")))?;
    cmd.stdin(Stdio::null())
        .stdout(Stdio::from(log.try_clone()?))
        .stderr(Stdio::from(log));
    let child = cmd
        .spawn()
        .map_err(|e| super::tools::spawn_error(what, cmd.get_program(), &e))?;
    write_pid(dir, what, child.id())?;
    // The child outlives this process; detach without waiting (the pid file is the handle).
    std::mem::forget(child);
    Ok(0)
}

/// Ends `pid`: asks it to (TERM), or at once (`hard`, KILL).
pub fn kill_pid(pid: u32, hard: bool) {
    let sig = if hard {
        super::procs::Sig::Kill
    } else {
        super::procs::Sig::Term
    };
    super::procs::signal(pid, sig);
}

/// Whether `pid` runs: a child of this process that ended and was not reaped (as the nodes
/// `test chaos` starts are) does not ([`super::procs::alive`]).
pub fn pid_alive(pid: u32) -> bool {
    super::procs::alive(pid)
}

/// Writes the pid file of `what` in `dir`: the pid and when that process started, which together
/// name one process within a boot (K4-13).
pub fn write_pid(dir: &Path, what: &str, pid: u32) -> std::io::Result<()> {
    let line = match super::procs::process_start(pid) {
        Some(start) => format!("{pid} {start}\n"),
        None => format!("{pid}\n"),
    };
    azinit::util::durable::DurableFile::new(pid_path(dir, what)).replace(line.as_bytes())
}

/// What a pid file says: the pid, and when its process started (none in a file from before
/// K4-13's fix).
pub fn parse_pid_file(text: &str) -> Option<(u32, Option<i64>)> {
    let mut words = text.split_whitespace();
    let pid = words.next()?.parse().ok()?;
    let start = match words.next() {
        Some(w) => Some(w.parse().ok()?),
        None => None,
    };
    Some((pid, start))
}

/// Whether the pid file's process may be the one running as `pid` now: a recorded start that
/// differs from the running process's names another process that got the same number (K4-13).
pub fn same_process(recorded: Option<i64>, now_running: Option<i64>) -> bool {
    match (recorded, now_running) {
        (Some(was), Some(is)) => was == is,
        _ => true,
    }
}

/// The pid in the pid file of `what` in `dir`. A pid file written before this machine started
/// names nothing: after a restart the same number may belong to an unrelated process, which must
/// never be signalled or counted as the environment's. Within a boot the same holds after a
/// crash: a pid file whose process start differs from the running process's names nothing.
pub fn read_pid(dir: &Path, what: &str) -> Option<u32> {
    let path = pid_path(dir, what);
    if written_before_boot(&path) {
        return None;
    }
    let (pid, start) = parse_pid_file(&std::fs::read_to_string(path).ok()?)?;
    same_process(start, super::procs::process_start(pid)).then_some(pid)
}

/// Whether the process `what` of `dir` was started at some point: its pid file is there, even
/// one from before a restart ([`read_pid`] ignores those). What a start resumes.
pub fn pid_file_kept(dir: &Path, what: &str) -> bool {
    // in doubt it was started: a start then resumes it (it is not started twice: the pid and the process
    // are looked at before), where "never ran" would leave a part of the stack down and unsaid
    !matches!(
        azinit::util::present::present(&pid_path(dir, what)),
        Ok(false)
    )
}

/// Whether something written at `at` (unix seconds) is from before the boot at `boot`.
pub fn before_boot(at: i64, boot: Option<i64>) -> bool {
    boot.is_some_and(|b| at < b)
}

/// Whether the file at `path` was last written before this machine started.
fn written_before_boot(path: &Path) -> bool {
    let Ok(modified) = std::fs::metadata(path).and_then(|m| m.modified()) else {
        return false;
    };
    let at = modified
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
    before_boot(at, super::procs::boot_time())
}

/// Whether the process `pid`, which a start recorded at `started_at`, still runs: one recorded
/// before this machine started never does, whatever has that pid now, and neither does a process
/// that started after the record (the same number, another process: K4-13).
pub fn runs_since(pid: u32, started_at: i64) -> bool {
    !before_boot(started_at, super::procs::boot_time())
        && super::procs::process_start(pid).is_none_or(|s| s <= started_at.saturating_add(2))
        && pid_alive(pid)
}

/// Stops the process `what` of `dir` and everything it started: it was started as the leader of
/// its own process group ([`spawn_group`]), as a Worker is (wrangler starts workerd, which would
/// otherwise keep the port).
pub fn stop_group(dir: &Path, what: &str) {
    use super::procs::{signal_group, Sig};
    if let Some(pid) = read_pid(dir, what) {
        signal_group(pid, Sig::Term);
        for _ in 0..50 {
            if !pid_alive(pid) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        // what it started may outlive it: the whole group, hard
        signal_group(pid, Sig::Kill);
        let _ = std::fs::remove_file(pid_path(dir, what));
    }
}

/// Starts `cmd` as the process `what` of `dir`: its pid file and its log there.
pub fn spawn_named(dir: &Path, what: &str, cmd: Command) -> anyhow::Result<()> {
    spawn(dir, what, cmd).map(|_| ())
}

/// Starts `cmd` as the process `what` of `dir` and the leader of a process group of its own, so
/// [`stop_group`] reaches what it starts.
pub fn spawn_group(dir: &Path, what: &str, mut cmd: Command) -> anyhow::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    spawn(dir, what, cmd).map(|_| ())
}

pub fn stop(dir: &Path, what: &str) {
    if let Some(pid) = read_pid(dir, what) {
        kill_pid(pid, false);
        for _ in 0..40 {
            if !pid_alive(pid) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if pid_alive(pid) {
            kill_pid(pid, true);
        }
        let _ = std::fs::remove_file(pid_path(dir, what));
    }
}

/// Starts the WebDAV stand-in for the off-site copy on a thread of the mock host (the dev stack's
/// `mocks` process), keeping the copy under the state directory, with its fault admin on
/// `admin`; a mock host that runs already serves it. Its base URL.
pub fn start_dav(port: u16, admin: u16) -> anyhow::Result<String> {
    let dir = state_dir();
    let url = format!("http://127.0.0.1:{port}/");
    // the stack starts the host before `dev up`, with the watcher's stand-ins beside this one
    if read_pid(&dir, MOCKS).is_some_and(pid_alive) {
        return Ok(url);
    }
    let mut cmd = crate::ctx::self_command();
    cmd.arg("mock-host").args(dav_args(&dir, port, admin));
    stop(&dir, MOCKS);
    spawn(&dir, MOCKS, cmd)?;
    Ok(url)
}

/// The process of the mock host: the off-site WebDAV stand-in and, for the stack, the watcher's
/// test webhook and its tick, each on a thread of it (`azctl mock-host`).
pub const MOCKS: &str = "mocks";

/// The mock host's flags for the WebDAV stand-in on `port`, its faults on `admin`, its files in
/// `dir`'s `offsite` folder.
pub fn dav_args(dir: &Path, port: u16, admin: u16) -> Vec<String> {
    vec![
        "--dav-listen".to_string(),
        format!("127.0.0.1:{port}"),
        "--dav-admin".to_string(),
        format!("127.0.0.1:{admin}"),
        "--dav-root".to_string(),
        dir.join("offsite").display().to_string(),
    ]
}

/// `url` as a node sees it: a VM reaches the host's services at the slirp address (its own
/// loopback is the guest's), a process node at the host's loopback as given.
pub fn guest_url(url: &str, vm: bool) -> String {
    if vm {
        url.replace("127.0.0.1", super::vm::SLIRP_HOST)
            .replace("localhost", super::vm::SLIRP_HOST)
    } else {
        url.to_string()
    }
}

/// The keys the dev nodes trust besides the compiled-in ones: this run's key, which the
/// automated suites sign their test images with, and the sealed dev key's public half when one
/// was made (`azctl release key new --dev`), which signs by hand.
///
/// None in a build without `dev`: the shipped test cluster has no key of its own to trust.
fn dev_release_pubkeys() -> Vec<String> {
    if !cfg!(feature = "dev") {
        return Vec::new();
    }
    let state = state_dir();
    let mut v: Vec<String> = super::relkey::run_key(&state)
        .ok()
        .map(|k| k.public())
        .into_iter()
        .collect();
    v.extend(super::relkey::dev_public_key(&state));
    v
}

/// A node program of one's own for process mode: the local settings' (the CLI: `$AZLIN_AZINIT`),
/// else the first found beside the running program, in its app bundle, in the checkout's builds,
/// PATH or Homebrew (`localcfg::discover`). Without a setting a node runs as azctl itself
/// ([`node_program`]).
///
/// # Errors
/// None chosen and none found, or the chosen one gone (`not_configured`).
pub fn azinit_exe() -> anyhow::Result<PathBuf> {
    super::localrun::path(crate::localcfg::Tool::Azinit)
}

/// How a wait for an address ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitEnd {
    /// It answered with a success.
    Answered,
    /// The process that was to answer ended first.
    Ended,
    /// Neither within the time.
    TimedOut,
    /// The run was told to stop: a start that changes this computer is not dropped at its await
    /// (OPS-CMD-2), so its waits are where it stops.
    Cancelled,
}

/// Waits until `url` answers with a success, while `alive` says the process that serves it
/// runs: a process that ended never answers, so its wait ends at once. A run that is told to
/// stop ends it too ([`WaitEnd::Cancelled`]).
pub async fn wait_http_while(url: &str, timeout: Duration, alive: impl Fn() -> bool) -> WaitEnd {
    let client = super::http::shared();
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if crate::ctx::cancelled() {
            return WaitEnd::Cancelled;
        }
        let probe = client.get(url).timeout(Duration::from_secs(2));
        if let Ok(r) = probe.send().await {
            if r.status().is_success() {
                return WaitEnd::Answered;
            }
        }
        if !alive() {
            return WaitEnd::Ended;
        }
        if tokio::time::Instant::now() >= deadline {
            return WaitEnd::TimedOut;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// Whether `url` answered within `timeout`; `false` also when the run was told to stop meanwhile.
pub async fn wait_http(url: &str, timeout: Duration) -> bool {
    wait_http_while(url, timeout, || true).await == WaitEnd::Answered
}

/// Whether the process `what` of `dir` runs; one without a pid file counts as running (there
/// is nothing to watch, so a wait for it waits its time).
pub fn process_runs(dir: &Path, what: &str) -> bool {
    read_pid(dir, what).is_none_or(pid_alive)
}

#[derive(Debug, Clone)]
pub struct UpOpts {
    pub processes: bool,
    pub nodes: u32,
    pub layout: String,
    pub no_token: bool,
    pub fast_raft: bool,
    pub disks_per_node: u32,
    pub extra_node_args: Vec<String>,
    /// Route every cluster connection through `azctl proxy` (partitions, latency, loss in chaos tests).
    pub fault_proxy: bool,
    /// The last node reports this release (canary routing, D53): test drives list it first, normal
    /// drives last.
    pub canary_release: Option<String>,
    /// VM mode: the kernel target (`cloud-x86` on x86 hosts, `qemu-arm64` on Apple silicon).
    pub target: Option<String>,
    /// The store the environment runs. `dev up` always names one. None, as some suites start it: told
    /// by its shape (one node with a larger layout is the v1 store's stage 0, anything else the block
    /// store).
    pub store: Option<super::devsim::StoreKind>,
}

/// Which of the local services a start runs: the settings' switches, and the start's own flags
/// (`--no-token` turns the token server off, `--fault-proxy` the fault proxy on).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Starts {
    pub token: bool,
    pub lb: bool,
    pub proxy: bool,
    pub ca: bool,
    pub sandbox: bool,
    pub relay: bool,
}

/// What a start of `opts` runs under the settings' `services`.
pub fn starts(services: &crate::localcfg::LocalServices, opts: &UpOpts) -> Starts {
    use crate::localcfg::Role;
    Starts {
        token: services.on(Role::TokenServer) && !opts.no_token,
        lb: services.on(Role::LoadBalancer),
        proxy: services.on(Role::FaultProxy) || opts.fault_proxy,
        ca: services.on(Role::LocalCa),
        sandbox: services.on(Role::PaymentSandbox),
        relay: services.on(Role::Relay),
    }
}

/// The environment's S3 endpoint: the load balancer, or without it the first server.
pub fn endpoint_url(lb: bool) -> String {
    let p = if lb {
        port(LB_PORT)
    } else {
        port(crate::localcfg::NODE_S3_PORT)
    };
    format!("http://127.0.0.1:{p}")
}

/// The dev provider's webhook secret in the state dir (the keychain's `<env>/token-webhook-secret`
/// elsewhere): what the dev token server checks `x-provider-signature` with
/// (`--webhook-secret`), what the local stack gives the Worker (`WEBHOOK_SECRET`) and what the
/// test suites sign with.
pub const WEBHOOK_SECRET_FILE: &str = "token-webhook-secret";

/// The dev token server's cash key (CONTRACT cash v1, `--cash-key`, the Worker's `CASH_KEY`): the
/// activation codes' MAC key, which `payments cash show` checks codes with.
pub const CASH_KEY_FILE: &str = "token-cash-key";

/// The local environment's own secrets repo in the state dir: a git repo encrypted to
/// [`AGE_IDENTITY_FILE`], made by [`throwaway_vault`]; `secrets::REPO_ENV` points every secrets
/// command of the environment at it.
pub const SECRETS_REPO_DIR: &str = "secrets";

/// The local environment's age test identity (0600): made for this environment, never an
/// operator's key, given to the secrets commands as the keychain's `secrets/age-identity`.
pub const AGE_IDENTITY_FILE: &str = "age-test-identity";

/// The local environment's secrets repo and test identity in `dir`, made once: the backup
/// export is encrypted to the repo's recipients and its drill and restore open it with the
/// identity, all without the operator's repo or keychain. A git repository made in-process
/// ([`super::secrets::init_repo`], no git program), so `secrets set` commits into it as into the
/// operator's and the Setup page reads each group's last change; the commands find it through
/// `secrets::REPO_ENV`.
pub fn throwaway_vault(dir: &Path) -> anyhow::Result<(PathBuf, String)> {
    let id_path = dir.join(AGE_IDENTITY_FILE);
    // a new identity only where none is: the throwaway vault's exports are encrypted to this one
    if !super::look::entry(&id_path)? {
        let id = super::secrets::Identity::generate();
        super::config::write_private(&id_path, id.text().as_bytes())?;
    }
    let identity = std::fs::read_to_string(&id_path)
        .map_err(|e| anyhow::anyhow!("{}: {e}", id_path.display()))?
        .trim()
        .to_string();
    let id = super::secrets::Identity::parse(&identity)
        .map_err(|e| anyhow::anyhow!("{}: {e}", id_path.display()))?;
    let repo = dir.join(SECRETS_REPO_DIR);
    std::fs::create_dir_all(&repo)?;
    super::secrets::init_repo(&repo)?;
    // the repo is this environment's alone, so its one key is the list, whatever this computer knows
    // of the operator's repo
    let public = id.public();
    super::secrets::lay_out(&repo, &public, &super::sealed_to::Knows::Own(id))?;
    super::secrets::commit(&repo, "secrets: the local environment's throwaway repo")?;
    Ok((repo, identity))
}

/// The postal address the dev token server gives for cash by post (`--cash-mail-to`, the Worker's
/// `CASH_MAIL_TO`): a placeholder, never anybody's real address.
pub const CASH_MAIL_TO_FILE: &str = "cash-mail-to.json";

/// The dev ACME account key in the state dir (base64 PKCS#8): the keychain's `dev/acme-account`,
/// the token server's `--acme-account-key`, the local Worker's `ACME_ACCOUNT_KEY`.
pub const ACME_ACCOUNT_FILE: &str = "acme-account";

/// The token of the mock CA's DNS API in the state dir: the token server's `--challenge-token`,
/// the local Worker's `CHALLENGE_ZONE_TOKEN`.
pub const ACME_ZONE_TOKEN_FILE: &str = "acme-zone-token";

/// The dev cash key ([`CASH_KEY_FILE`]); `None` before the dev state exists.
pub fn cash_key() -> Option<String> {
    let s = std::fs::read_to_string(state_dir().join(CASH_KEY_FILE)).ok()?;
    Some(s.trim().to_string()).filter(|s| !s.is_empty())
}

/// The dev webhook secret ([`WEBHOOK_SECRET_FILE`]); `None` before the dev state exists.
pub fn webhook_secret() -> Option<String> {
    let s = std::fs::read_to_string(state_dir().join(WEBHOOK_SECRET_FILE)).ok()?;
    Some(s.trim().to_string()).filter(|s| !s.is_empty())
}

/// The dev environment's own keychain-free secrets: everything is throwaway and lives in the state dir.
/// A file that cannot be written or read is said (the environment's next step then names what
/// is missing), never a panic.
fn dev_secret_env(dir: &Path) {
    if let Err(e) = dev_secrets_into_env(dir) {
        say!(
            "warning: the local environment's secrets in {}: {e:#}",
            dir.display()
        );
    }
    // Block box secrets and admin tokens of the dev env also go to files, through the same env override.
    crate::ctx::set_var("AZLIN_KEYCHAIN", "file");
    crate::ctx::set_var("AZLIN_CONFIG_DIR", dir.join("config"));
    if crate::ctx::var("AZLIN_KEYCHAIN_PASSPHRASE").is_err() {
        crate::ctx::set_var("AZLIN_KEYCHAIN_PASSPHRASE", "dev");
    }
}

/// The secrets for an environment that begins with an empty database. This program may have run another one in
/// the same folder a moment ago (AzCtl, or a test with one server and then one with three). The map key of
/// that one is gone from the folder but may still be in memory, and the new root key does not vouch for it.
fn secrets_of_a_new_environment(dir: &Path) {
    super::keychain::lock();
    dev_secret_env(dir);
}

/// [`dev_secret_env`]'s files, made once (0600) and read into `AZLIN_SECRET_DEV_*`.
fn dev_secrets_into_env(dir: &Path) -> anyhow::Result<()> {
    // the Setup page and `secrets` write these before any start: they make the folder the stack's, or
    // write nothing into one that holds other things
    super::statedir::StateDir::at(dir).make()?;
    // The keychain module reads AZLIN_SECRET_<NAME>; point the dev env's secrets at files in the state dir.
    let made_once = |path: &Path, value: &dyn Fn() -> String| -> anyhow::Result<()> {
        // a key or a token the stack's data was made with is made once: a stat that fails is no "not yet"
        if !super::look::entry(path)? {
            super::config::write_private(path, value().as_bytes())?;
        }
        Ok(())
    };
    let seed_path = dir.join("jwt-seed");
    made_once(&seed_path, &|| azlin_proto::keys::Seed::generate().to_b64())?;
    let master_path = dir.join("token-master");
    made_once(&master_path, &|| {
        azlin_proto::b64(&azlin_proto::random_vec(32))
    })?;
    // the dev provider's webhook secret: the token server checks `x-provider-signature` with it
    let hook_path = dir.join(WEBHOOK_SECRET_FILE);
    made_once(&hook_path, &|| {
        format!(
            "whsec_{}",
            azlin_proto::b64url(&azlin_proto::random_vec(32))
        )
    })?;
    // cash by post (CONTRACT cash v1): the codes' key, and a placeholder address
    let cash_path = dir.join(CASH_KEY_FILE);
    made_once(&cash_path, &|| {
        format!("cash_{}", azlin_proto::b64url(&azlin_proto::random_vec(32)))
    })?;
    let mail_to = dir.join(CASH_MAIL_TO_FILE);
    made_once(&mail_to, &|| {
        serde_json::json!({
            "name": "Azlin local test environment",
            "lines": ["This is a placeholder address", "Nothing posted here arrives"],
        })
        .to_string()
    })?;
    // the nodes' certificates against the mock CA: the ACME account key (the keychain's
    // dev/acme-account, the token server's --acme-account-key) and the challenge zone's token
    let acme_path = dir.join(ACME_ACCOUNT_FILE);
    if !super::look::entry(&acme_path)? {
        let key = super::acme::AccountKey::generate()?;
        super::config::write_private(&acme_path, azlin_proto::b64(key.pkcs8()).as_bytes())?;
    }
    let zone_token_path = dir.join(ACME_ZONE_TOKEN_FILE);
    made_once(&zone_token_path, &|| {
        format!("zone_{}", azlin_proto::b64url(&azlin_proto::random_vec(24)))
    })?;
    // the keys first: a secrets repo that cannot be made must not hide the control plane's key
    let secrets = [
        ("jwt-seed", seed_path),
        ("token-master", master_path),
        (WEBHOOK_SECRET_FILE, hook_path),
        (CASH_KEY_FILE, cash_path),
        (ACME_ACCOUNT_FILE, acme_path),
    ];
    for (name, path) in secrets {
        let v = std::fs::read_to_string(&path)
            .map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?
            .trim()
            .to_string();
        crate::ctx::set_var(
            format!(
                "AZLIN_SECRET_{}_{}",
                DEV_ENV.to_ascii_uppercase(),
                name.to_ascii_uppercase().replace('-', "_")
            ),
            v,
        );
    }
    let (repo, identity) = throwaway_vault(dir)?;
    crate::ctx::set_var(super::secrets::REPO_ENV, &repo);
    crate::ctx::set_var(
        super::keychain::env_name(super::secrets::IDENTITY_SECRET),
        identity,
    );
    Ok(())
}

/// Starts the environment; while it runs the state dir holds `up.json` (the status light's
/// `starting`), and after a failure the reason (`failed`).
pub async fn up(opts: UpOpts) -> anyhow::Result<()> {
    up_sized(opts, &super::devsim::Sizing::default()).await
}

/// [`up`] with what a preset sized: the VMs' memory, the directory disks' size, the disk
/// controller that takes new disks. A fresh start that would not fit this machine's memory is
/// refused before anything starts (and before the light says `starting`).
pub async fn up_sized(opts: UpOpts, sizing: &super::devsim::Sizing) -> anyhow::Result<()> {
    up_with(opts, sizing, &super::localrun::settings()).await
}

/// [`up_sized`] with the local settings `local` instead of the run's: the stack starts the
/// services its plan turns on, and the databases' engine it planned with.
pub async fn up_with(
    opts: UpOpts,
    sizing: &super::devsim::Sizing,
    local: &crate::localcfg::LocalConfig,
) -> anyhow::Result<()> {
    up_native(opts, sizing, local, &NativeOpts::default()).await
}

/// What the caller of [`up_native`] decides about `azlin/1` on the nodes.
#[derive(Debug, Clone, Default)]
pub struct NativeOpts {
    /// Where the signed map says that apps reach the first servers, one address for each in the order of `up`.
    /// None: where they listen ([`udp_of`]). Example: a test holds these ports and passes on what it wants.
    /// It cuts the line to a server, and a client that has read the map knows no other way to it.
    pub in_the_map: Option<Vec<SocketAddr>>,
    pub datacenters: Datacenters,
}

/// In how many datacenters the servers of the first map are.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Datacenters {
    /// All in one. The others take over the pieces of a missing server at once.
    #[default]
    One,
    /// Three servers, each alone in its own. The two others take over the pieces of a missing one only
    /// after a few minutes, since a whole datacenter is away.
    OneServerEach,
}

/// [`up_with`] with the caller's own `native`. An environment that is there already keeps what it has.
///
/// # Errors
/// What [`up_with`] returns.
pub async fn up_native(
    opts: UpOpts,
    sizing: &super::devsim::Sizing,
    local: &crate::localcfg::LocalConfig,
    native: &NativeOpts,
) -> anyhow::Result<()> {
    if dev_json_present()? {
        // the environment is kept (as after a restart of the computer): what of it does not run
        // starts again with its data, nothing is planned again
        match super::stack::resume().await {
            Ok(_) => return Ok(()),
            // M51: its control database does not fit this build: made again as a first start
            Err(e) if e.downcast_ref::<super::stack::MadeAgain>().is_some() => {}
            Err(e) => return Err(e),
        }
    }
    super::devsim::check_up_memory(&opts, sizing)?;
    // before the first file: `up.json` in a folder is one of the proofs that it may be wiped later
    super::statedir::StateDir::locate()?.make()?;
    let mode = if opts.processes { "processes" } else { "vms" };
    super::devenv::mark_starting(mode, &opts.layout);
    let r = up_inner(opts, sizing, local, native).await;
    super::devenv::mark_done(&r);
    r
}

async fn up_inner(
    opts: UpOpts,
    sizing: &super::devsim::Sizing,
    local: &crate::localcfg::LocalConfig,
    native: &NativeOpts,
) -> anyhow::Result<()> {
    // the load balancer, the databases and the nodes are roles of this program: without them the nodes
    // came up and nothing listened on the endpoint
    if !cfg!(feature = "local") {
        return Err(super::out::err(
            super::out::REFUSED,
            "this azctl was built without the local test cluster: build it with --features local",
        ));
    }
    let vm_target = if opts.processes {
        None
    } else {
        let t = super::vm::Target::chosen(
            opts.target.as_deref(),
            super::localrun::settings().vms.profile.as_deref(),
        )?;
        t.kernel()?;
        super::vm::qemu_ready(&t)?;
        Some(t)
    };
    let state = super::statedir::StateDir::locate()?;
    state.make()?;
    let dir = state.path().to_path_buf();
    if dev_json_present()? {
        say!(
            "dev environment already up ({}); run `azctl dev down` first",
            dev_json_path().display()
        );
        return Ok(());
    }
    // the commands after this one find the environment's ports without the variable
    record_port_base(&dir, port_base())?;
    // the test drives of a previous environment are gone with it
    let _ = std::fs::remove_file(super::devenv::drives_path());
    // a previous environment's database and node directories (after `dev down` without --wipe)
    // would clash with the fresh block row; the dev state is throwaway, so start clean
    if super::look::present(&dir.join("sqld"))? || super::look::present(&dir.join("nodes"))? {
        say!(
            "wiping the previous environment's state in {}",
            dir.display()
        );
        // only a folder this stack made: the state folder is never `.`, the home folder or a
        // folder of other things (REVIEW28 C2-21)
        state.wipeable()?.wipe_previous();
        // a process that runs keeps its pid file and its log (the stack's mock host, started
        // before this; a stray, which `dev down` can then still stop)
        let live: Vec<String> = std::fs::read_dir(&dir)?
            .flatten()
            .filter_map(|f| {
                let name = f.file_name().to_string_lossy().to_string();
                let stem = name.strip_suffix(".pid")?.to_string();
                read_pid(&dir, &stem).is_some_and(pid_alive).then_some(stem)
            })
            .collect();
        for f in std::fs::read_dir(&dir)?.flatten() {
            let name = f.file_name().to_string_lossy().to_string();
            let stem = name.rsplit_once('.').map_or(name.as_str(), |(s, _)| s);
            if live.iter().any(|l| l == stem) {
                continue;
            }
            if name.ends_with(".log") || name.ends_with(".pid") || name.ends_with(".jwt") {
                let _ = std::fs::remove_file(f.path());
            }
        }
    }
    secrets_of_a_new_environment(&dir);
    let (k, m, n, v1) = block_layout(&opts)?;
    let run = starts(&local.services, &opts);
    // the services' own ports, so later commands on this state find them
    record_own_ports(&dir, &local.services)?;
    let relay = iroh_relay_url(run.relay);

    // 1. the control plane's database (azctl's stand-in for Turso, or sqld) with JWT auth
    let seed = control::jwt_seed(DEV_ENV).ok_or_else(|| {
        anyhow::anyhow!(
            "the local environment's control-plane key is missing; see the warning above about {}",
            dir.display()
        )
    })?;
    std::fs::write(dir.join("jwt.pub.pem"), control::jwt_public_pem(&seed))?;
    let db = local.db.clone();
    spawn_control_db(&dir, &db)?;
    say!(
        "the control plane's database: starting on 127.0.0.1:{} ({})",
        port(SQLD_PORT),
        db_words(&db)
    );
    if !wait_http(
        &format!("http://127.0.0.1:{}/health", port(SQLD_PORT)),
        Duration::from_secs(30),
    )
    .await
    {
        anyhow::bail!(
            "the control plane's database did not come up; see {}",
            dir.join("sqld.log").display()
        );
    }

    // 2. schema, block, secrets, nodes
    let admin_jwt =
        control::mint_jwt(&seed, "rw", azinit::util::now() + 365 * 86_400, Some("ctl"))?;
    super::config::write_private(&dir.join("admin.jwt"), admin_jwt.as_bytes())?;
    let ctl = Ctl::with_token(&control_url(), Some(admin_jwt), DEV_ENV);
    let n_stmts = ctl.apply_schema().await?;
    say!("schema: {n_stmts} statements applied");
    // the checked-in hardware profiles, so the dev nodes' rows and the test images name them
    super::profiles::register(&ctl, &[], false).await?;
    let endpoint = endpoint_url(run.lb);
    let (block, box_key) = ctl.block_create("b1", &endpoint, k, m, "local").await?;
    let master = ctl.token_master()?;
    let epochs = ctl.block_secrets_rotate(&block, &master).await?;
    say!(
        "block b1: id {} layout {}+{} secrets for epochs {:?}",
        block.id,
        k,
        m,
        epochs
    );
    // the nodes' own certificates: the mock CA's root for their [tls] extra_roots (register_node
    // reads it), and their names under a test domain (signed tls_domains), ordered by the token
    // server from the mock
    super::testing::acme_mock::make_root(&dir)?;
    ctl.node_config_set(
        azlin_proto::acme::node::TLS_DOMAINS_KEY,
        super::testing::acme_mock::LOCAL_DOMAIN,
    )
    .await?;
    // what `server add` does before a server boots: the operator's inventory key announced, so
    // the nodes seal their disks' serials into their hardware reports and `disk burnin` and
    // `server confirm` can name a disk by the serial on its label
    super::servers::inventory_key_announced(&ctl, DEV_ENV).await?;
    let mut nodes = Vec::new();
    for slot in 0..n {
        // Peers reach a node through the proxy listener; the node itself binds the real port.
        let spec = NodeSpec {
            slot,
            name: format!("n{}", slot + 1),
            idx: slot as u16,
            proxy_port: run.proxy.then_some(port(PROXY_BASE_PORT) + slot as u16),
            release_override: (slot + 1 == n)
                .then(|| opts.canary_release.clone())
                .flatten(),
            disks: opts.disks_per_node,
            vm: vm_target.is_some(),
            iroh_relay: relay.clone(),
            beyond_layout: false,
        };
        nodes.push(register_node(&ctl, &block, &box_key, spec).await?);
    }
    // a preset's small directory disks: what each reports as its size, read at every start
    if let (Some(bytes), None) = (sizing.disk_bytes, &vm_target) {
        for nd in &nodes {
            write_disk_total(nd, bytes)?;
        }
    }
    // test drives: one normal, one canary
    let quota = control::parse_size("100GB")?;
    ctl.bucket_create(
        "d-devtest",
        &block,
        quota,
        false,
        azlin_proto::units::Days::new(14),
    )
    .await?;
    ctl.bucket_create(
        "d-devcanary",
        &block,
        quota,
        true,
        azlin_proto::units::Days::new(14),
    )
    .await?;
    // the ops bucket: the leader's event archives (§7.8)
    ctl.bucket_create(
        "azlin-ops",
        &block,
        quota,
        false,
        azlin_proto::units::Days::new(365),
    )
    .await?;

    // made before the first node starts, which reads the root's name at its start
    let map_root = if v1 {
        let (key, _) = super::map::key_init(&ctl, DEV_ENV).await?;
        Some(key.root())
    } else {
        None
    };
    let token_url = format!("http://127.0.0.1:{}", port(TOKEN_PORT));
    let mut dev = DevJson {
        mode: if vm_target.is_some() {
            "vms".into()
        } else {
            "processes".into()
        },
        target: vm_target.as_ref().map(|t| t.name().to_string()),
        nodes: nodes.clone(),
        layout: opts.layout.clone(),
        block: "b1".into(),
        block_id: block.id,
        endpoint: endpoint.clone(),
        control_url: control_url(),
        token_url: token_url.clone(),
        test_bucket: "d-devtest".into(),
        canary_bucket: "d-devcanary".into(),
        created_at: azinit::util::now(),
        fast_raft: opts.fast_raft,
        extra_node_args: opts.extra_node_args.clone(),
        proxy_admin: run
            .proxy
            .then(|| format!("127.0.0.1:{}", port(PROXY_ADMIN_PORT))),
        canary_release: opts.canary_release.clone(),
        disks_per_node: opts.disks_per_node.max(1),
        vm_memory_mb: local.vms.memory_mb.or(sizing.vm_memory_mb),
        vm_cpus: local.vms.cpus,
        iroh_relay: relay.clone(),
        pay_sandbox: run.sandbox.then(sandbox_url),
        preset: sizing.preset.map(|p| p.name().to_string()),
        store: if v1 {
            super::devsim::StoreKind::V1
        } else {
            super::devsim::StoreKind::Block
        }
        .name()
        .to_string(),
        hotplug: sizing.hotplug && vm_target.is_some(),
        disk_bytes: if vm_target.is_some() {
            None
        } else {
            sizing.disk_bytes
        },
        load_balancer: run.lb,
        db: Some(db),
        map_root,
    };

    // 3. the fault proxy and the relay, then the nodes
    if run.proxy {
        spawn_proxy(&dir, &dev)?;
        say!("fault proxy: admin 127.0.0.1:{}", port(PROXY_ADMIN_PORT));
    }
    if run.relay {
        spawn_relay(&dir)?;
        if let Some(url) = &relay {
            say!("relay: {url}");
        }
    }
    if v1 {
        if let Some(nd) = nodes.first() {
            offsite_for_dev(nd, vm_target.is_some())?;
        }
    }
    for nd in &nodes {
        say!("{}: starting", nd.name);
        spawn_node(&dev, nd)?;
    }
    say!("nodes: {} started", nodes.len());
    if v1 {
        let shape = crate::localcfg::Shape {
            servers: n,
            disks_per_server: opts.disks_per_node,
            k: crate::localcfg::v1_layout().0,
            m: crate::localcfg::v1_layout().1,
        };
        let disks = opts.disks_per_node as usize;
        first_map(&ctl, &nodes, disks, &shape, native).await?;
    }

    // 4. the load balancer
    if run.lb {
        spawn_lb(&dir, &nodes)?;
        say!("load balancer: starting on 127.0.0.1:{}", port(LB_PORT));
    } else {
        say!("load balancer: off; the endpoint is the first server, {endpoint}");
    }

    // 5. the local CA, then the token server that renews against it
    if run.ca {
        spawn_acme(&dir)?;
        let directory = acme_directory();
        if wait_http(&directory, Duration::from_secs(15)).await {
            say!("local CA: {directory}");
        } else {
            say!(
                "local CA did not come up (the nodes keep plain HTTP); see {}",
                dir.join("acme.log").display()
            );
        }
    } else {
        say!("local CA: off; the nodes keep plain HTTP");
    }
    // the payment sandbox the token server sells through (fake-stripe, fake-gocardless,
    // fake-dlocal, fake-ebanx)
    if run.sandbox {
        spawn_sandbox(&dir, &dev)?;
        let sandbox = sandbox_url();
        if wait_http(&format!("{sandbox}/health"), Duration::from_secs(15)).await {
            say!("payment sandbox: {sandbox} (test cards and test IBANs only)");
        } else {
            say!(
                "payment sandbox did not come up (provider checkouts fail); see {}",
                dir.join("sandbox.log").display()
            );
        }
    } else {
        say!("payment sandbox: off; the token server sells through its own checkout only");
    }
    if run.token {
        spawn_token(&dir, &dev)?;
        say!("token server: starting on {token_url}");
    }

    // 6. wait for health
    let mut ok = true;
    for nd in &nodes {
        let boot = Duration::from_secs(if vm_target.is_some() { 600 } else { 90 });
        if super::ops::dev_admin_wait(nd, boot, true).await {
            say!("{}: healthy (s3 :{}, admin :{})", nd.name, nd.s3, nd.admin);
        } else {
            say!(
                "{}: NOT healthy after 90 s; see {}/s3d.log",
                nd.name,
                nd.dir
            );
            ok = false;
        }
    }
    if run.token && !wait_http(&format!("{token_url}/v1/tiers"), Duration::from_secs(30)).await {
        say!(
            "token server: NOT healthy; see {}",
            dir.join("token.log").display()
        );
    }
    // the load balancer must see every node healthy before anyone uses the endpoint
    let lb_client = super::http::client(Duration::from_secs(2))?;
    let mut lb_healthy = !run.lb;
    for _ in 0..if run.lb { 60 } else { 0 } {
        if let Ok(r) = lb_client
            .get(format!("http://127.0.0.1:{}/status", port(LB_ADMIN_PORT)))
            .send()
            .await
        {
            if let Ok(v) = azinit::util::http::json_capped::<serde_json::Value>(
                r,
                azinit::util::http::ANSWER_MAX,
            )
            .await
            {
                if v["healthy"].as_array().map(|a| a.len()).unwrap_or(0) == nodes.len() {
                    lb_healthy = true;
                    break;
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    if !lb_healthy {
        say!(
            "load balancer: NOT every node healthy behind 127.0.0.1:{}; see {}",
            port(LB_PORT),
            dir.join("lb.log").display()
        );
        ok = false;
    }
    dev.nodes = nodes;
    super::config::write_private(&dev_json_path(), &serde_json::to_vec_pretty(&dev)?)?;
    say!(
        "\nendpoint {endpoint} (load balancer), control {}, token server {}",
        dev.control_url,
        dev.token_url
    );
    say!("next: `azctl test e2e --processes`, or `curl -X POST {}/v1/drives -d '{{\"tier\":\"100GB\"}}'`", dev.token_url);
    anyhow::ensure!(ok, "some nodes did not become healthy");
    Ok(())
}

/// The cluster the dev nodes read their maps from (node.toml `[map] cluster`'s default).
pub const DEV_CLUSTER: &str = "eu1";

/// The block a `dev up` makes (k, m), its node count, and whether the environment runs the v1
/// store: the servers of a cluster map (`store`, else stage 0's shape: `--nodes 1` with a larger
/// layout), whose disks the map places every chunk's pieces over. Their block then has a slot per
/// server and no parity (N+0): the map, not the block, decides where pieces go, and the block's
/// rows make the servers one metadata group from their start, before the first map lists them.
pub fn block_layout(opts: &UpOpts) -> anyhow::Result<(u32, u32, u32, bool)> {
    let (k, m) = control::parse_layout(&opts.layout)?;
    let v1 = match opts.store {
        Some(store) => store == super::devsim::StoreKind::V1,
        None => opts.nodes == 1 && k + m > 1,
    };
    if v1 {
        let servers = opts.nodes.max(1);
        let shape = crate::localcfg::Shape {
            servers,
            disks_per_server: opts.disks_per_node,
            k: crate::localcfg::v1_layout().0,
            m: crate::localcfg::v1_layout().1,
        };
        shape.check(super::devsim::StoreKind::V1).map_err(|e| {
            super::out::err(
                super::out::USAGE,
                format!(
                    "{e} (--nodes {servers}, --disks-per-node {})",
                    opts.disks_per_node
                ),
            )
        })?;
        return Ok((servers, 0, servers, true));
    }
    let n = if opts.nodes == 0 { k + m } else { opts.nodes };
    anyhow::ensure!(
        n == k + m,
        "a {n}-node block needs layout k+m = {n}, not {}",
        opts.layout
    );
    Ok((k, m, n, false))
}

/// The stage 0 node's off-site target: `AZLIN_DEV_DAV` when set, else the WebDAV stand-in
/// started here (the mock host's, on 8797, its fault admin on 8798, on the default port base), so every stage 0
/// environment keeps an off-site copy as the first server does. Written into the node's
/// node.toml as the node reaches it (a VM at the slirp address). Without the stand-in the node
/// keeps no copy, and `azctl check` says so.
fn offsite_for_dev(nd: &DevNode, vm: bool) -> anyhow::Result<()> {
    let set = crate::ctx::var(DEV_DAV_ENV)
        .ok()
        .filter(|u| !u.trim().is_empty());
    let url = match set {
        Some(url) => url,
        None => match start_dav(port(8797), port(8798)) {
            Ok(url) => {
                crate::ctx::set_var(DEV_DAV_ENV, &url);
                url
            }
            Err(e) => {
                say!("no off-site target for {} ({e}): it keeps no copy", nd.name);
                return Ok(());
            }
        },
    };
    let path = Path::new(&nd.dir).join("node.toml");
    let mut toml = azlin_proto::node_toml::NodeToml::parse(&std::fs::read_to_string(&path)?)?;
    toml.offsite.url = Some(guest_url(&url, vm));
    super::config::write_node_toml(&path, &toml)?;
    Ok(())
}

/// A dev node's `GET /admin/disks/life`.
async fn disk_life(nd: &DevNode) -> Result<azlin_proto::admin_doc::DiskLifeDoc, String> {
    super::testing::dev_helpers::admin_doc(nd, "/admin/disks/life").await
}

/// The size the stage-0 map gives each directory or virtual disk, the one `server confirm`
/// gives a stand-in disk that joins later. The bytes land on this computer's disk; the number
/// only feeds placement weights and the capacity gate.
pub const STAGE0_DISK_GB: u32 = azlin_proto::inventory::STAND_IN_DISK_GB;

/// Burns in the `disks` data disks of `nd` as an operator does, as its disk monitor reports them
/// (label and tag; directories in process mode, the VM's virtual disks as init mounted them), each
/// with its wipe confirmed by its tag (a directory or a virtual disk takes seconds), and returns
/// them as (label, tag) once every burn-in passed.
async fn burn_in_all(nd: &DevNode, disks: usize) -> anyhow::Result<Vec<(String, String)>> {
    // the disk monitor reports the disks once the node read its control rows and init mounted
    // them; a VM boots first
    let deadline = std::time::Instant::now() + Duration::from_secs(300);
    let rows: Vec<(String, String)> = loop {
        let last = match disk_life(nd).await {
            Ok(v) => {
                let rows: Vec<(String, String)> = v
                    .disks
                    .iter()
                    .filter(|d| !d.tag.is_empty())
                    .map(|d| (d.label.clone(), d.tag.clone()))
                    .collect();
                if rows.len() >= disks {
                    break rows;
                }
                format!("{} disks reported", rows.len())
            }
            Err(e) => e,
        };
        anyhow::ensure!(
            std::time::Instant::now() < deadline,
            "{}: its disk monitor did not report {disks} disks within 5 minutes ({last})",
            nd.name
        );
        tokio::time::sleep(Duration::from_secs(1)).await;
    };
    for (label, tag) in &rows {
        let body = serde_json::json!({ "disk": label, "confirm": tag, "wipe": true });
        super::testing::dev_helpers::admin_post(nd, "/admin/disks/burnin", body)
            .await
            .map_err(|e| anyhow::anyhow!("{}: burn-in of {label}: {e}", nd.name))?;
    }
    say!("{}: burning in {} disks", nd.name, rows.len());
    let deadline = std::time::Instant::now() + Duration::from_secs(300);
    loop {
        let v = disk_life(nd)
            .await
            .map_err(|e| anyhow::anyhow!("{}: {e}", nd.name))?;
        use azlin_proto::inventory::BurnInResult;
        let failed: Vec<String> = v
            .burnins
            .iter()
            .filter(|r| matches!(r.result, Some(BurnInResult::Failed | BurnInResult::Aborted)))
            .map(|r| format!("{} ({})", r.label, r.reason))
            .collect();
        anyhow::ensure!(failed.is_empty(), "burn-in failed: {}", failed.join(", "));
        let passed = v
            .burnins
            .iter()
            .filter(|r| r.result == Some(BurnInResult::Passed))
            .count();
        if passed >= rows.len() {
            break;
        }
        anyhow::ensure!(
            std::time::Instant::now() < deadline,
            "{}: {passed} of {} burn-ins passed after 5 minutes",
            nd.name,
            rows.len()
        );
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    Ok(rows)
}

/// What whoever asks gets on a local cluster. A cluster on real servers begins with invitations; here nobody else can
/// ask, and an app that is tried out needs an account at once. `azctl map sign-up` changes it as on any other cluster.
const FREE_ACCOUNT: FreeAccount = FreeAccount {
    kind: AccountKind::Personal,
    bytes: ByteSize::gib(8).get(),
    seats: 1,
};

/// The first map of the v1 store's `nodes`, the operator's flow in a few seconds: every
/// server's disks burned in at once ([`burn_in_all`]), then one map with all of them `In` under
/// the rule of `shape` ([`super::devsim::first_map_of`]), signed with the dev map key and published. The
/// servers take it on their next poll and open their disks; their metadata group formed from the
/// block's rows already, with the same members the map names. `native` says where apps reach the
/// servers and in which datacenters they are.
async fn first_map(
    ctl: &Ctl,
    nodes: &[DevNode],
    disks: usize,
    shape: &crate::localcfg::Shape,
    native: &NativeOpts,
) -> anyhow::Result<()> {
    use azlin_proto::placement::map::Rule;
    let (dcs, rule): (&[&str], Rule) = match native.datacenters {
        Datacenters::One => (&[super::devsim::DEV_DC], shape.rule()),
        Datacenters::OneServerEach => {
            anyhow::ensure!(
                nodes.len() == 3,
                "one server in each of three datacenters needs three servers, not {}",
                nodes.len()
            );
            let dcs: &[&str] = &[super::devsim::DEV_DC, "dev2", "dev3"];
            (dcs, Rule::THREE_DCS_ONE_SERVER)
        }
    };
    let burned =
        futures::future::try_join_all(nodes.iter().map(|nd| burn_in_all(nd, disks))).await?;
    let (key, _) = super::map::key_init(ctl, DEV_ENV).await?;
    let mut servers = Vec::new();
    for (number, (nd, rows)) in nodes.iter().zip(burned).enumerate() {
        let row = ctl.node_by_name(&nd.name).await?;
        let tags = rows.into_iter().map(|(_, tag)| tag).collect();
        let udp = match &native.in_the_map {
            None => udp_of(nd, &row),
            Some(held) => match held.get(number) {
                Some(address) => vec![*address],
                None => anyhow::bail!("{}: there is no address for it in the map", nd.name),
            },
        };
        // the datacenter's id is the map's to give; first_map_of sets it
        servers.push((super::map::server_from_node(&row, 0, udp)?, tags));
    }
    let mut m = super::devsim::first_map_of(
        DEV_CLUSTER,
        dcs,
        key.root(),
        rule,
        azinit::util::now(),
        STAGE0_DISK_GB,
        servers,
    )?;
    super::map::set_sign_up(&mut m, SignUp::Free(FREE_ACCOUNT))?;
    // the metadata group takes no map without one, and then nobody opens an account
    let from = m.created_at;
    super::payments_key::name_first(&mut m, DEV_ENV, from)?;
    // no named voters: every server of the map votes, so the servers `dev node add` adds later
    // join the metadata group when a map lists them
    let signed = key
        .sign(&m)
        .map_err(|e| anyhow::anyhow!("signing the first map: {e}"))?;
    super::map::publish(ctl, &signed).await?;
    for w in super::map::seal_keys(ctl, &signed).await {
        say!("  {w}");
    }
    say!(
        "cluster map {DEV_CLUSTER} epoch {}: {} servers, {} disks, at most {} pieces of a chunk per server",
        m.epoch,
        m.servers.len(),
        m.disks.len(),
        m.rule().max_per_server
    );
    // a server opens placed storage on its next look at the map; until then it has no store to
    // serve S3 from, so `up` is done once every one has
    let deadline = std::time::Instant::now() + Duration::from_secs(180);
    for nd in nodes {
        while !super::testing::dev_helpers::placed(nd)
            .await
            .unwrap_or(false)
        {
            anyhow::ensure!(
                std::time::Instant::now() < deadline,
                "{}: no placed storage 180 s after the map",
                nd.name
            );
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        say!("{}: placed storage on", nd.name);
    }
    name_the_group_key(ctl, &key, &m, deadline).await
}

/// Puts the key of the metadata group into the map. A server makes it when it has the first map, so it can stand only in the second one. As
/// long as no map names it nobody gets a credential: the client has no key with which it could check one.
async fn name_the_group_key(
    ctl: &Ctl,
    key: &azlin_proto::placement::sign::MapKey,
    first: &azlin_proto::placement::map::ClusterMap,
    deadline: std::time::Instant,
) -> anyhow::Result<()> {
    use super::map::trusted;
    let found = loop {
        match trusted::first_group_key(ctl, first, None).await {
            Ok(found) => break found,
            Err(why) if std::time::Instant::now() > deadline => return Err(why),
            Err(_not_made_yet) => tokio::time::sleep(Duration::from_secs(1)).await,
        }
    };
    let mut next = first.successor(azinit::util::now());
    let from = next.created_at;
    trusted::name_group_key(&mut next, &found.key, from)?;
    let signed = key
        .sign(&next)
        .map_err(|e| anyhow::anyhow!("signing the map with the key of the metadata group: {e}"))?;
    super::map::publish(ctl, &signed).await?;
    say!(
        "the map names the key of the metadata group, which {} has made",
        found.name
    );
    Ok(())
}

/// One node of the dev environment to register (`dev up`, `add_block`, `replace_node`).
pub struct NodeSpec {
    pub slot: u32,
    pub name: String,
    /// The port index: s3 9001+idx, cluster 17001+idx, admin 9101+idx, `azlin/1` 12611+idx on UDP (on
    /// the default port base).
    pub idx: u16,
    pub proxy_port: Option<u16>,
    pub release_override: Option<String>,
    pub disks: u32,
    /// A QEMU VM (`dev up --vms`): peers and the control plane at the slirp host address.
    pub vm: bool,
    /// The iroh relay the node homes on, as the host reaches it (dev.json `iroh_relay`, from
    /// `AZLIN_DEV_IROH_RELAY` at `up`); none: n0's public relays. Every node of the environment
    /// takes the same one, also the ones added or replaced after `up`, whose caller may not have
    /// the variable set.
    pub iroh_relay: Option<String>,
    /// A server of the v1 cluster joining its block past the block-store layout
    /// ([`Ctl::node_add_at`]).
    pub beyond_layout: bool,
}

/// Registers one node (node row, sealed block key, admin token, node.toml in its directory) the
/// way every dev path does it; the caller spawns it. One implementation for processes and VMs.
pub async fn register_node(
    ctl: &Ctl,
    block: &super::signed::Signed<azlin_proto::control::Block>,
    box_key: &azlin_proto::keys::BoxKey,
    spec: NodeSpec,
) -> anyhow::Result<DevNode> {
    let ndir = state_dir().join("nodes").join(&spec.name);
    std::fs::create_dir_all(&ndir)?;
    let data_dirs: Vec<String> = (0..spec.disks.max(1))
        .map(|i| {
            ndir.join(format!("azlin-data{i}"))
                .to_string_lossy()
                .to_string()
        })
        .collect();
    let ports = Ports {
        s3: port(9001) + spec.idx,
        cluster: port(17001) + spec.idx,
        admin: port(9101) + spec.idx,
    };
    // peers reach this node through the proxy listener when there is one
    let advertised_cluster = spec.proxy_port.unwrap_or(ports.cluster);
    // VMs: peers and the control plane are host ports seen from the guest at 10.0.2.2
    let (cluster_addr, ctl_url, node_ports, node_dirs) = if spec.vm {
        (
            format!("{}:{advertised_cluster}", super::vm::SLIRP_HOST),
            guest_url(&control_url(), true),
            Ports::default(),
            vec![],
        )
    } else {
        (
            format!("127.0.0.1:{advertised_cluster}"),
            control_url(),
            ports.clone(),
            data_dirs,
        )
    };
    let (node, mut toml) = ctl
        .node_add_at(
            block,
            box_key,
            spec.slot,
            &spec.name,
            &cluster_addr,
            &format!("http://127.0.0.1:{}", ports.s3),
            Some("127.0.0.1"),
            None,
            None,
            node_ports,
            node_dirs,
            Some(ctl_url),
            Dev {
                poll_interval_secs: Some(DEV_POLL_SECS),
                release_override: spec.release_override.clone(),
                release_pubkeys: dev_release_pubkeys(),
                upgrade_poll_secs: Some(azlin_proto::units::Secs::new(2)),
                drain_secs: Some(DEV_DRAIN_SECS),
                generation_overlap_secs: azlin_proto::units::Secs::from_i64(
                    dev_generation_overlap(),
                ),
                admin_token_lifetime_secs: dev_admin_token_lifetime()
                    .and_then(azlin_proto::units::Secs::from_i64),
                ..Default::default()
            },
            spec.beyond_layout,
        )
        .await?;
    // the node runs as the VM profile of this machine's arch: the images it may install cover it
    let profile = super::vm::Target::native().slug.to_string();
    ctl.node_change(node.id, |row| row.profile = Some(profile.clone()))
        .await?;
    // the v1 store's stage 0 when a test asks for it: a directory as the metadata group's SSD
    if !spec.vm && crate::ctx::var(DEV_META_SSD_ENV).is_ok_and(|v| v == "1") {
        let ssd = ndir.join("ssd");
        std::fs::create_dir_all(&ssd)?;
        toml.meta.dir = Some(ssd.display().to_string());
    }
    // the mock ACME CA's root: the node checks its own certificate against it (TLS stays off in
    // the local stack; /admin/status shows the certificate)
    let root = state_dir().join(super::testing::acme_mock::ROOT_FILE);
    // the file exists only after the mock ACME CA ran; no file is no mock CA, and a node then trusts
    // the public roots only
    // policy: no mock CA root file is no mock CA
    let acme_root = std::fs::read_to_string(&root).ok();
    apply_stack_overrides(&mut toml, spec.vm, spec.iroh_relay.as_deref(), acme_root);
    let (native, native_port) = native_of(spec.vm, spec.idx);
    toml.native = Some(native);
    let shape = shape_of(&toml);
    super::config::write_node_toml(&ndir.join("node.toml"), &toml)?;
    ctl.node_toml_written(&spec.name);
    Ok(DevNode {
        id: node.id,
        name: spec.name.clone(),
        slot: spec.slot,
        s3: ports.s3,
        cluster: ports.cluster,
        admin: ports.admin,
        dir: ndir.to_string_lossy().to_string(),
        admin_token: ctl.node_admin_token(&spec.name).unwrap_or_default().into(),
        admin_token_next: None,
        proxy_port: spec.proxy_port,
        shape,
        native: native_port.map(|port| NativeDoor {
            address: (std::net::Ipv4Addr::LOCALHOST, port).into(),
            node: node.mesh_id.clone(),
        }),
    })
}

/// The `[native]` of the node with the port index `idx`, and the UDP port of this computer at which it
/// is reached. It takes the credentials of its own cluster and no others.
///
/// A process listens on this computer alone, on a port of its own that stays the same over its
/// restarts, so a client finds it again. A VM is a machine of its own and listens as a server does; it
/// has no port here, because QEMU passes it the TCP ports of [`spawn_vm`] only.
fn native_of(vm: bool, idx: u16) -> (NativeToml, Option<u16>) {
    let anchors = AnchorsToml::default();
    if vm {
        let native = NativeToml {
            address: ListenAddress::Every,
            port: azlin_proto::node_toml::NATIVE_PORT,
            anchors,
        };
        return (native, None);
    }
    let here = port(crate::localcfg::NODE_NATIVE_PORT) + idx;
    let native = NativeToml {
        address: ListenAddress::Only(std::net::Ipv4Addr::LOCALHOST.into()),
        port: here,
        anchors,
    };
    (native, Some(here))
}

/// What the local stack changes in a node's node.toml outside `[dev]`: each of these is a row of
/// [`azlin_proto::shape::OVERRIDES`] (REVIEW28 X-AR4-9), and [`shape_of`] reads back which. `vm`: a
/// QEMU machine, else a process on this host. `relay`: the local iroh relay as the host sees it;
/// `acme_root`: the mock ACME CA's root (PEM).
fn apply_stack_overrides(
    toml: &mut azlin_proto::node_toml::NodeToml,
    vm: bool,
    relay: Option<&str>,
    acme_root: Option<String>,
) {
    if vm {
        // A QEMU guest keeps the host's clock (its RTC): no NTP, so a laptop without a way out
        // boots without waiting for one.
        toml.ntp = vec!["off".into()];
        // its data disks are QEMU's (no SMART, sparse files on this machine): judged as
        // process mode's directories, burned in with a sample
        toml.dev.virtual_disks = true;
        // the other nodes are ports of this computer, and s3d connects only to ports it was told
        toml.dev.peer_ports = peer_ports();
    } else {
        toml.bind = Some("127.0.0.1".into());
    }
    // a local relay (as the host sees it): the nodes register there and stay out of n0's DNS;
    // VMs reach the host's loopback at the slirp address
    if let Some(relay) = relay.filter(|s| !s.is_empty()) {
        toml.iroh.relays = vec![guest_url(relay, vm)];
        toml.iroh.address_lookup = Some("none".into());
    }
    // Host processes share one host, so a fixed iroh port would let only the first node bind it;
    // each VM is its own host and keeps the fleet's fixed port.
    if !vm {
        toml.iroh.port = Some(0);
    }
    if let Some(pem) = acme_root {
        toml.tls.extra_roots = vec![pem];
    }
    // the local stack's nodes talk to each other and to azctl over QEMU's user network or
    // loopback: no firewall, the one place it is turned off on purpose
    toml.firewall.enabled = false;
}

/// The ports of this computer at which a VM may find another node: each node's cluster port, or the
/// fault proxy in front of it. Nodes that join later have a port of these too.
fn peer_ports() -> Vec<u16> {
    use crate::localcfg::{NODE_CLUSTER_PORT, NODE_PORT_ROOM};
    let first = [port(NODE_CLUSTER_PORT), port(PROXY_BASE_PORT)];
    first
        .into_iter()
        .flat_map(|first| first..first.saturating_add(NODE_PORT_ROOM))
        .collect()
}

/// The ids of the production overrides `toml` sets, in the table's order. The flags the node is
/// started with, and the stack's own rows, are [`DevJson::shape`]'s.
fn shape_of(toml: &azlin_proto::node_toml::NodeToml) -> Vec<String> {
    use azlin_proto::shape::{active, Probe};
    active(&Probe {
        node: toml,
        args: &[],
    })
    .into_iter()
    .map(|o| o.id.to_string())
    .collect()
}

/// Adds a block of `nodes` process-mode nodes to the running environment (the overflow block of §7.10
/// in `azctl test overflow`): ports continue after the existing nodes; `remote` configures the
/// remote-s3 backend (`endpoint, bucket, access key, secret`).
pub async fn add_block(
    name: &str,
    layout: &str,
    backend: &str,
    remote: Option<(String, String, String, String)>,
) -> anyhow::Result<Vec<DevNode>> {
    add_block_healthy(name, layout, backend, remote).await
}

/// [`add_block`]: its nodes registered, started, and waited for until `/health` answers 200
/// (they form their group and serve).
async fn add_block_healthy(
    name: &str,
    layout: &str,
    backend: &str,
    remote: Option<(String, String, String, String)>,
) -> anyhow::Result<Vec<DevNode>> {
    let dir = state_dir();
    dev_secret_env(&dir);
    let mut dev = load_dev()?;
    let vm = dev.mode == "vms";
    let (k, m) = control::parse_layout(layout)?;
    let n = k + m;
    let ctl = dev_ctl(&dev);
    let port_offset = next_port_index(&dev);
    let endpoint = format!("http://127.0.0.1:{}", port(9001) + port_offset);
    let (block, box_key) = ctl.block_create(name, &endpoint, k, m, backend).await?;
    let master = ctl.token_master()?;
    ctl.block_secrets_rotate(&block, &master).await?;
    if let Some((ep, bucket, ak, sk)) = &remote {
        let sealed = azlin_proto::keys::seal_to_b64(&block.box_pubkey, sk.as_bytes())
            .map_err(|e| anyhow::anyhow!("seal: {e}"))?;
        let p = format!("remote_s3:{}:", block.id);
        for (key, value) in [
            ("endpoint", ep.clone()),
            ("bucket", bucket.clone()),
            ("access_key", ak.clone()),
            ("secret_sealed", sealed),
        ] {
            ctl.node_config_set(&format!("{p}{key}"), &value).await?;
        }
    }
    let mut added = Vec::new();
    for slot in 0..n {
        let idx = port_offset + slot as u16;
        let spec = NodeSpec {
            slot,
            name: format!("n{}", idx + 1),
            idx,
            proxy_port: None,
            release_override: None,
            disks: dev.disks_per_node,
            vm,
            iroh_relay: dev.iroh_relay.clone(),
            beyond_layout: false,
        };
        let nd = register_node(&ctl, &block, &box_key, spec).await?;
        if let (Some(bytes), false) = (dev.disk_bytes, vm) {
            write_disk_total(&nd, bytes)?;
        }
        spawn_node(&dev, &nd)?;
        added.push(nd);
    }
    let boot = Duration::from_secs(if vm { 600 } else { 120 });
    for nd in &added {
        anyhow::ensure!(
            super::ops::dev_admin_wait(nd, boot, true).await,
            "{} did not become healthy",
            nd.name
        );
    }
    dev.nodes.extend(added.clone());
    super::config::write_private(&dev_json_path(), &serde_json::to_vec_pretty(&dev)?)?;
    Ok(added)
}

/// `dev add-server`: one more server for the v1 store's growth: a node with the environment's
/// disks per node in the cluster's block, past its nodes' slots (as `server add` joins a cluster), started,
/// every disk burned in with its wipe confirmed by its tag. The block is the cluster's S3
/// identity (its secrets, its buckets, the balancer's pool), so the new server answers S3 for
/// every bucket as soon as it serves: one server down leaves reads going (planning/architecture.md §2.16,
/// "any server can take an S3 request for any bucket"). It stays out of the map, and out of the
/// metadata group, until the operator takes it in (`server adopt <id> --dc <dc>`, `server
/// confirm <id>`, `map apply`); the group's leader adds it once a map lists it.
pub async fn add_server(dc: &str) -> anyhow::Result<DevNode> {
    add_server_disks(dc).await.map(|(nd, _)| nd)
}

/// [`add_server`] and the disks it burned in, as (label, tag): what a map epoch that takes the
/// server in lists (`dev node add`).
/// The datacenter (`--dc`) is the map's business: `server adopt <id> --dc <dc>` puts it there.
pub async fn add_server_disks(_dc: &str) -> anyhow::Result<(DevNode, Vec<(String, String)>)> {
    let nd = join_cluster_block().await?;
    let dev = load_dev()?;
    let disks = burn_in_all(&nd, dev.disks_per_node.max(1) as usize).await?;
    Ok((nd, disks))
}

/// One more node in the environment's block past its nodes' slots, registered, started and
/// answering, and in the balancer's pool. In a one-node block of its own (as before) the node
/// could not take a request for the cluster's buckets: their credentials come from the block's
/// secrets and their rows from the block's buckets, and the balancer kept only the first node.
async fn join_cluster_block() -> anyhow::Result<DevNode> {
    let dir = state_dir();
    dev_secret_env(&dir);
    let mut dev = load_dev()?;
    let vm = dev.mode == "vms";
    let ctl = dev_ctl(&dev);
    let block = ctl.block_by_name(&dev.block).await?;
    let box_key = ctl.block_key(&block.name)?;
    // past every slot the environment's nodes hold: a v1 block is laid out for the servers it
    // started with (`dev up`: 1+0), and the map, not the slots, places a server's shards
    let slot = dev.nodes.iter().map(|n| n.slot + 1).max().unwrap_or(0);
    let idx = next_port_index(&dev);
    // with the fault proxy, the newcomer's cluster links pass it as the first nodes' do: a
    // server added without a proxied port was out of every network fault (CHAOSSTORE28
    // conn-reset-mid-shard at stage 1')
    let proxy_port = joined_proxy_port(dev.proxy_admin.as_deref(), slot);
    let spec = NodeSpec {
        slot,
        name: format!("n{}", idx + 1),
        idx,
        proxy_port,
        release_override: None,
        disks: dev.disks_per_node,
        vm,
        iroh_relay: dev.iroh_relay.clone(),
        beyond_layout: true,
    };
    let nd = register_node(&ctl, &block, &box_key, spec).await?;
    if let (Some(admin), Some(p)) = (dev.proxy_admin.as_deref(), nd.proxy_port) {
        proxy_route(admin, p, nd.cluster).await?;
    }
    if let (Some(bytes), false) = (dev.disk_bytes, vm) {
        write_disk_total(&nd, bytes)?;
    }
    spawn_node(&dev, &nd)?;
    let boot = Duration::from_secs(if vm { 600 } else { 120 });
    anyhow::ensure!(
        super::ops::dev_admin_wait(&nd, boot, false).await,
        "{} did not start",
        nd.name
    );
    dev.nodes.push(nd.clone());
    dev.nodes.sort_by_key(|n| n.slot);
    super::config::write_private(&dev_json_path(), &serde_json::to_vec_pretty(&dev)?)?;
    lb_follow(&dev).await;
    Ok(nd)
}

/// The proxied cluster port of a node that joins at `slot`: the one `dev up` gives the node of
/// that slot, when the environment has a fault proxy (`proxy_admin`).
fn joined_proxy_port(proxy_admin: Option<&str>, slot: u32) -> Option<u16> {
    proxy_admin.map(|_| port(PROXY_BASE_PORT) + slot as u16)
}

/// Adds the route `listen` -> 127.0.0.1:`cluster` to the running fault proxy at `admin`.
async fn proxy_route(admin: &str, listen: u16, cluster: u16) -> anyhow::Result<()> {
    let r = super::http::shared()
        .post(format!("http://{admin}/route/{listen}"))
        .timeout(Duration::from_secs(5))
        .body(format!("127.0.0.1:{cluster}"))
        .send()
        .await?;
    let status = r.status();
    anyhow::ensure!(
        status.is_success(),
        "the fault proxy refused the route {listen}: {status} {}",
        azinit::util::http::text_capped(r, 64 * 1024)
            .await
            .unwrap_or_default()
    );
    Ok(())
}

/// The next free port index of the environment (after every node it has and had).
fn next_port_index(dev: &DevJson) -> u16 {
    dev.nodes
        .iter()
        .map(|n| n.s3.saturating_sub(port(9000)))
        .max()
        .unwrap_or(0)
}

/// `node replace` in the dev environment (processes or VMs): the old node's rows go, a fresh node
/// takes its slot (new id, dir and ports; in VM mode a 4th VM), the leader reconfigures Raft from the
/// `nodes` rows, the newcomer audits its slot (not ready until then, RC1) and refills it from the
/// peers. `keep_old`: a planned drain: the old node is drained first and keeps running (it reports
/// itself out of the block, RC13) until the caller stops it; otherwise it is stopped first (a dead
/// node).
pub async fn replace_node(old_name: &str, keep_old: bool) -> anyhow::Result<DevNode> {
    let dir = state_dir();
    dev_secret_env(&dir);
    let mut dev = load_dev()?;
    let vm = dev.mode == "vms";
    let ctl = dev_ctl(&dev);
    let old = dev
        .nodes
        .iter()
        .find(|n| n.name == old_name)
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("no node {old_name}"))?;
    if keep_old {
        if let Err(e) =
            super::testing::dev_helpers::admin_post(&old, "/admin/drain", serde_json::json!({}))
                .await
        {
            say!("  {old_name}: not drained ({e}); it is replaced anyway");
        }
    } else {
        stop(Path::new(&old.dir), "s3d");
    }
    let block = ctl.block_by_name(&dev.block).await?;
    let box_key = ctl.block_key(&block.name)?;
    ctl.client
        .execute(
            "delete from block_keys where node_id = ?",
            azlin_proto::args![old.id],
        )
        .await?;
    ctl.client
        .execute("delete from nodes where id = ?", azlin_proto::args![old.id])
        .await?;
    let spec = NodeSpec {
        slot: old.slot,
        name: format!("{old_name}r"),
        idx: next_port_index(&dev),
        proxy_port: None,
        release_override: None,
        disks: dev.disks_per_node,
        vm,
        iroh_relay: dev.iroh_relay.clone(),
        beyond_layout: false,
    };
    let nd = register_node(&ctl, &block, &box_key, spec).await?;
    spawn_node(&dev, &nd)?;
    if !keep_old {
        dev.nodes.retain(|n| n.name != old_name);
    }
    dev.nodes.push(nd.clone());
    dev.nodes.sort_by_key(|n| n.slot);
    super::config::write_private(&dev_json_path(), &serde_json::to_vec_pretty(&dev)?)?;
    lb_follow(&dev).await;
    Ok(nd)
}

/// After a `replace_node(.., keep_old: true)`: stops the old node and forgets it.
pub async fn retire_node(old_name: &str) -> anyhow::Result<()> {
    let mut dev = load_dev()?;
    if let Some(old) = dev.nodes.iter().find(|n| n.name == old_name) {
        stop(Path::new(&old.dir), "s3d");
    }
    dev.nodes.retain(|n| n.name != old_name);
    super::config::write_private(&dev_json_path(), &serde_json::to_vec_pretty(&dev)?)?;
    lb_follow(&dev).await;
    Ok(())
}

/// The load balancer's pool after the node list changed: every node's S3 port, in the list's
/// order (what `up` started it with). Without it the balancer keeps a replaced node's address and
/// never sends to its successor. A balancer that does not take it is said, not fatal: the nodes
/// changed already.
pub async fn lb_follow(dev: &DevJson) {
    if !dev.load_balancer {
        return;
    }
    let pool: Vec<String> = dev
        .nodes
        .iter()
        .map(|n| format!("127.0.0.1:{}", n.s3))
        .collect();
    let url = format!("http://127.0.0.1:{}/backends", port(LB_ADMIN_PORT));
    let sent = super::http::shared()
        .put(&url)
        .timeout(std::time::Duration::from_secs(5))
        .json(&pool)
        .send()
        .await;
    match sent {
        Ok(r) if r.status().is_success() => {}
        Ok(r) => say!(
            "warning: the load balancer kept its pool: {} {}",
            r.status(),
            azinit::util::http::text_capped(r, azinit::util::http::ANSWER_MAX)
                .await
                .unwrap_or_default()
        ),
        Err(e) => say!("warning: the load balancer kept its pool: {e}"),
    }
}

/// The arguments that serve a database of the stack on `port` with its data in `data` and its
/// tokens checked against `key_file`: azctl's own `local-db` role (after azctl's own program),
/// or sqld's (after the sqld program). The flags are sqld's in both; sqld keeps its data on
/// disk whatever `storage` says.
pub fn db_args(
    engine: crate::localcfg::DbEngine,
    storage: crate::localcfg::DbStorage,
    data: &Path,
    key_file: &Path,
    port: u16,
) -> Vec<String> {
    use crate::localcfg::{DbEngine, DbStorage};
    let listen = format!("127.0.0.1:{port}");
    let data = data.display().to_string();
    let key = key_file.display().to_string();
    let mut a: Vec<String> = Vec::new();
    match engine {
        DbEngine::Builtin => {
            a.extend(["local-db".into(), "--http-listen-addr".into(), listen]);
            match storage {
                DbStorage::Disk => a.extend(["--db-path".into(), data]),
                DbStorage::Memory => a.push("--memory".into()),
            }
        }
        DbEngine::Sqld => {
            a.extend([
                "--db-path".into(),
                data,
                "--http-listen-addr".into(),
                listen,
            ]);
        }
    }
    a.extend(["--auth-jwt-key-file".into(), key]);
    a
}

/// The database a running environment serves: what it started with, else (a dev.json from
/// before the record, or none yet) the settings.
pub fn db_of(
    dev: Option<&DevJson>,
    settings: &crate::localcfg::DbSettings,
) -> crate::localcfg::DbSettings {
    dev.and_then(|d| d.db.clone())
        .unwrap_or_else(|| settings.clone())
}

/// The database in words: which program, and where its data lives.
pub fn db_words(db: &crate::localcfg::DbSettings) -> &'static str {
    use crate::localcfg::{DbEngine, DbStorage};
    match (db.engine(), db.storage()) {
        (DbEngine::Builtin, DbStorage::Disk) => "azctl's own stand-in for Turso, on disk",
        (DbEngine::Builtin, DbStorage::Memory) => "azctl's own stand-in for Turso, in memory",
        (DbEngine::Sqld, _) => "sqld",
    }
}

/// Starts a database of the stack as the process `what` of `dir` (its pid file and log there):
/// `db`'s engine on `port`, its data in `data`, its tokens checked against `key_file`.
///
/// # Errors
/// sqld chosen and not found (`not_configured`), or the process does not start.
pub fn spawn_db(
    dir: &Path,
    what: &str,
    db: &crate::localcfg::DbSettings,
    data: &Path,
    key_file: &Path,
    port: u16,
) -> anyhow::Result<()> {
    use crate::localcfg::DbEngine;
    let args = db_args(db.engine(), db.storage(), data, key_file, port);
    let mut cmd = match db.engine() {
        DbEngine::Builtin => crate::ctx::self_command(),
        DbEngine::Sqld => crate::ctx::command(sqld_binary()?),
    };
    cmd.args(&args).env("RUST_LOG", "warn");
    stop(dir, what);
    spawn(dir, what, cmd).map(|_| ())
}

/// Starts the control plane's database of the environment in `dir` with `db`: its data in
/// `sqld/`, its key `jwt.pub.pem`, its process `sqld` (whichever engine serves it).
fn spawn_control_db(dir: &Path, db: &crate::localcfg::DbSettings) -> anyhow::Result<()> {
    spawn_db(
        dir,
        "sqld",
        db,
        &dir.join("sqld"),
        &dir.join("jwt.pub.pem"),
        port(SQLD_PORT),
    )
}

/// (Re)starts the control plane's database for a dev environment that `up` created, with the
/// engine it started with.
pub fn spawn_sqld(dir: &Path) -> anyhow::Result<()> {
    let dev = load_dev().ok();
    let db = db_of(dev.as_ref(), &super::localrun::settings().db);
    spawn_control_db(dir, &db)
}

/// A process-mode node's disk size in bytes, when a test wants small disks to fill
/// (`<node dir>/disk-total`, read at every start).
pub const DISK_TOTAL_FILE: &str = "disk-total";

/// Makes every directory disk of `nd` report `bytes` as its size from its next start on.
fn write_disk_total(nd: &DevNode, bytes: u64) -> anyhow::Result<()> {
    let file = Path::new(&nd.dir).join(DISK_TOTAL_FILE);
    std::fs::write(&file, bytes.to_string()).map_err(|e| anyhow::anyhow!("{}: {e}", file.display()))
}

/// Where an app reaches a server over UDP, for the map: a process at its port of this computer, a VM at the
/// address that its row has.
pub(super) fn udp_of(nd: &DevNode, row: &azlin_proto::control::Node) -> Vec<SocketAddr> {
    match &nd.native {
        Some(door) => vec![door.address],
        None => super::map::udp_of(row),
    }
}

/// Writes what the environment decides into the node.toml at `path`, before the node starts and reads
/// it: the root key whose maps it takes, and for a process `disk_bytes`, the size its directory disks report.
fn before_the_start(
    path: &Path,
    dev: &DevJson,
    disk_bytes: Option<ByteSize>,
) -> anyhow::Result<()> {
    let text =
        std::fs::read_to_string(path).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
    let was = azlin_proto::node_toml::NodeToml::parse(&text)
        .map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
    let mut node = was.clone();
    if disk_bytes.is_some() {
        node.dev.disk_total_bytes = disk_bytes;
    }
    node.map.root = dev.map_root;
    let same_size = node.dev.disk_total_bytes == was.dev.disk_total_bytes;
    if node.map == was.map && same_size {
        return Ok(());
    }
    super::config::write_node_toml(path, &node)
}

/// The role a process-mode node runs as: azinit's own word, which azctl takes too.
pub const NODE_ROLE: &str = "s3d";

/// The program a process-mode node runs as: the node program the settings name (a build to try),
/// else none, azctl itself, which links the node's code (`AzCtl --cli s3d` in the GUI).
///
/// # Errors
/// The node program the settings name is gone (`not_configured`).
pub fn node_program() -> anyhow::Result<Option<PathBuf>> {
    if super::localrun::settings().paths.azinit.is_some() {
        azinit_exe().map(Some)
    } else {
        Ok(None)
    }
}

pub fn spawn_node(dev: &DevJson, nd: &DevNode) -> anyhow::Result<()> {
    spawn_node_with(dev, nd, &StartAs::default())
}

/// How one start of a process-mode node differs from the others.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StartAs {
    /// The soft limit of open files (a chaos test's fd shortage, REVIEW27 R05). Unix only.
    pub nofile: Option<u64>,
    /// The release the node reports: what it asked for before it ended for an update
    /// ([`super::keeper`]).
    pub release: Option<String>,
}

/// Starts the keeper of the process-mode nodes in `dir`, unless it runs ([`super::keeper`]).
fn ensure_keeper(dir: &Path) -> anyhow::Result<()> {
    use super::keeper::{PROCESS, ROLE};
    if read_pid(dir, PROCESS).is_some_and(pid_alive) {
        return Ok(());
    }
    let mut cmd = crate::ctx::self_command();
    cmd.arg(ROLE);
    spawn(dir, PROCESS, cmd).map(|_| ())
}

/// Runs a program with a soft limit of open files. Its arguments are the limit, the program and the words of the program.
static WITH_FEWER_FILES: &str = "ulimit -S -n \"$1\" && shift && exec \"$@\"";

/// [`spawn_node`] with `start`'s differences, in process mode (a VM starts as it always does). With a
/// limit of open files the node starts through [`WITH_FEWER_FILES`], so its hard limit stays the one it
/// inherits.
pub fn spawn_node_with(dev: &DevJson, nd: &DevNode, start: &StartAs) -> anyhow::Result<()> {
    let ndir = PathBuf::from(&nd.dir);
    let settings = ndir.join("node.toml");
    if dev.mode == "vms" {
        before_the_start(&settings, dev, None)?;
        return spawn_vm(dev, nd);
    }
    ensure_keeper(&state_dir())?;
    let mut cmd = match node_program()? {
        Some(azinit) => crate::ctx::command(azinit),
        None => crate::ctx::self_command(),
    };
    // The node writes in its own folder and not in the /tmp of this computer
    // (`azinit::init::locks::close_local`): SQLite puts there what does not fit into its memory.
    cmd.env("SQLITE_TMPDIR", &ndir);
    cmd.arg(NODE_ROLE)
        .arg("--node-toml")
        .arg(&settings)
        .arg("--max-volume-bytes")
        .arg((256u64 * 1024 * 1024).to_string());
    if dev.fast_raft {
        cmd.arg("--fast-raft");
    }
    cmd.args(&dev.extra_node_args);
    if let Some(release) = &start.release {
        cmd.arg("--release").arg(release);
    }
    // process-mode "disks" have no size; report 64 GiB each so capacity and placement see free
    // space, or the bytes in `<node dir>/disk-total`, which the tests that fill disks write
    let total = std::fs::read_to_string(ndir.join(DISK_TOTAL_FILE))
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(64u64 * 1024 * 1024 * 1024);
    before_the_start(&settings, dev, Some(ByteSize::new(total)))?;
    if let Some(n) = start.nofile {
        anyhow::ensure!(cfg!(unix), "a node's file limit is set on Unix only");
        let mut sh = crate::ctx::command("/bin/sh");
        sh.arg("-c")
            .arg(WITH_FEWER_FILES)
            .arg("sh")
            .arg(n.to_string())
            .arg(cmd.get_program())
            .args(cmd.get_args());
        for (k, v) in cmd.get_envs() {
            match v {
                Some(v) => sh.env(k, v),
                None => sh.env_remove(k),
            };
        }
        if let Some(d) = cmd.get_current_dir() {
            sh.current_dir(d);
        }
        return spawn(&ndir, "s3d", sh).map(|_| ());
    }
    spawn(&ndir, "s3d", cmd).map(|_| ())
}

/// The disk images of a node VM, by bay: the `bays` that `up` made (their images made from the
/// blank ones when missing), then the bays filled after it in a row (a disk hot-plugged by
/// local/drills/disk.sh), which a server keeps over a restart too.
pub fn vm_disk_images(ndir: &Path, bays: u32) -> Vec<PathBuf> {
    // the bays after the ones `up` made: the walk ends at the first image the file system says is not
    // there, and at this many whatever it says
    const HOT_BAYS_MAX: u32 = 64;
    let image = |i: u32| ndir.join(format!("disk{i}.img"));
    // an image that cannot be looked at stays in the list: the VM then fails loudly at its open, where
    // leaving it out started the node without a data disk, unsaid (ARCH30-3)
    let added = (bays..bays.saturating_add(HOT_BAYS_MAX))
        .map(image)
        .take_while(|p| !matches!(azinit::util::present::present(p), Ok(false)));
    (0..bays).map(image).chain(added).collect()
}

/// One node as a QEMU VM: the pid file `s3d.pid` holds QEMU's pid, so kill / stop / restart work the
/// same way as in process mode (a kill is a crash of the whole machine).
pub fn spawn_vm(dev: &DevJson, nd: &DevNode) -> anyhow::Result<()> {
    let ndir = PathBuf::from(&nd.dir);
    // the target `up` booted (dev.json); an environment from before that field: the host's own, as `up`
    let target = match dev.target.as_deref() {
        Some(t) => super::vm::Target::parse(t)?,
        None => super::vm::Target::native(),
    };
    let disks = vm_disk_images(&ndir, dev.disks_per_node.max(1));
    for (i, img) in (0u32..).zip(&disks) {
        super::vm::prepare_disk(i, img)?;
    }
    let spec = super::vm::VmSpec {
        target,
        dir: ndir.clone(),
        node_toml: ndir.join("node.toml"),
        disks,
        forwards: vec![(nd.s3, 9000), (nd.cluster, 7000), (nd.admin, 9100)],
        memory_mb: vm_memory_mb(dev.vm_memory_mb, dev.disks_per_node),
        cpus: dev.vm_cpus.unwrap_or(2),
        monitor: ndir.join("monitor.sock"),
        // `local/drills/` starts the stack with AZLIN_VM_DRILLS=1 to reach the disks; a preset's
        // VMs take a new disk while they run (`dev disk add`) on the same controller
        drill_disks: dev.hotplug || crate::ctx::var_os("AZLIN_VM_DRILLS").is_some_and(|v| v == "1"),
    };
    let cmd = super::vm::command(&spec)?;
    spawn(&ndir, "s3d", cmd).map(|_| ())
}

/// The disks from which a VM serves as a server of the v1 store that holds every piece of a
/// chunk itself (stage 0), not as a node of a block or one of several servers: one per piece.
const SERVER_DISKS: u32 = azlin_proto::placement::SHARDS as u32;

/// A VM's memory: `AZLIN_VM_MEMORY_MB` at `up` when set; else 2.5 GB for a VM that serves the
/// v1 store's disks (a heal under load needs about 2 GiB: at 1.5 GB it was OOM-killed), 1 GiB for
/// a node of the block layout.
pub fn vm_memory_mb(asked: Option<u32>, disks: u32) -> u32 {
    asked.unwrap_or(if disks >= SERVER_DISKS { 2560 } else { 1024 })
}

/// The mock ACME CA's directory (`azctl acme-mock` on [`super::testing::acme_mock::ACME_PORT`] on the
/// environment's port base).
pub fn acme_directory() -> String {
    format!(
        "http://127.0.0.1:{}/acme/directory",
        port(super::testing::acme_mock::ACME_PORT)
    )
}

/// Starts the mock ACME CA: its key and root in the state dir, the local challenge zone and its
/// token.
pub fn spawn_acme(dir: &Path) -> anyhow::Result<()> {
    use super::testing::acme_mock::{ACME_PORT, ZONE};
    stop(dir, "acme");
    let mut cmd = crate::ctx::self_command();
    cmd.arg("acme-mock")
        .arg("--listen")
        .arg(format!("127.0.0.1:{}", port(ACME_PORT)))
        .arg("--state")
        .arg(dir)
        .arg("--zone")
        .arg(ZONE)
        .arg("--zone-token")
        .arg(dir.join(ACME_ZONE_TOKEN_FILE));
    spawn(dir, "acme", cmd).map(|_| ())
}

/// The dev token server's issuer keys, made the way `azctl token keys --file` makes them for a
/// Worker: the server itself never makes one.
pub const ISSUER_KEYS_FILE: &str = "token-issuer-keys.json";
/// The payment sandbox's port: its own in the local settings (the CLI: `AZLIN_PAY_SANDBOX_PORT`),
/// else its default on the environment's port base.
pub fn sandbox_port() -> u16 {
    port(SANDBOX_PORT)
}

/// Where the payment sandbox answers.
pub fn sandbox_url() -> String {
    format!("http://127.0.0.1:{}", sandbox_port())
}

/// `azctl pay-sandbox` for `dev`: its webhooks go to the token server's provider routes. It is
/// the local test stack's, which opts in (`--local-test-stack`): a release azctl or AzCtl starts
/// it too.
pub fn sandbox_command(dev: &DevJson) -> Command {
    let mut cmd = crate::ctx::self_command();
    cmd.arg("pay-sandbox")
        .arg("--local-test-stack")
        .arg("--port")
        .arg(sandbox_port().to_string())
        .arg("--webhook-url")
        .arg(format!(
            "{}/v1/webhook/{{provider}}",
            dev.token_url.trim_end_matches('/')
        ));
    cmd
}

pub fn spawn_sandbox(dir: &Path, dev: &DevJson) -> anyhow::Result<()> {
    stop(dir, "sandbox");
    spawn(dir, "sandbox", sandbox_command(dev)).map(|_| ())
}

/// The token server's switches for the sandbox at `sandbox`: every stand-in with the sandbox's
/// test keys, their APIs on it, the return pages on the token server itself.
/// The payment sandbox's stand-ins the dev token server sells through: id, path prefix, test keys.
fn sandbox_fakes() -> [(&'static str, &'static str, azul_pay_sandbox::Keys); 5] {
    [
        (
            "fake-stripe",
            "stripe",
            azul_pay_sandbox::Keys::stripe_default(),
        ),
        (
            "fake-gocardless",
            "gocardless",
            azul_pay_sandbox::Keys::gocardless_default(),
        ),
        (
            "fake-dlocal",
            "dlocal",
            azul_pay_sandbox::Keys::dlocal_default(),
        ),
        (
            "fake-ebanx",
            "ebanx",
            azul_pay_sandbox::Keys::ebanx_default(),
        ),
        // KOMOJU's API is below /api/v1 of its host, as the real one's
        (
            "fake-komoju",
            "komoju/api/v1",
            azul_pay_sandbox::Keys::komoju_default(),
        ),
    ]
}

/// The methods a contracted provider's stand-in is switched on for: its routes with documented
/// test data (a merchant takes only what its contract grants); none for the others, which take
/// every generally available route.
fn contracted_methods(id: &str) -> Option<String> {
    let provider = match id {
        "fake-dlocal" => "dlocal",
        "fake-ebanx" => "ebanx",
        "fake-komoju" => "komoju",
        _ => return None,
    };
    let registry = azul_pay_methods::Registry::builtin().ok()?;
    let methods: Vec<&str> = registry
        .routes
        .iter()
        .filter(|r| r.provider == provider && r.faked())
        .map(|r| r.method.as_str())
        .collect();
    (!methods.is_empty()).then(|| methods.join(","))
}

/// The stand-ins' settings as the dev token server has them (its `--provider-*` switches): what
/// an operator command that talks to a provider (`payments refund`) uses in the local environment.
pub fn sandbox_provider_keys(sandbox: &str) -> Vec<azlin_token::providers::Secrets> {
    let base = sandbox.trim_end_matches('/');
    sandbox_fakes()
        .into_iter()
        .map(|(id, prefix, k)| azlin_token::providers::Secrets {
            id: id.to_string(),
            mode: azlin_token::providers::Mode::Test,
            secret_key: k.secret_key.into(),
            webhook_secrets: vec![k.webhook_secret.into()],
            public: Some(k.publishable_key).filter(|p| !p.is_empty()),
            api_base: Some(format!("{base}/{prefix}")),
            fields_page: None,
            test_clocks: false,
            methods: contracted_methods(id)
                .map(|m| m.split(',').map(String::from).collect())
                .unwrap_or_default(),
            login: Some(k.login).filter(|l| !l.is_empty()).map(Into::into),
            trans_key: Some(k.trans_key).filter(|t| !t.is_empty()).map(Into::into),
            timeout_secs: None,
            page_hosts: Vec::new(),
            jws_key: Some(k.jws_key).filter(|v| !v.is_empty()).map(Into::into),
            jws_kid: Some(k.jws_kid).filter(|v| !v.is_empty()),
            notify_key: Some(k.notify_key).filter(|v| !v.is_empty()),
            notify_fingerprint: Some(k.notify_fingerprint).filter(|v| !v.is_empty()),
        })
        .collect()
}

fn sandbox_provider_args(cmd: &mut Command, sandbox: &str, token_url: &str) {
    let base = sandbox.trim_end_matches('/');
    let fakes = sandbox_fakes();
    for (id, _, _) in &fakes {
        cmd.arg("--provider").arg(format!("{id}:test"));
    }
    for (id, prefix, keys) in &fakes {
        cmd.arg("--provider-secret")
            .arg(format!("{id}={}", keys.secret_key))
            .arg("--provider-webhook-secret")
            .arg(format!("{id}={}", keys.webhook_secret))
            .arg("--provider-api")
            .arg(format!("{id}={base}/{prefix}"));
        if !keys.publishable_key.is_empty() {
            cmd.arg("--provider-public")
                .arg(format!("{id}={}", keys.publishable_key));
        }
        if !keys.login.is_empty() {
            cmd.arg("--provider-login")
                .arg(format!("{id}={}", keys.login))
                .arg("--provider-trans-key")
                .arg(format!("{id}={}", keys.trans_key));
        }
        // EBANX's stand-in: our JWS key and its id, its notifications' key and fingerprint
        if !keys.jws_key.is_empty() {
            cmd.arg("--provider-jws-key")
                .arg(format!("{id}={}", keys.jws_key))
                .arg("--provider-jws-kid")
                .arg(format!("{id}={}", keys.jws_kid))
                .arg("--provider-notify-key")
                .arg(format!("{id}={}", keys.notify_key))
                .arg("--provider-notify-fingerprint")
                .arg(format!("{id}={}", keys.notify_fingerprint));
        }
    }
    // a provider by contract offers only the methods named: the ones with documented test data
    for (id, _, _) in &fakes {
        if let Some(methods) = contracted_methods(id) {
            cmd.arg("--provider-methods").arg(format!("{id}={methods}"));
        }
    }
    cmd.arg("--pay-base-url").arg(token_url);
}

pub fn spawn_token(dir: &Path, dev: &DevJson) -> anyhow::Result<()> {
    spawn_token_with(dir, dev, &[])
}

/// [`spawn_token`] with the methods `(provider, "m1,m2")` switched on for those providers in
/// place of the stack's own (the contract test switches one off).
pub fn spawn_token_with(
    dir: &Path,
    dev: &DevJson,
    methods: &[(String, String)],
) -> anyhow::Result<()> {
    let year = azlin_proto::time::civil_from_days(azinit::util::now().div_euclid(86_400)).0;
    crate::token_native::ensure_keys_file(
        Some(&dir.join(ISSUER_KEYS_FILE)),
        &azlin_token::tiers::known_tier_ids(),
        year,
    )?;
    let mut cmd = token_command(dir, dev);
    for (id, m) in methods {
        cmd.arg("--provider-methods").arg(format!("{id}={m}"));
    }
    spawn(dir, "token", cmd).map(|_| ())
}

/// The dev token server's command line: the dev state's secrets, and the renewal of the nodes'
/// certificates against the mock CA with short waits (it answers at once).
pub fn token_command(dir: &Path, dev: &DevJson) -> Command {
    use super::testing::acme_mock::{ACME_PORT, ZONE, ZONE_ID};
    let listen = dev.token_url.trim_start_matches("http://").to_string();
    // the secrets are files, and say so: the explicit `file:` form, which stops the server when
    // the file cannot be read, whatever its name looks like (REVIEW28-delta MONEY-APPS-17)
    let file = |name: &str| format!("file:{}", dir.join(name).display());
    let mut cmd = crate::ctx::self_command();
    cmd.arg("token")
        .arg("--listen")
        .arg(listen)
        .arg("--state")
        .arg(dir.join("token"))
        .arg("--control-url")
        .arg(&dev.control_url)
        .arg("--control-token")
        .arg(file("admin.jwt"))
        .arg("--token-master")
        .arg(file("token-master"))
        .arg("--webhook-secret")
        .arg(file(WEBHOOK_SECRET_FILE))
        .arg("--issuer-keys")
        .arg(dir.join(ISSUER_KEYS_FILE))
        .arg("--cash-key")
        .arg(file(CASH_KEY_FILE))
        .arg("--cash-mail-to")
        .arg(file(CASH_MAIL_TO_FILE))
        .arg("--base-url")
        .arg(&dev.token_url)
        .arg("--acme-account-key")
        .arg(file(ACME_ACCOUNT_FILE))
        .arg("--acme-directory")
        .arg(acme_directory())
        .arg("--challenge-api")
        .arg(format!("http://127.0.0.1:{}/client/v4", port(ACME_PORT)))
        .arg("--challenge-zone")
        .arg(ZONE)
        .arg("--challenge-zone-id")
        .arg(ZONE_ID)
        .arg("--challenge-token")
        .arg(file(ACME_ZONE_TOKEN_FILE))
        .arg("--acme-wait-secs")
        .arg("2")
        .arg("--dev");
    if let Some(sandbox) = &dev.pay_sandbox {
        sandbox_provider_args(&mut cmd, sandbox, &dev.token_url);
    }
    cmd
}

/// Restarts the dev token server (it reads the token master and its issuer keys at start) and
/// returns once it answers again, so the next request of the caller reaches the new one; `false`
/// when the environment runs without one (`dev up --no-token`).
pub async fn restart_token() -> anyhow::Result<bool> {
    let dir = state_dir();
    let dev = load_dev()?;
    if read_pid(&dir, "token").is_none() {
        return Ok(false);
    }
    stop(&dir, "token");
    spawn_token(&dir, &dev)?;
    let ready = format!("{}/v1/tiers", dev.token_url.trim_end_matches('/'));
    anyhow::ensure!(
        wait_http(&ready, Duration::from_secs(30)).await,
        "the dev token server did not come back within 30 s; see {}",
        dir.join("token.log").display()
    );
    Ok(true)
}

/// What `dev restart` restarts: the services a rebuilt azctl runs (itself) and the nodes (the
/// azinit beside it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Token,
    Sandbox,
    Nodes,
}

impl Part {
    /// The parts `name` stands for; `all` in the order a restart wants them: the token server
    /// last, so it comes back to a sandbox and nodes that answer.
    pub fn parse(name: &str) -> anyhow::Result<Vec<Part>> {
        Ok(match name {
            "token" => vec![Part::Token],
            "sandbox" => vec![Part::Sandbox],
            "nodes" => vec![Part::Nodes],
            "all" => vec![Part::Sandbox, Part::Nodes, Part::Token],
            other => anyhow::bail!("{other}: token, sandbox, nodes or all"),
        })
    }
}

/// Restarts `parts` of the running environment with this azctl and the azinit beside it,
/// keeping its state: `dev down` and `up` start the next environment clean, so this is how a
/// running one takes a rebuild. The payment sandbox keeps its test payments in memory only: it
/// starts empty, and a refund of a payment made before it is refused there. What was restarted,
/// in words.
pub async fn restart(parts: &[Part]) -> anyhow::Result<Vec<String>> {
    let dir = state_dir();
    let dev = load_dev()?;
    dev_secret_env(&dir);
    let mut done = Vec::new();
    for part in parts {
        match part {
            Part::Sandbox => {
                anyhow::ensure!(
                    dev.pay_sandbox.is_some(),
                    "the environment runs without the payment sandbox"
                );
                spawn_sandbox(&dir, &dev)?;
                let health = format!("{}/health", sandbox_url());
                anyhow::ensure!(
                    wait_http(&health, Duration::from_secs(30)).await,
                    "the payment sandbox did not come back within 30 s; see {}",
                    dir.join("sandbox.log").display()
                );
                done.push(String::from("payment sandbox"));
            }
            Part::Nodes => {
                for nd in &dev.nodes {
                    node("restart", &nd.name)?;
                    done.push(format!("node {}", nd.name));
                }
            }
            Part::Token => {
                if restart_token().await? {
                    done.push(String::from("token server"));
                }
            }
        }
    }
    Ok(done)
}

/// Starts the load balancer (`azctl dev-lb`) in front of `nodes`' S3 ports, its admin beside it.
pub fn spawn_lb(dir: &Path, nodes: &[DevNode]) -> anyhow::Result<()> {
    let mut cmd = crate::ctx::self_command();
    cmd.arg("dev-lb")
        .arg("--listen")
        .arg(format!("127.0.0.1:{}", port(LB_PORT)))
        .arg("--admin")
        .arg(format!("127.0.0.1:{}", port(LB_ADMIN_PORT)));
    for nd in nodes {
        cmd.arg("--backend").arg(format!("127.0.0.1:{}", nd.s3));
    }
    stop(dir, "lb");
    spawn(dir, "lb", cmd).map(|_| ())
}

pub fn spawn_proxy(dir: &Path, dev: &DevJson) -> anyhow::Result<()> {
    let admin = dev
        .proxy_admin
        .clone()
        .ok_or_else(|| anyhow::anyhow!("no proxy configured"))?;
    let mut cmd = crate::ctx::self_command();
    cmd.arg("proxy").arg("--admin").arg(admin);
    for nd in &dev.nodes {
        if let Some(p) = nd.proxy_port {
            cmd.arg("--route")
                .arg(format!("{p}=127.0.0.1:{}", nd.cluster));
        }
    }
    spawn(dir, "proxy", cmd).map(|_| ())
}

/// Copies every `*.log` under `dir` into `to`, named by its path below `root` (`nodes_n1_s3d.log`).
/// A copy that fails is said and skipped: the logs are for reading after a failed test.
#[expect(
    clippy::disallowed_methods,
    reason = "ARCH30-3 C display only: logs are copied for reading after a failed test; a folder that cannot be looked at is skipped and a copy that fails is said"
)]
fn keep_logs(root: &Path, dir: &Path, to: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            keep_logs(root, &p, to);
        } else if p.extension().is_some_and(|x| x == "log") {
            let name = p
                .strip_prefix(root)
                .unwrap_or(&p)
                .to_string_lossy()
                .replace('/', "_");
            let copied = std::fs::create_dir_all(to).and_then(|_| std::fs::copy(&p, to.join(name)));
            if let Err(e) = copied {
                say!("keeping {}: {e}", p.display());
            }
        }
    }
}

pub async fn down(wipe: bool) -> anyhow::Result<()> {
    // no folder found: a wipe has nothing it may delete (it used to delete `.`, REVIEW28 C2-21),
    // and nothing can be looked at to stop either - a stack started elsewhere may be running, so
    // this is not "nothing to stop" with an exit status of success (X-DELTA-OPS-CMD-20)
    let state = super::statedir::StateDir::locate()?;
    let dir = state.path().to_path_buf();
    // a folder that cannot be looked at is not "nothing to stop": a stack in it may run (ARCH30-3)
    if !super::look::present(&dir)? {
        say!("nothing to stop");
        return Ok(());
    }
    // the proof before anything stops: a folder that is no state folder is refused with the
    // environment still running, and it is checked while dev.json and plan.json are there
    let proof = if wipe { Some(state.wipeable()?) } else { None };
    // the keeper first: it starts a node that ended for an update
    stop(&dir, super::keeper::PROCESS);
    if let Ok(dev) = load_dev() {
        for nd in &dev.nodes {
            say!("{}: stopping", nd.name);
            stop(Path::new(&nd.dir), "s3d");
        }
    } else if let Ok(rd) = std::fs::read_dir(dir.join("nodes")) {
        for e in rd.flatten() {
            stop(&e.path(), "s3d");
        }
    }
    // the stack's Workers first (each with the workerd it started, and its secrets file in the
    // checkout), then what reads the control plane, the control plane last
    let checkout = workspace_root();
    for w in [
        super::devworkers::Worker::Meet,
        super::devworkers::Worker::Watcher,
        super::devworkers::Worker::Token,
    ] {
        if read_pid(&dir, w.process()).is_some() {
            say!("{}: stopping", w.process());
        }
        super::devworkers::stop(&dir, w, checkout.as_deref());
    }
    for what in [
        MOCKS, "apps-db", "lb", "token", "acme", "sandbox", "proxy", "relay", "sqld", "dav",
    ] {
        if read_pid(&dir, what).is_some() {
            say!("{what}: stopping");
        }
        stop(&dir, what);
    }
    let _ = std::fs::remove_file(dev_json_path());
    // the stack's plan goes with it; a start under way or a failure is no longer
    let _ = std::fs::remove_file(dir.join(super::stack::PLAN_FILE));
    super::stack::clear_marker(&dir);
    super::devenv::clear_marker();
    if let Some(proof) = proof {
        // a test harness keeps the env's logs past the wipe (`AZLIN_KEEP_LOGS=<dir>`)
        if let Ok(keep) = crate::ctx::var("AZLIN_KEEP_LOGS") {
            keep_logs(&dir, &dir, Path::new(&keep));
        }
        proof.wipe()?;
        say!("stopped and wiped {}", dir.display());
    } else {
        say!(
            "stopped; data kept in {} (use --wipe to delete)",
            dir.display()
        );
    }
    Ok(())
}

/// The services of an environment besides its nodes, in the order the documents list them: `dev
/// up`'s, then the local stack's (the apps' database, the Workers, the watcher's helpers).
pub const SERVICES: [&str; 13] = [
    "sqld",
    "lb",
    "token",
    "acme",
    "sandbox",
    "proxy",
    "relay",
    "apps-db",
    "worker-token",
    "worker-watcher",
    "worker-meet",
    MOCKS,
    super::keeper::PROCESS,
];

/// Where a service of `dev` answers (`proxy`: its admin address).
fn service_url(dev: &DevJson, what: &str) -> Option<String> {
    match what {
        "sqld" => Some(dev.control_url.clone()),
        "lb" => Some(dev.endpoint.clone()),
        "token" => Some(dev.token_url.clone()),
        "acme" => Some(acme_directory()),
        "sandbox" => dev.pay_sandbox.clone(),
        "proxy" => dev.proxy_admin.as_ref().map(|a| format!("http://{a}")),
        "relay" => dev.iroh_relay.clone(),
        "apps-db" => Some(format!(
            "http://127.0.0.1:{}",
            port(crate::localcfg::APPS_DB_PORT)
        )),
        "worker-token" => Some(dev.token_url.clone()),
        "worker-watcher" => Some(format!(
            "http://127.0.0.1:{}",
            port(crate::localcfg::WATCHER_PORT)
        )),
        "worker-meet" => Some(format!(
            "http://127.0.0.1:{}",
            port(crate::localcfg::MEET_PORT)
        )),
        // the off-site WebDAV stand-in's address (the host's other stand-ins are the stack's)
        "mocks" => Some(format!(
            "http://127.0.0.1:{}",
            port(crate::localcfg::DAV_PORT)
        )),
        _ => None,
    }
}

/// Every process of `dev`: its pid file, whether it runs, its address and its log (no node asked).
pub fn processes(dev: &DevJson) -> (Vec<DevNodeStatus>, Vec<DevService>) {
    let dir = state_dir();
    let nodes = dev
        .nodes
        .iter()
        .map(|nd| {
            let pid = read_pid(Path::new(&nd.dir), "s3d");
            DevNodeStatus {
                name: nd.name.clone(),
                pid,
                alive: pid.map(pid_alive).unwrap_or(false),
                admin: None,
                error: None,
                url: format!("http://127.0.0.1:{}", nd.s3),
                admin_url: format!("https://127.0.0.1:{}", nd.admin),
                log: Path::new(&nd.dir).join("s3d.log").display().to_string(),
            }
        })
        .collect();
    let services = SERVICES
        .iter()
        .map(|what| {
            let pid = read_pid(&dir, what);
            DevService {
                name: what.to_string(),
                pid,
                alive: pid.map(pid_alive).unwrap_or(false),
                url: service_url(dev, what),
                log: dir.join(format!("{what}.log")).display().to_string(),
            }
        })
        .collect();
    (nodes, services)
}

/// `running` when every node runs and every service that was started (it has a pid file) runs;
/// `down` when none of them runs (the computer restarted, or every process ended: the
/// environment and its data are kept, and `dev up` starts it again); else `degraded`.
pub fn state_of(nodes: &[DevNodeStatus], services: &[DevService]) -> &'static str {
    if !nodes.iter().any(|n| n.alive) && !services.iter().any(|s| s.alive) {
        return "down";
    }
    let nodes_run = nodes.iter().all(|n| n.alive);
    let services_run = services.iter().filter(|s| s.pid.is_some()).all(|s| s.alive);
    if nodes_run && services_run {
        "running"
    } else {
        "degraded"
    }
}

/// The status document of the running environment `dev` with its processes.
pub fn status_doc(
    dev: &DevJson,
    nodes: Vec<DevNodeStatus>,
    services: Vec<DevService>,
    quick: bool,
) -> DevStatusDoc {
    DevStatusDoc {
        state: state_of(&nodes, &services).to_string(),
        quick,
        mode: dev.mode.clone(),
        layout: dev.layout.clone(),
        block: dev.block.clone(),
        endpoint: dev.endpoint.clone(),
        control_url: dev.control_url.clone(),
        token_url: dev.token_url.clone(),
        relay: dev.iroh_relay.clone(),
        state_dir: state_dir().display().to_string(),
        nodes_up: nodes.iter().filter(|n| n.alive).count(),
        nodes_total: nodes.len(),
        failure: None,
        started_at: Some(dev.created_at),
        nodes,
        services,
        apps_config: None,
        preset: dev.preset.clone(),
        store: dev.store_kind().name().to_string(),
        hotplug: dev.hotplug,
        disks_per_node: dev.disks_per_node,
        vm_memory_mb: vm_memory_mb(dev.vm_memory_mb, dev.disks_per_node),
        shape: dev.shape().into_iter().map(String::from).collect(),
    }
}

/// `dev status`: the environment's processes and what each node's admin endpoint says.
pub async fn status() -> anyhow::Result<DevStatusDoc> {
    let dev = load_dev()?;
    let (mut nodes, services) = processes(&dev);
    for (nd, n) in dev.nodes.iter().zip(nodes.iter_mut()) {
        // a status that does not answer or read is the node's error, never "not ready, nothing"
        let (admin, error) = match super::testing::dev_helpers::node_status(nd).await {
            Ok(v) => (
                Some(DevAdmin {
                    role: Some(v.role.as_str().to_string()),
                    ready: v.ready,
                    leader: v.leader.and_then(|l| i64::try_from(l).ok()),
                    applied_index: v.applied_index.and_then(|i| i64::try_from(i).ok()),
                    missing_pieces: Some(v.missing_pieces),
                    objects: v.objects.and_then(|o| i64::try_from(o).ok()),
                }),
                None,
            ),
            Err(e) => (None, Some(e)),
        };
        n.admin = admin;
        n.error = error;
    }
    let mut doc = status_doc(&dev, nodes, services, false);
    doc.apps_config = Some(super::devenv::apps_config());
    Ok(doc)
}

/// `dev status` (`--quick`: no node asked, and a stopped environment is a document too).
#[derive(Debug, Clone, Default, Serialize)]
pub struct DevStatusDoc {
    /// `running` | `degraded` (a process of it is down) | `down` (none of its processes runs,
    /// as after a restart of the computer: `dev up` starts it again with its data) | `starting`
    /// (a `dev up` runs) | `failed` (the last `dev up` failed) | `stopped`.
    pub state: String,
    /// No node was asked: every `admin` is null.
    pub quick: bool,
    pub mode: String,
    pub layout: String,
    pub block: String,
    pub endpoint: String,
    pub control_url: String,
    pub token_url: String,
    pub relay: Option<String>,
    pub state_dir: String,
    pub nodes_up: usize,
    pub nodes_total: usize,
    /// Why the last `dev up` failed.
    pub failure: Option<String>,
    /// When the environment was made (or, `starting`, when its start began).
    pub started_at: Option<i64>,
    pub nodes: Vec<DevNodeStatus>,
    pub services: Vec<DevService>,
    /// What the Azlin apps on this computer use (the shared Azlin config).
    pub apps_config: Option<super::devenv::AppsConfig>,
    /// The preset it was started with (none: a custom layout, or nothing runs).
    pub preset: Option<String>,
    /// `block` or `v1` ("" when nothing runs): whether a server can join (`dev node add`, v1
    /// only) and where the rebalance progress comes from.
    pub store: String,
    /// VM mode: its VMs take a new disk while they run (`dev disk add`).
    pub hotplug: bool,
    /// The data disks each node started with.
    pub disks_per_node: u32,
    /// VM mode: each VM's guest memory, MB (what one more server would take).
    pub vm_memory_mb: u32,
    /// The ways the environment differs from production, by the ids of
    /// [`azlin_proto::shape::OVERRIDES`]: what a result obtained here was obtained under
    /// (REVIEW28 X-AR4-9, X-AR4-13). Absent when nothing runs.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub shape: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct DevNodeStatus {
    pub name: String,
    pub pid: Option<u32>,
    pub alive: bool,
    pub admin: Option<DevAdmin>,
    pub error: Option<String>,
    /// Its own S3 address (the endpoint is the load balancer in front of every node).
    pub url: String,
    pub admin_url: String,
    pub log: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct DevAdmin {
    pub role: Option<String>,
    pub ready: bool,
    pub leader: Option<i64>,
    pub applied_index: Option<i64>,
    pub missing_pieces: Option<i64>,
    pub objects: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct DevService {
    pub name: String,
    pub pid: Option<u32>,
    pub alive: bool,
    pub url: Option<String>,
    pub log: String,
}

fn or_null(v: Option<i64>) -> String {
    v.map(|x| x.to_string()).unwrap_or_else(|| "null".into())
}

pub fn status_text(d: &DevStatusDoc) -> String {
    let mut out = format!("local environment: {}", d.state);
    if d.nodes_total > 0 {
        out.push_str(&format!(" ({} of {} nodes up)", d.nodes_up, d.nodes_total));
    }
    out.push('\n');
    if let Some(f) = &d.failure {
        out.push_str(&format!("the last start failed: {f}\n"));
    }
    if d.endpoint.is_empty() {
        return out;
    }
    out.push_str(&format!(
        "mode {} layout {} block {} endpoint {}\n",
        d.mode, d.layout, d.block, d.endpoint
    ));
    for n in &d.nodes {
        let line = match (&n.admin, &n.error) {
            (Some(a), _) => format!(
                "{} ready={} leader={} applied={} missing={} objects={}",
                a.role.as_deref().unwrap_or("?"),
                a.ready,
                or_null(a.leader),
                or_null(a.applied_index),
                or_null(a.missing_pieces),
                or_null(a.objects)
            ),
            (None, Some(e)) => e.clone(),
            (None, None) => String::new(),
        };
        out.push_str(&format!(
            "{:<4} pid {:<7} {} {}\n",
            n.name,
            n.pid.map(|p| p.to_string()).unwrap_or("-".into()),
            if n.alive { "up  " } else { "down" },
            line
        ));
    }
    for s in &d.services {
        out.push_str(&format!(
            "{:<6} pid {:<7} {}\n",
            s.name,
            s.pid.map(|p| p.to_string()).unwrap_or("-".into()),
            if s.alive { "up" } else { "down" }
        ));
    }
    out
}

/// `dev logs`: the last `lines` lines of each process's log.
pub fn logs(node: Option<&str>, lines: usize) -> anyhow::Result<DevLogsDoc> {
    let dev = load_dev()?;
    let targets: Vec<(String, PathBuf)> = match node {
        Some(n) => {
            let nd =
                dev.nodes.iter().find(|x| x.name == n).ok_or_else(|| {
                    super::out::err(super::out::NOT_FOUND, format!("no node {n}"))
                })?;
            vec![(nd.name.clone(), PathBuf::from(&nd.dir).join("s3d.log"))]
        }
        None => {
            let mut v: Vec<(String, PathBuf)> = dev
                .nodes
                .iter()
                .map(|nd| (nd.name.clone(), PathBuf::from(&nd.dir).join("s3d.log")))
                .collect();
            v.push(("sqld".into(), state_dir().join("sqld.log")));
            v.push(("lb".into(), state_dir().join("lb.log")));
            v.push(("token".into(), state_dir().join("token.log")));
            v.push(("proxy".into(), state_dir().join("proxy.log")));
            v
        }
    };
    let files = targets
        .into_iter()
        .map(|(name, path)| {
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            let all: Vec<&str> = text.lines().collect();
            DevLogFile {
                name,
                path: path.display().to_string(),
                lines: all[all.len().saturating_sub(lines)..]
                    .iter()
                    .map(|l| l.to_string())
                    .collect(),
            }
        })
        .collect();
    Ok(DevLogsDoc { files })
}

#[derive(Debug, Clone, Serialize)]
pub struct DevLogsDoc {
    pub files: Vec<DevLogFile>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DevLogFile {
    pub name: String,
    pub path: String,
    pub lines: Vec<String>,
}

pub fn logs_text(d: &DevLogsDoc) -> String {
    let mut out = String::new();
    for f in &d.files {
        out.push_str(&format!("==> {} ({}) <==\n", f.name, f.path));
        for l in &f.lines {
            out.push_str(l);
            out.push('\n');
        }
    }
    out
}

/// Temporary credentials for a dev bucket, minted by ctl (no token server needed).
pub fn dev_creds(
    dev: &DevJson,
    bucket: &str,
    drive: &str,
    perms: Perms,
) -> anyhow::Result<azlin_proto::creds::Credentials> {
    dev_secret_env(&state_dir());
    let ctl = Ctl::with_token(&dev.control_url, None, DEV_ENV);
    let master = ctl.token_master()?;
    Ok(ctl.issue_creds(
        &master,
        dev.block_id as u32,
        bucket,
        drive,
        perms,
        Some("ctl".into()),
    ))
}

/// Read-write credentials for a bucket on another block of the dev environment (after `bucket move`).
pub fn dev_creds_on_block(
    dev: &DevJson,
    block_id: i64,
    bucket: &str,
    drive: &str,
) -> anyhow::Result<azlin_proto::creds::Credentials> {
    dev_secret_env(&state_dir());
    let ctl = Ctl::with_token(&dev.control_url, None, DEV_ENV);
    let master = ctl.token_master()?;
    Ok(ctl.issue_creds(
        &master,
        block_id as u32,
        bucket,
        drive,
        Perms::Rw,
        Some("ctl".into()),
    ))
}

/// Read-write credentials for a dev bucket as issued at `at`: what a client holds then, for a node
/// whose clock a test moved ahead (credentials issued now expired there).
pub fn dev_creds_at(
    dev: &DevJson,
    bucket: &str,
    drive: &str,
    at: azlin_proto::units::UnixSecs,
) -> anyhow::Result<azlin_proto::creds::Credentials> {
    dev_secret_env(&state_dir());
    let ctl = Ctl::with_token(&dev.control_url, None, DEV_ENV);
    let master = ctl.token_master()?;
    Ok(Ctl::issue_creds_at(
        at,
        &master,
        dev.block_id as u32,
        bucket,
        drive,
        Perms::Rw,
        Some("ctl".into()),
    ))
}

/// Read-write credentials for a dev bucket under another drive id.
pub fn dev_creds_for(
    dev: &DevJson,
    bucket: &str,
    drive: &str,
) -> anyhow::Result<azlin_proto::creds::Credentials> {
    dev_creds(dev, bucket, drive, Perms::Rw)
}

/// Exposes the dev state's secrets to the keychain module (for `azctl jwt --dev` etc.).
/// `azctl dev node stop|kill|start|restart <name>`: a fault or a repair for one node by hand (the chaos
/// suite does the same through the same pid files).
pub fn node(action: &str, name: &str) -> anyhow::Result<()> {
    let dev = load_dev()?;
    let nd = dev.nodes.iter().find(|n| n.name == name).ok_or_else(|| {
        anyhow::anyhow!(
            "no node {name} (the environment has {})",
            dev.nodes
                .iter()
                .map(|n| n.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )
    })?;
    let dir = Path::new(&nd.dir);
    match action {
        "stop" => stop(dir, "s3d"),
        "kill" => {
            if let Some(pid) = read_pid(dir, "s3d") {
                kill_pid(pid, true);
                let _ = std::fs::remove_file(pid_path(dir, "s3d"));
            }
        }
        "start" => {
            anyhow::ensure!(
                read_pid(dir, "s3d").is_none_or(|p| !pid_alive(p)),
                "{name} is running"
            );
            spawn_node(&dev, nd)?;
        }
        "restart" => {
            stop(dir, "s3d");
            spawn_node(&dev, nd)?;
        }
        other => anyhow::bail!("{other}: stop, kill, start or restart"),
    }
    Ok(())
}

/// The iroh relay `up` homes the nodes on: `AZLIN_DEV_IROH_RELAY` (local/up.sh sets it); none:
/// n0's public relays.
/// The iroh relay the nodes home on: `AZLIN_DEV_IROH_RELAY` (a relay of the CLI's choosing), else
/// the local relay when it is on (`on`), else none: n0's public relays.
fn iroh_relay_url(on: bool) -> Option<String> {
    crate::ctx::var("AZLIN_DEV_IROH_RELAY")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| on.then(|| format!("http://127.0.0.1:{}", port(RELAY_PORT))))
}

/// Starts the local iroh relay (`iroh-relay --dev`, plain HTTP; local/relay.sh installs it): its
/// metrics on the next port (their default would be the load balancer's admin port).
pub fn spawn_relay(dir: &Path) -> anyhow::Result<()> {
    let bin = super::localrun::path(crate::localcfg::Tool::IrohRelay)?;
    let rdir = dir.join("relay");
    std::fs::create_dir_all(&rdir)?;
    let p = port(RELAY_PORT);
    let toml = format!(
        "http_bind_addr = \"127.0.0.1:{p}\"\nenable_quic_addr_discovery = false\nenable_metrics = true\nmetrics_bind_addr = \"127.0.0.1:{}\"\n",
        p.saturating_add(1)
    );
    std::fs::write(rdir.join("relay.toml"), toml)?;
    stop(dir, "relay");
    let mut cmd = crate::ctx::command(bin);
    cmd.arg("--dev")
        .arg("--config-path")
        .arg(rdir.join("relay.toml"));
    cmd.env("RUST_LOG", "info");
    spawn(dir, "relay", cmd).map(|_| ())
}

pub fn dev_secret_env_public() {
    dev_secret_env(&state_dir());
}

pub fn dev_ctl(dev: &DevJson) -> Ctl {
    dev_secret_env(&state_dir());
    let jwt = std::fs::read_to_string(state_dir().join("admin.jwt")).ok();
    Ctl::with_token(&dev.control_url, jwt, DEV_ENV)
}

#[cfg(test)]
#[path = "dev_db_tests.rs"]
mod db_tests;

#[cfg(test)]
#[path = "dev_secrets_tests.rs"]
mod secrets_tests;

#[cfg(test)]
#[path = "dev_shape_tests.rs"]
mod shape_tests;

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// INTEGRATE27: AzCtl started from the Finder (cwd `/`) found its checkout through the
    /// binary's own path, the main checkout under the shared target directory, which need not be
    /// the tree it was built from; the local stack then built that tree's Workers. The tree the
    /// binary was built from comes before the binary's path, and the working directory first.
    #[test]
    fn the_checkout_is_the_working_directory_s_then_the_build_tree_then_the_binary_s() {
        let checkout = |root: &std::path::Path| {
            std::fs::create_dir_all(root.join("iso")).unwrap();
            std::fs::write(root.join("iso").join("Cargo.toml"), "[workspace]").unwrap();
            root.to_path_buf()
        };
        let t = tempfile::tempdir().unwrap();
        let built = checkout(&t.path().join("worktree"));
        let main = checkout(&t.path().join("main"));
        let exe = main.join("target").join("release").join("AzCtl");
        let cwd_none = t.path().join("elsewhere");
        std::fs::create_dir_all(&cwd_none).unwrap();
        // started from the Finder: the build tree, not the main checkout the binary sits in
        let got = root_of(&[
            cwd_none.clone(),
            built.join("iso/crates/azctl"),
            exe.clone(),
        ]);
        assert_eq!(got, Some(built.clone()));
        // the build tree removed since: the binary's own checkout, as before
        let gone = t.path().join("removed").join("iso/crates/azctl");
        assert_eq!(
            root_of(&[cwd_none.clone(), gone, exe.clone()]),
            Some(main.clone())
        );
        // started in a checkout: that one
        let inside = main.join("iso").join("crates");
        assert_eq!(root_of(&[inside, built.clone(), exe]), Some(main));
        // this build's own tree is three folders above its manifest
        assert!(build_tree()
            .join("iso")
            .join("crates")
            .join("azctl")
            .exists());
    }

    /// A part whose process ended before it answered is waited for no longer: a Worker whose
    /// runtime did not start leaves wrangler ended and its port silent, and the stack's start
    /// waited the Worker's whole 15 minutes for it.
    #[tokio::test]
    async fn a_wait_for_a_process_that_ended_ends_at_once() {
        // a port nothing listens on: never one a listener of this process just let go of (a program
        // another test starts meanwhile inherits that socket and the port keeps listening in it,
        // X-C5B-1, X-EDGE-C-5)
        let port = crate::ctl::stub_http::closed_port();
        let url = format!("http://127.0.0.1:{port}/health");
        let started = std::time::Instant::now();
        let end = wait_http_while(&url, Duration::from_secs(6), || false).await;
        assert_eq!(end, WaitEnd::Ended);
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "ended after {:?}",
            started.elapsed()
        );
        let end = wait_http_while(&url, Duration::from_millis(700), || true).await;
        assert_eq!(end, WaitEnd::TimedOut, "a process that runs is waited for");
    }

    /// OPS-CMD-2: a start of the local stack is not dropped at its await any more (a stack that
    /// is half started and forgotten is the harm of a Stop), so its waits are where a Stop is seen:
    /// the wait of a run that was told to stop ends at once and says so, instead of waiting its
    /// 15 minutes for a Worker.
    #[tokio::test]
    async fn ops_cmd_2_a_wait_of_a_run_that_was_told_to_stop_ends_at_once() {
        // a port nothing listens on (the shared closed port: X-C5B-1, X-EDGE-C-5)
        let port = crate::ctl::stub_http::closed_port();
        let url = format!("http://127.0.0.1:{port}/health");
        let io = crate::Io::new(std::io::sink(), std::io::sink());
        io.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        let (_run, entered) = crate::ctx::begin(io);
        let started = std::time::Instant::now();
        let end = wait_http_while(&url, Duration::from_secs(600), || true).await;
        let plain = wait_http(&url, Duration::from_secs(600)).await;
        drop(entered);
        assert_eq!(end, WaitEnd::Cancelled);
        assert!(!plain, "a stopped wait did not answer");
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "waited {:?}",
            started.elapsed()
        );
    }

    /// A VM that serves stage 0 (one server with its twelve data disks under 4+2) needs about
    /// 2.5 GB: at 1.5 GB a heal under the soak was OOM-killed on the drill VM. A VM of the 2+1
    /// block layout (two disks) keeps 1 GiB, and `AZLIN_VM_MEMORY_MB` at `up` wins.
    #[test]
    fn a_vm_serving_stage_0_gets_the_memory_its_heal_needs() {
        assert_eq!(vm_memory_mb(None, 12), 2560);
        assert_eq!(vm_memory_mb(None, 6), 2560);
        assert_eq!(vm_memory_mb(None, 2), 1024);
        assert_eq!(vm_memory_mb(Some(768), 12), 768);
    }

    /// A second environment runs next to the first on another port base: every port keeps its
    /// distance to the base, the default base keeps the ports every script and doc names, a base
    /// that would push a port out of range is refused, and the state dir remembers its base.
    #[test]
    fn a_port_base_moves_every_port_and_the_default_keeps_them() {
        let ports = [
            SQLD_PORT,
            TOKEN_PORT,
            LB_PORT,
            LB_ADMIN_PORT,
            PROXY_ADMIN_PORT,
            PROXY_BASE_PORT,
            9001,
            9101,
            17001,
            crate::localcfg::NODE_NATIVE_PORT,
            8797,
            8798,
            super::super::testing::acme_mock::ACME_PORT,
            azul_pay_sandbox::DEFAULT_PORT,
        ];
        for p in ports {
            assert_eq!(on_base(DEFAULT_PORT_BASE, p), p);
            assert_eq!(on_base(18080, p), p + 10_000);
        }
        assert_eq!(on_base(18080, SQLD_PORT), 18080);
        assert_eq!(port_base_of(" 18080\n").unwrap(), 18080);
        assert_eq!(port_base_of("8080").unwrap(), DEFAULT_PORT_BASE);
        for bad in ["", "x", "80", "5000", "60000", "-1", "18080x"] {
            assert!(port_base_of(bad).is_err(), "{bad:?} is no port base");
        }
        let dir = tempfile::tempdir().expect("tempdir");
        assert_eq!(recorded_port_base(dir.path()).unwrap(), None);
        record_port_base(dir.path(), 18080).unwrap();
        assert_eq!(recorded_port_base(dir.path()).unwrap(), Some(18080));
    }

    /// A node that `test chaos` started is its child: once it exits it stays a zombie until
    /// reaped, and `kill -0` still answers for it. It has stopped all the same.
    #[test]
    fn a_child_that_exited_and_was_not_reaped_is_not_alive() {
        let child = crate::ctx::command("true").spawn().expect("spawns");
        let pid = child.id();
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(!pid_alive(pid), "a zombie is not a running process");
        drop(child);
        assert!(pid_alive(std::process::id()), "this test runs");
    }

    /// K4-13: a pid file named no process identity within a boot. After a crash, a pid the
    /// system gave to an unrelated process counted as running ("runs already"), and `dev down`
    /// signalled it. The file records the process's start; another start is another process.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn k4_13_a_reused_pid_names_no_process_of_the_environment() {
        let dir = tempfile::tempdir().expect("tempdir");
        let me = std::process::id();
        write_pid(dir.path(), "token", me).unwrap();
        let text = std::fs::read_to_string(pid_path(dir.path(), "token")).unwrap();
        let (pid, start) = parse_pid_file(&text).unwrap();
        assert_eq!(pid, me);
        let mine = super::super::procs::process_start(me).expect("this process's start reads");
        assert_eq!(
            start,
            Some(mine),
            "the file names the process, not only its number"
        );
        assert_eq!(read_pid(dir.path(), "token"), Some(me));
        // the same number, a process that started at another time: the crash and the reuse
        std::fs::write(
            pid_path(dir.path(), "token"),
            format!("{me} {}\n", mine - 100),
        )
        .unwrap();
        assert_eq!(
            read_pid(dir.path(), "token"),
            None,
            "a reused pid counted as the environment's process"
        );
        // a file from before (no start) reads as it did
        std::fs::write(pid_path(dir.path(), "token"), me.to_string()).unwrap();
        assert_eq!(read_pid(dir.path(), "token"), Some(me));
        assert_eq!(parse_pid_file("12 x"), None);
        assert!(same_process(None, Some(5)) && same_process(Some(5), None));
        assert!(!same_process(Some(5), Some(6)));
        // a marker recorded before this process started is not this process's
        assert!(
            !runs_since(me, mine - 100),
            "a later process with the marker's pid"
        );
        assert!(runs_since(me, mine));
    }

    /// After a restart of the computer the pid files are still there and their numbers may name
    /// other processes: a pid file older than the boot is never read, so nothing signals or
    /// counts that process; a start resumes what it named all the same.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn a_pid_file_from_before_the_boot_names_no_process() {
        let dir = tempfile::tempdir().expect("tempdir");
        let me = std::process::id();
        std::fs::write(pid_path(dir.path(), "token"), me.to_string()).unwrap();
        assert_eq!(
            read_pid(dir.path(), "token"),
            Some(me),
            "written after the boot"
        );
        let boot = super::super::procs::boot_time().expect("the boot reads");
        let before =
            std::time::UNIX_EPOCH + Duration::from_secs(u64::try_from(boot - 3600).unwrap());
        std::fs::File::options()
            .write(true)
            .open(pid_path(dir.path(), "token"))
            .unwrap()
            .set_modified(before)
            .unwrap();
        assert_eq!(
            read_pid(dir.path(), "token"),
            None,
            "written before the boot"
        );
        assert!(pid_file_kept(dir.path(), "token"), "a start resumes it");
        assert!(!pid_file_kept(dir.path(), "sandbox"));
        assert!(
            !runs_since(me, boot - 3600),
            "a start recorded before the boot"
        );
        assert!(runs_since(me, azinit::util::now()), "this test runs");
        assert!(before_boot(99, Some(100)) && !before_boot(100, Some(100)));
        assert!(!before_boot(99, None), "no boot known: nothing is stale");
    }

    /// `dev restart` names the services a rebuilt azctl runs and the nodes; `all` is each of them,
    /// the token server last so it comes back to a sandbox and nodes that answer; anything else
    /// is refused with the names it takes.
    #[test]
    fn dev_restart_takes_the_token_server_the_sandbox_the_nodes_or_all() {
        assert_eq!(Part::parse("token").unwrap(), vec![Part::Token]);
        assert_eq!(Part::parse("sandbox").unwrap(), vec![Part::Sandbox]);
        assert_eq!(Part::parse("nodes").unwrap(), vec![Part::Nodes]);
        assert_eq!(
            Part::parse("all").unwrap(),
            vec![Part::Sandbox, Part::Nodes, Part::Token]
        );
        let err = Part::parse("sqld").unwrap_err().to_string();
        assert!(
            err.contains("token, sandbox, nodes or all"),
            "the refusal names the parts: {err}"
        );
    }

    /// A disk hot-plugged into the next free bay after `up` (local/drills/disk.sh new) is in
    /// that bay over a restart, as in a server; the bays `up` made are there whether or not
    /// their image exists yet. A bay past a gap is no bay of the VM.
    #[test]
    fn a_vm_boots_with_the_disks_hot_plugged_after_up() {
        let dir = tempfile::tempdir().unwrap();
        for i in [12, 13, 15] {
            std::fs::write(dir.path().join(format!("disk{i}.img")), b"").unwrap();
        }
        let names: Vec<String> = vm_disk_images(dir.path(), 12)
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().to_string())
            .collect();
        let want: Vec<String> = (0..14).map(|i| format!("disk{i}.img")).collect();
        assert_eq!(names, want);
    }

    /// A VM reaches the host's services at the slirp address, never at its own loopback: the
    /// control plane, the relay and the off-site target's URLs are rewritten for it, and a
    /// process node keeps them as they are.
    #[test]
    fn a_vm_reaches_the_host_s_services_at_the_slirp_address() {
        assert_eq!(
            guest_url("http://127.0.0.1:8797/", true),
            format!("http://{}:8797/", super::super::vm::SLIRP_HOST)
        );
        assert_eq!(
            guest_url("http://localhost:3340", true),
            format!("http://{}:3340", super::super::vm::SLIRP_HOST)
        );
        assert_eq!(
            guest_url("http://127.0.0.1:8797/", false),
            "http://127.0.0.1:8797/"
        );
    }

    /// The local environment has a secrets repo of its own: a git repo in its state dir whose
    /// files are encrypted to an age test identity made for this environment, so `backup
    /// export|drill|restore` run there without the operator's repo or keychain. It is made once:
    /// a second call finds the same identity.
    #[test]
    fn the_local_environment_has_a_throwaway_secrets_repo_and_test_identity() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (repo, identity) = throwaway_vault(dir.path()).expect("made");
        assert!(repo.starts_with(dir.path()), "{}", repo.display());
        assert!(repo.join(".git").exists(), "a git repo");
        let id = super::super::secrets::Identity::parse(&identity).expect("an identity");
        let knows = super::super::sealed_to::Knows::Own(id.clone());
        let list = super::super::sealed_to::Accepted::of(&repo, &knows).expect("the list");
        assert_eq!(list.lines(), [id.public()]);
        let sealed = list.seal(b"rows").expect("sealed");
        let open = super::super::secrets::decrypt_with(&id, &sealed).expect("opens");
        assert_eq!(open, b"rows");
        let (_, again) = throwaway_vault(dir.path()).expect("found");
        assert_eq!(again, identity, "made once");
    }
}
