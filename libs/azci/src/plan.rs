//! `azci plan`: where would each job of a workflow go if it were submitted now, and why.
//!
//! The planner reads three things. The jobs of a workflow, with what `check` says about
//! each of them. The reports of the nodes of a network. A cost model: the seconds a job took
//! in earlier runs. It simulates no machine. It puts the jobs one after the other on the node
//! where each would end first, with the terms of compute-api.md 5.4: wait for a free slot,
//! fetch tools and inputs, run, send the results back.
//!
//! The network is behind a trait. A real one (this machine and the nodes of `node add`), a
//! made-up one read from a file (`--network fake:<file.toml>`), or none: then the jobs can
//! only run on this machine, and the plan says so. The planner is the same code in all
//! three cases. The cost model is a separate input, so the receipts of real runs can replace
//! it later.

use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
    fs,
    path::Path,
    thread,
};

use serde_json::{json, Value as Json};

use crate::{
    catalogue::Catalogue,
    check::{self, Need, StepWasm, Verdict, Wasm},
    event::Event,
    expr::Tri,
    inventory,
    job::Store,
    lanes::{LaneModel, OverCap},
    node,
    rights::Takes,
    workflow::{self, Arch, Os, What, Workflow},
};

/// A network file, a cost file or a savings file larger than this is not read.
const LARGEST_FILE: u64 = 4 << 20;
/// The most seconds that a file of costs or of a network may name for one job, step or span: a year.
const MOST_SECONDS: u64 = 366 * 24 * 3600;

/// A number of seconds of a file: a negative one is invalid, a big one is a year.
fn seconds_of(n: i64) -> Option<u64> {
    u64::try_from(n).ok().map(|seconds| seconds.min(MOST_SECONDS))
}

/// More nodes than this are not read.
const MOST_NODES: usize = 1_000;
/// Busy spans of a fake network, all pools together.
const MOST_BUSY: usize = 100_000;
/// `count` of a node in a network file.
const MOST_COUNT: u64 = 256;
/// `speed` of a node below this is refused: a ratio written as 0.7 is read as 1, a thousandth of a runner core.
const LEAST_SPEED: u64 = 10;
/// A job asks for this many cores unless `--job-cores` says otherwise: the size of a GitHub runner.
pub(crate) const JOB_CORES: u32 = 4;
/// Cloud nodes are used as overflow when the best own node would take longer than this.
const SPILL_AFTER_S: u64 = 60;

/// Whether a candidate that is held back is worth using: the best own node would take longer than `SPILL_AFTER_S` and more than
/// twice as long as the candidate. The cloud is chosen by it, and a machine of the network that is not in the mesh yet is suggested by it.
pub(crate) fn spills(own_s: u64, other_s: u64) -> bool {
    own_s > 2 * other_s && own_s > SPILL_AFTER_S
}

/// What a tool weighs when the cost file does not say.
const TOOL_MB: u64 = 40;
/// The link the durations of the cost model were measured on: a GitHub runner.
const REFERENCE_MBPS: u64 = 1_000;
/// Chains of `needs` longer than this are cut.
const MOST_LEVELS: usize = 10_000;

// ---------------------------------------------------------------------------------------
// nodes and networks

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    Own,
    Team,
    Cloud,
}

impl Tier {
    fn parse(text: &str) -> Option<Tier> {
        match text {
            "own" => Some(Tier::Own),
            "team" => Some(Tier::Team),
            "cloud" => Some(Tier::Cloud),
            _ => None,
        }
    }

    /// Own and team machines come first, the cloud is for overflow.
    fn rank(self) -> u8 {
        u8::from(self == Tier::Cloud)
    }
}

/// How a node runs a step: the compiler in a Wasmer instance (an azci node), or as it is (a hosted runner).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lane {
    Wasm,
    Native,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Open,
    Draining,
    Closed,
    /// It takes no job of this machine now, and this is why.
    Refuses(String),
}

/// What one node says about itself, the way compute-api.md 2.1 lists it (the part a plan uses).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeReport {
    pub name: String,
    pub tier: Tier,
    pub os: Os,
    pub arch: Arch,
    pub cores: u32,
    pub memory_mb: u64,
    /// 1000 is a core of a GitHub runner.
    pub speed: u32,
    pub link_mbps: u32,
    pub state: State,
    /// Why it takes no further command of one job now, empty when it does. The jobs of a workflow have places of their own.
    pub full: String,
    /// The owner allows steps that run natively here (`brew`, `codesign`).
    pub native: bool,
    /// The steps that run natively here run in the lockdown.
    pub lockdown: bool,
    /// The node has `/dev/kvm` that its user opens: it can take a job whose steps start a guest with KVM.
    pub kvm: bool,
    /// What the node answered about `/dev/kvm`: the sentence of its probe, or the file that the flag was read from. Empty: no answer.
    pub kvm_why: String,
    /// The handlers by which it runs programs of other processors ([`crate::processor::emulators`]).
    pub emulators: Vec<String>,
    /// The programs on the list of the node (`azci native allow linux PROGRAM --repo OWNER/NAME`): it can take a job whose steps are `@linux PROGRAM ...`.
    pub native_linux: BTreeSet<String>,
    /// How a step runs here. Only a plan with a lane model (`--lanes`) looks at it: a `Wasm` node takes the wasm speed
    /// ratio, and a job with a crate over the cap needs the native lane there.
    pub lane: Lane,
    /// The tools it holds.
    pub tools: BTreeSet<String>,
    pub busy_cores: u32,
    /// Seconds until the busy cores are free.
    pub free_in_s: u64,
    pub owner_active: bool,
    /// How old the report is when the plan is made.
    pub age_ms: u32,
    /// Nodes of one pool share a number of slots (the concurrency of a GitHub plan). A node can be
    /// in several: a Mac runner counts in the pool of all runners and in the pool of Macs.
    pub pools: Vec<String>,
    /// Seconds from the slot being taken to the job running: a cloud runner starts first.
    pub start_delay_s: u64,
    /// Seconds a ready job waits before it can have a slot, without holding one: the queue of a
    /// provider whose runners are not there at once.
    pub queue_delay_s: u64,
    /// It runs only jobs of its own system and architecture: a hosted runner has those of its label.
    pub same_os: bool,
    /// How many jobs it takes at a time, when it said so. `None`: its cores decide.
    pub jobs_at_once: Option<u32>,
    /// What it has to do already, in thousandths: 1000 is one busy program for each core, or all its places taken. A job there takes that much longer.
    pub pressure: u32,
    /// How well it knows the job that is placed (`ci_cache::knows`): a directory cache for it, or the last run of it. 0 for nothing.
    pub knows: u8,
    /// What its settings take from this machine.
    pub takes: Takes,
}

impl NodeReport {
    pub fn new(name: &str, os: Os, arch: Arch, cores: u32) -> NodeReport {
        NodeReport {
            name: name.to_string(),
            tier: Tier::Own,
            os,
            arch,
            cores,
            memory_mb: 16 << 10,
            speed: 1000,
            link_mbps: 1000,
            state: State::Open,
            full: String::new(),
            native: false,
            lockdown: false,
            kvm: false,
            kvm_why: String::new(),
            emulators: Vec::new(),
            native_linux: BTreeSet::new(),
            lane: Lane::Wasm,
            tools: BTreeSet::new(),
            busy_cores: 0,
            free_in_s: 0,
            owner_active: false,
            age_ms: 0,
            pools: Vec::new(),
            start_delay_s: 0,
            queue_delay_s: 0,
            same_os: false,
            jobs_at_once: None,
            pressure: 0,
            knows: 0,
            takes: Takes::NotAsked,
        }
    }

    /// How many jobs of `job_cores` it runs at a time. A node runs one at least.
    pub fn slots(&self, job_cores: u32) -> u32 {
        self.jobs_at_once.unwrap_or(self.cores / job_cores.max(1)).max(1)
    }

    /// Adds the load of the processors, 1.0 for one busy program on each core, and the `busy` of its `places`.
    pub fn press(&mut self, load: f64, busy: usize, places: usize) {
        let milli = (load.max(0.0) + busy as f64 / places.max(1) as f64) * 1000.0;
        self.pressure = self.pressure.saturating_add(milli.min(1e6) as u32);
    }

    /// What the node says about `/dev/kvm`, as one phrase for a line that names the node: `kvm yes: ...` or `kvm no: ...`.
    pub fn kvm_answer(&self) -> String {
        let answer = if self.kvm_why.is_empty() { "it gave no answer" } else { self.kvm_why.as_str() };
        format!("kvm {}: {answer}", if self.kvm { "yes" } else { "no" })
    }
}

/// A provider of node reports. The planner never knows which one it has.
pub trait Network {
    fn reports(&self) -> Vec<NodeReport>;
    /// Slots shared by the nodes of a pool.
    fn pools(&self) -> BTreeMap<String, u32> {
        BTreeMap::new()
    }
    /// Seconds of the plan in which a pool is already taken by others: `(from, to)`, in seconds
    /// from now. The load of other runs on the same GitHub account is the example.
    fn busy(&self) -> BTreeMap<String, Vec<(u64, u64)>> {
        BTreeMap::new()
    }
    fn connected(&self) -> bool {
        !self.reports().is_empty()
    }
    /// Nodes it knows that did not answer.
    fn silent(&self) -> Vec<String> {
        Vec::new()
    }
}

/// No network: only this machine.
pub struct NoNetwork;

impl Network for NoNetwork {
    fn reports(&self) -> Vec<NodeReport> {
        Vec::new()
    }
}

/// A made-up network: the nodes of a small file, or of a test.
#[derive(Clone, Debug, Default)]
pub struct FakeNetwork {
    pub nodes: Vec<NodeReport>,
    pub pools: BTreeMap<String, u32>,
    pub busy: BTreeMap<String, Vec<(u64, u64)>>,
}

impl Network for FakeNetwork {
    fn reports(&self) -> Vec<NodeReport> {
        self.nodes.clone()
    }

    fn pools(&self) -> BTreeMap<String, u32> {
        self.pools.clone()
    }

    fn busy(&self) -> BTreeMap<String, Vec<(u64, u64)>> {
        self.busy.clone()
    }
}

fn text_of(table: &toml::Table, key: &str) -> Option<String> {
    table.get(key)?.as_str().map(String::from)
}

fn number_of(table: &toml::Table, key: &str) -> Option<u64> {
    match table.get(key)? {
        toml::Value::Integer(i) => u64::try_from(*i).ok(),
        toml::Value::Float(f) if *f >= 0.0 && f.is_finite() => Some(f.round() as u64),
        _ => None,
    }
}

fn words_of(table: &toml::Table, key: &str) -> Vec<String> {
    table
        .get(key)
        .and_then(|v| v.as_array())
        .map(|list| list.iter().filter_map(|v| v.as_str().map(String::from)).collect())
        .unwrap_or_default()
}

pub(crate) fn os_of(text: &str) -> Option<Os> {
    match text {
        "linux" => Some(Os::Linux),
        "macos" => Some(Os::Mac),
        "windows" => Some(Os::Windows),
        _ => None,
    }
}

pub(crate) fn arch_of(text: &str) -> Option<Arch> {
    match text {
        "x64" | "x86_64" | "amd64" => Some(Arch::X64),
        "arm64" | "aarch64" => Some(Arch::Arm64),
        _ => None,
    }
}

pub(crate) fn os_name(os: Os) -> &'static str {
    match os {
        Os::Linux => "linux",
        Os::Mac => "macos",
        Os::Windows => "windows",
        Os::Unknown => "?",
    }
}

pub(crate) fn arch_name(arch: Arch) -> &'static str {
    match arch {
        Arch::X64 => "x64",
        Arch::Arm64 => "arm64",
        Arch::Unknown => "?",
    }
}

