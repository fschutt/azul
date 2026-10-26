//! The local test environment as AzCtl shows it - plain Rust, no azul types: the status light
//! (always in the sidebar) from `dev status --quick` and the start or stop running now, and the
//! arguments of the buttons that need no confirm (Start, Stop, Create test drive, Open AzDrive,
//! Add disk, Add node). Teardown with its data, deleting a test drive, evacuating a disk and
//! pointing the apps on this computer at the local environment (or back) are plans with a
//! confirm ([`crate::actions`]).
//!
//! The Start offers the library's presets (single, stage 0, cluster) as the local settings shape
//! them (Settings > Local testing), each named by its shape's numbers and greyed out with the
//! library's reason when this machine cannot hold it, and Custom (nodes and layout as typed);
//! it runs as a typed call ([`Call::DevUp`]), as do the adds.

use azctl::api::{Preset, UpRequest};
use azctl::localcfg::{LocalConfig, Shape};

use crate::l10n::{decimal, t, t_args, Arg};
use crate::model::{DevStatusDoc, Failure};
use crate::runner::Call;

/// What the light says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalState {
    /// Not asked yet.
    Unknown,
    Stopped,
    Starting,
    Stopping,
    Running,
    /// It runs, but a process of it is down.
    Degraded,
    /// It is kept with its data and nothing of it runs (after a restart of the computer): Start
    /// brings it back.
    Down,
    /// The last start failed (or azctl could not tell).
    Failed,
}

impl LocalState {
    /// The word scripts read (`AZCTL_LOCAL <word> <up>/<total>`).
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            LocalState::Unknown => "unknown",
            LocalState::Stopped => "stopped",
            LocalState::Starting => "starting",
            LocalState::Stopping => "stopping",
            LocalState::Running => "running",
            LocalState::Degraded => "degraded",
            LocalState::Down => "down",
            LocalState::Failed => "failed",
        }
    }

    /// Whether the environment is up (its keys, its drives, "use local" make sense).
    #[must_use]
    pub fn runs(self) -> bool {
        matches!(self, LocalState::Running | LocalState::Degraded)
    }

    /// Whether Start is the button to offer (else Stop).
    #[must_use]
    pub fn startable(self) -> bool {
        matches!(
            self,
            LocalState::Stopped | LocalState::Failed | LocalState::Unknown
        )
    }

    /// Whether a start or a stop runs now (neither button acts).
    #[must_use]
    pub fn busy(self) -> bool {
        matches!(self, LocalState::Starting | LocalState::Stopping)
    }
}

/// The status light.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Light {
    pub state: LocalState,
    pub nodes_up: i64,
    pub nodes_total: i64,
    /// "Local environment: running (3 of 3 nodes)" (the status bar, the Local environment page).
    pub text: String,
    /// "Running, 3 of 3 nodes": the sidebar's words under its caption.
    pub short: String,
    /// Why it failed, what is down.
    pub detail: Option<String>,
}

impl Light {
    /// The marker line's rest: `<word> <up>/<total>`.
    #[must_use]
    pub fn marker(&self) -> String {
        format!("{} {}/{}", self.state.word(), self.nodes_up, self.nodes_total)
    }
}

