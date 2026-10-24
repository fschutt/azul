//! The local environment as a model of the storage: `dev up --preset` starts it in one of three
//! shapes sized for this machine, and refuses a shape this machine cannot hold before anything
//! starts, so a start never ends in swap.
//!
//! - `single`: one node, a block of one slot (1+0), three small disks - the least that runs;
//! - `stage0`: one server whose twelve disks a signed cluster map places 4+2 across (the v1
//!   store), as the first rented server runs it;
//! - `cluster`: six nodes, one block of six slots (4+2 across the nodes).
//!
//! The memory check counts what an environment takes: each VM's guest memory and QEMU's own beside
//! it (or each node's process), the local services (sqld, the load balancer, the token server, the
//! mock CA, the payment sandbox), and a reserve the machine keeps for itself and its programs.

use serde::{Deserialize, Serialize};

use super::dev::{self, UpOpts};
use super::out;

/// What a process-mode directory disk of a preset reports as its size (1 GiB): small, so the fill
/// bars move as soon as a test writes.
pub const PRESET_DISK_BYTES: u64 = 1 << 30;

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

/// The shapes `dev up --preset` starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Preset {
    /// One node, a block of one slot, three small disks.
    Single,
    /// One server, 4+2 across its twelve disks (the v1 store's stage 0).
    Stage0,
    /// Six nodes, 4+2 across them.
    Cluster,
}

/// Which store an environment runs. It decides how a new disk or a new server is taken in, and
/// where the progress of the moves comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StoreKind {
    /// The block store: a block's k+m slots are its nodes, and a node spreads its pieces over its
    /// own disks (`/admin/disks/rebalance`). A node never joins a block.
    Block,
    /// The v1 store (stage 0 and the servers added to it): a signed cluster map places 4+2 over
    /// every disk of every server; a disk or a server joins with the next map epoch, and the
    /// servers' PG engines move the shards to where the new epoch puts them.
    V1,
}

impl StoreKind {
    /// The word dev.json and the documents use.
    pub fn name(self) -> &'static str {
        match self {
            StoreKind::Block => "block",
            StoreKind::V1 => "v1",
        }
    }
}

/// What a preset starts and how large it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PresetPlan {
    pub preset: Preset,
    pub nodes: u32,
    /// The layout `dev up` takes (`k+m`).
    pub layout: &'static str,
    pub disks_per_node: u32,
    pub store: StoreKind,
    /// Each VM's guest memory, MB (`AZLIN_VM_MEMORY_MB` at `up` still wins).
    pub vm_memory_mb: u32,
    /// What each directory disk reports as its size in process mode, bytes.
    pub disk_bytes: u64,
}

impl Preset {
    /// Every preset, smallest first: the order the GUI offers them in.
    pub const ALL: [Preset; 3] = [Preset::Single, Preset::Stage0, Preset::Cluster];

