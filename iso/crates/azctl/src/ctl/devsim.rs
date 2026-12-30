//! The local environment as a model of the storage: `dev up --preset` starts it in one of three
//! shapes sized for this machine, and refuses a shape this machine cannot hold before anything
//! starts, so a start never ends in swap. A preset is only a starting map: its servers, their
//! disks and the layout come from the local settings, over the defaults table
//! ([`crate::localcfg::Preset::default_shape`]):
//!
//! - `single`: one node on the block store, a block of one slot - the least that runs;
//! - `stage0`: one server whose disks a signed cluster map places every chunk across (the v1
//!   store), as the first rented server runs it;
//! - `cluster`: several servers on the cluster map, one group from the start, so a server joins
//!   it while it runs.
//!
//! The memory check counts what an environment takes: each VM's guest memory and QEMU's own beside
//! it (or each node's process), the local services (sqld, the load balancer, the token server, the
//! mock CA, the payment sandbox), and a reserve the machine keeps for itself and its programs.
//!
//! While it runs, a node takes one more disk (`dev disk add`: a new directory, or a blank disk
//! hot-plugged into its VM through the QEMU monitor) and the v1 store one more server (`dev node
//! add`), each taken in the way the store takes one: the block store spreads a node's pieces over
//! its disks, the v1 store burns the disk in and publishes the next map epoch, and its servers move
//! the shards to where that epoch places them. `dev disk evacuate` empties a disk the same ways.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use azinit::util::human_bytes;
use azlin_proto::admin_doc::Route;
use azlin_proto::placement::map::{
    ClusterMap, DcId, DiskId, DiskState, Founding, Rule, Server, ServerId,
};
use azlin_proto::placement::names::RootId;
use azlin_proto::placement::sign::MapKey;
use azlin_proto::placement::SHARDS;
use azlin_proto::units::Secs;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::localcfg::{self, LocalConfig};
pub use crate::localcfg::{Preset, StoreKind};

use super::control::Ctl;
use super::dev::{self, DevJson, DevNode, UpOpts};
use super::out::{self, Action};
use super::target::{Target, TargetKind, Targets};
use super::testing::dev_helpers as dh;

/// What a process-mode directory disk of a preset reports as its size (1 GiB): small, so the fill
/// bars move as soon as a test writes.
pub const PRESET_DISK_BYTES: azlin_proto::units::ByteSize =
    azlin_proto::units::ByteSize::new(1 << 30);

/// QEMU's own memory beside a VM's guest memory, MB. The stack measured about 100 MiB per VM on
/// HVF and KVM (local/README.md); the rest is the margin for its block and network buffers.
pub const QEMU_OVERHEAD_MB: u64 = 150;
/// One node as a host process: s3d with its caches under a test's load, MB.
pub const PROCESS_NODE_MB: u64 = 384;
/// The local services together (sqld, the load balancer, the token server, the mock CA, the
/// payment sandbox), MB.
pub const SERVICES_MB: u64 = 512;
/// What the machine keeps for the system and the programs on it (AzCtl, a browser, an editor),
/// MB. An 8 GB machine has 5.5 GB left for an environment.
pub const SYSTEM_RESERVE_MB: u64 = 2560;

/// What a preset starts and how large it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PresetPlan {
    pub preset: Preset,
    pub nodes: u32,
    /// The layout `dev up` takes (`k+m`).
    pub layout: String,
    pub disks_per_node: u32,
    pub store: StoreKind,
    /// Each VM's guest memory, MB (`AZLIN_VM_MEMORY_MB` at `up` still wins).
    pub vm_memory_mb: u32,
    /// What each directory disk reports as its size in process mode, bytes.
    pub disk_bytes: u64,
}

impl Preset {
    /// What it starts with the default shapes.
    pub fn plan(self) -> PresetPlan {
        self.plan_in(&LocalConfig::default())
    }

    /// What it starts with the shapes and VM memory of `cfg`.
    pub fn plan_in(self, cfg: &LocalConfig) -> PresetPlan {
        let shape = cfg.shape(self);
        PresetPlan {
            preset: self,
            nodes: shape.servers,
            layout: shape.layout(),
            disks_per_node: shape.disks_per_server,
            store: self.store(),
            // a server of the v1 store with many disks gets what a heal under load needs
            // (dev::vm_memory_mb), a node of a few disks 1 GiB
            vm_memory_mb: cfg
                .vms
                .memory_mb
                .unwrap_or_else(|| dev::vm_memory_mb(None, shape.disks_per_server)),
            disk_bytes: PRESET_DISK_BYTES.get(),
        }
    }
}

/// What `dev up` sizes beyond the nodes and the layout: a preset's choices, nothing without one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sizing {
    /// The preset that chose these, recorded in dev.json for the status and the GUI.
    pub preset: Option<Preset>,
    /// Each VM's guest memory, MB (under `AZLIN_VM_MEMORY_MB`).
    pub vm_memory_mb: Option<u32>,
    /// Process mode: each directory disk's reported size (`<node dir>/disk-total`).
    pub disk_bytes: Option<u64>,
    /// VM mode: the data disks hang off the SCSI controller that takes a new disk while the VM
    /// runs (`dev disk add`); without it a VM's disks are fixed until it restarts.
    pub hotplug: bool,
}

/// What a `dev up` starts: from a preset, or from the flags.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpChoice {
    /// 0, on the block store only: as many as the layout's k+m.
    pub nodes: u32,
    pub layout: String,
    pub disks_per_node: u32,
    pub sizing: Sizing,
    /// The store it runs.
    pub store: StoreKind,
}

/// The start that the flags of `dev up` ask for, without a preset: servers of the cluster map, by
/// default [`localcfg::SERVERS`] with [`localcfg::disks_for`] each. The map stores every chunk in one
/// layout ([`localcfg::v1_layout`]). Another one, such as `--layout 2+1`, is a block of the block store:
/// the suites that were not moved to the map yet ask for it, and it goes with the block store.
///
/// # Errors
/// A layout that is not `k+m`.
fn custom(
    nodes: Option<u32>,
    layout: Option<&str>,
    disks_per_node: Option<u32>,
) -> anyhow::Result<UpChoice> {
    let map = localcfg::v1_layout();
    let layout = layout.map(super::control::parse_layout).transpose()?;
    let (store, nodes, (k, m)) = match layout.filter(|asked| *asked != map) {
        None => {
            let servers = nodes.filter(|n| *n > 0).unwrap_or(localcfg::SERVERS);
            (StoreKind::V1, servers, map)
        }
        Some(block) => (StoreKind::Block, nodes.unwrap_or(0), block),
    };
    Ok(UpChoice {
        nodes,
        layout: format!("{k}+{m}"),
        disks_per_node: disks_per_node.unwrap_or(match store {
            StoreKind::V1 => localcfg::disks_for(nodes),
            StoreKind::Block => 2,
        }),
        sizing: Sizing::default(),
        store,
    })
}