/// The light from the latest `dev status --quick` (`quick`), the error of its latest fetch
/// (`error`), and whether AzCtl runs a start (`starting`) or a stop (`stopping`) now.
#[must_use]
pub fn light(
    quick: Option<&DevStatusDoc>,
    error: Option<&Failure>,
    starting: bool,
    stopping: bool,
) -> Light {
    let (up, total) = quick.map_or((0, 0), nodes_of);
    let (state, detail) = if stopping {
        (LocalState::Stopping, None)
    } else if starting {
        (LocalState::Starting, None)
    } else {
        match (quick, error) {
            (Some(d), _) => match d.state.as_str() {
                "running" => (LocalState::Running, None),
                "degraded" => (LocalState::Degraded, Some(down_words(d))),
                "down" => (LocalState::Down, None),
                "starting" => (LocalState::Starting, None),
                "failed" => (LocalState::Failed, d.failure.clone()),
                "stopped" => (LocalState::Stopped, None),
                // an azctl from before the light: the environment runs when it has nodes
                _ if total > 0 && up == total => (LocalState::Running, None),
                _ if total > 0 => (LocalState::Degraded, Some(down_words(d))),
                _ => (LocalState::Stopped, None),
            },
            (None, Some(f)) if f.kind == "no_environment" => (LocalState::Stopped, None),
            (None, Some(f)) => (LocalState::Failed, Some(f.message.clone())),
            (None, None) => (LocalState::Unknown, None),
        }
    };
    let nodes = [("up", Arg::from(up)), ("total", Arg::from(total))];
    let (short, text) = match state {
        LocalState::Unknown => ("azctl-light-checking", "azctl-light-text-checking"),
        LocalState::Stopped => ("azctl-light-stopped", "azctl-light-text-stopped"),
        LocalState::Starting => ("azctl-light-starting", "azctl-light-text-starting"),
        LocalState::Stopping => ("azctl-light-stopping", "azctl-light-text-stopping"),
        LocalState::Running => ("azctl-light-running", "azctl-light-text-running"),
        LocalState::Degraded => ("azctl-light-degraded", "azctl-light-text-degraded"),
        LocalState::Down => ("azctl-light-down", "azctl-light-text-down"),
        LocalState::Failed => ("azctl-light-failed", "azctl-light-text-failed"),
    };
    let (short, text) = (t_args(short, &nodes), t_args(text, &nodes));
    Light {
        state,
        nodes_up: up,
        nodes_total: total,
        text,
        short,
        detail,
    }
}

/// The nodes up and in all (an azctl from before the counts: counted from its nodes).
fn nodes_of(d: &DevStatusDoc) -> (i64, i64) {
    if d.nodes_total > 0 || d.nodes.is_empty() {
        return (d.nodes_up, d.nodes_total);
    }
    let up = d.nodes.iter().filter(|n| n.alive).count();
    (
        i64::try_from(up).unwrap_or(0),
        i64::try_from(d.nodes.len()).unwrap_or(0),
    )
}

/// "n3 and the token server are down".
fn down_words(d: &DevStatusDoc) -> String {
    let mut down: Vec<String> = d
        .nodes
        .iter()
        .filter(|n| !n.alive)
        .map(|n| n.name.clone())
        .collect();
    down.extend(
        d.services
            .iter()
            .filter(|s| s.pid.is_some() && !s.alive)
            .map(|s| service_title(&s.name)),
    );
    match down.as_slice() {
        [] => t("azctl-light-down-some"),
        [one] => t_args("azctl-light-down-one", &[("name", Arg::from(one))]),
        [rest @ .., last] => t_args(
            "azctl-light-down-many",
            &[("names", Arg::from(rest.join(", "))), ("last", Arg::from(last))],
        ),
    }
}

/// A service's name for people.
#[must_use]
pub fn service_title(name: &str) -> String {
    match name {
        "sqld" => t("azctl-service-sqld"),
        "lb" => t("azctl-service-lb"),
        "token" => t("azctl-service-token"),
        "proxy" => t("azctl-service-proxy"),
        // the local stack's parts beside `dev up`'s (crate::stackcard)
        "acme" => t("azctl-stack-part-local-ca"),
        "sandbox" => t("azctl-stack-part-payment-sandbox"),
        "relay" => t("azctl-stack-part-relay"),
        "apps-db" => t("azctl-stack-part-apps-db"),
        "worker-token" => t("azctl-stack-part-token-server"),
        "worker-watcher" | "watcher-tick" => t("azctl-stack-part-watcher"),
        "hook" => t("azctl-stack-service-hook"),
        "mocks" => t("azctl-stack-service-mocks"),
        "worker-meet" => t("azctl-stack-part-meet"),
        other => other.to_string(),
    }
}