    /// Its word (`--preset <word>`).
    pub fn name(self) -> &'static str {
        match self {
            Preset::Single => "single",
            Preset::Stage0 => "stage0",
            Preset::Cluster => "cluster",
        }
    }

    /// The preset `word` names (case and spaces aside).
    pub fn parse(word: &str) -> Option<Preset> {
        let w = word.trim().to_ascii_lowercase();
        Preset::ALL.into_iter().find(|p| p.name() == w)
    }

    pub fn plan(self) -> PresetPlan {
        match self {
            Preset::Single => PresetPlan {
                preset: self,
                nodes: 1,
                layout: "1+0",
                disks_per_node: 3,
                store: StoreKind::Block,
                vm_memory_mb: 1024,
                disk_bytes: PRESET_DISK_BYTES,
            },
            Preset::Stage0 => PresetPlan {
                preset: self,
                nodes: 1,
                layout: "4+2",
                disks_per_node: 12,
                store: StoreKind::V1,
                // what a server of the v1 store gets (dev::vm_memory_mb): a heal under load
                // needs about 2 GiB
                vm_memory_mb: dev::vm_memory_mb(None, 12),
                disk_bytes: PRESET_DISK_BYTES,
            },
            Preset::Cluster => PresetPlan {
                preset: self,
                nodes: 6,
                layout: "4+2",
                disks_per_node: 2,
                store: StoreKind::Block,
                vm_memory_mb: 1024,
                disk_bytes: PRESET_DISK_BYTES,
            },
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

/// What a `dev up` starts: from a preset, or from the flags as they always were.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpChoice {
    /// 0: as many as the layout's k+m.
    pub nodes: u32,
    pub layout: String,
    pub disks_per_node: u32,
    pub sizing: Sizing,
}

/// The defaults of `dev up` without a preset: `--layout 2+1`, two disks per node, as many nodes
/// as the layout has slots.
const DEFAULT_LAYOUT: &str = "2+1";
const DEFAULT_DISKS: u32 = 2;

/// The start `preset` (a word) or the flags (`--nodes`, `--layout`, `--disks-per-node`, none:
/// their defaults) ask for.
///
/// # Errors
/// An unknown preset, or a preset with any of the flags beside it (`usage`).
pub fn up_choice(
    preset: Option<&str>,
    nodes: Option<u32>,
    layout: Option<&str>,
    disks_per_node: Option<u32>,
) -> anyhow::Result<UpChoice> {
    let Some(word) = preset else {
        return Ok(UpChoice {
            nodes: nodes.unwrap_or(0),
            layout: layout.unwrap_or(DEFAULT_LAYOUT).to_string(),
            disks_per_node: disks_per_node.unwrap_or(DEFAULT_DISKS),
            sizing: Sizing::default(),
        });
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
    let plan = p.plan();
    Ok(UpChoice {
        nodes: plan.nodes,
        layout: plan.layout.to_string(),
        disks_per_node: plan.disks_per_node,
        sizing: Sizing {
            preset: Some(p),
            vm_memory_mb: Some(plan.vm_memory_mb),
            disk_bytes: Some(plan.disk_bytes),
            hotplug: true,
        },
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
    if tenths % 10 == 0 {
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
fn judge(what: &str, nodes: u32, vms: bool, nodes_mb: u64, need_mb: u64, with: &str, total_mb: Option<u64>) -> Fit {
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
            let way = if vms {
                "use the Linux PC, or start it as processes"
            } else {
                "use the Linux PC"
            };
            Some(format!(
                "{what} needs about {} GB for {noun} ({} GB {with}); this machine has {} GB in total and keeps {} GB for itself: {way}",
                gb(nodes_mb),
                gb(need_mb),
                gb(total),
                gb(SYSTEM_RESERVE_MB)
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
    let per = if vms { u64::from(vm_memory_mb) } else { PROCESS_NODE_MB };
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

/// Whether `preset` fits a machine of `total_mb` (`vms`: as VMs, else as processes).
pub fn preset_fit(preset: Preset, vms: bool, total_mb: Option<u64>) -> Fit {
    let plan = preset.plan();
    env_fit(preset.name(), plan.nodes, vms, plan.vm_memory_mb, total_mb)
}

/// Every preset with whether it fits a machine of `total_mb`.
pub fn preset_fits(vms: bool, total_mb: Option<u64>) -> Vec<PresetFit> {
    Preset::ALL
        .into_iter()
        .map(|p| PresetFit {
            plan: p.plan(),
            fit: preset_fit(p, vms, total_mb),
        })
        .collect()
}

/// Whether one more node (a VM of `vm_memory_mb`, or a process) fits beside `running_mb` the
/// environment takes already ([`env_need_mb`] of what runs).
pub fn add_fit(what: &str, running_mb: u64, vms: bool, vm_memory_mb: u32, total_mb: Option<u64>) -> Fit {
    let one = if vms { u64::from(vm_memory_mb) } else { PROCESS_NODE_MB };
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

/// A VM's guest memory: `AZLIN_VM_MEMORY_MB` (`var`), else what the preset sized (`sized`), else
/// what the layout gives a node of `disks` ([`dev::vm_memory_mb`]).
pub fn effective_vm_memory_mb(var: Option<u32>, sized: Option<u32>, disks: u32) -> u32 {
    var.or(sized).unwrap_or_else(|| dev::vm_memory_mb(None, disks))
}

/// macOS `sysctl -n hw.memsize` (bytes) in MB.
pub fn memsize_mb(text: &str) -> Option<u64> {
    text.trim().parse::<u64>().ok().map(|b| b / (1024 * 1024))
}

/// Linux `/proc/meminfo`'s `MemTotal` (kB) in MB.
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
    if cfg!(target_os = "macos") {
        let out = crate::ctx::command("sysctl")
            .args(["-n", "hw.memsize"])
            .output()
            .ok()?;
        memsize_mb(&String::from_utf8_lossy(&out.stdout))
    } else if cfg!(target_os = "linux") {
        meminfo_mb(&std::fs::read_to_string("/proc/meminfo").ok()?)
    } else {
        None
    }
}

/// Whether a fresh `dev up` of `opts` with `sizing` fits a machine of `total_mb`.
///
/// # Errors
/// A layout `dev up` does not take.
pub fn up_fit(opts: &UpOpts, sizing: &Sizing, total_mb: Option<u64>) -> anyhow::Result<Fit> {
    let (_, _, nodes, _) = dev::block_layout(opts)?;
    let vms = !opts.processes;
    let memory = effective_vm_memory_mb(
        dev::env_u32("AZLIN_VM_MEMORY_MB"),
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

#[cfg(test)]
#[path = "devsim_tests.rs"]
mod tests;