/// The start `preset` (a word) or the flags (`--nodes`, `--layout`, `--disks-per-node`, none:
/// their defaults) ask for, with the run's local settings ([`up_choice_in`]).
///
/// # Errors
/// What [`up_choice_in`] refuses.
pub fn up_choice(
    preset: Option<&str>,
    nodes: Option<u32>,
    layout: Option<&str>,
    disks_per_node: Option<u32>,
) -> anyhow::Result<UpChoice> {
    up_choice_in(
        &super::localrun::settings(),
        preset,
        nodes,
        layout,
        disks_per_node,
    )
}

/// [`up_choice`] with the presets' shapes and VM memory of `cfg`.
///
/// # Errors
/// An unknown preset, or a preset with any of the flags beside it (`usage`); a shape its store
/// cannot run (`not_configured`: the settings say it); a layout that is not `k+m`.
pub fn up_choice_in(
    cfg: &LocalConfig,
    preset: Option<&str>,
    nodes: Option<u32>,
    layout: Option<&str>,
    disks_per_node: Option<u32>,
) -> anyhow::Result<UpChoice> {
    let Some(word) = preset else {
        return custom(nodes, layout, disks_per_node);
    };
    let p = Preset::parse(word).ok_or_else(|| {
        out::err(
            out::USAGE,
            format!("no preset {word:?}: single, stage0, cluster"),
        )
    })?;
    if nodes.is_some() || layout.is_some() || disks_per_node.is_some() {
        return Err(out::err(
            out::USAGE,
            format!(
                "the preset {} sets the nodes, the layout and the disks: leave out --nodes, --layout and --disks-per-node, or the preset",
                p.name()
            ),
        ));
    }
    cfg.shape(p).check(p.store()).map_err(|e| {
        out::err(
            out::NOT_CONFIGURED,
            format!("the {} preset's shape: {e}", p.name()),
        )
    })?;
    let plan = p.plan_in(cfg);
    Ok(UpChoice {
        nodes: plan.nodes,
        layout: plan.layout.clone(),
        disks_per_node: plan.disks_per_node,
        sizing: Sizing {
            preset: Some(p),
            vm_memory_mb: Some(plan.vm_memory_mb),
            disk_bytes: Some(plan.disk_bytes),
            hotplug: true,
        },
        store: plan.store,
    })
}

/// The `dev up` options of `choice`: the nodes as processes or VMs (`target`: the VM profile),
/// everything else as a plain `dev up` has it.
pub fn up_opts(choice: &UpChoice, processes: bool, target: Option<String>) -> UpOpts {
    UpOpts {
        processes,
        nodes: choice.nodes,
        layout: choice.layout.clone(),
        no_token: false,
        fast_raft: false,
        disks_per_node: choice.disks_per_node,
        extra_node_args: vec![],
        fault_proxy: false,
        canary_release: None,
        target,
        store: Some(choice.store),
    }
}

// ---- memory ---------------------------------------------------------------------------------------

/// What an environment asks of this machine's memory, and whether it fits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fit {
    /// The machine's memory, MB; none when it could not be read (then nothing is refused).
    pub total_mb: Option<u64>,
    /// What an environment may take: the total less [`SYSTEM_RESERVE_MB`].
    pub budget_mb: Option<u64>,
    /// The guests' memory (VMs) or the node processes': the figure the reason names first.
    pub nodes_mb: u64,
    /// All of it: the nodes, QEMU beside each VM, the local services (and what runs already,
    /// for one more server).
    pub need_mb: u64,
    pub fits: bool,
    /// Why it does not fit, in a sentence that names no command; none when it fits.
    pub reason: Option<String>,
}

/// A preset with whether it fits: what the GUI offers, greyed out with the reason when not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PresetFit {
    pub plan: PresetPlan,
    pub fit: Fit,
}

/// Memory in GB with one decimal at most: `6`, `7.4`.
pub fn gb(mb: u64) -> String {
    let tenths = (mb.saturating_mul(10) + 512) / 1024;
    if tenths.is_multiple_of(10) {
        format!("{}", tenths / 10)
    } else {
        format!("{}.{}", tenths / 10, tenths % 10)
    }
}

/// One node's share: a VM's guest memory and QEMU's beside it, or one s3d process.
fn node_mb(vms: bool, vm_memory_mb: u32) -> u64 {
    if vms {
        u64::from(vm_memory_mb) + QEMU_OVERHEAD_MB
    } else {
        PROCESS_NODE_MB
    }
}

/// What a whole environment of `nodes` takes: its nodes and the local services.
pub fn env_need_mb(nodes: u32, vms: bool, vm_memory_mb: u32) -> u64 {
    u64::from(nodes) * node_mb(vms, vm_memory_mb) + SERVICES_MB
}

/// `need_mb` against `total_mb`; `what` names the thing in the reason ("cluster", "one more
/// server"), `nodes` and `vms` the noun after it, `with` what the second figure counts.
fn judge(
    what: &str,
    nodes: u32,
    vms: bool,
    nodes_mb: u64,
    need_mb: u64,
    with: &str,
    total_mb: Option<u64>,
) -> Fit {
    let budget_mb = total_mb.map(|t| t.saturating_sub(SYSTEM_RESERVE_MB));
    let fits = budget_mb.is_none_or(|b| need_mb <= b);
    let reason = match (fits, total_mb) {
        (false, Some(total)) => {
            let noun = match (vms, nodes) {
                (true, 1) => "its VM",
                (true, _) => "its VMs",
                (false, 1) => "its process",
                (false, _) => "its processes",
            };
            Some(format!(
                "too little RAM: {what} needs about {} GB for {noun} ({} GB {with}); this machine has {} GB, {} GB of it usable",
                gb(nodes_mb),
                gb(need_mb),
                gb(total),
                gb(total.saturating_sub(SYSTEM_RESERVE_MB))
            ))
        }
        _ => None,
    };
    Fit {
        total_mb,
        budget_mb,
        nodes_mb,
        need_mb,
        fits,
        reason,
    }
}

/// Whether an environment of `nodes` (VMs of `vm_memory_mb` each, or processes) fits a machine
/// of `total_mb`.
pub fn env_fit(what: &str, nodes: u32, vms: bool, vm_memory_mb: u32, total_mb: Option<u64>) -> Fit {
    let per = if vms {
        u64::from(vm_memory_mb)
    } else {
        PROCESS_NODE_MB
    };
    let with = if vms {
        "with QEMU and the local services"
    } else {
        "with the local services"
    };
    judge(
        what,
        nodes,
        vms,
        u64::from(nodes) * per,
        env_need_mb(nodes, vms, vm_memory_mb),
        with,
        total_mb,
    )
}

/// Whether `preset` as `cfg` shapes it fits a machine of `total_mb` (`vms`: as VMs, else as
/// processes).
pub fn preset_fit_in(cfg: &LocalConfig, preset: Preset, vms: bool, total_mb: Option<u64>) -> Fit {
    let plan = preset.plan_in(cfg);
    env_fit(preset.name(), plan.nodes, vms, plan.vm_memory_mb, total_mb)
}