/// A button the light offers (the sidebar's, the Overview's environment card).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LightButton {
    /// A new environment, as last chosen on the Local page.
    Start,
    /// The kept environment again, with its data.
    Resume,
    /// What of the running environment is down, again.
    Restart,
    Stop,
    /// The plan of deleting the environment and its data, then its confirm.
    Delete,
}

impl LightButton {
    /// Its label: a key of the resources (its tooltip is `<label>-tip`).
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            LightButton::Start => "azctl-light-start",
            LightButton::Resume => "azctl-light-resume",
            LightButton::Restart => "azctl-light-restart",
            LightButton::Stop => "azctl-light-stop",
            LightButton::Delete => "azctl-light-delete",
        }
    }

    /// Its id stem.
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            LightButton::Start | LightButton::Resume => crate::ids::LOCAL_START,
            LightButton::Restart => crate::ids::LOCAL_RESTART,
            LightButton::Stop => crate::ids::LOCAL_STOP,
            LightButton::Delete => crate::ids::LOCAL_DELETE,
        }
    }
}

/// The buttons the light offers in `state`, the main one first: a kept environment that does
/// not run starts again (or goes with its data), one that runs half restarts what is down or
/// stops, one that runs stops, a failed start starts anew (or its leftovers go). None while a
/// start or a stop runs.
#[must_use]
pub fn light_buttons(state: LocalState) -> Vec<LightButton> {
    match state {
        LocalState::Down => vec![LightButton::Resume, LightButton::Delete],
        LocalState::Degraded => vec![LightButton::Restart, LightButton::Stop],
        LocalState::Running => vec![LightButton::Stop],
        LocalState::Failed => vec![LightButton::Start, LightButton::Delete],
        LocalState::Stopped | LocalState::Unknown => vec![LightButton::Start],
        LocalState::Starting | LocalState::Stopping => Vec::new(),
    }
}

/// Start again of a kept environment (and Restart of a half-running one): `dev up` on it
/// starts what does not run and keeps its data.
#[must_use]
pub fn resume_args() -> Vec<String> {
    vec!["dev".to_string(), "up".to_string()]
}

/// The most nodes a local environment takes.
pub const MAX_NODES: u32 = 12;

/// Custom's start: the nodes as VMs (`vms`) or processes, `nodes` of them, `layout` k+m.
///
/// # Errors
/// A node count that is not a whole number from 1 to [`MAX_NODES`], a layout that is not `k+m`,
/// a layout whose `k+m` is not the node count.
pub fn custom_request(vms: bool, nodes: &str, layout: &str) -> Result<UpRequest, String> {
    let n: u32 = nodes
        .trim()
        .parse()
        .map_err(|_| t_args("azctl-form-not-whole", &[("what", Arg::from(t("azctl-what-servers"))), ("text", Arg::from(nodes.trim()))]))?;
    if !(1..=MAX_NODES).contains(&n) {
        return Err(t_args("azctl-form-nodes-range", &[("max", Arg::from(MAX_NODES)), ("n", Arg::from(n))]));
    }
    let layout = layout.trim();
    let (k, m) = layout
        .split_once('+')
        .and_then(|(k, m)| Some((k.trim().parse::<u32>().ok()?, m.trim().parse::<u32>().ok()?)))
        .ok_or_else(|| t_args("azctl-form-not-layout", &[("layout", Arg::from(layout))]))?;
    if k == 0 {
        return Err(t("azctl-form-layout-no-data"));
    }
    if k + m != n {
        return Err(t_args(
            "azctl-form-layout-nodes",
            &[("k", Arg::from(k)), ("m", Arg::from(m)), ("need", Arg::from(k + m)), ("n", Arg::from(n))],
        ));
    }
    Ok(UpRequest {
        vms,
        nodes: Some(n),
        layout: Some(format!("{k}+{m}")),
        ..UpRequest::default()
    })
}