impl FakeNetwork {
    /// The nodes of a TOML file:
    ///
    /// ```toml
    /// [[node]]
    /// name = "srv"        # with count = 3: srv-1, srv-2, srv-3
    /// count = 3
    /// os = "linux"        # linux | macos | windows
    /// arch = "x64"        # x64 | arm64; a node says which, there is no default
    /// cores = 16
    /// memory_gb = 32
    /// speed = 1000        # 1000 is a core of a GitHub runner
    /// link_mbps = 1000
    /// tier = "own"        # own | team | cloud
    /// native = false      # steps that run natively (brew, codesign) are allowed here
    /// lockdown = false    # and they run in the lockdown (the native lane needs it)
    /// kvm = false         # the node has /dev/kvm that its user opens (azci kvm test): it takes jobs whose steps start a guest with KVM
    /// native_linux = ["qemu-system-x86_64"]   # the programs on the list of the node (azci native allow linux): it takes jobs whose steps are @linux steps
    /// lane = "wasm"       # wasm (an azci node) or native (a hosted runner); the default is native for tier cloud, wasm otherwise
    /// tools = ["cargo", "git"]
    /// state = "open"      # open | draining | closed
    ///
    /// pool = "github"     # or ["github", "github-mac"]: every pool needs a free slot
    /// start_delay_s = 4   # a cloud runner starts first
    /// queue_delay_s = 600 # a job waits this long for a runner, holding no slot
    /// same_os = true      # a hosted runner takes only the jobs of its own system and architecture
    ///
    /// [pool.github]       # nodes with pool = "github" share these slots
    /// slots = 20
    ///
    /// [busy]              # seconds from now in which others hold slots of a pool
    /// github = [[0, 600], [30, 900]]
    /// ```
    pub fn parse(text: &str, label: &str) -> Result<FakeNetwork, String> {
        if text.len() as u64 > LARGEST_FILE {
            return Err(format!("{label}: larger than {} MiB", LARGEST_FILE >> 20));
        }
        let table: toml::Table = text.parse().map_err(|e| format!("{label}: {e}"))?;
        let entries = table
            .get("node")
            .and_then(|v| v.as_array())
            .ok_or_else(|| format!("{label}: there is no [[node]]"))?;
        let mut out = FakeNetwork::default();
        for (index, entry) in entries.iter().enumerate() {
            let at = index + 1;
            let entry = entry.as_table().ok_or_else(|| format!("{label}: node {at} is not a table"))?;
            let name = text_of(entry, "name").ok_or_else(|| format!("{label}: node {at} has no name"))?;
            let count = number_of(entry, "count").unwrap_or(1);
            if count == 0 || count > MOST_COUNT {
                return Err(format!("{label}: node {name}: count must be 1 to {MOST_COUNT}"));
            }
            let os = match text_of(entry, "os") {
                None => Os::Linux,
                Some(text) => os_of(&text).ok_or_else(|| format!("{label}: node {name}: os {text:?} is not linux, macos or windows"))?,
            };
            let arch = match text_of(entry, "arch") {
                None => return Err(format!("{label}: node {name}: it has no arch: write arch = \"x64\" or arch = \"arm64\"")),
                Some(text) => arch_of(&text).ok_or_else(|| format!("{label}: node {name}: arch {text:?} is not x64 or arm64"))?,
            };
            let tier = match text_of(entry, "tier") {
                None => Tier::Own,
                Some(text) => Tier::parse(&text).ok_or_else(|| format!("{label}: node {name}: tier {text:?} is not own, team or cloud"))?,
            };
            let state = match text_of(entry, "state").as_deref() {
                None | Some("open") => State::Open,
                Some("draining") => State::Draining,
                Some("closed") => State::Closed,
                Some(other) => return Err(format!("{label}: node {name}: state {other:?} is not open, draining or closed")),
            };
            let speed = number_of(entry, "speed").unwrap_or(1000);
            if speed < LEAST_SPEED {
                return Err(format!(
                    "{label}: node {name}: speed {speed} is far too slow: the unit is a thousandth of a core of a GitHub runner, so 1000 is one core and 700 is 0.7"
                ));
            }
            for k in 1..=count {
                if out.nodes.len() >= MOST_NODES {
                    return Err(format!("{label}: more than {MOST_NODES} nodes"));
                }
                let full = if count == 1 { name.clone() } else { format!("{name}-{k}") };
                let cores = number_of(entry, "cores").unwrap_or(4).clamp(1, 4096) as u32;
                let mut node = NodeReport::new(&full, os, arch, cores);
                node.tier = tier;
                node.state = state.clone();
                node.memory_mb = number_of(entry, "memory_gb").map_or(node.memory_mb, |gb| gb.min(1 << 20) << 10);
                node.speed = speed.min(100_000) as u32;
                node.link_mbps = number_of(entry, "link_mbps").unwrap_or(1000).clamp(1, 1_000_000) as u32;
                node.native = entry.get("native").and_then(|v| v.as_bool()).unwrap_or(false);
                node.lockdown = entry.get("lockdown").and_then(|v| v.as_bool()).unwrap_or(false);
                node.kvm = entry.get("kvm").and_then(|v| v.as_bool()).unwrap_or(false);
                node.kvm_why = if entry.get("kvm").is_some() { format!("the nodes file says kvm = {}", node.kvm) } else { "the nodes file has no line kvm".to_string() };
                node.native_linux = words_of(entry, "native_linux").into_iter().filter(|name| crate::native_linux::valid_name(name).is_ok()).collect();
                node.lane = match text_of(entry, "lane").as_deref() {
                    None if tier == Tier::Cloud => Lane::Native,
                    None | Some("wasm") => Lane::Wasm,
                    Some("native") => Lane::Native,
                    Some(other) => return Err(format!("{label}: node {name}: lane {other:?} is not wasm or native")),
                };
                node.owner_active = entry.get("owner_active").and_then(|v| v.as_bool()).unwrap_or(false);
                node.tools = words_of(entry, "tools").into_iter().collect();
                if entry.get("warm").is_some() {
                    return Err(format!("{label}: node {name}: warm is not a key of a node: the plan reads the programs a node holds from tools = [...] and the seconds a cache saves from [saved] of the costs file"));
                }
                node.busy_cores = number_of(entry, "busy_cores").unwrap_or(0).min(u64::from(cores)) as u32;
                node.free_in_s = number_of(entry, "free_in_s").unwrap_or(0);
                node.pools = match entry.get("pool") {
                    Some(toml::Value::Array(_)) => words_of(entry, "pool"),
                    _ => text_of(entry, "pool").into_iter().collect(),
                };
                node.start_delay_s = number_of(entry, "start_delay_s").unwrap_or(0).min(3600);
                node.queue_delay_s = number_of(entry, "queue_delay_s").unwrap_or(0).min(86_400);
                node.same_os = entry.get("same_os").and_then(|v| v.as_bool()).unwrap_or(false);
                if out.nodes.iter().any(|other| other.name == node.name) {
                    return Err(format!("{label}: two nodes are called {}", node.name));
                }
                out.nodes.push(node);
            }
        }
        if let Some(pools) = table.get("pool").and_then(|v| v.as_table()) {
            for (name, pool) in pools {
                let slots = pool.as_table().and_then(|t| number_of(t, "slots")).unwrap_or(0);
                out.pools.insert(name.clone(), slots.clamp(1, 100_000) as u32);
            }
        }
        for node in &out.nodes {
            for pool in &node.pools {
                if !out.pools.contains_key(pool) {
                    return Err(format!("{label}: node {} is in pool {pool}, which has no [pool.{pool}]", node.name));
                }
            }
        }
        if let Some(busy) = table.get("busy").and_then(|v| v.as_table()) {
            let mut total = 0usize;
            for (name, list) in busy {
                if !out.pools.contains_key(name) {
                    return Err(format!("{label}: [busy] names pool {name}, which has no [pool.{name}]"));
                }
                let list = list.as_array().ok_or_else(|| format!("{label}: busy.{name} is not a list of [from, to]"))?;
                let mut spans = Vec::new();
                for item in list {
                    let pair: Vec<u64> = item
                        .as_array()
                        .map(|a| a.iter().filter_map(|v| v.as_integer().and_then(seconds_of)).collect())
                        .unwrap_or_default();
                    match pair.as_slice() {
                        [from, to] if from <= to => spans.push((*from, *to)),
                        _ => return Err(format!("{label}: busy.{name}: each entry is [from, to] in seconds, from <= to")),
                    }
                }
                total += spans.len();
                if total > MOST_BUSY {
                    return Err(format!("{label}: more than {MOST_BUSY} busy spans"));
                }
                out.busy.insert(name.clone(), spans);
            }
        }
        Ok(out)
    }

    pub fn read(path: &Path) -> Result<FakeNetwork, String> {
        let name = path.display().to_string();
        let text = crate::fsio::read_text_capped(path, LARGEST_FILE)?;
        let label = path.file_name().map_or(name.clone(), |n| n.to_string_lossy().into_owned());
        FakeNetwork::parse(&text, &label)
    }
}

/// This machine, the members of its network and the nodes of `node add`, as they answer now.
pub struct RealNetwork {
    reports: Vec<NodeReport>,
    /// Nodes that did not answer.
    pub silent: Vec<String>,
}

impl RealNetwork {
    pub fn probe(store: &Store) -> RealNetwork {
        let mut out = RealNetwork { reports: Vec::new(), silent: Vec::new() };
        let members = members_of(store);
        // a machine that is a member and an ssh node is one machine: the member says more
        let names: Vec<String> = node::names(store).into_iter().filter(|name| !members.iter().any(|(member, _)| member == name)).collect();
        if names.is_empty() && members.is_empty() {
            return out;
        }
        out.reports.push(local_report());
        for (name, report) in members {
            match report {
                Some(report) => out.reports.push(report),
                None => out.silent.push(name),
            }
        }
        let mut read: Vec<(String, String)> = Vec::new();
        for name in names.iter().take(MOST_NODES) {
            let text = node::Node::load(store, name).ok().and_then(|n| node::facts(&n));
            let report = text.as_deref().and_then(|text| parse_facts(name, text));
            match (report, text) {
                (Some(report), Some(text)) => {
                    out.reports.push(report);
                    read.push((name.clone(), text));
                }
                _ => out.silent.push(name.clone()),
            }
        }
        // what the nodes said of their build is kept for the warning of `azci run`
        crate::update::record(store, &read, crate::clock::now_ms());
        out
    }
}

/// The other members of the network, asked now: the report of each that answered.
pub(crate) fn members_of(store: &Store) -> Vec<(String, Option<NodeReport>)> {
    #[cfg(feature = "mesh")]
    match crate::mesh::net::ci_net::Fleet::look(store) {
        Ok(fleet) => {
            return fleet.members.iter().map(|member| (member.name.clone(), member.report())).collect();
        }
        Err(why) => eprintln!("AzCI: the members of the network were not asked: {}", crate::terminal::plain(&why)),
    }
    #[cfg(not(feature = "mesh"))]
    let _ = store;
    Vec::new()
}

impl Network for RealNetwork {
    fn reports(&self) -> Vec<NodeReport> {
        self.reports.clone()
    }

    fn silent(&self) -> Vec<String> {
        self.silent.clone()
    }
}

pub(crate) fn this_os() -> Os {
    match std::env::consts::OS {
        "linux" => Os::Linux,
        "macos" => Os::Mac,
        "windows" => Os::Windows,
        _ => Os::Unknown,
    }
}

pub(crate) fn this_arch() -> Arch {
    match std::env::consts::ARCH {
        "x86_64" => Arch::X64,
        "aarch64" => Arch::Arm64,
        _ => Arch::Unknown,
    }
}

/// The memory of this machine in MiB, 0 when it cannot be told.
pub(crate) fn memory_mb() -> u64 {
    if let Ok(text) = fs::read_to_string("/proc/meminfo") {
        let kb = text
            .lines()
            .find_map(|l| l.strip_prefix("MemTotal:"))
            .and_then(|rest| rest.trim().split_whitespace().next())
            .and_then(|n| n.parse::<u64>().ok());
        if let Some(kb) = kb {
            return kb >> 10;
        }
    }
    crate::system::memory_bytes().map_or(0, |bytes| bytes >> 20)
}

/// The tools of the local tool cache.
pub(crate) fn local_tools() -> BTreeSet<String> {
    let Ok(setup) = crate::replicate::Setup::from_env() else { return BTreeSet::new() };
    if !setup.cache.is_file() {
        return BTreeSet::new();
    }
    let location = crate::location::Location::Database(crate::tools::Database::File(setup.cache.clone()));
    match crate::replicate::tools_of(&location, &crate::bundled::Bundled, setup.scratch.join("own")) {
        Ok(tools) => tools.iter().map(|t| t.name.clone()).collect(),
        Err(_) => BTreeSet::new(),
    }
}

/// How many jobs the plan lets this machine run at once.
pub fn slots_here() -> u32 {
    local_report().slots(JOB_CORES)
}

/// This machine and the nodes of `azci node add`, asked now about `/dev/kvm`: the reports of the nodes that answered, and the names of
/// those that did not.
pub fn kvm_nodes(store: &Store) -> (Vec<NodeReport>, Vec<String>) {
    let asked = RealNetwork::probe(store);
    let mut reports = asked.reports();
    if reports.is_empty() {
        reports.push(local_report());
    }
    (reports, asked.silent)
}

/// The lines that tell which machine has `/dev/kvm`: each node that answered with its answer, each that stayed silent, and the line
/// that says where a step that starts a guest can go.
pub fn kvm_lines(reports: &[NodeReport], silent: &[String]) -> Vec<String> {
    let mut lines = vec!["nodes asked about /dev/kvm:".to_string()];
    lines.extend(reports.iter().map(|node| format!("  {}: {}", node.name, node.kvm_answer())));
    lines.extend(silent.iter().map(|name| format!("  {name}: it gave no answer (azci list shows why)")));
    let with: Vec<&str> = reports.iter().filter(|node| node.kvm).map(|node| node.name.as_str()).collect();
    lines.push(if with.is_empty() {
        "  no node has /dev/kvm: a step that starts a guest waits for a machine that passes `azci kvm test`".to_string()
    } else {
        format!("  a step that starts a guest goes to: {}", with.join(", "))
    });
    lines
}

/// This machine with its system, its size and its load, and nothing that takes long to find out.
pub fn bare_report() -> NodeReport {
    let cores = thread::available_parallelism().map_or(1, usize::from) as u32;
    let mut report = NodeReport::new("here", this_os(), this_arch(), cores);
    report.memory_mb = memory_mb();
    report.press(crate::system::load_average().unwrap_or(0.0) / f64::from(cores), 0, 1);
    report
}

/// This machine as a node.
pub fn local_report() -> NodeReport {
    let mut report = bare_report();
    report.tools = local_tools();
    let probe = crate::kvm::probe();
    report.kvm = probe.usable;
    report.kvm_why = probe.why;
    report.emulators = crate::processor::emulators();
    report.native_linux = crate::native_linux::names_here();
    report
}

/// What `AzCI __facts` prints on a node: one `key=value` a line.
pub fn facts_text() -> String {
    let report = local_report();
    format!(
        "cores={}\nmemory_mb={}\nos={}\narch={}\ntools={}\nemulators={}\n{}{}",
        report.cores,
        report.memory_mb,
        os_name(report.os),
        arch_name(report.arch),
        report.tools.iter().cloned().collect::<Vec<_>>().join(","),
        report.emulators.join(","),
        crate::kvm::facts_lines(&crate::kvm::probe()),
        crate::update::facts_lines() + &crate::native_linux::facts_line(&report.native_linux)
    )
}

/// The report of a node from its `__facts`, `None` when the answer is not one.
pub fn parse_facts(name: &str, text: &str) -> Option<NodeReport> {
    let value = |key: &str| crate::fsio::field(text, key).map(str::trim);
    let cores: u32 = value("cores")?.parse().ok()?;
    let mut report = NodeReport::new(
        name,
        os_of(value("os")?).unwrap_or(Os::Unknown),
        arch_of(value("arch")?).unwrap_or(Arch::Unknown),
        cores.clamp(1, 4096),
    );
    report.memory_mb = value("memory_mb").and_then(|m| m.parse().ok()).unwrap_or(0);
    report.tools = value("tools")
        .unwrap_or("")
        .split(',')
        .filter(|t| !t.is_empty())
        .map(String::from)
        .collect();
    report.emulators = crate::processor::named_well(value("emulators").unwrap_or("").split(',').map(String::from));
    report.kvm = value("kvm") == Some("yes");
    report.kvm_why = value("kvm_why").map_or_else(|| "the node sent no line about /dev/kvm (an older build of azci)".to_string(), str::to_string);
    report.native_linux = value("native_linux").map(crate::native_linux::names_of_facts).unwrap_or_default();
    Some(report)
}

// ---------------------------------------------------------------------------------------
// the cost model

/// The part of a job's seconds that is not the job itself, by the names of its steps.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Parts {
    /// Start of the runner, checkout, toolchains, packages.
    pub setup: u64,
    /// Downloads of artifacts and caches.
    pub fetch: u64,
    /// Uploads and cache saves.
    pub ret: u64,
}

/// What the cost model knows about one job.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub name: String,
    pub seconds: u64,
    pub parts: Parts,
    /// The job failed in the run: its seconds are those up to the failure.
    pub partial: bool,
    /// Seconds of each step of the job, by the name of the step (the same name twice adds up). Empty: the model has none.
    pub steps: BTreeMap<String, u64>,
}

/// Seconds per job from earlier runs, and the few numbers that go with them.
#[derive(Clone, Debug, Default)]
pub struct Costs {
    /// Where the numbers come from, for a line of the plan.
    pub source: String,
    /// The model is one real run: a job of the workflow that is not in it did not run.
    pub replay: bool,
    jobs: BTreeMap<String, Hit>,
    tool_mb: BTreeMap<String, u64>,
    saved: BTreeMap<String, u64>,
}

fn pieces_of(name: &str) -> Vec<String> {
    let mut pieces = Vec::new();
    let mut rest = name;
    loop {
        let Some(open) = rest.find("${{") else {
            pieces.push(rest.to_string());
            break;
        };
        pieces.push(rest[..open].to_string());
        match rest[open..].find("}}") {
            Some(close) => rest = &rest[open + close + 2..],
            None => {
                pieces.push(String::new());
                break;
            }
        }
    }
    pieces
}