/// Every preset with whether it fits a machine of `total_mb`, with the shapes of `cfg`.
pub fn preset_fits_in(cfg: &LocalConfig, vms: bool, total_mb: Option<u64>) -> Vec<PresetFit> {
    Preset::ALL
        .into_iter()
        .map(|p| PresetFit {
            plan: p.plan_in(cfg),
            fit: preset_fit_in(cfg, p, vms, total_mb),
        })
        .collect()
}

/// Whether one more node (a VM of `vm_memory_mb`, or a process) fits beside `running_mb` the
/// environment takes already ([`env_need_mb`] of what runs).
pub fn add_fit(
    what: &str,
    running_mb: u64,
    vms: bool,
    vm_memory_mb: u32,
    total_mb: Option<u64>,
) -> Fit {
    let one = if vms {
        u64::from(vm_memory_mb)
    } else {
        PROCESS_NODE_MB
    };
    let with = if vms {
        "with what runs, QEMU and the local services"
    } else {
        "with what runs and the local services"
    };
    judge(
        what,
        1,
        vms,
        one,
        running_mb + node_mb(vms, vm_memory_mb),
        with,
        total_mb,
    )
}

/// Whether one more server fits beside an environment of `nodes` (VMs of `vm_memory_mb` each, or
/// processes) on a machine of `total_mb`: what `dev node add` checks, and the GUI before it
/// offers Add node.
pub fn server_fit(nodes: u32, vms: bool, vm_memory_mb: u32, total_mb: Option<u64>) -> Fit {
    add_fit(
        "one more server",
        env_need_mb(nodes, vms, vm_memory_mb),
        vms,
        vm_memory_mb,
        total_mb,
    )
}

/// A VM's guest memory: `AZLIN_VM_MEMORY_MB` (`var`), else what the preset sized (`sized`), else
/// what the layout gives a node of `disks` ([`dev::vm_memory_mb`]).
pub fn effective_vm_memory_mb(var: Option<u32>, sized: Option<u32>, disks: u32) -> u32 {
    var.or(sized)
        .unwrap_or_else(|| dev::vm_memory_mb(None, disks))
}

/// Linux `/proc/meminfo`'s `MemTotal` (kB) in MB (ctl/procs.rs; macOS asks sysctlbyname).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn meminfo_mb(text: &str) -> Option<u64> {
    let line = text.lines().find(|l| l.starts_with("MemTotal:"))?;
    let kb: u64 = line
        .trim_start_matches("MemTotal:")
        .split_whitespace()
        .next()?
        .parse()
        .ok()?;
    Some(kb / 1024)
}

/// This machine's memory, MB; none where it cannot be read.
pub fn host_memory_mb() -> Option<u64> {
    super::procs::host_memory_mb()
}

/// Why this build runs no servers in VMs: a VM boots an image that takes the local environment's
/// addresses, plain HTTP and its run key. A release image takes none of them, and only a dev build
/// makes the other kind.
pub const VMS_NEED_DEV: &str = "the test cluster's servers run as processes here (`azctl dev up --processes`): servers in VMs need a test image, which only a development build of azctl makes";

/// Whether this build starts the servers so. The plan, the start, the stack and the window ask here.
///
/// # Errors
/// VMs, in a build without `dev` (`refused`).
pub fn vms_ok(processes: bool) -> anyhow::Result<()> {
    if processes || cfg!(feature = "dev") {
        return Ok(());
    }
    Err(out::err(out::REFUSED, VMS_NEED_DEV))
}

/// Whether a fresh `dev up` of `opts` with `sizing` fits a machine of `total_mb`.
///
/// # Errors
/// A layout `dev up` does not take; VMs in a build that runs none ([`vms_ok`]).
pub fn up_fit(opts: &UpOpts, sizing: &Sizing, total_mb: Option<u64>) -> anyhow::Result<Fit> {
    vms_ok(opts.processes)?;
    let (_, _, nodes, _) = dev::block_layout(opts)?;
    let vms = !opts.processes;
    let memory = effective_vm_memory_mb(
        super::localrun::settings().vms.memory_mb,
        sizing.vm_memory_mb,
        opts.disks_per_node,
    );
    let what = sizing
        .preset
        .map_or_else(|| "this environment".to_string(), |p| p.name().to_string());
    Ok(env_fit(&what, nodes, vms, memory, total_mb))
}

/// The memory check before a fresh `dev up` starts anything.
///
/// # Errors
/// The environment does not fit this machine (`refused`, with the reason).
pub fn check_up_memory(opts: &UpOpts, sizing: &Sizing) -> anyhow::Result<Fit> {
    let f = up_fit(opts, sizing, host_memory_mb())?;
    if !f.fits {
        return Err(out::err(out::REFUSED, f.reason.clone().unwrap_or_default()));
    }
    Ok(f)
}

/// The words of a fit in a plan: what the environment takes of what this machine gives.
pub fn fit_step(f: &Fit, vms: bool) -> String {
    let nodes = if vms { "the VMs" } else { "the node processes" };
    let with = if vms {
        "with QEMU and the local services"
    } else {
        "with the local services"
    };
    match f.budget_mb {
        Some(b) => format!(
            "memory: about {} GB for {nodes}, {} GB {with}, of the {} GB this machine gives an environment",
            gb(f.nodes_mb),
            gb(f.need_mb),
            gb(b)
        ),
        None => format!(
            "memory: about {} GB for {nodes}, {} GB {with}; this machine's memory could not be read, so nothing is checked",
            gb(f.nodes_mb),
            gb(f.need_mb)
        ),
    }
}

// ---- the typed start ------------------------------------------------------------------------------

/// A start as the GUI asks for it: a preset, or a custom layout (`nodes`, `layout`,
/// `disks_per_node`; none: `dev up`'s defaults).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UpRequest {
    pub preset: Option<Preset>,
    /// VMs (QEMU) instead of processes.
    pub vms: bool,
    pub nodes: Option<u32>,
    pub layout: Option<String>,
    pub disks_per_node: Option<u32>,
}

impl UpRequest {
    /// The start it asks for.
    ///
    /// # Errors
    /// A preset with a layout beside it (`usage`).
    pub fn choice(&self) -> anyhow::Result<UpChoice> {
        up_choice(
            self.preset.map(Preset::name),
            self.nodes,
            self.layout.as_deref(),
            self.disks_per_node,
        )
    }
}

// ---- a disk while the environment runs ------------------------------------------------------------

/// The size of a disk `dev disk add` plugs into a VM when none is asked for (4 GiB, sparse: it
/// takes room on this machine's disk only as it fills).
pub const NEW_VM_DISK_BYTES: azlin_proto::units::ByteSize =
    azlin_proto::units::ByteSize::new(4 << 30);
/// The least a new VM disk may be: XFS and the burn-in's sample need room on it.
pub const MIN_VM_DISK_BYTES: azlin_proto::units::ByteSize =
    azlin_proto::units::ByteSize::new(1 << 30);