/// What Custom's fields start, in words, while they are typed: the servers, how many may fail and
/// how much of the disk space holds data. None while the fields do not read.
#[must_use]
pub fn custom_preview(nodes: &str, layout: &str) -> Option<String> {
    let request = custom_request(false, nodes, layout).ok()?;
    let (k, m) = request.layout.as_deref()?.split_once('+')?;
    let (k, m): (u32, u32) = (k.parse().ok()?, m.parse().ok()?);
    Some(t_args(
        "azctl-local-custom-preview",
        &[
            ("nodes", Arg::from(k + m)),
            ("m", Arg::from(m)),
            ("percent", Arg::from((k * 100 + (k + m) / 2) / (k + m))),
        ],
    ))
}

/// Custom's start as its command line: `dev up --processes|--vms --nodes N --layout k+m`.
///
/// # Errors
/// What [`custom_request`] refuses.
pub fn up_args(vms: bool, nodes: &str, layout: &str) -> Result<Vec<String>, String> {
    custom_request(vms, nodes, layout).map(|r| Call::DevUp(r).args())
}

/// What the Start offers: a preset, or a layout of one's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartChoice {
    Preset(Preset),
    Custom,
}

impl StartChoice {
    /// Every choice in the order the page shows them, the simplest first: the index is the
    /// form's (`Forms::local_preset`).
    pub const ALL: [StartChoice; 4] = [
        StartChoice::Preset(Preset::Single),
        StartChoice::Preset(Preset::Stage0),
        StartChoice::Preset(Preset::Cluster),
        StartChoice::Custom,
    ];

    /// The choice at `index` (past the end: Custom).
    #[must_use]
    pub fn of_index(index: usize) -> StartChoice {
        StartChoice::ALL
            .get(index)
            .copied()
            .unwrap_or(StartChoice::Custom)
    }

    #[must_use]
    pub fn index(self) -> usize {
        StartChoice::ALL
            .iter()
            .position(|c| *c == self)
            .unwrap_or(StartChoice::ALL.len() - 1)
    }

    /// Its label (a key of the resources).
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            StartChoice::Preset(Preset::Single) => "azctl-local-preset-single",
            StartChoice::Preset(Preset::Stage0) => "azctl-local-preset-stage0",
            StartChoice::Preset(Preset::Cluster) => "azctl-local-preset-cluster",
            StartChoice::Custom => "azctl-local-preset-custom",
        }
    }

    /// What it is for (a key of the resources): its button's tooltip.
    #[must_use]
    pub fn tip(self) -> &'static str {
        match self {
            StartChoice::Preset(Preset::Single) => "azctl-local-preset-single-tip",
            StartChoice::Preset(Preset::Stage0) => "azctl-local-preset-stage0-tip",
            StartChoice::Preset(Preset::Cluster) => "azctl-local-preset-cluster-tip",
            StartChoice::Custom => "azctl-local-preset-custom-tip",
        }
    }

    /// Its button's id stem.
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            StartChoice::Preset(Preset::Single) => "local-preset-single",
            StartChoice::Preset(Preset::Stage0) => "local-preset-stage0",
            StartChoice::Preset(Preset::Cluster) => "local-preset-cluster",
            StartChoice::Custom => "local-preset-custom",
        }
    }
}

/// A preset's name: a page's heading, the facts of what runs.
#[must_use]
pub fn preset_name(p: Preset) -> String {
    t(match p {
        Preset::Single => "azctl-local-preset-name-single",
        Preset::Stage0 => "azctl-local-preset-name-stage0",
        Preset::Cluster => "azctl-local-preset-name-cluster",
    })
}

/// The numbers a preset's words take from its shape: servers, disks, the layout, how many
/// pieces of a chunk one server holds at most and how many servers may fail.
fn shape_args(shape: &Shape) -> Vec<(&'static str, Arg)> {
    let per = u32::from(shape.rule().max_per_server).max(1);
    vec![
        ("servers", Arg::from(shape.servers)),
        ("disks", Arg::from(shape.disks_per_server)),
        ("k", Arg::from(shape.k)),
        ("m", Arg::from(shape.m)),
        ("per", Arg::from(per)),
        ("lose", Arg::from(shape.m / per)),
    ]
}

/// A preset's button: its name with its shape's numbers.
#[must_use]
pub fn preset_label(p: Preset, shape: &Shape) -> String {
    t_args(StartChoice::Preset(p).label(), &shape_args(shape))
}