/// `AZ_E2E ${{ matrix.family.key }} (windows-2022)` matches `AZ_E2E rust (windows-2022)`.
fn matches_template(pieces: &[String], candidate: &str) -> bool {
    let (Some(first), Some(last)) = (pieces.first(), pieces.last()) else { return false };
    if pieces.len() == 1 {
        return candidate == first;
    }
    if !candidate.starts_with(first.as_str()) {
        return false;
    }
    let mut at = first.len();
    for piece in &pieces[1..pieces.len() - 1] {
        match candidate[at..].find(piece.as_str()) {
            Some(found) => at += found + piece.len(),
            None => return false,
        }
    }
    candidate.len() >= at + last.len() && candidate.ends_with(last.as_str())
}

impl Costs {
    /// ```toml
    /// [meta]
    /// runs = [47498680679]
    /// replay = true        # the jobs of one real run: a job that is not listed did not run
    /// [seconds]            # job name = seconds
    /// "Clippy" = 301
    /// [parts]              # job name = [setup, fetch, return] seconds, inside the seconds
    /// "Clippy" = [20, 4, 1]
    /// [partial]            # jobs that failed: seconds up to the failure
    /// [steps."Clippy"]     # the seconds of each step of a job, by the name of the step
    /// "Check crates" = 94
    /// [tool_mb]            # a tool's size in MB
    /// [saved]              # job name = seconds a cache saves
    /// ```
    pub fn parse(text: &str, label: &str) -> Result<Costs, String> {
        if text.len() as u64 > LARGEST_FILE {
            return Err(format!("{label}: larger than {} MiB", LARGEST_FILE >> 20));
        }
        let table: toml::Table = text.parse().map_err(|e| format!("{label}: {e}"))?;
        let runs: Vec<String> = table
            .get("meta")
            .and_then(|m| m.as_table())
            .and_then(|m| m.get("runs"))
            .and_then(|r| r.as_array())
            .map(|list| list.iter().filter_map(|v| v.as_integer()).map(|n| n.to_string()).collect())
            .unwrap_or_default();
        let replay = table
            .get("meta")
            .and_then(|m| m.as_table())
            .and_then(|m| m.get("replay"))
            .and_then(|r| r.as_bool())
            .unwrap_or(false);
        let mut out = Costs { source: format!("{label}, runs {}", runs.join(" ")), replay, ..Costs::default() };
        let numbers = |name: &str| -> BTreeMap<String, u64> {
            table
                .get(name)
                .and_then(|t| t.as_table())
                .map(|t| t.iter().filter_map(|(k, v)| Some((k.clone(), seconds_of(v.as_integer()?)?))).collect())
                .unwrap_or_default()
        };
        let parts: BTreeMap<String, Parts> = table
            .get("parts")
            .and_then(|t| t.as_table())
            .map(|t| {
                t.iter()
                    .filter_map(|(k, v)| {
                        let list: Vec<u64> = v.as_array()?.iter().filter_map(|n| seconds_of(n.as_integer()?)).collect();
                        match list.as_slice() {
                            [setup, fetch, ret] => Some((k.clone(), Parts { setup: *setup, fetch: *fetch, ret: *ret })),
                            _ => None,
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();
        let steps: BTreeMap<String, BTreeMap<String, u64>> = table
            .get("steps")
            .and_then(|t| t.as_table())
            .map(|t| {
                t.iter()
                    .filter_map(|(job, list)| {
                        let list = list.as_table()?;
                        let named = list.iter().filter_map(|(step, v)| Some((step.clone(), seconds_of(v.as_integer()?)?))).collect();
                        Some((job.clone(), named))
                    })
                    .collect()
            })
            .unwrap_or_default();
        for (name, seconds) in numbers("seconds") {
            let parts = parts.get(&name).cloned().unwrap_or_default();
            let steps = steps.get(&name).cloned().unwrap_or_default();
            out.jobs.insert(name.clone(), Hit { name, seconds, parts, partial: false, steps });
        }
        for (name, seconds) in numbers("partial") {
            let parts = parts.get(&name).cloned().unwrap_or_default();
            let steps = steps.get(&name).cloned().unwrap_or_default();
            out.jobs.entry(name.clone()).or_insert(Hit { name, seconds, parts, partial: true, steps });
        }
        out.tool_mb = numbers("tool_mb");
        out.saved = numbers("saved");
        Ok(out)
    }

    pub fn read(path: &Path) -> Result<Costs, String> {
        let name = path.display().to_string();
        let text = crate::fsio::read_text_capped(path, LARGEST_FILE)?;
        let label = path.file_name().map_or(name.clone(), |n| n.to_string_lossy().into_owned());
        Costs::parse(&text, &label)
    }

    /// Adds the `[saved]` seconds of another file: what a cache would save, by job.
    pub fn with_savings(mut self, other: &Costs) -> Costs {
        for (name, seconds) in &other.saved {
            self.saved.insert(name.clone(), *seconds);
        }
        self
    }

    pub fn is_empty(&self) -> bool {
        self.jobs.is_empty()
    }

    /// The names of all jobs of the model.
    pub fn names(&self) -> impl Iterator<Item = &String> {
        self.jobs.keys()
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.jobs.len()
    }

    /// The job of that name. A name with `${{ }}` in it (a matrix made up when the run
    /// starts) is every job of the model it fits: the cells of that run.
    pub fn find(&self, name: &str) -> Vec<Hit> {
        if let Some(hit) = self.jobs.get(name) {
            return vec![hit.clone()];
        }
        if !name.contains("${{") {
            return Vec::new();
        }
        let pieces = pieces_of(name);
        self.jobs
            .values()
            .filter(|hit| matches_template(&pieces, &hit.name))
            .cloned()
            .collect()
    }

    pub fn saved(&self, name: &str) -> u64 {
        self.saved.get(name).copied().unwrap_or(0)
    }
}

// ---------------------------------------------------------------------------------------
// the jobs

/// The seconds that are assumed for a job nobody has timed, when a machine is chosen for it: with none, a loaded machine would be as good as an
/// idle one. An assumption, not a measurement.
const NOT_TIMED_S: u64 = 120;

/// One job of the plan: a cell of a matrix is one job.
#[derive(Clone, Debug)]
pub struct PlanJob {
    pub id: String,
    pub key: String,
    pub name: String,
    pub needs: Vec<usize>,
    /// 1 for a job that needs nothing.
    pub level: usize,
    /// Seconds from the start of this job to the end of the longest chain behind it.
    pub rank: u64,
    pub os: Os,
    /// The architecture its `runs-on` names (`Unknown` when it names none).
    pub arch: Arch,
    /// A step runs natively: only a node of that system and architecture that allows it can take the job.
    pub native: bool,
    /// A step needs `/dev/kvm`: only a node with `kvm = true` can take the job.
    pub kvm: bool,
    /// The programs of the `@linux` steps of the job: only a node that put them on its list can take the job.
    pub linux: BTreeSet<String>,
    /// Why no node can run it, if so.
    pub blocked: Vec<String>,
    /// `strategy.max-parallel` of the job: the cells with the same `key` never run more at a time.
    pub max_parallel: Option<u32>,
    pub tools: BTreeSet<String>,
    pub artifacts: Vec<String>,
    pub cost: Option<Hit>,
    pub seconds: u64,
    /// Steps with a cargo command that compiles.
    pub compile_steps: usize,
    /// The crates over the cap of a wasm step that its cargo commands compile (with a lane model).
    pub over_cap: Vec<OverCap>,
    /// The largest heap, in MiB on the native compiler, of a crate of the lane table that its cargo commands compile (0: none).
    pub peak_mb: u64,
    /// Seconds of the steps with a cargo command that compiles, from the steps of the cost model. `None`: the model has no
    /// step seconds for this job, or a compiling step of the workflow is not among them: then the whole job counts.
    pub compile_s: Option<u64>,
    /// Each step, and whether it can run in WASM (`check`). Empty for a command.
    pub steps: Vec<StepWasm>,
}

fn artifacts_of(job: &workflow::Job) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for step in &job.steps {
        let What::Uses { action, with, .. } = &step.what else { continue };
        let name = if action.contains("download-artifact") {
            with.get("name").or_else(|| with.get("pattern")).cloned().unwrap_or_else(|| action.clone())
        } else if action.starts_with("./") && action.contains("codegen-tree") {
            action.clone()
        } else {
            continue;
        };
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

/// A command that runs the Rust compiler: a cargo command that builds, checks, tests or installs.
fn compiles(command: &crate::shell::Command) -> bool {
    inventory::is_cargo(command) && inventory::cargo_subcommand(command).is_some_and(|s| inventory::COMPILES.contains(&s) || s == "install")
}

fn compile_steps_of(job: &workflow::Job) -> usize {
    inventory::job_commands(job).iter().filter(|(_, commands)| commands.iter().any(compiles)).count()
}

/// The name a run shows for a step: its own name, or `Run` and the first line of its script.
fn step_names(step: &workflow::Step) -> Vec<String> {
    if !step.name.is_empty() {
        return vec![step.name.trim().to_string()];
    }
    match &step.what {
        What::Run { script, .. } => {
            let first = script.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
            vec![format!("Run {first}")]
        }
        _ => Vec::new(),
    }
}

/// The seconds of the steps of a job that compile Rust, from the step seconds of the cost model. `None` when the model has no
/// steps for this job, or when a compiling step of the workflow has no step of that name in it.
fn compile_seconds(job: &workflow::Job, hit: &Hit) -> Option<u64> {
    if hit.steps.is_empty() {
        return None;
    }
    let mut total = 0u64;
    for (index, commands) in inventory::job_commands(job) {
        if !commands.iter().any(compiles) {
            continue;
        }
        let names = step_names(job.steps.get(index)?);
        let seconds = names.iter().find_map(|name| hit.steps.get(name))?;
        total = total.saturating_add(*seconds);
    }
    Some(total)
}

/// The jobs of a workflow that run. `assume`: take every program for available, and every job
/// that is not Linux for one that needs a node of its own system that allows native steps.
#[cfg(test)]
pub fn jobs_of(
    workflow: &Workflow,
    report: &check::Report,
    catalogue: &Catalogue,
    costs: &Costs,
    assume: bool,
) -> Vec<PlanJob> {
    jobs_and_drops(workflow, report, catalogue, costs, assume).0
}

/// The jobs, and how many jobs of the workflow a replayed run did not run.
pub fn jobs_and_drops(
    workflow: &Workflow,
    report: &check::Report,
    catalogue: &Catalogue,
    costs: &Costs,
    assume: bool,
) -> (Vec<PlanJob>, usize) {
    let mut dropped = 0usize;
    let mut findings: BTreeMap<&str, Vec<&check::Finding>> = BTreeMap::new();
    for finding in &report.findings {
        findings.entry(finding.cell.as_str()).or_default().push(finding);
    }
    let mut jobs: Vec<PlanJob> = Vec::new();
    let mut raw_needs: Vec<Vec<String>> = Vec::new();
    let mut by_id: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    // A job whose name is made up when the run starts (`Apps (${{ matrix.name }})`) is every job of
    // the cost model that fits it. A job of the model belongs to one of them: to the one with the most
    // text of its own (it fits best), and never to a second.
    let displays: Vec<String> = workflow
        .jobs
        .iter()
        .map(|j| if j.name.is_empty() { j.id.clone() } else { j.name.clone() })
        .collect();
    let mut claimed: BTreeSet<String> = BTreeSet::new();
    for (job, display) in workflow.jobs.iter().zip(&displays) {
        if job.condition != Tri::False && !display.contains("${{") {
            if let Some(hit) = costs.find(display).into_iter().next() {
                claimed.insert(hit.name);
            }
        }
    }
    let mut templates: Vec<usize> = (0..displays.len())
        .filter(|&i| workflow.jobs[i].condition != Tri::False && displays[i].contains("${{"))
        .collect();
    templates.sort_by_key(|&i| (Reverse(pieces_of(&displays[i]).iter().map(String::len).sum::<usize>()), i));
    let mut assigned: BTreeMap<usize, Vec<Hit>> = BTreeMap::new();
    for i in templates {
        let hits: Vec<Hit> = costs.find(&displays[i]).into_iter().filter(|h| !claimed.contains(&h.name)).collect();
        for hit in &hits {
            claimed.insert(hit.name.clone());
        }
        assigned.insert(i, hits);
    }
    for (position, job) in workflow.jobs.iter().enumerate() {
        if job.condition == Tri::False {
            by_id.insert(job.id.clone(), Vec::new());
            continue;
        }
        let (mut blocked, mut native, mut kvm) = (Vec::new(), false, false);
        let (mut tools, mut linux) = (BTreeSet::new(), BTreeSet::new());
        for finding in findings.get(job.id.as_str()).into_iter().flatten() {
            match finding.verdict {
                Verdict::Missing => {
                    let line = format!("{}: {}", finding.what, finding.note);
                    if blocked.len() < 5 && !blocked.contains(&line) {
                        blocked.push(line);
                    }
                }
                Verdict::Native => {
                    // a `@linux` step that starts a guest with KVM needs the program on the list and the device
                    kvm |= finding.kvm;
                    linux.extend(finding.linux.clone());
                    native |= !finding.kvm && finding.linux.is_none();
                }
                Verdict::Unsure => {}
                Verdict::Ok | Verdict::Patched => {
                    if finding.kind == Need::Program {
                        if let Some(entry) = catalogue.tool_of(&finding.what) {
                            tools.insert(entry.name.clone());
                        }
                    }
                }
            }
        }
        if assume {
            blocked.clear();
            native = !matches!(job.platform.os, Os::Linux | Os::Unknown);
        }
        let display = displays[position].clone();
        let cells: Vec<(String, Option<Hit>)> = if display.contains("${{") {
            let hits = assigned.remove(&position).unwrap_or_default();
            if hits.is_empty() {
                vec![(display.clone(), None)]
            } else {
                hits.into_iter().map(|hit| (hit.name.clone(), Some(hit))).collect()
            }
        } else {
            vec![(display.clone(), costs.find(&display).into_iter().next())]
        };
        let cells: Vec<(String, Option<Hit>)> = if costs.replay {
            cells.into_iter().filter(|(_, hit)| hit.is_some()).collect()
        } else {
            cells
        };
        if cells.is_empty() {
            by_id.insert(job.id.clone(), Vec::new());
            dropped += 1;
            continue;
        }
        let artifacts = artifacts_of(job);
        let compile_steps = compile_steps_of(job);
        for (k, (name, cost)) in cells.into_iter().enumerate() {
            let id = if k == 0 { job.id.clone() } else { format!("{} #{}", job.id, k + 1) };
            let compile_s = cost.as_ref().and_then(|hit| compile_seconds(job, hit));
            by_id.entry(job.id.clone()).or_default().push(jobs.len());
            raw_needs.push(job.needs.clone());
            jobs.push(PlanJob {
                id,
                key: job.key.clone(),
                name,
                needs: Vec::new(),
                level: 1,
                rank: 0,
                os: job.platform.os,
                arch: job.platform.arch,
                native,
                kvm,
                linux: linux.clone(),
                blocked: blocked.clone(),
                max_parallel: job.max_parallel,
                tools: tools.clone(),
                artifacts: artifacts.clone(),
                seconds: cost.as_ref().map_or(0, |h| h.seconds),
                cost,
                compile_steps,
                over_cap: Vec::new(),
                peak_mb: 0,
                compile_s,
                steps: report.steps_wasm.get(&job.id).cloned().unwrap_or_default(),
            });
        }
    }
    for (i, raw) in raw_needs.iter().enumerate() {
        let mut resolved = BTreeSet::new();
        for id in raw {
            for &other in by_id.get(id).into_iter().flatten() {
                if other != i {
                    resolved.insert(other);
                }
            }
        }
        jobs[i].needs = resolved.into_iter().collect();
    }
    // a job the model has no seconds for takes the median of the others
    let mut known: Vec<u64> = jobs.iter().filter_map(|j| j.cost.as_ref().map(|h| h.seconds)).collect();
    known.sort_unstable();
    let fallback = known.get(known.len() / 2).copied().unwrap_or(60);
    for job in &mut jobs {
        if job.cost.is_none() {
            job.seconds = fallback;
        }
    }
    let _ = shape(&mut jobs);
    (jobs, dropped)
}

/// Levels and ranks. A cycle of `needs` is told in the answer and its jobs cannot run.
fn shape(jobs: &mut [PlanJob]) -> Vec<String> {
    let n = jobs.len();
    let mut waiting: Vec<usize> = jobs.iter().map(|j| j.needs.len()).collect();
    let mut dependents: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (i, job) in jobs.iter().enumerate() {
        for &need in &job.needs {
            dependents[need].push(i);
        }
    }
    let mut order: Vec<usize> = (0..n).filter(|i| waiting[*i] == 0).collect();
    let mut at = 0;
    while at < order.len() {
        let i = order[at];
        at += 1;
        for &d in &dependents[i] {
            waiting[d] -= 1;
            if waiting[d] == 0 {
                order.push(d);
            }
        }
    }
    let mut notes = Vec::new();
    if order.len() < n {
        let cyclic: Vec<usize> = (0..n).filter(|i| waiting[*i] > 0).collect();
        notes.push(format!("{} jobs wait for each other in a cycle of `needs`", cyclic.len()));
        for i in cyclic {
            jobs[i].blocked.push("needs form a cycle".to_string());
        }
    }
    for &i in &order {
        let level = jobs[i].needs.iter().map(|&d| jobs[d].level).max().unwrap_or(0) + 1;
        jobs[i].level = level.min(MOST_LEVELS);
    }
    for &i in order.iter().rev() {
        let behind = dependents[i].iter().map(|&d| jobs[d].rank).max().unwrap_or(0);
        jobs[i].rank = jobs[i].seconds + behind;
    }
    notes
}

/// The jobs that wait for the longest chain, in the order of the chain, and its seconds.
pub fn critical_path(jobs: &[PlanJob]) -> (Vec<usize>, u64) {
    let mut dependents: Vec<Vec<usize>> = vec![Vec::new(); jobs.len()];
    for (i, job) in jobs.iter().enumerate() {
        for &need in &job.needs {
            dependents[need].push(i);
        }
    }
    let Some(mut at) = (0..jobs.len()).filter(|i| jobs[*i].needs.is_empty()).max_by_key(|i| (jobs[*i].rank, Reverse(*i))) else {
        return (Vec::new(), 0);
    };
    let total = jobs[at].rank;
    let mut path = vec![at];
    while let Some(next) = dependents[at].iter().copied().max_by_key(|d| (jobs[*d].rank, Reverse(*d))) {
        if path.len() > MOST_LEVELS {
            break;
        }
        path.push(next);
        at = next;
    }
    (path, total)
}

/// The longest chain of `needs` by jobs: the names of its jobs, first to last.
pub fn longest_chain(jobs: &[PlanJob]) -> Vec<usize> {
    let Some(mut at) = (0..jobs.len()).max_by_key(|i| (jobs[*i].level, Reverse(*i))) else { return Vec::new() };
    let mut chain = vec![at];
    while let Some(previous) = jobs[at].needs.iter().copied().filter(|d| jobs[*d].level + 1 == jobs[at].level).min() {
        chain.push(previous);
        at = previous;
    }
    chain.reverse();
    chain
}

impl PlanJob {
    /// A job that any machine can run: what it asks for is set by the caller.
    pub fn plain(name: &str) -> PlanJob {
        PlanJob {
            id: "command".to_string(),
            key: "command".to_string(),
            name: name.to_string(),
            needs: Vec::new(),
            level: 1,
            rank: 0,
            os: Os::Unknown,
            arch: Arch::Unknown,
            native: false,
            kvm: false,
            linux: BTreeSet::new(),
            blocked: Vec::new(),
            max_parallel: None,
            tools: BTreeSet::new(),
            artifacts: Vec::new(),
            cost: None,
            seconds: 0,
            compile_steps: 0,
            over_cap: Vec::new(),
            peak_mb: 0,
            compile_s: None,
            steps: Vec::new(),
        }
    }

    /// A command that runs in WASM, as every machine can: its `@linux` steps and `/dev/kvm` alone bind it to machines, those of the processor `arch`.
    pub fn in_wasm(command: &str, arch: Arch) -> PlanJob {
        let asks = PlanJob::of_command(command, &Catalogue::default());
        PlanJob { kvm: asks.kvm, linux: asks.linux, arch, ..PlanJob::plain(command) }
    }

    /// A command that runs in the closed box of a native job, which is an Ubuntu of the processor `arch` on any machine.
    pub fn in_a_box(command: &str, arch: Arch) -> PlanJob {
        PlanJob { native: true, os: Os::Linux, arch, ..PlanJob::plain(command) }
    }

    /// What the programs of a command ask for, on a machine of this system.
    pub fn of_command(command: &str, catalogue: &Catalogue) -> PlanJob {
        let commands = crate::shell::commands(command, crate::shell::Shell::Bash);
        let mut job = PlanJob { os: this_os(), arch: this_arch(), compile_steps: usize::from(commands.iter().any(compiles)), ..PlanJob::plain(command) };
        for item in commands.iter().filter(|item| item.kind == crate::shell::Kind::Program) {
            let wants = crate::kvm::needs(item);
            job.kvm |= wants.iter().any(|w| w.want == crate::kvm::Want::Kvm);
            if item.program == crate::native_linux::MARK {
                job.linux.extend(crate::native_linux::program_in(&item.args));
                continue;
            }
            let name = crate::shell::program_base(&item.program);
            job.blocked.extend(wants.iter().filter(|w| w.want == crate::kvm::Want::Kernel).map(|want| format!("{}: {}", want.program, want.note)));
            if wants.iter().any(|w| w.replaces && w.program == name) {
                continue;
            }
            let (verdict, note) = check::program_check(catalogue, &item.program);
            match verdict {
                Verdict::Missing => job.blocked.push(format!("{}: {note}", item.program)),
                Verdict::Native => job.native = true,
                Verdict::Ok | Verdict::Patched => job.tools.extend(catalogue.tool_of(&item.program).map(|entry| entry.name.clone())),
                Verdict::Unsure => {}
            }
        }
        job
    }
}

// ---------------------------------------------------------------------------------------
// the plan

/// Which of two nodes that are equally good gets a job.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tie {
    /// The name of the job decides, so that the jobs of a plan spread.
    ByName,
    /// The one that stands first: a job that starts now stays here when nothing is gained elsewhere.
    First,
}

/// The switches of the cost model.
#[derive(Clone, Debug)]
pub struct Model {
    pub job_cores: u32,
    /// A node pays the setup (checkout, toolchain, packages) and each input once, not for each job.
    pub share_setup: bool,
    /// The inputs of a job are sent while the job waits for a free slot.
    pub prefetch: bool,
    /// Jobs no node can run are left out, and what needs them runs anyway.
    pub skip_unrunnable: bool,
    /// Spans in which others hold slots of a pool (from the network).
    pub busy: BTreeMap<String, Vec<(u64, u64)>>,
    /// The two lanes of a step: with it, a node of the wasm lane takes the speed ratio longer, and a job with a crate over the
    /// cap needs the native lane. Without it, every node runs a job as the cost model measured it.
    pub lanes: Option<LaneModel>,
    /// Jobs that are ready at the same time start in the order of the workflow (the queue of a hosted runner), not the one
    /// with the longest chain behind it first.
    pub fifo: bool,
    pub tie: Tie,
}

impl Default for Model {
    fn default() -> Model {
        Model { job_cores: JOB_CORES, share_setup: false, prefetch: false, skip_unrunnable: false, busy: BTreeMap::new(), lanes: None, fifo: false, tie: Tie::ByName }
    }
}

/// Where a job goes, and what its time is made of.
#[derive(Clone, Debug)]
pub struct Placed {
    pub node: usize,
    pub ready_s: u64,
    pub start_s: u64,
    pub end_s: u64,
    pub queue_s: u64,
    pub setup_s: u64,
    pub fetch_s: u64,
    pub tool_s: u64,
    pub run_s: u64,
    pub return_s: u64,
    pub tool_bytes: u64,
    pub warm_pct: u32,
    /// Of `run_s`: the part that runs in the native lane.
    pub native_s: u64,
    /// The memory the job holds on a wasm node while it runs, and the seconds it waited for that memory to be free.
    pub mem_mb: u64,
    pub mem_wait_s: u64,
    pub why: String,
}

#[derive(Clone, Debug)]
pub struct Plan {
    pub jobs: Vec<PlanJob>,
    pub nodes: Vec<NodeReport>,
    pub placed: Vec<Option<Placed>>,
    /// No node can run it, and why.
    pub unrunnable: Vec<(usize, Vec<String>)>,
    /// It needs a job that cannot run.
    pub blocked: Vec<usize>,
    pub model: Model,
    pub makespan_s: u64,
    /// The seconds of all placed jobs on their nodes, added up.
    pub summed_s: u64,
    /// Jobs of the workflow a replayed run did not run.
    pub dropped: usize,
    /// Jobs of the cost model that no job of the workflow matched.
    pub unused_costs: usize,
    /// Jobs of the plan that share the seconds of one job of the cost model with another.
    pub reused_costs: usize,
    /// Jobs of the file whose `if:` is false for the run (`--event`): they are not in the plan.
    pub skipped: usize,
    /// The run the plan is for, when the reader was told one (`--event`): `workflow_dispatch with run_mode=deploy`.
    pub run: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Status {
    Pending,
    Done(u64),
    Cannot,
    Blocked,
}

/// The slots of a pool as spans of time: others hold some, the jobs placed so far hold the rest.
struct PoolState {
    limit: usize,
    spans: Vec<(u64, u64)>,
}

impl PoolState {
    /// The first second from `ready` on in which a slot is free.
    fn earliest(&self, ready: u64) -> u64 {
        let mut count = 0usize;
        let mut changes: Vec<(u64, i64)> = Vec::new();
        for &(from, to) in &self.spans {
            if to <= ready {
                continue;
            }
            if from <= ready {
                count += 1;
            } else {
                changes.push((from, 1));
            }
            changes.push((to, -1));
        }
        if count < self.limit {
            return ready;
        }
        changes.sort_unstable();
        let mut at = 0;
        let mut now = count as i64;
        while at < changes.len() {
            let time = changes[at].0;
            while at < changes.len() && changes[at].0 == time {
                now += changes[at].1;
                at += 1;
            }
            if now < self.limit as i64 {
                return time;
            }
        }
        changes.last().map_or(ready, |c| c.0)
    }
}

struct NodeState {
    slots: Vec<u64>,
    tools: BTreeSet<String>,
    setup_paid: BTreeMap<Os, u64>,
    fetched: BTreeSet<String>,
    /// The memory the jobs placed here hold while they run: (from, to, MiB).
    memory: Vec<(u64, u64, u64)>,
}

impl NodeState {
    /// `None` when `need` MiB fit beside the jobs that run in `from..to`, else the first second at which one of them lets go
    /// of its memory.
    fn memory_clear(&self, from: u64, to: u64, need: u64, capacity: u64) -> Option<u64> {
        let overlapping: Vec<&(u64, u64, u64)> = self.memory.iter().filter(|span| span.0 < to && span.1 > from).collect();
        let mut points: Vec<u64> = vec![from];
        points.extend(overlapping.iter().filter(|span| span.0 > from).map(|span| span.0));
        for point in points {
            let holding: Vec<&&(u64, u64, u64)> = overlapping.iter().filter(|span| span.0 <= point && point < span.1).collect();
            let load: u64 = holding.iter().map(|span| span.2).sum();
            if load + need > capacity {
                return holding.iter().map(|span| span.1).min();
            }
        }
        None
    }
}

#[derive(Clone, Debug)]
struct Terms {
    node: usize,
    slot: usize,
    /// When the slot is taken.
    taken_s: u64,
    queue_s: u64,
    setup_s: u64,
    fetch_s: u64,
    tool_s: u64,
    run_s: u64,
    return_s: u64,
    /// From `ready` to the results being back.
    eta: u64,
    start_s: u64,
    end_s: u64,
    compute_end: u64,
    tool_bytes: u64,
    warm_pct: u32,
    native_s: u64,
    /// The memory the job holds on the node while it runs (0: not counted).
    mem_mb: u64,
    /// Seconds the job waits for memory.
    mem_wait_s: u64,
}

fn scaled(seconds: u64, speed: u64) -> u64 {
    seconds.saturating_mul(1000).div_ceil(speed.max(1))
}

/// The index of `cost` in the powers of 1.05: a cost within 5 percent is a tie.
fn bucket(cost_s: u64) -> u32 {
    let target = cost_s.saturating_mul(1000);
    let (mut limit, mut index) = (1000u64, 0u32);
    while limit < target && index < 1000 {
        limit = limit * 21 / 20 + 1;
        index += 1;
    }
    index
}

/// Breaks a tie the same way for the same job and the same nodes.
fn tie(job: &str, node: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in job.bytes().chain([0u8]).chain(node.bytes()) {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

struct Scheduler<'a> {
    nodes: &'a [NodeReport],
    model: &'a Model,
    costs: &'a Costs,
    state: Vec<NodeState>,
    pools: BTreeMap<String, PoolState>,
    /// `strategy.max-parallel`: the cells of one job (by its `key`) that run at the same time.
    groups: BTreeMap<String, PoolState>,
}

/// The nodes that were asked about `/dev/kvm`, each with its answer; the first few when there are many.
fn kvm_asked(nodes: &[NodeReport]) -> String {
    const MOST: usize = 8;
    let mut lines: Vec<String> = nodes.iter().take(MOST).map(|node| format!("{}: {}", node.name, node.kvm_answer())).collect();
    if nodes.len() > MOST {
        lines.push(format!("and {} more", nodes.len() - MOST));
    }
    lines.join("; ")
}

/// What a node has to do in tenths: two nodes that are nearly as busy as each other are equally good.
fn pressed(node: &NodeReport) -> u32 {
    node.pressure / 100
}

/// Whether the architecture of a node is the one the job runs on. A job that names none runs on any.
fn arch_fits(job: &PlanJob, node: &NodeReport) -> bool {
    job.arch == Arch::Unknown || job.arch == node.arch
}

impl<'a> Scheduler<'a> {
    /// The nodes as they are now, with nothing placed yet.
    fn new(nodes: &'a [NodeReport], model: &'a Model, costs: &'a Costs) -> Scheduler<'a> {
        let state = nodes
            .iter()
            .map(|node| {
                let slots = node.slots(model.job_cores) as usize;
                let busy = (node.busy_cores.div_ceil(model.job_cores.max(1)) as usize).min(slots);
                NodeState {
                    slots: (0..slots).map(|i| if i < busy { node.free_in_s } else { 0 }).collect(),
                    tools: node.tools.clone(),
                    setup_paid: BTreeMap::new(),
                    fetched: BTreeSet::new(),
                    memory: Vec::new(),
                }
            })
            .collect();
        Scheduler { nodes, model, costs, state, pools: BTreeMap::new(), groups: BTreeMap::new() }
    }

    fn why_not(&self, job: &PlanJob, node: &NodeReport) -> Option<String> {
        match &node.state {
            State::Open => {}
            State::Draining => return Some("it takes no new jobs (draining)".to_string()),
            State::Closed => return Some("it is closed".to_string()),
            State::Refuses(why) => return Some(why.clone()),
        }
        if node.same_os && job.os != Os::Unknown && job.os != node.os {
            return Some(format!("it runs only {} jobs", os_name(node.os)));
        }
        if node.same_os && !arch_fits(job, node) {
            return Some(format!("it is {} and the job runs on {}", arch_name(node.arch), arch_name(job.arch)));
        }
        if job.kvm && !node.kvm {
            return Some(format!("a step needs /dev/kvm: only a node with kvm = true can take the job ({})", node.kvm_answer()));
        }
        if let Some(program) = job.linux.iter().find(|program| !node.native_linux.contains(*program)) {
            return Some(crate::native_linux::plan_note(program));
        }
        if job.native && !(node.native && node.os == job.os) {
            return Some(format!("a step runs natively: only a {} node that allows it can take the job", os_name(job.os)));
        }
        if (job.native || job.kvm || !job.linux.is_empty()) && !arch_fits(job, node) {
            return Some(format!("a step runs natively: the job runs on {} and this node is {}", arch_name(job.arch), arch_name(node.arch)));
        }
        if let Some(lanes) = &self.model.lanes {
            if node.lane == Lane::Wasm && !job.native && !job.over_cap.is_empty() {
                let crates: Vec<String> = job.over_cap.iter().map(|c| format!("{} ({} MiB)", c.name, c.peak_mb)).collect();
                if !lanes.native_lane {
                    return Some(format!("{} is over the {} MiB of a wasm step, and the native lane is off", crates.join(", "), lanes.cap_mb));
                }
                let fits = node.native
                    && node.lockdown
                    && node.memory_mb >= lanes.native_memory_mb
                    && (job.os == Os::Unknown || node.os == job.os)
                    && arch_fits(job, node);
                if !fits {
                    let arch = if arch_fits(job, node) {
                        String::new()
                    } else {
                        format!(" (and the job runs on {}, this node is {})", arch_name(job.arch), arch_name(node.arch))
                    };
                    return Some(format!(
                        "{} is over the {} MiB of a wasm step: it needs the native lane, a node with {} MiB that allows native steps and has the lockdown{arch}, or the step `@linux cargo ...` once the node ran `{}`",
                        crates.join(", "),
                        lanes.cap_mb,
                        lanes.native_memory_mb,
                        crate::native_linux::allow_line("cargo")
                    ));
                }
            }
            let need = self.memory_of(job, node);
            let capacity = node.memory_mb.saturating_sub(lanes.shared_mb);
            if need > capacity {
                return Some(format!("its compiler processes hold {need} MiB at once, and the node has {capacity} MiB left after the {} MiB they share", lanes.shared_mb));
            }
        }
        None
    }

    /// The memory a job holds on a node while it runs: its rustc processes. 0 where the model does not count it (no lane model,
    /// a node that runs the steps as they are, a job without a cargo command that compiles).
    fn memory_of(&self, job: &PlanJob, node: &NodeReport) -> u64 {
        match &self.model.lanes {
            Some(lanes) if node.lane == Lane::Wasm && !job.native && job.compile_steps > 0 => lanes.job_memory_mb(job.peak_mb, self.model.job_cores),
            _ => 0,
        }
    }

    /// What a job runs for on a node, in seconds of the reference node, and the part of it in the native lane. Only the
    /// steps that compile Rust take the speed ratio longer, and a hit of the cache takes its share of them away; shell, git and
    /// setup steps stay as measured. Without a lane model, and on a node that runs the steps as they are, the seconds are
    /// those of the cost model.
    fn run_seconds(&self, job: &PlanJob, node: &NodeReport, own: u64) -> (u64, u64) {
        let Some(lanes) = &self.model.lanes else { return (own, 0) };
        let compile = if job.compile_steps == 0 { 0 } else { job.compile_s.map_or(own, |c| c.min(own)) };
        let other = own - compile;
        let miss = 1000 - lanes.cache_milli.min(1000);
        if node.lane != Lane::Wasm || job.native {
            if !lanes.cache_native {
                return (own, 0);
            }
            return (other + compile.saturating_mul(miss) / 1000, 0);
        }
        let kept = compile.saturating_mul(miss) / 1000;
        let over = job.over_cap.iter().map(|c| c.seconds).sum::<u64>().saturating_mul(miss) / 1000;
        let native = over.min(kept);
        (other + native + lanes.wasm_seconds(kept - native), native)
    }

    fn terms(&self, job: &PlanJob, k: usize, ready_s: u64) -> Terms {
        let node = &self.nodes[k];
        let state = &self.state[k];
        let (slot, slot_free) = state.slots.iter().copied().enumerate().min_by_key(|(_, t)| *t).unwrap_or((0, 0));
        let speed = u64::from(node.speed.max(1));
        let link = u64::from(node.link_mbps.max(1));
        let parts = job.cost.as_ref().map(|h| h.parts.clone()).unwrap_or_default();
        let outside = parts.setup + parts.fetch + parts.ret;
        let own = job.seconds.saturating_sub(outside);
        let saved = self.costs.saved(&job.name).min(own);
        let (run_ref, native_ref) = self.run_seconds(job, node, own - saved);
        let pressed = |seconds: u64| seconds.saturating_mul(10 + u64::from(pressed(node))).div_ceil(10);
        let run_s = pressed(scaled(run_ref, speed));
        let native_s = pressed(scaled(native_ref, speed));
        let setup_ref = if self.model.share_setup {
            parts.setup.saturating_sub(state.setup_paid.get(&job.os).copied().unwrap_or(0))
        } else {
            parts.setup
        };
        let setup_s = scaled(setup_ref, speed) + node.start_delay_s;
        let fetch_ref = if self.model.share_setup && !job.artifacts.is_empty() {
            let new = job.artifacts.iter().filter(|a| !state.fetched.contains(*a)).count() as u64;
            parts.fetch * new / job.artifacts.len() as u64
        } else {
            parts.fetch
        };
        let fetch_s = fetch_ref * REFERENCE_MBPS / link;
        let return_s = parts.ret * REFERENCE_MBPS / link;
        let missing: Vec<&String> = job.tools.iter().filter(|t| !state.tools.contains(*t)).collect();
        let tool_bytes: u64 = missing
            .iter()
            .map(|t| self.costs.tool_mb.get(*t).copied().unwrap_or(TOOL_MB) << 20)
            .sum();
        let tool_s = (tool_bytes * 8).div_ceil(link * 1_000_000);
        let warm_pct = if job.tools.is_empty() { 100 } else { ((job.tools.len() - missing.len()) * 100 / job.tools.len()) as u32 };
        // the seconds from the slot being taken to the run
        let fixed_s = if self.model.prefetch { setup_s } else { setup_s + fetch_s + tool_s };
        let before_run = |queue_s: u64| -> u64 {
            if self.model.prefetch {
                queue_s.max(tool_s + fetch_s) + setup_s
            } else {
                queue_s + setup_s + fetch_s + tool_s
            }
        };
        let mem_mb = self.memory_of(job, node);
        let capacity = self.model.lanes.as_ref().map_or(0, |l| node.memory_mb.saturating_sub(l.shared_mb));
        let mut taken = slot_free.max(ready_s + node.queue_delay_s);
        let mut mem_wait_s = 0u64;
        for _ in 0..512 {
            let before = taken;
            for pool in &node.pools {
                if let Some(state) = self.pools.get(pool) {
                    taken = state.earliest(taken);
                }
            }
            if let Some(group) = self.groups.get(&job.key) {
                taken = group.earliest(taken);
            }
            if mem_mb > 0 && run_s > 0 {
                let start = ready_s + before_run(taken - ready_s);
                if let Some(later) = state.memory_clear(start, start + run_s, mem_mb, capacity) {
                    if later > start {
                        mem_wait_s += later - start;
                        taken = later.saturating_sub(fixed_s).max(taken + 1);
                    }
                }
            }
            if taken == before {
                break;
            }
        }
        let queue_s = taken - ready_s;
        let before_run = before_run(queue_s);
        let start_s = ready_s + before_run;
        Terms {
            node: k,
            slot,
            taken_s: taken,
            queue_s,
            setup_s,
            fetch_s,
            tool_s,
            run_s,
            return_s,
            eta: before_run + run_s + return_s,
            start_s,
            end_s: start_s + run_s + return_s,
            compute_end: start_s + run_s,
            tool_bytes,
            warm_pct,
            native_s,
            mem_mb,
            mem_wait_s,
        }
    }

    fn commit(&mut self, job: &PlanJob, terms: &Terms) {
        if let Some(group) = self.groups.get_mut(&job.key) {
            group.spans.push((terms.taken_s, terms.compute_end));
        }
        let state = &mut self.state[terms.node];
        state.slots[terms.slot] = terms.compute_end;
        if terms.mem_mb > 0 {
            state.memory.push((terms.start_s, terms.compute_end, terms.mem_mb));
        }
        state.tools.extend(job.tools.iter().cloned());
        if self.model.share_setup {
            let paid = state.setup_paid.entry(job.os).or_insert(0);
            let setup = job.cost.as_ref().map_or(0, |h| h.parts.setup);
            *paid = (*paid).max(setup);
            state.fetched.extend(job.artifacts.iter().cloned());
        }
        for pool in &self.nodes[terms.node].pools {
            if let Some(state) = self.pools.get_mut(pool) {
                state.spans.push((terms.taken_s, terms.compute_end));
            }
        }
    }

    /// The candidates of a job in the order of the planner: tier, then the one that knows the job, then the bucket of the cost, then the one with
    /// less to do, then a tie that is the same every time.
    fn candidates(&self, job: &PlanJob, ready_s: u64) -> Vec<Terms> {
        let mut all: Vec<Terms> = (0..self.nodes.len())
            .filter(|&k| self.why_not(job, &self.nodes[k]).is_none())
            .map(|k| self.terms(job, k, ready_s))
            .collect();
        all.sort_by_key(|t| {
            (
                self.nodes[t.node].tier.rank(),
                Reverse(self.nodes[t.node].knows),
                bucket(t.eta),
                pressed(&self.nodes[t.node]),
                match self.model.tie {
                    Tie::ByName => tie(&job.name, &self.nodes[t.node].name),
                    Tie::First => 0,
                },
                t.node,
            )
        });
        all
    }
}

/// Picks among the candidates: the cloud only as overflow (compute-api.md 5.4).
fn choose(nodes: &[NodeReport], candidates: &[Terms], broken_by: Tie) -> Option<(usize, String)> {
    let first = candidates.first()?;
    let best_own = candidates.iter().filter(|t| nodes[t.node].tier.rank() == 0).map(|t| t.eta).min();
    let best_cloud = candidates.iter().filter(|t| nodes[t.node].tier.rank() == 1).map(|t| t.eta).min();
    let (use_cloud, spilled) = match (best_own, best_cloud) {
        (None, Some(_)) => (true, false),
        (Some(own), Some(cloud)) if spills(own, cloud) => (true, true),
        _ => (false, false),
    };
    let wanted = u8::from(use_cloud);
    let pool: Vec<&Terms> = candidates.iter().filter(|t| nodes[t.node].tier.rank() == wanted).collect();
    let pick = if pool.is_empty() { first } else { pool[0] };
    let why = if candidates.len() == 1 {
        "the only node that can run it".to_string()
    } else if spilled {
        let own = best_own.unwrap_or(0);
        format!("overflow to the cloud: the best own node would take {}", duration(own))
    } else if let Some(next) = pool.get(1) {
        let gap = next.eta.saturating_sub(pick.eta);
        let (one, other) = (&nodes[pick.node], &nodes[next.node]);
        if one.knows > other.knows {
            "it ran the job last or has its cache".to_string()
        } else if bucket(next.eta) == bucket(pick.eta) && pressed(one) < pressed(other) {
            format!("it has less to do than {}", other.name)
        } else if bucket(next.eta) == bucket(pick.eta) && broken_by == Tie::First {
            format!("{} would not be faster", other.name)
        } else if bucket(next.eta) == bucket(pick.eta) {
            format!("ties with {} within 5 percent; the name of the job decides", nodes[next.node].name)
        } else {
            format!(
                "ends first of {} nodes; next is {}, {} later",
                pool.len(),
                nodes[next.node].name,
                duration(gap)
            )
        }
    } else {
        "the only node of its tier that can run it".to_string()
    };
    Some((pick.node, why))
}

/// The machine for one job that starts now, and why: the one choice of `azci run --node any` and of the jobs of a workflow run. The error has the reason
/// of each machine that does not take it.
pub fn best(job: &PlanJob, nodes: &[NodeReport]) -> Result<(usize, String), Vec<String>> {
    let (model, costs) = (Model { tie: Tie::First, ..Model::default() }, Costs::default());
    let scheduler = Scheduler::new(nodes, &model, &costs);
    let timed = if job.seconds == 0 { Some(PlanJob { seconds: NOT_TIMED_S, ..job.clone() }) } else { None };
    let job = timed.as_ref().unwrap_or(job);
    choose(nodes, &scheduler.candidates(job, 0), model.tie).ok_or_else(|| nodes.iter().filter_map(|node| scheduler.why_not(job, node).map(|why| format!("{}: {why}", node.name))).collect())
}

/// Puts the jobs on the nodes. `pools`: slots shared by the nodes of a pool.
pub fn schedule(
    jobs: Vec<PlanJob>,
    nodes: Vec<NodeReport>,
    pools: &BTreeMap<String, u32>,
    model: &Model,
    costs: &Costs,
) -> Plan {
    let n = jobs.len();
    let mut scheduler = Scheduler {
        pools: pools
            .iter()
            .map(|(name, slots)| {
                let spans = model.busy.get(name).cloned().unwrap_or_default();
                (name.clone(), PoolState { limit: *slots as usize, spans })
            })
            .collect(),
        groups: jobs
            .iter()
            .filter_map(|job| Some((job.key.clone(), PoolState { limit: job.max_parallel? as usize, spans: Vec::new() })))
            .collect(),
        ..Scheduler::new(&nodes, model, costs)
    };
    let mut status = vec![Status::Pending; n];
    let mut unrunnable: Vec<(usize, Vec<String>)> = Vec::new();
    for (i, job) in jobs.iter().enumerate() {
        let mut reasons = job.blocked.clone();
        if reasons.is_empty() && !nodes.iter().any(|node| scheduler.why_not(job, node).is_none()) {
            // every node takes only jobs of its own system, and none has the system of this job: one reason for all of them
            let by_system = job.os != Os::Unknown && nodes.iter().all(|node| node.same_os && node.os != job.os);
            let by_arch = job.arch != Arch::Unknown && nodes.iter().all(|node| node.same_os && node.arch != job.arch);
            let by_kvm = job.kvm && nodes.iter().all(|node| !node.kvm);
            let by_linux = job.linux.iter().find(|program| nodes.iter().all(|node| !node.native_linux.contains(*program)));
            let mut why: Vec<String> = if by_system {
                vec![format!("no node runs {} jobs", os_name(job.os))]
            } else if by_arch {
                vec![format!("no node runs {} jobs", arch_name(job.arch))]
            } else if by_kvm || by_linux.is_some() {
                // a `@linux` step that starts a guest needs the device and the list: each reason that holds for every node is named
                let mut both = Vec::new();
                if by_kvm {
                    both.push(format!(
                        "no node has /dev/kvm: a step starts a guest with KVM, and only a node with kvm = true takes the job. Asked: {}",
                        kvm_asked(&nodes)
                    ));
                }
                if let Some(program) = by_linux {
                    both.push(crate::native_linux::split_note(program));
                }
                both
            } else {
                nodes.iter().filter_map(|node| scheduler.why_not(job, node).map(|r| format!("{}: {r}", node.name))).take(3).collect()
            };
            if why.is_empty() {
                why.push("there is no node".to_string());
            }
            reasons = why;
        }
        if !reasons.is_empty() {
            unrunnable.push((i, reasons));
            status[i] = if model.skip_unrunnable { Status::Done(0) } else { Status::Cannot };
        }
    }
    let mut placed: Vec<Option<Placed>> = vec![None; n];
    loop {
        let mut pick: Option<(u64, Reverse<u64>, usize)> = None;
        let mut changed = false;
        for i in 0..n {
            if status[i] != Status::Pending {
                continue;
            }
            let (mut ready, mut waiting, mut dead) = (0u64, false, false);
            for &need in &jobs[i].needs {
                match status[need] {
                    Status::Done(at) => ready = ready.max(at),
                    Status::Pending => waiting = true,
                    Status::Cannot | Status::Blocked => dead = true,
                }
            }
            if dead {
                status[i] = Status::Blocked;
                changed = true;
                continue;
            }
            if waiting {
                continue;
            }
            let key = (ready, Reverse(if model.fifo { 0 } else { jobs[i].rank }), i);
            if pick.map_or(true, |p| key < p) {
                pick = Some(key);
            }
        }
        let Some((ready, _, i)) = pick else {
            if changed {
                continue;
            }
            break;
        };
        let candidates = scheduler.candidates(&jobs[i], ready);
        let Some((node, why)) = choose(&nodes, &candidates, model.tie) else {
            status[i] = Status::Cannot;
            unrunnable.push((i, vec!["no node passes the filters".to_string()]));
            continue;
        };
        let terms = candidates.iter().find(|t| t.node == node).cloned().unwrap_or_else(|| candidates[0].clone());
        scheduler.commit(&jobs[i], &terms);
        status[i] = Status::Done(terms.end_s);
        placed[i] = Some(Placed {
            node: terms.node,
            ready_s: ready,
            start_s: terms.start_s,
            end_s: terms.end_s,
            queue_s: terms.queue_s,
            setup_s: terms.setup_s,
            fetch_s: terms.fetch_s,
            tool_s: terms.tool_s,
            run_s: terms.run_s,
            return_s: terms.return_s,
            tool_bytes: terms.tool_bytes,
            warm_pct: terms.warm_pct,
            native_s: terms.native_s,
            mem_mb: terms.mem_mb,
            mem_wait_s: terms.mem_wait_s,
            why,
        });
    }
    let blocked: Vec<usize> = (0..n)
        .filter(|i| matches!(status[*i], Status::Blocked | Status::Pending))
        .collect();
    let makespan_s = placed.iter().flatten().map(|p| p.end_s).max().unwrap_or(0);
    let summed_s = placed
        .iter()
        .flatten()
        .map(|p| p.setup_s + p.fetch_s + p.tool_s + p.run_s + p.return_s)
        .sum();
    unrunnable.sort();
    unrunnable.dedup_by_key(|(i, _)| *i);
    drop(scheduler);
    Plan { jobs, nodes, placed, unrunnable, blocked, model: model.clone(), makespan_s, summed_s, dropped: 0, unused_costs: 0, reused_costs: 0, skipped: 0, run: String::new() }
}

// ---------------------------------------------------------------------------------------
// text

/// `42 s`, `1 min 24 s`, `9 min`, `2 h 05 min`
pub fn duration(seconds: u64) -> String {
    if seconds < 60 {
        format!("{seconds} s")
    } else if seconds < 3600 {
        if seconds % 60 == 0 {
            format!("{} min", seconds / 60)
        } else {
            format!("{} min {:02} s", seconds / 60, seconds % 60)
        }
    } else {
        format!("{} h {:02} min", seconds / 3600, seconds % 3600 / 60)
    }
}

/// `1,611`
fn count(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn memory_text(mb: u64) -> String {
    if mb == 0 {
        "? GiB".to_string()
    } else {
        format!("{} GiB", mb.div_ceil(1 << 10))
    }
}

fn names_of(jobs: &[PlanJob], list: &[usize], most: usize) -> String {
    let names: Vec<&str> = list.iter().take(most).map(|i| jobs[*i].key.as_str()).collect();
    let mut text = names.join(", ");
    if list.len() > most {
        let _ = write!(text, " and {} more", list.len() - most);
    }
    text
}

impl Plan {
    pub fn levels(&self) -> usize {
        self.jobs.iter().map(|j| j.level).max().unwrap_or(0)
    }

    pub fn start_at_once(&self) -> usize {
        self.jobs.iter().filter(|j| j.needs.is_empty()).count()
    }

    pub fn placed_count(&self) -> usize {
        self.placed.iter().flatten().count()
    }

    pub fn unknown_cost(&self) -> usize {
        self.jobs.iter().filter(|j| j.cost.is_none()).count()
    }

    /// The chain of jobs that decides the end, with its seconds.
    pub fn critical(&self) -> (Vec<usize>, u64) {
        critical_path(&self.jobs)
    }

    fn per_node(&self) -> Vec<(usize, u64, u64, u64)> {
        // jobs, warm sum, tool bytes, busy seconds
        let mut rows = vec![(0usize, 0u64, 0u64, 0u64); self.nodes.len()];
        for placed in self.placed.iter().flatten() {
            let row = &mut rows[placed.node];
            row.0 += 1;
            row.1 += u64::from(placed.warm_pct);
            row.2 += placed.tool_bytes;
            row.3 += placed.run_s + placed.setup_s + placed.fetch_s + placed.tool_s;
        }
        rows
    }

    /// One line: what the analysis scripts read.
    pub fn summary(&self) -> String {
        let (_, critical_s) = self.critical();
        format!(
            "jobs={} placed={} unrunnable={} blocked={} unknown_cost={} makespan_s={} summed_s={} critical_s={} dropped={} unused_costs={} reused_costs={} over_cap_jobs={} native_lane_jobs={} memory_waits={} compile_unknown={}",
            self.jobs.len(),
            self.placed_count(),
            self.unrunnable.len(),
            self.blocked.len(),
            self.unknown_cost(),
            self.makespan_s,
            self.summed_s,
            critical_s,
            self.dropped,
            self.unused_costs,
            self.reused_costs,
            self.over_cap_jobs(),
            self.native_lane_jobs(),
            self.memory_waits(),
            self.compile_unknown()
        )
    }

    /// Placed jobs that waited for the memory of their node.
    pub fn memory_waits(&self) -> usize {
        self.placed.iter().flatten().filter(|p| p.mem_wait_s > 0).count()
    }

    /// Jobs with a cargo command that compiles but no seconds of the compiling steps in the cost model: the whole job counts as
    /// compile (only with a lane model).
    pub fn compile_unknown(&self) -> usize {
        if self.model.lanes.is_none() {
            return 0;
        }
        self.jobs.iter().filter(|j| j.compile_steps > 0 && j.compile_s.is_none()).count()
    }

    /// Jobs with a crate over the cap of a wasm step (only with a lane model).
    pub fn over_cap_jobs(&self) -> usize {
        self.jobs.iter().filter(|j| !j.over_cap.is_empty()).count()
    }

    /// Placed jobs that run their crates over the cap in the native lane of a wasm node.
    pub fn native_lane_jobs(&self) -> usize {
        self.placed.iter().flatten().filter(|p| p.native_s > 0).count()
    }

    /// The lines about the lanes: the model, and what it did to this plan.
    /// The placed jobs that end the plan, last first: from the job that ends last, the job it needs that ended last, and so on.
    /// This is the chain of the schedule, with the waits for a slot, not the chain of the workflow.
    pub fn floor(&self) -> Vec<usize> {
        let ends = |i: &usize| self.placed[*i].as_ref().map_or(0, |p| p.end_s);
        let Some(mut at) = (0..self.jobs.len()).filter(|i| self.placed[*i].is_some()).max_by_key(|i| (ends(i), Reverse(*i))) else {
            return Vec::new();
        };
        let mut chain = vec![at];
        while let Some(next) = self.jobs[at].needs.iter().copied().filter(|d| self.placed[*d].is_some()).max_by_key(|d| (ends(d), Reverse(*d))) {
            if chain.len() > MOST_LEVELS {
                break;
            }
            chain.push(next);
            at = next;
        }
        chain.reverse();
        chain
    }

    /// What sets the end of the plan: the chain, job by job, where each ran and how long it waited and ran.
    pub fn floor_text(&self) -> String {
        let chain = self.floor();
        if chain.is_empty() {
            return String::new();
        }
        let mut out = String::new();
        let (mut run, mut wait, mut other, mut native, mut hosted) = (0u64, 0u64, 0u64, 0u64, 0usize);
        for i in &chain {
            let Some(p) = &self.placed[*i] else { continue };
            let node = &self.nodes[p.node];
            let own = node.tier != Tier::Cloud;
            if !own {
                hosted += 1;
            }
            run += p.run_s;
            wait += p.queue_s;
            other += p.setup_s + p.fetch_s + p.tool_s + p.return_s;
            native += p.native_s;
            let lane = if self.model.lanes.is_none() {
                String::new()
            } else if p.native_s > 0 && p.native_s >= p.run_s {
                " native lane".to_string()
            } else if p.native_s > 0 {
                format!(" wasm lane, {} of it native", duration(p.native_s))
            } else if node.lane == Lane::Wasm {
                " wasm lane".to_string()
            } else {
                " native".to_string()
            };
            let _ = writeln!(
                out,
                "  {:<46} {:<10} {}{}: ready {}, waited {}, ran {}, ended {}",
                self.jobs[*i].name.chars().take(46).collect::<String>(),
                node.name,
                if own { "own" } else { "hosted" },
                lane,
                duration(p.ready_s),
                duration(p.queue_s),
                duration(p.run_s),
                duration(p.end_s)
            );
        }
        let end = self.placed[*chain.last().unwrap_or(&0)].as_ref().map_or(0, |p| p.end_s);
        let _ = writeln!(
            out,
            "the chain has {} jobs ({} hosted): {} running, {} waiting for a slot, {} of setup, fetch and return; {} of the running is native; the plan ends at {}",
            chain.len(),
            hosted,
            duration(run),
            duration(wait),
            duration(other),
            duration(native),
            duration(end)
        );
        format!("what ends the plan, first job first:\n{out}")
    }

    fn lanes_text(&self) -> String {
        let Some(lanes) = &self.model.lanes else { return String::new() };
        let mut crates: BTreeMap<&str, u64> = BTreeMap::new();
        for job in &self.jobs {
            for c in &job.over_cap {
                let peak = crates.entry(c.name.as_str()).or_default();
                *peak = (*peak).max(c.peak_mb);
            }
        }
        let list: Vec<String> = crates.iter().map(|(name, mb)| format!("{name} ({mb} MiB)")).collect();
        let mut out = format!("{}\n", lanes.line());
        let placed = self.jobs.iter().zip(&self.placed).filter(|(_, p)| p.is_some()).count();
        let scaled = self.jobs.iter().zip(&self.placed).filter(|(j, p)| p.is_some() && j.compile_steps > 0).count();
        let _ = writeln!(
            out,
            "lanes: the model changes the seconds of {scaled} of {placed} jobs, those with a cargo command that compiles in their steps; the other {} run as the cost model has them (a compile inside a script or an action cannot be seen)",
            placed - scaled
        );
        let _ = writeln!(out, "lanes: what a node holds, wasm rustc processes at once: {}; {}", lanes.fit_text(32 << 10), lanes.fit_text(128 << 10));
        if list.is_empty() {
            out.push_str("lanes: no job compiles a crate over the cap\n");
        } else {
            let _ = writeln!(
                out,
                "lanes: {} jobs compile a crate over the cap ({}); {} of them run in the native lane, {} cannot run (the reason of the native lane: {})",
                self.over_cap_jobs(),
                list.join(", "),
                self.native_lane_jobs(),
                self.unrunnable.iter().filter(|(i, _)| !self.jobs[*i].over_cap.is_empty()).count(),
                lanes.native_reason.name()
            );
        }
        out
    }

    /// The line about the run, when the reader was told one: the event, and the jobs its `if:` leaves out.
    fn run_line(&self) -> String {
        if self.run.is_empty() {
            return String::new();
        }
        let (jobs, are, their) = if self.skipped == 1 { ("job", "is", "its") } else { ("jobs", "are", "their") };
        format!("run: {}. {} {jobs} {are} left out by {their} `if`.\n", self.run, self.skipped)
    }

    /// How many steps of the jobs in the plan can run in WASM. Nothing when no job has steps.
    fn steps_line(&self) -> String {
        let mut counts = [0usize; 5];
        for step in self.jobs.iter().flat_map(|job| &job.steps) {
            counts[wasm_slot(step.wasm)] += 1;
        }
        let total: usize = counts.iter().sum();
        if total == 0 {
            return String::new();
        }
        format!(
            "steps: {} of {} can run in WASM, {} only on a node that allows native steps, {} cannot, {} are unsure, {} are skipped by their `if` (azci plan --steps lists them)\n",
            counts[0], total, counts[1], counts[2], counts[3], counts[4]
        )
    }

    /// Every step of the jobs of the plan, with whether it can run in WASM and what stops it: `--steps`.
    pub fn steps_text(&self, limit: usize) -> String {
        let mut out = String::new();
        let with_steps: Vec<&PlanJob> = self.jobs.iter().filter(|job| !job.steps.is_empty()).collect();
        for job in with_steps.iter().take(limit) {
            let _ = writeln!(out, "{}", job.name);
            for step in &job.steps {
                let why = if step.why.is_empty() { String::new() } else { format!("  [{}]", step.why) };
                let _ = writeln!(out, "  {:>3} {:<8} {}{}", step.step + 1, step.wasm.name(), step.label, why);
            }
        }
        if with_steps.len() > limit {
            let more = with_steps.len() - limit;
            let _ = writeln!(out, "... and {more} more {} (--all lists them)", if more == 1 { "job" } else { "jobs" });
        }
        out.trim_end().to_string()
    }

    fn unrunnable_text(&self, most: usize) -> String {
        if self.unrunnable.is_empty() && self.blocked.is_empty() {
            return String::new();
        }
        let mut reasons: BTreeMap<&str, usize> = BTreeMap::new();
        for (_, why) in &self.unrunnable {
            if let Some(first) = why.first() {
                *reasons.entry(first.as_str()).or_default() += 1;
            }
        }
        let mut rows: Vec<(&str, usize)> = reasons.into_iter().collect();
        rows.sort_by_key(|(why, n)| (Reverse(*n), *why));
        let cannot = self.unrunnable.len();
        let after = match self.blocked.len() {
            0 => String::new(),
            1 => ", and 1 more cannot start because it needs one of them".to_string(),
            n => format!(", and {n} more cannot start because they need one of them"),
        };
        let mut out = format!("\n{cannot} {} cannot run on any node{after}", if cannot == 1 { "job" } else { "jobs" });
        if self.model.skip_unrunnable {
            out.push_str(" (left out of the plan; what needs them runs anyway)");
        }
        out.push_str(". Most often:");
        for (why, n) in rows.iter().take(most) {
            let _ = write!(out, "\n  {n:>3} jobs  {why}");
        }
        out
    }

    /// The plan with a network that answers.
    pub fn text(&self, view: &View, limit: usize) -> String {
        let mut out = String::new();
        let _ = writeln!(
            out,
            "{} jobs, {} levels. {} start at once.",
            self.jobs.len(),
            self.levels(),
            self.start_at_once()
        );
        let mut gates: Vec<usize> = (0..self.jobs.len()).filter(|i| self.jobs[*i].needs.is_empty()).collect();
        gates.sort_by_key(|i| (Reverse(self.jobs[*i].rank), *i));
        let _ = writeln!(out, "gates first: {}", names_of(&self.jobs, &gates, 6));
        out.push_str(&self.run_line());
        out.push_str(&self.steps_line());
        out.push_str(&self.lanes_text());
        let _ = writeln!(out);
        let name_w = self.nodes.iter().take(limit).map(|n| n.name.chars().count()).max().unwrap_or(0).max(14);
        let _ = writeln!(out, "{:<name_w$} {:>5}   {:<9} {:<9} {:<9} note", "node", "jobs", "free now", "warm for", "fetch");
        let rows = self.per_node();
        for (k, node) in self.nodes.iter().enumerate().take(limit) {
            let (jobs, warm, bytes, _) = rows[k];
            let slots = node.slots(self.model.job_cores) as usize;
            let free = slots.saturating_sub((node.busy_cores.div_ceil(self.model.job_cores.max(1))) as usize);
            let warm = if jobs == 0 { "-".to_string() } else { format!("{}%", warm / jobs as u64) };
            let mut notes: Vec<String> = Vec::new();
            if node.owner_active {
                notes.push("the owner is at the keyboard: it will ask first".to_string());
            }
            if node.state != State::Open {
                notes.push("takes no new jobs".to_string());
            }
            if node.tier == Tier::Cloud {
                notes.push("cloud: overflow only".to_string());
            }
            if node.age_ms > 15_000 {
                notes.push(format!("report {} old", duration(u64::from(node.age_ms) / 1000)));
            }
            let _ = writeln!(
                out,
                "{:<name_w$} {:>5}   {:<9} {:<9} {:<9} {}",
                node.name,
                jobs,
                format!("{free} of {slots}"),
                warm,
                crate::textfmt::size(bytes),
                notes.join("; ")
            );
        }
        if self.nodes.len() > limit {
            let _ = writeln!(out, "... and {} more nodes (--all lists them)", self.nodes.len() - limit);
        }
        let _ = writeln!(out);
        let _ = writeln!(out, "view {} ({} nodes, newest report {} old)", view.id, view.nodes, view.newest);
        if self.placed_count() > 0 {
            let _ = write!(out, "estimate: {}", duration(self.makespan_s));
            if view.costs.is_empty() {
                let _ = writeln!(out, "   (no durations known: every job counted as {}; give --costs)", duration(self.jobs.first().map_or(0, |j| j.seconds)));
            } else {
                let _ = writeln!(
                    out,
                    "   (from the durations of {}; {} of {} jobs have one, the others take the median)",
                    view.costs,
                    self.jobs.len() - self.unknown_cost(),
                    self.jobs.len()
                );
            }
        }
        if self.model.lanes.is_some() && self.placed_count() > 0 {
            out.push_str(&self.floor_text());
        }
        out.push_str(&self.unrunnable_text(5));
        out.trim_end().to_string()
    }

    /// The plan when nothing is connected: this machine alone.
    pub fn text_local(&self, view: &View, cache: &CacheView) -> String {
        let mut out = String::new();
        let here = self.nodes.first();
        let machine = here.map_or("this machine".to_string(), |n| format!("{} cores, {}", n.cores, memory_text(n.memory_mb)));
        let _ = writeln!(
            out,
            "not connected to a remote network: jobs can only run on this machine ({machine})"
        );
        let _ = writeln!(
            out,
            "{} jobs, {} levels. {} can start at once; the other {} wait for their `needs`.",
            self.jobs.len(),
            self.levels(),
            self.start_at_once(),
            self.jobs.len() - self.start_at_once()
        );
        let chain = longest_chain(&self.jobs);
        let keys: Vec<&str> = chain.iter().map(|i| self.jobs[*i].key.as_str()).collect();
        let shown = if keys.len() > 4 {
            format!("{} > {} > {} > ... > {}", keys[0], keys[1], keys[2], keys[keys.len() - 1])
        } else {
            keys.join(" > ")
        };
        let _ = writeln!(out, "longest chain: {shown} ({} jobs)", chain.len());
        out.push_str(&self.run_line());
        out.push_str(&self.steps_line());
        if let Some(node) = here {
            let slots = node.slots(self.model.job_cores);
            let _ = writeln!(
                out,
                "this machine runs {slots} {} at a time ({} cores, jobs ask for {})",
                if slots == 1 { "job" } else { "jobs" },
                node.cores,
                self.model.job_cores
            );
        }
        let native = self.unrunnable.iter().filter(|(i, _)| self.jobs[*i].native && self.jobs[*i].blocked.is_empty()).count();
        let _ = writeln!(
            out,
            "{} {} can run here, {} cannot, {} need a machine that allows native steps",
            self.placed_count(),
            if self.placed_count() == 1 { "job" } else { "jobs" },
            self.unrunnable.len() - native,
            native
        );
        let _ = writeln!(
            out,
            "cache here: {} of {} compile steps answered ({})",
            count(cache.answered),
            count(cache.total),
            cache.note
        );
        if self.placed_count() > 0 && !view.costs.is_empty() {
            let _ = writeln!(
                out,
                "estimate here: {} (the durations of {}, one machine, {} at a time)",
                duration(self.makespan_s),
                view.costs,
                here.map_or(1, |n| n.slots(self.model.job_cores))
            );
        }
        let _ = writeln!(out, "connect a network with `azci node add`, or try a made-up one: azci plan --network fake:2nodes.toml");
        out.push_str(&self.unrunnable_text(5));
        out.trim_end().to_string()
    }

    /// Every job: where, when, and why.
    pub fn explain(&self, limit: usize) -> String {
        let mut out = String::new();
        let mut order: Vec<usize> = (0..self.jobs.len()).filter(|i| self.placed[*i].is_some()).collect();
        order.sort_by_key(|i| (self.placed[*i].as_ref().map_or(0, |p| p.start_s), *i));
        for i in order.iter().take(limit) {
            let Some(p) = &self.placed[*i] else { continue };
            let _ = writeln!(
                out,
                "{:<48} {:<12} start {:>7}  end {:>7}  (wait {}, setup {}, fetch {}, tools {}, run {}, back {})  {}",
                self.jobs[*i].name.chars().take(48).collect::<String>(),
                self.nodes[p.node].name,
                duration(p.start_s),
                duration(p.end_s),
                duration(p.queue_s),
                duration(p.setup_s),
                duration(p.fetch_s),
                duration(p.tool_s),
                duration(p.run_s),
                duration(p.return_s),
                p.why
            );
        }
        if order.len() > limit {
            let _ = writeln!(out, "... and {} more jobs (--all lists them)", order.len() - limit);
        }
        out.trim_end().to_string()
    }

    pub fn json(&self) -> Json {
        let jobs: Vec<Json> = self
            .jobs
            .iter()
            .enumerate()
            .map(|(i, job)| {
                let placed = self.placed[i].as_ref().map(|p| {
                    json!({
                        "node": self.nodes[p.node].name, "ready_s": p.ready_s, "start_s": p.start_s, "end_s": p.end_s,
                        "queue_s": p.queue_s, "setup_s": p.setup_s, "fetch_s": p.fetch_s, "tool_s": p.tool_s,
                        "run_s": p.run_s, "return_s": p.return_s, "warm_pct": p.warm_pct, "native_s": p.native_s, "mem_mb": p.mem_mb, "mem_wait_s": p.mem_wait_s, "why": p.why,
                    })
                });
                let blocked = self.unrunnable.iter().find(|(k, _)| *k == i).map(|(_, why)| why.clone());
                json!({
                    "id": job.id, "name": job.name, "level": job.level, "seconds": job.seconds,
                    "known_cost": job.cost.is_some(), "compile_s": job.compile_s, "peak_mb": job.peak_mb, "needs": job.needs.iter().map(|n| self.jobs[*n].id.clone()).collect::<Vec<_>>(),
                    "placed": placed, "cannot_run": blocked,
                    "over_cap": job.over_cap.iter().map(|c| json!({"crate": c.name, "class": c.class, "peak_mb": c.peak_mb, "seconds": c.seconds})).collect::<Vec<_>>(),
                    "steps": job.steps.iter().map(|s| json!({"step": s.step + 1, "label": s.label, "wasm": s.wasm.name(), "why": s.why})).collect::<Vec<_>>(),
                })
            })
            .collect();
        let (_, critical_s) = self.critical();
        json!({
            "jobs": jobs,
            "levels": self.levels(),
            "start_at_once": self.start_at_once(),
            "makespan_s": self.makespan_s,
            "summed_s": self.summed_s,
            "critical_s": critical_s,
            "unrunnable": self.unrunnable.len(),
            "blocked": self.blocked.len(),
            "unknown_cost": self.unknown_cost(),
            "over_cap_jobs": self.over_cap_jobs(),
            "native_lane_jobs": self.native_lane_jobs(),
            "memory_waits": self.memory_waits(),
            "compile_unknown": self.compile_unknown(),
            "run": (!self.run.is_empty()).then(|| self.run.clone()),
            "skipped_jobs": self.skipped,
            "lanes": self.model.lanes.as_ref().map(|l| json!({
                "wasm_speed_ratio": l.speed_milli as f64 / 1000.0, "wasm_heap_ratio": l.heap_milli as f64 / 1000.0,
                "wasm_private_mb": l.private_mb, "wasm_shared_mb": l.shared_mb, "cache_hit_share": l.cache_milli as f64 / 1000.0, "cache_both": l.cache_native,
                "memory_cap_mb": l.cap_mb, "native_memory_mb": l.native_memory_mb, "native_lane": l.native_lane, "source": l.source,
            })),
        })
    }
}

fn wasm_slot(wasm: Wasm) -> usize {
    match wasm {
        Wasm::Yes => 0,
        Wasm::Native => 1,
        Wasm::No => 2,
        Wasm::Unsure => 3,
        Wasm::Skipped => 4,
    }
}

/// What the plan says about the reports it was made from.
pub struct View {
    pub id: String,
    pub nodes: usize,
    pub newest: String,
    /// Where the durations come from, empty when there are none.
    pub costs: String,
}

impl View {
    pub fn of(nodes: &[NodeReport], costs: &Costs) -> View {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for node in nodes {
            for byte in format!("{}/{}/{}/{}", node.name, node.cores, node.busy_cores, node.tools.len()).bytes() {
                hash ^= u64::from(byte);
                hash = hash.wrapping_mul(0x0100_0000_01b3);
            }
        }
        let newest = nodes.iter().map(|n| n.age_ms).min().unwrap_or(0);
        View {
            id: format!("{:06x}", hash & 0xff_ffff),
            nodes: nodes.len(),
            newest: format!("{:.1} s", f64::from(newest) / 1000.0),
            costs: if costs.is_empty() { String::new() } else { costs.source.clone() },
        }
    }
}

/// What the cache of this machine answers.
pub struct CacheView {
    pub answered: usize,
    pub total: usize,
    pub note: String,
}

impl CacheView {
    /// The compile steps of the jobs that run here, and how many of them the cache of this
    /// machine answers. A cache of results does not exist yet, so nothing is answered.
    pub fn of(store: &Store, plan: &Plan) -> CacheView {
        let total = plan
            .jobs
            .iter()
            .zip(&plan.placed)
            .filter(|(_, placed)| placed.is_some())
            .map(|(job, _)| job.compile_steps)
            .sum();
        let entries = fs::read_dir(store.root.join("cache")).map_or(0, |d| d.flatten().count());
        let note = if entries == 0 {
            "the cache is empty".to_string()
        } else {
            format!("{entries} entries; which steps they answer is not worked out yet")
        };
        CacheView { answered: 0, total, note }
    }
}

// ---------------------------------------------------------------------------------------
// the command

#[derive(Default)]
struct Arguments {
    files: Vec<String>,
    network: Option<String>,
    costs: Option<String>,
    savings: Option<String>,
    manifests: Vec<String>,
    job_cores: Option<u32>,
    share_setup: bool,
    prefetch: bool,
    fifo: bool,
    skip_unrunnable: bool,
    assume: bool,
    called: bool,
    explain: bool,
    json: bool,
    summary: bool,
    all: bool,
    command: Option<String>,
    like: Option<String>,
    seconds: Option<u64>,
    lanes: Option<String>,
    no_native_lane: bool,
    wasm_speed_ratio: Option<f64>,
    wasm_heap_ratio: Option<f64>,
    cache_hit_share: Option<f64>,
    cache_both: bool,
    event: Option<String>,
    inputs: Vec<String>,
    steps: bool,
}

fn parse(args: &[String]) -> Result<Arguments, String> {
    let mut out = Arguments { called: true, ..Arguments::default() };
    let mut args = crate::args::Cursor::new(args);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--" => {
                let rest: Vec<String> = args.cloned().collect();
                if rest.is_empty() {
                    return Err("`--` needs a command: azci plan -- 'cargo test'".to_string());
                }
                out.command = Some(rest.join(" "));
                break;
            }
            "--network" => out.network = Some(args.value("--network")?),
            "--costs" => out.costs = Some(args.value("--costs")?),
            "--savings" => out.savings = Some(args.value("--savings")?),
            "--manifest" => out.manifests.push(args.value("--manifest")?),
            "--job-cores" => {
                let text = args.value("--job-cores")?;
                let cores: u32 = text.parse().map_err(|_| format!("{text:?} is not a number of cores"))?;
                out.job_cores = Some(cores.clamp(1, 256));
            }
            "--like" => out.like = Some(args.value("--like")?),
            "--seconds" => {
                let text = args.value("--seconds")?;
                out.seconds = Some(text.parse().map_err(|_| format!("{text:?} is not a number of seconds"))?);
            }
            "--model" => {
                for word in args.value("--model")?.split(',').filter(|w| !w.is_empty()) {
                    match word {
                        "share-setup" => out.share_setup = true,
                        "prefetch" => out.prefetch = true,
                        "fifo" => out.fifo = true,
                        other => return Err(format!("--model {other:?}: share-setup, prefetch or fifo")),
                    }
                }
            }
            "--lanes" => out.lanes = Some(args.value("--lanes")?),
            "--no-native-lane" => out.no_native_lane = true,
            "--cache-both" => out.cache_both = true,
            "--wasm-speed-ratio" | "--wasm-heap-ratio" | "--cache-hit-share" => {
                let text = args.value(arg)?;
                let number: f64 = text.parse().map_err(|_| format!("{arg}: {text:?} is not a number"))?;
                match arg.as_str() {
                    "--wasm-speed-ratio" => out.wasm_speed_ratio = Some(number),
                    "--wasm-heap-ratio" => out.wasm_heap_ratio = Some(number),
                    _ => out.cache_hit_share = Some(number),
                }
            }
            "--event" => out.event = Some(args.value("--event")?),
            "--input" => out.inputs.push(args.value("--input")?),
            "--steps" => out.steps = true,
            "--skip-unrunnable" => out.skip_unrunnable = true,
            "--assume-runnable" => out.assume = true,
            "--no-called" => out.called = false,
            "--explain" => out.explain = true,
            "--json" => out.json = true,
            "--summary" => out.summary = true,
            "--all" => out.all = true,
            other if other.starts_with("--") => return Err(format!("unknown option {other}")),
            other => out.files.push(other.to_string()),
        }
    }
    Ok(out)
}

/// The lane model of the options: none without `--lanes`; `--lanes builtin` or `--lanes <file>` with it.
fn lanes_of(options: &Arguments) -> Result<Option<LaneModel>, String> {
    let Some(spec) = options.lanes.as_deref() else {
        if options.no_native_lane || options.wasm_speed_ratio.is_some() || options.wasm_heap_ratio.is_some() || options.cache_hit_share.is_some() || options.cache_both {
            return Err("--no-native-lane, the ratios, --cache-hit-share and --cache-both belong to --lanes builtin (or --lanes <file>)".to_string());
        }
        return Ok(None);
    };
    let mut model = if spec == "builtin" { LaneModel::built_in() } else { LaneModel::read(Path::new(spec))? };
    model = model.with_ratios(options.wasm_speed_ratio, options.wasm_heap_ratio)?.with_cache(options.cache_hit_share)?;
    model.native_lane = !options.no_native_lane;
    model = model.with_cache_native(options.cache_both);
    Ok(Some(model))
}

fn network_of(store: &Store, spec: Option<&str>) -> Result<Box<dyn Network>, String> {
    match spec {
        None => Ok(Box::new(RealNetwork::probe(store))),
        Some("none") => Ok(Box::new(NoNetwork)),
        Some(other) => match other.strip_prefix("fake:") {
            Some(file) => Ok(Box::new(FakeNetwork::read(Path::new(file))?)),
            None => Err(format!("--network {other:?}: use none or fake:<file.toml>")),
        },
    }
}

fn catalogue_of(manifests: &[String]) -> Result<Catalogue, String> {
    check::catalogue_of(manifests)
}

/// Tells each job of the plan which crates over the cap its cargo commands compile.
fn set_over_cap(jobs: &mut [PlanJob], workflow: &Workflow, lanes: &LaneModel) {
    for planned in jobs {
        // the cells of a matrix are `id`, `id #2`, ...
        let base = planned.id.split(" #").next().unwrap_or(&planned.id);
        if let Some(job) = workflow.jobs.iter().find(|j| j.id == base) {
            let commands: Vec<crate::shell::Command> = inventory::job_commands(job).into_iter().flat_map(|(_, c)| c).collect();
            planned.over_cap = lanes.over_cap(&commands);
            planned.peak_mb = lanes.largest_mb(&commands);
        }
    }
}

/// The plan of one workflow.
fn plan_workflow(
    path: &Path,
    options: &Arguments,
    catalogue: &Catalogue,
    costs: &Costs,
    network: &dyn Network,
) -> Result<(Plan, bool), String> {
    let event = Event::from_args(options.event.as_deref(), &options.inputs)?;
    let workflow_options = workflow::options_with(path, event.as_ref());
    let mut workflow = workflow::read_file(path, &workflow_options)?;
    if options.called {
        workflow.include_called(&workflow_options);
    }
    let report = check::check_here(&workflow, catalogue, workflow_options.root.as_deref());
    let (mut jobs, dropped) = jobs_and_drops(&workflow, &report, catalogue, costs, options.assume);
    let lanes = lanes_of(options)?;
    if let Some(lanes) = &lanes {
        set_over_cap(&mut jobs, &workflow, lanes);
    }
    let used: BTreeSet<&str> = jobs.iter().filter_map(|j| j.cost.as_ref().map(|h| h.name.as_str())).collect();
    let unused_costs = costs.names().filter(|name| !used.contains(name.as_str())).count();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let reused_costs = jobs
        .iter()
        .filter_map(|j| j.cost.as_ref().map(|h| h.name.as_str()))
        .filter(|name| !seen.insert(name))
        .count();
    let model = Model {
        job_cores: options.job_cores.unwrap_or(JOB_CORES),
        share_setup: options.share_setup,
        prefetch: options.prefetch,
        skip_unrunnable: options.skip_unrunnable,
        busy: network.busy(),
        lanes,
        fifo: options.fifo,
        tie: Tie::ByName,
    };
    let connected = network.connected();
    let nodes = if connected { network.reports() } else { vec![local_report()] };
    let mut plan = schedule(jobs, nodes, &network.pools(), &model, costs);
    plan.dropped = dropped;
    plan.unused_costs = unused_costs;
    plan.reused_costs = reused_costs;
    plan.skipped = report.skipped.len();
    plan.run = crate::event::describe(&workflow.facts).unwrap_or_default();
    Ok((plan, connected))
}

/// A command of a person: `azci plan -- 'cargo test -p azul-layout'`.
fn plan_command(options: &Arguments, command: &str, catalogue: &Catalogue, costs: &Costs, network: &dyn Network) -> Result<u8, String> {
    let connected = network.connected();
    let nodes = if connected { network.reports() } else { vec![local_report()] };
    let commands = crate::shell::commands(command, crate::shell::Shell::Bash);
    let lanes = lanes_of(options)?;
    let hit = match &options.like {
        Some(name) => costs.find(name).into_iter().next().ok_or_else(|| format!("the cost model has no job {name:?}"))?,
        None => Hit {
            name: command.to_string(),
            seconds: options.seconds.unwrap_or(0),
            parts: Parts::default(),
            partial: false,
            steps: BTreeMap::new(),
        },
    };
    let known = options.like.is_some() || options.seconds.is_some();
    let job = PlanJob {
        name: hit.name.clone(),
        rank: hit.seconds,
        seconds: hit.seconds,
        cost: Some(hit),
        over_cap: lanes.as_ref().map(|l| l.over_cap(&commands)).unwrap_or_default(),
        peak_mb: lanes.as_ref().map_or(0, |l| l.largest_mb(&commands)),
        ..PlanJob::of_command(command, catalogue)
    };
    let blocked = &job.blocked;
    let model = Model { job_cores: options.job_cores.unwrap_or(JOB_CORES), lanes, ..Model::default() };
    let scheduler = Scheduler::new(&nodes, &model, costs);
    let view = View::of(&nodes, costs);
    let mut out = String::new();
    let runnable = blocked.is_empty() && nodes.iter().any(|n| scheduler.why_not(&job, n).is_none());
    if !connected {
        let _ = writeln!(out, "not connected to a remote network: the job can only run on this machine");
    }
    let _ = writeln!(
        out,
        "view {} ({} node{}, newest report {} old)   runnable: {}",
        view.id,
        view.nodes,
        if view.nodes == 1 { "" } else { "s" },
        view.newest,
        if runnable { "yes" } else { "no" }
    );
    if !runnable {
        let _ = writeln!(out, "\nnot runnable here, because:");
        for line in blocked {
            let _ = writeln!(out, "  {line}");
        }
        for node in &nodes {
            if let Some(why) = scheduler.why_not(&job, node) {
                let _ = writeln!(out, "  {}: {why}", node.name);
            }
        }
        crate::say(out.trim_end());
        return Ok(3);
    }
    let candidates = scheduler.candidates(&job, 0);
    let worst_tool = candidates.iter().map(|t| t.tool_s).max().unwrap_or(0);
    let shown = if options.all { candidates.len() } else { candidates.len().min(8) };
    let _ = writeln!(out);
    let name_w = candidates.iter().take(shown).map(|t| nodes[t.node].name.chars().count()).max().unwrap_or(0).max(12);
    for (rank, terms) in candidates.iter().take(shown).enumerate() {
        let node = &nodes[terms.node];
        let free = if terms.queue_s == 0 { "free now".to_string() } else { format!("free in {}", duration(terms.queue_s)) };
        let eta = if known { format!("eta {}", duration(terms.eta)) } else { format!("ready in {}", duration(terms.eta - terms.run_s)) };
        let _ = writeln!(
            out,
            "{:>2}  {:<name_w$} {:<14} warm {:>3}%   saves {}   {}",
            rank + 1,
            node.name,
            free,
            terms.warm_pct,
            duration(worst_tool.saturating_sub(terms.tool_s)),
            eta
        );
    }
    if candidates.len() > shown {
        let _ = writeln!(out, "... and {} more nodes (--all lists them)", candidates.len() - shown);
    }
    if let Some((node, why)) = choose(&nodes, &candidates, model.tie) {
        let _ = writeln!(out, "\n{} wins: {why}.", nodes[node].name);
        if nodes[node].owner_active {
            let _ = writeln!(out, "the owner is at the keyboard, so {} will ask first.", nodes[node].name);
        }
    }
    if options.explain {
        let _ = writeln!(out, "\nthe terms, in seconds, for each node:");
        for terms in &candidates {
            let _ = writeln!(
                out,
                "  {:<12} wait {} setup {} fetch {} tools {} run {} back {}  = {}",
                nodes[terms.node].name,
                terms.queue_s,
                terms.setup_s,
                terms.fetch_s,
                terms.tool_s,
                terms.run_s,
                terms.return_s,
                terms.eta
            );
        }
    }
    crate::say(out.trim_end());
    Ok(0)
}

/// Whether these arguments are ones of `azci plan`, read by its own parser; nothing is run.
#[cfg(test)]
pub fn accepts(args: &[String]) -> Result<(), String> {
    parse(args).map(|_| ())
}

/// `azci plan [file.yml ...] [--network none|fake:<file>] [--costs file] [--savings file]
/// [--manifest tools.json] [--job-cores N] [--model share-setup,prefetch] [--skip-unrunnable]
/// [--assume-runnable] [--no-called] [--explain] [--json] [--summary] [--all]`, and
/// `azci plan [--like <job>|--seconds N] -- '<command>'`.
pub fn command(store: &Store, args: &[String]) -> Result<u8, String> {
    let options = parse(args)?;
    let network = network_of(store, options.network.as_deref())?;
    let catalogue = catalogue_of(&options.manifests)?;
    let mut costs = match &options.costs {
        Some(file) => Costs::read(Path::new(file))?,
        None => Costs::default(),
    };
    if let Some(file) = &options.savings {
        costs = costs.with_savings(&Costs::read(Path::new(file))?);
    }
    if let Some(command) = &options.command {
        return plan_command(&options, command, &catalogue, &costs, network.as_ref());
    }
    let files: Vec<std::path::PathBuf> = if options.files.is_empty() {
        let root = check::repo_root().ok_or("no .github/workflows here; name a workflow file")?;
        workflow::find(&root)
    } else {
        options.files.iter().map(std::path::PathBuf::from).collect()
    };
    if files.is_empty() {
        return Err("no workflow files".to_string());
    }
    let (mut code, mut documents) = (0u8, Vec::new());
    for file in &files {
        let (plan, connected) = plan_workflow(file, &options, &catalogue, &costs, network.as_ref())?;
        if !plan.unrunnable.is_empty() {
            code = 3;
        }
        let limit = if options.all { usize::MAX } else { 12 };
        let view = View::of(&plan.nodes, &costs);
        if options.json {
            documents.push(plan.json());
            continue;
        }
        if options.summary {
            crate::say(&plan.summary());
            continue;
        }
        let mut text = if connected {
            plan.text(&view, limit)
        } else {
            plan.text_local(&view, &CacheView::of(store, &plan))
        };
        if options.explain {
            text.push_str("\n\n");
            text.push_str(&plan.explain(if options.all { usize::MAX } else { 40 }));
        }
        if options.steps {
            text.push_str("\n\n");
            text.push_str(&plan.steps_text(limit));
        }
        let silent = network.silent();
        if !silent.is_empty() {
            text.push_str(&format!("\nno answer from {}", silent.join(", ")));
        }
        crate::say(&text);
    }
    if options.json {
        let document = if documents.len() == 1 { documents.remove(0) } else { Json::Array(documents) };
        crate::say(&serde_json::to_string_pretty(&document).map_err(|e| e.to_string())?);
    }
    Ok(code)
}

#[cfg(test)]
#[path = "plan_test.rs"]
mod tests;