/// The datacenter `dev node add` puts a server in: the one stage 0's first server stands in.
pub const DEV_DC: &str = "dev1";

/// How long a node may take for a disk rescan: init mounts new disks and looks at every head.
const RESCAN_WAIT: Duration = Duration::from_secs(90);
/// How long the disk monitor may take to report a new disk with its tag.
const REPORT_WAIT: Duration = Duration::from_secs(180);
/// How long a new disk's format and burn-in may take (a directory or a virtual disk: seconds).
const BURNIN_WAIT: Duration = Duration::from_secs(600);

/// How `dev disk add` gives a node its new disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DiskAddPlan {
    pub node: String,
    /// The disk's bay: its directory's number, or the VM's disk index.
    pub bay: u32,
    /// The data label it gets (`azlin-data<bay>`; a VM's format names it, normally the same).
    pub label: String,
    pub store: StoreKind,
    pub vm: bool,
    /// Process mode: the new directory.
    pub dir: Option<PathBuf>,
    /// VM mode: the blank image, its size, the serial the VM reports it by, the monitor socket
    /// and what is sent there.
    pub image: Option<PathBuf>,
    pub size_bytes: Option<u64>,
    pub serial: Option<String>,
    pub monitor: Option<PathBuf>,
    pub monitor_commands: Vec<String>,
    /// The plan in words (a `--dry-run`'s steps).
    pub steps: Vec<String>,
}

/// What `dev disk add` did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiskAdded {
    pub node: String,
    /// The new disk's data label (`azlin-data12`).
    pub label: String,
    pub bay: u32,
    /// The node's tag of it: what the map names it by (none in the block store's process mode,
    /// where nothing waits for the disk monitor).
    pub tag: Option<String>,
    /// VM mode: the blank image's size.
    pub size_bytes: Option<u64>,
    pub store: StoreKind,
    /// The block store: the node spreads its pieces over its disks now.
    pub rebalancing: bool,
    /// The v1 store: the map epoch that took the disk in; the servers move onto it the shards
    /// that epoch places there.
    pub map_epoch: Option<u64>,
}

impl DiskAdded {
    /// What happened and what happens next, in a sentence.
    pub fn summary(&self) -> String {
        match self.map_epoch {
            Some(e) => format!(
                "{} joined {} and map epoch {e} took it in: the shards the epoch places on it move there",
                self.label, self.node
            ),
            None => format!(
                "{} joined {}: the node spreads its pieces over its disks",
                self.label, self.node
            ),
        }
    }
}

/// What `dev node add` did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeAdded {
    pub name: String,
    /// Its node id: the server's id in the map.
    pub id: i64,
    /// The datacenter it stands in.
    pub dc: String,
    /// Its disks, burned in and taken in by the epoch.
    pub disks: u32,
    pub map_epoch: u64,
}

impl NodeAdded {
    pub fn summary(&self) -> String {
        format!(
            "{} joined the cluster map at epoch {} with {} disks: the shards the epoch places on it move there",
            self.name, self.map_epoch, self.disks
        )
    }
}

/// The next free number of a node's directory disks: one past the highest `azlin-data<N>` there
/// is. A disk that was evacuated keeps its directory, so its number is never handed out again.
fn next_dir_bay(labels: &[String]) -> u32 {
    labels
        .iter()
        .filter_map(|l| l.strip_prefix("azlin-data")?.parse::<u32>().ok())
        .max()
        .map_or(0, |n| n.saturating_add(1))
}

/// The plan of a new disk for `node` of `dev`: `size` for a VM's disk (none: 4 GiB), `vm_bays`
/// the bays its VM has filled (its disk images in a row), `dir_labels` the names in the node's
/// directory.
///
/// # Errors
/// No such node (`not_found`); a VM without the hot-plug controller (`refused`); a size for a
/// directory disk, or a VM disk under 1 GiB (`usage`).
pub fn disk_add_plan(
    dev: &DevJson,
    node: &str,
    size: Option<u64>,
    vm_bays: u32,
    dir_labels: &[String],
) -> anyhow::Result<DiskAddPlan> {
    let nd = dev.nodes.iter().find(|n| n.name == node).ok_or_else(|| {
        let names: Vec<&str> = dev.nodes.iter().map(|n| n.name.as_str()).collect();
        out::err(
            out::NOT_FOUND,
            format!(
                "no node {node} in the local environment (it has {})",
                names.join(", ")
            ),
        )
    })?;
    let vm = dev.mode == "vms";
    let store = dev.store_kind();
    let ndir = Path::new(&nd.dir);
    let mut p = DiskAddPlan {
        node: node.to_string(),
        bay: 0,
        label: String::new(),
        store,
        vm,
        dir: None,
        image: None,
        size_bytes: None,
        serial: None,
        monitor: None,
        monitor_commands: Vec::new(),
        steps: Vec::new(),
    };
    if vm {
        if !dev.hotplug {
            return Err(out::err(
                out::REFUSED,
                format!(
                    "{node}'s VM started without the disk controller that takes a new disk while it runs: start the environment with a preset to add disks to its VMs"
                ),
            ));
        }
        let size = size.unwrap_or(NEW_VM_DISK_BYTES.get());
        if size < MIN_VM_DISK_BYTES.get() {
            return Err(out::err(
                out::USAGE,
                format!("a new disk needs at least 1 GiB, not {}", human_bytes(size)),
            ));
        }
        let bay = vm_bays;
        let image = ndir.join(format!("disk{bay}.img"));
        let serial = format!("azlin-blank{bay}");
        p.bay = bay;
        p.label = format!("azlin-data{bay}");
        // the ids follow the VM's own disks (vm::disk_args): drive d<i>, device sd<i>, SCSI id i
        p.monitor_commands = vec![
            format!(
                "drive_add 0 if=none,id=d{bay},file={},format=raw,cache=unsafe,discard=unmap",
                image.display()
            ),
            format!(
                "device_add scsi-hd,drive=d{bay},id=sd{bay},bus=scsi0.0,scsi-id={bay},lun=0,serial={serial}"
            ),
        ];
        p.steps = vec![
            format!(
                "a blank {} disk in bay {bay} of {node}'s VM ({})",
                human_bytes(size),
                image.display()
            ),
            format!("the VM takes it on its SCSI controller as disk {serial}, through its QEMU monitor"),
            format!(
                "{node} picks it up, formats it as {} and burns it in (a virtual disk takes seconds)",
                p.label
            ),
        ];
        p.monitor = Some(ndir.join("monitor.sock"));
        p.image = Some(image);
        p.size_bytes = Some(size);
        p.serial = Some(serial);
    } else {
        if size.is_some() {
            return Err(out::err(
                out::USAGE,
                "a directory disk reports the size its node's disks report: a size is for a VM's disk",
            ));
        }
        let bay = next_dir_bay(dir_labels);
        p.bay = bay;
        p.label = format!("azlin-data{bay}");
        let dir = ndir.join(&p.label);
        p.steps = vec![
            format!(
                "a new directory disk {} for {node} ({})",
                p.label,
                dir.display()
            ),
            format!("{node} picks it up"),
        ];
        if store == StoreKind::V1 {
            p.steps.push(format!(
                "{node} burns {} in (a directory takes seconds)",
                p.label
            ));
        }
        p.dir = Some(dir);
    }
    p.steps.push(match store {
        StoreKind::Block => format!(
            "{node} spreads its pieces over its disks; new writes go to {} at once",
            p.label
        ),
        StoreKind::V1 => format!(
            "the next map epoch takes {} in; the servers move the shards that epoch places on it",
            p.label
        ),
    });
    Ok(p)
}