/// What a preset starts, in a sentence a newcomer understands: its button's tooltip.
#[must_use]
pub fn preset_tip(p: Preset, shape: &Shape) -> String {
    t_args(StartChoice::Preset(p).tip(), &shape_args(shape))
}

/// A choice as the Start shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartOption {
    pub choice: StartChoice,
    /// Its button's words (a preset's with its shape's numbers).
    pub words: String,
    /// Its button's tooltip.
    pub tip: String,
    /// This machine holds it (Custom always: its start checks itself).
    pub fits: bool,
    /// Why not, in the library's words.
    pub why: Option<String>,
    /// What it starts ("Nodes: 1, disks per node: 12, ..."); Custom shows its fields instead.
    pub detail: String,
}

/// The Start's choices as the local settings `cfg` shape them, on a machine of `host_mb` (none:
/// unknown, nothing held back) with the nodes as VMs (`vms`) or processes.
#[must_use]
pub fn start_options(cfg: &LocalConfig, vms: bool, host_mb: Option<u64>) -> Vec<StartOption> {
    let mut out: Vec<StartOption> = azctl::api::preset_fits(cfg, vms, host_mb)
        .into_iter()
        .map(|p| {
            let plan = &p.plan;
            let shape = cfg.shape(plan.preset);
            let common = [
                ("nodes", Arg::from(i64::from(plan.nodes))),
                ("disks", Arg::from(i64::from(plan.disks_per_node))),
                ("layout", Arg::from(plan.layout.as_str())),
            ];
            let detail = if vms {
                let memory = decimal(&format!(
                    "{} GB",
                    azctl::api::gb(u64::from(plan.vm_memory_mb))
                ));
                let mut args = common.to_vec();
                args.push(("memory", Arg::from(memory)));
                t_args("azctl-local-preset-detail-vms", &args)
            } else {
                let disk = crate::format::bytes(i64::try_from(plan.disk_bytes).unwrap_or(i64::MAX));
                let mut args = common.to_vec();
                args.push(("disk", Arg::from(disk)));
                t_args("azctl-local-preset-detail-processes", &args)
            };
            StartOption {
                choice: StartChoice::Preset(plan.preset),
                words: preset_label(plan.preset, &shape),
                tip: preset_tip(plan.preset, &shape),
                fits: p.fit.fits,
                why: p.fit.reason.clone().filter(|_| !p.fit.fits),
                detail,
            }
        })
        .collect();
    out.push(StartOption {
        choice: StartChoice::Custom,
        words: t(StartChoice::Custom.label()),
        tip: t(StartChoice::Custom.tip()),
        fits: true,
        why: None,
        detail: String::new(),
    });
    out
}

/// The Start's typed call for `choice` (`nodes`, `layout`: Custom's fields) as the local
/// settings `cfg` shape the presets, on a machine of `host_mb`.
///
/// # Errors
/// A preset this machine cannot hold (the library's reason), Custom's fields as
/// [`custom_request`] checks them.
pub fn start_call(
    cfg: &LocalConfig,
    choice: StartChoice,
    vms: bool,
    nodes: &str,
    layout: &str,
    host_mb: Option<u64>,
) -> Result<Call, String> {
    match choice {
        StartChoice::Preset(p) => {
            let fit = azctl::api::preset_fits(cfg, vms, host_mb)
                .into_iter()
                .find(|x| x.plan.preset == p)
                .map(|x| x.fit);
            if let Some(f) = fit.filter(|f| !f.fits) {
                return Err(f.reason.unwrap_or_default());
            }
            Ok(Call::DevUp(UpRequest {
                preset: Some(p),
                vms,
                ..UpRequest::default()
            }))
        }
        StartChoice::Custom => custom_request(vms, nodes, layout).map(Call::DevUp),
    }
}