/// The names in a node's directory (its directory disks among them).
fn dir_labels(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                // in doubt a name is taken: a new disk is not given the label of a folder that cannot be
                // looked at
                .filter(|e| super::look::dir(&e.path()).unwrap_or(true))
                .map(|e| e.file_name().to_string_lossy().to_string())
                .collect()
        })
        .unwrap_or_default()
}

/// [`disk_add_plan`] with the bays and directories as they are on this machine now.
/// The size of a new disk: the one asked for, else for a VM the local settings' (GiB; none: the
/// library's default). A directory disk takes none: it reports its node's size.
pub fn new_disk_size(vm: bool, asked: Option<u64>, setting_gib: Option<u32>) -> Option<u64> {
    if !vm {
        return asked;
    }
    asked.or_else(|| setting_gib.map(|g| u64::from(g) << 30))
}

fn plan_now(dev: &DevJson, node: &str, size: Option<u64>) -> anyhow::Result<DiskAddPlan> {
    let size = new_disk_size(
        dev.mode == "vms",
        size,
        super::localrun::settings().vms.new_disk_gib,
    );
    let ndir = dev
        .nodes
        .iter()
        .find(|n| n.name == node)
        .map(|n| PathBuf::from(&n.dir));
    let (bays, labels) = match &ndir {
        Some(d) => (
            u32::try_from(dev::vm_disk_images(d, dev.disks_per_node.max(1)).len())
                .unwrap_or(u32::MAX),
            dir_labels(d),
        ),
        None => (0, Vec::new()),
    };
    disk_add_plan(dev, node, size, bays, &labels)
}

/// A disk size as typed (`4GiB`, `8GB`).
///
/// # Errors
/// One that does not read (`usage`).
pub fn parse_disk_size(size: Option<&str>) -> anyhow::Result<Option<u64>> {
    let Some(s) = size.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let bytes = super::control::parse_size(s)
        .map_err(|e| out::err(out::USAGE, format!("the size {s:?}: {e} (4GiB, 8GB)")))?;
    Ok(Some(bytes.get()))
}

/// The plan of `dev disk add --dry-run`.
///
/// # Errors
/// No running environment, or what [`disk_add_plan`] refuses.
pub fn disk_add_preview(node: &str, size: Option<u64>) -> anyhow::Result<Action> {
    let dev = dev::load_dev()?;
    let p = plan_now(&dev, node, size)?;
    let mut a = Action::new("dev disk add", true, format!("Add {} to {node}", p.label));
    a.steps = p.steps.clone();
    a.details = serde_json::to_value(&p)?;
    Ok(a)
}

/// Puts the disk of `p` in: the directory, or the blank image hot-plugged into the VM. A plug
/// QEMU refused leaves nothing behind.
fn plug(p: &DiskAddPlan) -> anyhow::Result<()> {
    if let Some(dir) = &p.dir {
        std::fs::create_dir_all(dir).map_err(|e| anyhow::anyhow!("{}: {e}", dir.display()))?;
        return Ok(());
    }
    let (Some(image), Some(size), Some(sock)) = (&p.image, p.size_bytes, &p.monitor) else {
        return Ok(());
    };
    // sparse and all zero: blank, as a new disk arrives
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(image)
        .map_err(|e| {
            out::err(
                out::REFUSED,
                format!(
                    "{}: {e} (bay {} of {} is taken)",
                    image.display(),
                    p.bay,
                    p.node
                ),
            )
        })?;
    file.set_len(size)?;
    drop(file);
    for cmd in &p.monitor_commands {
        let answer = match super::vm::hmp(sock, cmd) {
            Ok(a) => a,
            Err(e) => {
                unplug(p);
                return Err(out::err(
                    out::UNREACHABLE,
                    format!(
                        "{}'s VM does not answer on its QEMU monitor ({e}): does it run?",
                        p.node
                    ),
                ));
            }
        };
        if let Some(why) = super::vm::hmp_error(&answer) {
            unplug(p);
            return Err(out::err(
                out::REFUSED,
                format!("QEMU did not take the new disk of {}: {why}", p.node),
            ));
        }
    }
    Ok(())
}

/// What a refused plug left: the drive QEMU may hold, the image.
fn unplug(p: &DiskAddPlan) {
    if let Some(sock) = &p.monitor {
        let _ = super::vm::hmp(sock, &format!("drive_del d{}", p.bay));
    }
    if let Some(image) = &p.image {
        let _ = std::fs::remove_file(image);
    }
}

/// A node's disk rescan: the data labels it opened.
async fn rescan(nd: &DevNode) -> anyhow::Result<Vec<String>> {
    let r = dh::admin_post_with(nd, "/admin/disks/rescan", json!({}), RESCAN_WAIT)
        .await
        .map_err(|e| {
            out::err(
                out::UNREACHABLE,
                format!("{}: the disk rescan: {e}", nd.name),
            )
        })?;
    let v: azlin_proto::admin_doc::DiskRescan = serde_json::from_str(&r)
        .map_err(|e| anyhow::anyhow!("{}: the disk rescan's answer: {e}", nd.name))?;
    Ok(v.added)
}

/// The disk monitor's row of `label` on `nd`; None while it does not report the disk (an error
/// when the node does not answer or its answer does not read).
async fn life_row(
    nd: &DevNode,
    label: &str,
) -> Result<Option<azlin_proto::disklife::DiskRow>, String> {
    let v: azlin_proto::admin_doc::DiskLifeDoc = dh::admin_doc(nd, "/admin/disks/life").await?;
    Ok(v.disks.into_iter().find(|d| d.label == label))
}

/// The tag the disk monitor reports `label` by, once it does. A process node's monitor looks on
/// a slow beat: each round asks it to look now (the test hooks every process node has).
async fn wait_reported(nd: &DevNode, label: &str) -> anyhow::Result<String> {
    let deadline = Instant::now() + REPORT_WAIT;
    loop {
        let last = match life_row(nd, label).await {
            Ok(Some(row)) if !row.tag.is_empty() => return Ok(row.tag),
            Ok(_) => "not reported".to_string(),
            Err(e) => e,
        };
        anyhow::ensure!(
            Instant::now() < deadline,
            "{}: its disk monitor did not report {label} within {} s ({last})",
            nd.name,
            REPORT_WAIT.as_secs()
        );
        let _ = dh::set_fault(nd, json!({"smart_report_now": true})).await;
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

/// Starts a burn-in on `nd` with the wipe confirmed (`format`: a blank disk, formatted first);
/// the node's answer.
async fn burnin(
    nd: &DevNode,
    disk: &str,
    confirm: &str,
    format: bool,
) -> anyhow::Result<azlin_proto::admin_doc::BurnInAnswer> {
    let body = json!({ "disk": disk, "confirm": confirm, "wipe": true, "format": format });
    let r = dh::admin_post(nd, "/admin/disks/burnin", body)
        .await
        .map_err(|e| {
            out::err(
                out::REFUSED,
                format!("{}: the burn-in of {disk}: {e}", nd.name),
            )
        })?;
    serde_json::from_str(&r).map_err(|e| {
        out::err(
            out::FAILED,
            format!(
                "{}: the burn-in's answer does not read ({e}): {}",
                nd.name,
                r.trim()
            ),
        )
    })
}

/// Waits until the newest burn-in of `label` passed.
///
/// # Errors
/// It failed or was aborted, or it did not end within [`BURNIN_WAIT`].
async fn wait_passed(nd: &DevNode, label: &str) -> anyhow::Result<()> {
    use azlin_proto::inventory::BurnInResult;
    let deadline = Instant::now() + BURNIN_WAIT;
    loop {
        // the newest run of the disk, ended or not: an earlier run that passed is not this one
        // (the last run with a result was taken, so a running burn-in read as passed)
        let newest = dh::admin_doc::<azlin_proto::admin_doc::DiskLifeDoc>(nd, "/admin/disks/life")
            .await
            .map(|v| v.burnins.into_iter().rfind(|b| b.label == label));
        let last = match newest {
            Ok(Some(b)) => match b.result {
                Some(BurnInResult::Passed) => return Ok(()),
                Some(r @ (BurnInResult::Failed | BurnInResult::Aborted)) => {
                    return Err(out::err(
                        out::FAILED,
                        format!("{}: the burn-in of {label} {r:?}: {}", nd.name, b.reason),
                    ))
                }
                None => format!("{} at {} per mille", b.phase.as_str(), b.permille),
            },
            Ok(None) => "no burn-in listed".to_string(),
            Err(e) => e,
        };
        anyhow::ensure!(
            Instant::now() < deadline,
            "{}: the burn-in of {label} did not end within {} s ({last})",
            nd.name,
            BURNIN_WAIT.as_secs()
        );
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
}

/// The block store's spread of a node's pieces over its disks.
async fn start_rebalance(nd: &DevNode) -> anyhow::Result<()> {
    dh::admin_post(nd, "/admin/disks/rebalance", json!({}))
        .await
        .map_err(|e| out::err(out::REFUSED, format!("{}: the rebalance: {e}", nd.name)))?;
    Ok(())
}

/// A node's id as the map's server id.
fn server_id(nd: &DevNode) -> anyhow::Result<ServerId> {
    ServerId::try_from(nd.id)
        .map_err(|_| anyhow::anyhow!("{}: node id {} is no server id", nd.name, nd.id))
}

/// The disk monitor's tag of `label` on `nd`.
async fn tag_of(nd: &DevNode, label: &str) -> anyhow::Result<String> {
    let row = life_row(nd, label)
        .await
        .map_err(|e| out::err(out::UNREACHABLE, format!("{}: {e}", nd.name)))?;
    row.map(|r| r.tag).filter(|t| !t.is_empty()).ok_or_else(|| {
        out::err(
            out::NOT_FOUND,
            format!(
                "{}: no disk {label} (or its disk monitor does not answer)",
                nd.name
            ),
        )
    })
}

/// `dev disk add`: the disk in, picked up by the node, and taken in as its store takes a disk.
///
/// # Errors
/// What the plan refuses, a VM that does not take the disk, a node that does not pick it up, a
/// burn-in that fails, a map epoch that cannot be published.
pub async fn disk_add(node: &str, size: Option<u64>) -> anyhow::Result<DiskAdded> {
    let dev = dev::load_dev()?;
    let p = plan_now(&dev, node, size)?;
    let nd = dev
        .nodes
        .iter()
        .find(|n| n.name == node)
        .cloned()
        .ok_or_else(|| out::err(out::NOT_FOUND, format!("no node {node}")))?;
    plug(&p)?;
    match &p.size_bytes {
        Some(s) => say!(
            "{node}: a blank {} disk in bay {} ({})",
            human_bytes(*s),
            p.bay,
            p.serial.as_deref().unwrap_or("")
        ),
        None => say!("{node}: the directory disk {}", p.label),
    }
    let opened = rescan(&nd).await?;
    let mut added = DiskAdded {
        node: node.to_string(),
        label: p.label.clone(),
        bay: p.bay,
        tag: None,
        size_bytes: p.size_bytes,
        store: p.store,
        rebalancing: false,
        map_epoch: None,
    };
    if p.vm {
        // a blank disk: the node has init format it as its next data disk, then burns it in
        let serial = p.serial.clone().unwrap_or_default();
        let answer = burnin(&nd, &serial, &serial, true).await?;
        added.label = answer.label().to_string();
        added.tag = Some(answer.tag().to_string());
        say!(
            "{node}: formatting {serial} as {} for its burn-in",
            added.label
        );
    } else {
        anyhow::ensure!(
            opened.contains(&p.label),
            "{node} did not pick up {} (its rescan opened {opened:?})",
            p.label
        );
        say!("{node}: {} picked up", p.label);
        if p.store == StoreKind::V1 {
            let tag = wait_reported(&nd, &p.label).await?;
            burnin(&nd, &p.label, &tag, false).await?;
            say!("{node}: burning {} in", p.label);
            added.tag = Some(tag);
        }
    }
    if p.vm || p.store == StoreKind::V1 {
        wait_passed(&nd, &added.label).await?;
        say!("{node}: the burn-in of {} passed", added.label);
    }
    match p.store {
        StoreKind::Block => {
            start_rebalance(&nd).await?;
            say!("{node}: rebalancing over its disks");
            added.rebalancing = true;
        }
        StoreKind::V1 => {
            let tag = match added.tag.clone() {
                Some(t) => t,
                None => tag_of(&nd, &added.label).await?,
            };
            let ctl = dev::dev_ctl(&dev);
            let (key, published) = next_epoch_base(&ctl).await?;
            let now = azinit::util::now();
            let next = with_disk(&published, server_id(&nd)?, &tag, dev::STAGE0_DISK_GB, now)?;
            added.map_epoch = Some(publish_next(&ctl, &key, &next).await?);
            added.tag = Some(tag);
        }
    }
    Ok(added)
}

// ---- a server while the environment runs ----------------------------------------------------------

/// Whether one more server may join `dev` on a machine of `total_mb`: the v1 store only, and only
/// when it fits beside what runs.
///
/// # Errors
/// The block store, or not enough memory (`refused`, with the reason).
pub fn node_add_check(dev: &DevJson, total_mb: Option<u64>) -> anyhow::Result<Fit> {
    if dev.store_kind() != StoreKind::V1 {
        return Err(out::err(
            out::REFUSED,
            "the block store keeps its nodes: a node never joins a block (it takes the place of one, or forms a block of its own). A server joins the v1 store's cluster map: start the stage0 preset to watch one join and the shards move onto it",
        ));
    }
    let vm = dev.mode == "vms";
    let memory = dev::vm_memory_mb(dev.vm_memory_mb, dev.disks_per_node);
    let nodes = u32::try_from(dev.nodes.len()).unwrap_or(u32::MAX);
    let f = server_fit(nodes, vm, memory, total_mb);
    if !f.fits {
        return Err(out::err(out::REFUSED, f.reason.clone().unwrap_or_default()));
    }
    Ok(f)
}

/// `dev node add`: one more server in `dc` (none: stage 0's), its disks burned in, then the next
/// map epoch with it and its disks in; the load balancer takes it into its pool.
///
/// # Errors
/// What [`node_add_check`] refuses, a server that does not come up, an epoch that cannot be
/// published.
pub async fn node_add(dc: Option<&str>) -> anyhow::Result<NodeAdded> {
    node_add_as(dc, &Joins::default()).await
}

/// What the caller of [`node_add_as`] decides about the epoch that takes the server in.
#[derive(Debug, Clone, Default)]
pub struct Joins {
    /// Where the signed map says that apps reach the new server; none: where it listens. As
    /// [`dev::NativeOpts::in_the_map`] for the first servers.
    pub in_the_map: Option<SocketAddr>,
    /// The rule from this epoch on, as `azctl map rule` sets it; none: the rule stays. Example: two servers hold
    /// three pieces of a chunk each. With a third one two each are enough, and only then may one be lost.
    pub rule: Option<Rule>,
    /// For how long the new server moves no pieces, as after `azctl repair pause`. It gets the order before it is in
    /// the map, so it has moved none until then either; none: it begins as soon as it is in the map.
    pub repair_paused_for: Option<Secs>,
}

/// [`node_add`] with the caller's own `joins`.
///
/// # Errors
/// As [`node_add`].
pub async fn node_add_as(dc: Option<&str>, joins: &Joins) -> anyhow::Result<NodeAdded> {
    let dev = dev::load_dev()?;
    node_add_check(&dev, host_memory_mb())?;
    let ctl = dev::dev_ctl(&dev);
    // refused before minutes of start and burn-in, when epochs are waiting already
    next_epoch_base(&ctl).await?;
    let dc = dc
        .map(str::trim)
        .filter(|d| !d.is_empty())
        .unwrap_or(DEV_DC);
    let (nd, disks) = dev::add_server_disks(dc).await?;
    say!("{}: started, {} disks burned in", nd.name, disks.len());
    if let Some(pause) = joins.repair_paused_for {
        let body = json!({"action": "pause", "for_secs": pause});
        let paused = dh::admin_post(&nd, Route::PgRepair.path(), body).await;
        paused.map_err(|e| {
            out::err(
                out::FAILED,
                format!("{}: the pause of its repair: {e}", nd.name),
            )
        })?;
    }
    let row = ctl.node_by_name(&nd.name).await?;
    let (key, published) = next_epoch_base(&ctl).await?;
    let tags: Vec<String> = disks.into_iter().map(|(_, tag)| tag).collect();
    let udp = match joins.in_the_map {
        Some(address) => vec![address],
        None => dev::udp_of(&nd, &row),
    };
    let mut next = with_server(
        &published,
        dc,
        |dc_id| super::map::server_from_node(&row, dc_id, udp),
        &tags,
        dev::STAGE0_DISK_GB,
        azinit::util::now(),
    )?;
    if let Some(rule) = joins.rule {
        next.set_rule(rule);
    }
    let epoch = publish_next(&ctl, &key, &next).await?;
    // the balancer's pool: the new server serves S3 once its epoch places it
    dev::lb_follow(&dev::load_dev()?).await;
    Ok(NodeAdded {
        name: nd.name,
        id: nd.id,
        dc: dc.to_string(),
        disks: u32::try_from(tags.len()).unwrap_or(u32::MAX),
        map_epoch: epoch,
    })
}

// ---- the map's next epoch -------------------------------------------------------------------------

/// The new disk (burned in on its node already) in the next epoch at full weight.
///
/// # Errors
/// The server is not in the map (`not_found`), the disk is in it already (`refused`).
pub fn with_disk(
    map: &ClusterMap,
    server: ServerId,
    tag: &str,
    capacity_gb: u32,
    now: i64,
) -> anyhow::Result<ClusterMap> {
    let mut next = map.successor(now);
    let id = super::map::add_disk(&mut next, server, tag, capacity_gb, 1000)?;
    take_in(&mut next, id)?;
    Ok(next)
}

/// A disk the dev burn-in passed: new, burn-in, in, in one epoch (the operator's draft takes
/// these one map apply at a time; here the node ran the burn-in already).
fn take_in(m: &mut ClusterMap, id: DiskId) -> anyhow::Result<()> {
    super::map::set_disk_state(m, id, DiskState::BurnIn)?;
    super::map::set_disk_state(m, id, DiskState::In)
}

/// The first epoch of a cluster map: the datacenters named `dcs`, and the servers of `servers` in them
/// in turn (the `dc` field is set here) with their disks' tags, every disk `In` at full weight, under
/// `rule`. With one name all servers are in it; with three names and three servers each is alone in its
/// own. `root` is the key that vouches for it. Every server may vote.
///
/// # Errors
/// No datacenter is named, or a server or a disk the map refuses (a server twice, a tag twice).
pub fn first_map_of(
    cluster: &str,
    dcs: &[&str],
    root: RootId,
    rule: azlin_proto::placement::map::Rule,
    now: i64,
    capacity_gb: u32,
    servers: Vec<(Server, Vec<String>)>,
) -> anyhow::Result<ClusterMap> {
    let mut m = ClusterMap::first(Founding {
        cluster,
        operator: "Local cluster",
        root,
        rule,
        created_at: now,
    });
    anyhow::ensure!(!dcs.is_empty(), "the first map names no datacenter");
    for ((mut server, tags), dc) in servers.into_iter().zip(dcs.iter().cycle()) {
        server.dc = super::map::ensure_dc(&mut m, dc, "dev");
        let id = server.id;
        super::map::put_server(&mut m, server)?;
        for tag in &tags {
            let disk = m.next_disk_id();
            m.disks.push(azlin_proto::placement::map::Disk {
                id: disk,
                server: id,
                tag: tag.clone(),
                capacity_gb,
                state: DiskState::In,
                weight_milli: 1000,
            });
        }
    }
    super::map::settle_voters(&mut m);
    super::map::settle_receipts(&mut m);
    Ok(m)
}

/// The new server (`make` it for its datacenter's id) and its disks in the next epoch, in the
/// datacenter named `dc`. The rule stays; how many servers vote follows from how many there are now.
///
/// # Errors
/// The server is in the map already (`refused`), or `make` could not make it.
pub fn with_server(
    map: &ClusterMap,
    dc: &str,
    make: impl FnOnce(DcId) -> anyhow::Result<Server>,
    tags: &[String],
    capacity_gb: u32,
    now: i64,
) -> anyhow::Result<ClusterMap> {
    let mut next = map.successor(now);
    let dc_id = super::map::ensure_dc(&mut next, dc, "dev");
    let server = make(dc_id)?;
    if next.server(server.id).is_some() {
        return Err(out::err(
            out::REFUSED,
            format!(
                "server {} ({}) is in the map already",
                server.id, server.name
            ),
        ));
    }
    let id = server.id;
    super::map::put_server(&mut next, server)?;
    for tag in tags {
        let disk = super::map::add_disk(&mut next, id, tag, capacity_gb, 1000)?;
        take_in(&mut next, disk)?;
    }
    super::map::settle_voters(&mut next);
    super::map::settle_receipts(&mut next);
    Ok(next)
}

/// The next epoch with the disk `tag` of `server` draining: the servers copy its shards to the
/// disks the epoch places them on, and it serves reads until they are copied.
///
/// # Errors
/// No such disk (`not_found`), one draining already, or fewer disks left in than a chunk has
/// pieces (`refused`).
pub fn with_draining(
    map: &ClusterMap,
    server: ServerId,
    tag: &str,
    now: i64,
) -> anyhow::Result<ClusterMap> {
    let disk = map
        .disks_of(server)
        .find(|d| d.tag == tag && d.state != DiskState::Out)
        .ok_or_else(|| {
            out::err(
                out::NOT_FOUND,
                format!("server {server} has no disk {tag} in the map"),
            )
        })?;
    if disk.state == DiskState::Draining {
        return Err(out::err(
            out::REFUSED,
            format!("disk {} drains already", disk.id),
        ));
    }
    let id = disk.id;
    let left = map
        .disks
        .iter()
        .filter(|d| d.id != id && d.state == DiskState::In)
        .count();
    if left < SHARDS {
        return Err(out::err(
            out::REFUSED,
            format!("draining it leaves {left} disks in: a placement group needs {SHARDS} disks of its own, one per piece of a chunk"),
        ));
    }
    let mut next = map.successor(now);
    super::map::set_disk_state(&mut next, id, DiskState::Draining)?;
    Ok(next)
}

/// The published map of the dev cluster and the key that signs its next epoch.
///
/// # Errors
/// No map (the block store), or two epochs still unsettled: the servers move their shards, and
/// old epochs must not pile up (`map apply` refuses the same).
async fn next_epoch_base(ctl: &Ctl) -> anyhow::Result<(MapKey, ClusterMap)> {
    let (key, _) = super::map::key_init(ctl, dev::DEV_ENV).await?;
    let (_, published) = super::map::published(ctl, dev::DEV_ENV, dev::DEV_CLUSTER)
        .await?
        .ok_or_else(|| {
            out::err(
                out::NOT_FOUND,
                "the local environment has no cluster map: it runs the block store",
            )
        })?;
    let waiting = super::map::unsettled(ctl, &published).await?;
    if waiting.len() >= 2 {
        return Err(out::err(
            out::REFUSED,
            format!(
                "map epochs {waiting:?} are not settled yet: the servers still move their shards; try again once they have"
            ),
        ));
    }
    Ok((key, published))
}

/// Signs `next` with the dev map key and publishes it; the nodes take it on their next poll.
async fn publish_next(ctl: &Ctl, key: &MapKey, next: &ClusterMap) -> anyhow::Result<u64> {
    let row = key.sign(next).map_err(|e| {
        out::err(
            out::REFUSED,
            format!("signing map epoch {}: {e}", next.epoch),
        )
    })?;
    super::map::publish(ctl, &row).await?;
    for w in super::map::seal_keys(ctl, &row).await {
        say!("  {w}");
    }
    say!(
        "cluster map {} epoch {}: {} servers, {} disks in",
        next.cluster,
        row.epoch,
        next.servers.len(),
        next.in_disks()
    );
    Ok(row.epoch)
}

// ---- evacuate a disk ------------------------------------------------------------------------------

/// `dev disk evacuate`: the plan (`dry_run`), or everything moved off the disk `label` of `node`.
/// The block store evacuates it on its node (`disk evacuate`); the v1 store drains it in the next
/// map epoch.
///
/// # Errors
/// No running environment, no such node or disk, a drain that would leave fewer disks than a
/// chunk has pieces.
pub async fn disk_evacuate(
    ops: &super::ops::Ops,
    node: &str,
    label: &str,
    yes: bool,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let dev = dev::load_dev()?;
    if dev.store_kind() == StoreKind::Block {
        return super::sites::disk_evacuate(ops, node, label, yes, dry_run).await;
    }
    let nd = dev
        .nodes
        .iter()
        .find(|n| n.name == node)
        .cloned()
        .ok_or_else(|| {
            out::err(
                out::NOT_FOUND,
                format!("no node {node} in the local environment"),
            )
        })?;
    let tag = tag_of(&nd, label).await?;
    let ctl = dev::dev_ctl(&dev);
    let (key, published) = next_epoch_base(&ctl).await?;
    let next = with_draining(&published, server_id(&nd)?, &tag, azinit::util::now())?;
    let disk = next
        .disks_of(server_id(&nd)?)
        .find(|d| d.tag == tag && d.state == DiskState::Draining)
        .map_or(0, |d| d.id);
    let mut a = Action::destructive(
        "dev disk evacuate",
        dry_run,
        format!("Evacuate {label} on {node}: the next map epoch drains it"),
        Targets::one(Target::own(
            TargetKind::Disk,
            format!("{label} of {node}: drained, its shards are copied to other disks"),
        )),
    );
    a.steps = vec![
        format!("map epoch {}: disk {disk} ({label} of {node}) draining", next.epoch),
        "the servers copy its shards to the disks the epoch places them on; it serves reads until they are copied".to_string(),
        "once it holds no shard it can be pulled".to_string(),
    ];
    a.details = json!({
        "node": node,
        "disk": label,
        "map_disk": disk,
        "epoch": next.epoch,
        "store": StoreKind::V1.name(),
    });
    if dry_run {
        return Ok(a);
    }
    anyhow::ensure!(
        super::config::confirm(
            &format!("drain {label} on {node} in map epoch {}?", next.epoch),
            yes
        )?,
        "cancelled"
    );
    let epoch = publish_next(&ctl, &key, &next).await?;
    a.finish(json!({ "epoch": epoch, "map_disk": disk }));
    Ok(a)
}

#[cfg(test)]
#[path = "devsim_tests.rs"]
mod tests;