/// Why Add disk cannot act on the running environment `quick` now (a key of the resources): an
/// add runs (`adding`), or its VMs started without the controller that takes a new disk.
#[must_use]
pub fn disk_add_blocked(quick: &DevStatusDoc, adding: bool) -> Option<&'static str> {
    if adding {
        Some("azctl-local-adding")
    } else if quick.mode == "vms" && !quick.hotplug {
        Some("azctl-local-add-disk-no-hotplug")
    } else {
        None
    }
}

/// Why Add node cannot act on the running environment `quick` now, in words: an add runs, the
/// block store keeps its nodes, or one more server does not fit a machine of `host_mb`.
#[must_use]
pub fn node_add_blocked(quick: &DevStatusDoc, adding: bool, host_mb: Option<u64>) -> Option<String> {
    if adding {
        return Some(t("azctl-local-adding"));
    }
    if quick.store != "v1" {
        return Some(t("azctl-local-add-node-block"));
    }
    let nodes = u32::try_from(quick.nodes_total.max(0)).unwrap_or(u32::MAX);
    let memory = u32::try_from(quick.vm_memory_mb.max(0)).unwrap_or(u32::MAX);
    let fit = azctl::api::server_fit(nodes, quick.mode == "vms", memory, host_mb);
    (!fit.fits).then(|| fit.reason.unwrap_or_default())
}

/// Add disk's typed call: the node, and a VM disk's size (blank: the library's default; a
/// directory disk has no size of its own).
///
/// # Errors
/// No node.
pub fn disk_add_call(node: &str, vms: bool, size: &str) -> Result<Call, String> {
    let node = node.trim();
    if node.is_empty() {
        return Err(t("azctl-form-pick-node"));
    }
    let size = size.trim();
    Ok(Call::DevDiskAdd {
        node: node.to_string(),
        size: (vms && !size.is_empty()).then(|| size.to_string()),
    })
}

/// Whether a job's label adds storage (`dev disk add`, `dev node add`): one add at a time.
#[must_use]
pub fn is_add(label: &str) -> bool {
    label == "dev disk add" || label == "dev node add"
}

/// Stop (the data stays until the next start): `dev down`.
#[must_use]
pub fn down_args() -> Vec<String> {
    vec!["dev".to_string(), "down".to_string()]
}

/// Create test drive: `dev drive create --tier T --name N`.
///
/// # Errors
/// A missing tier or name.
pub fn drive_create_args(tier: &str, name: &str) -> Result<Vec<String>, String> {
    let (tier, name) = (tier.trim(), name.trim());
    if tier.is_empty() {
        return Err(t("azctl-form-tier"));
    }
    if name.is_empty() {
        return Err(t("azctl-form-drive-name"));
    }
    Ok(["dev", "drive", "create", "--tier", tier, "--name", name]
        .iter()
        .map(|s| (*s).to_string())
        .collect())
}

/// Open AzDrive: `dev open-azdrive`.
#[must_use]
pub fn open_azdrive_args() -> Vec<String> {
    vec!["dev".to_string(), "open-azdrive".to_string()]
}

/// Whether a job's label is the local environment's start (`dev up ...`, the Local stack
/// card's Start all).
#[must_use]
pub fn is_start(label: &str) -> bool {
    label == "dev up" || label.starts_with("dev up ") || label == "dev stack up"
}

/// Whether a job's label is the local environment's stop (`dev down ...`, the Local stack card's
/// Stop and Wipe).
#[must_use]
pub fn is_stop(label: &str) -> bool {
    label == "dev down"
        || label.starts_with("dev down ")
        || label == "dev stack down"
        || label == "dev stack wipe"
}

/// Whether "Use local everywhere" is on: AzCtl works on dev and the shared config names the local
/// environment (the apps' built-in default being local is not enough: use-local still has
/// something to write, and the way back nothing to undo).
#[must_use]
pub fn everywhere(env: Option<&str>, quick: Option<&DevStatusDoc>) -> bool {
    env == Some("dev")
        && quick
            .and_then(|d| d.apps_config.as_ref())
            .is_some_and(|a| a.names_local)
}

#[cfg(test)]
#[path = "tests/local_tests.rs"]
mod tests;
