//! The two lanes of a step: wasm and native.
//!
//! A step of a job runs in a Wasmer instance by default. The compiler there takes longer than the native one, and an
//! instance holds at most a fixed number of mebibytes. A crate whose compile needs more than that leaves the wasm lane. Its
//! step runs natively, on a node that holds enough memory, allows native steps and has the lockdown.
//!
//! The numbers are data, not code (`analysis/lanes.toml`, or a file given to `azci plan --lanes`): the ratio of the speed of
//! the two lanes, the memory of a wasm compiler process, the cap of an instance, the memory of a node for the native lane, the
//! share of the compile seconds that a cache hit takes away, and a table of the crates that take more than 1 GiB to compile
//! (peak and seconds on the native compiler, by what the step does). The planner prices a job from its crates: what a crate over
//! the cap takes natively is priced as it was measured, the rest of the compile steps of the job takes the speed ratio
//! longer. Shell, git and setup steps stay at 1.0.
//!
//! A wasm rustc process holds the heap of the native one (the ratio is 1.0, measured), and besides it a private part of its own
//! (`wasm_private_mb`). The compiled compiler module is shared by all processes of a node (`wasm_shared_mb`, once). The jobs
//! that run at the same time on a node must fit in its memory.
//!
//! ```toml
//! format = 1
//! [model]
//! wasm_speed_ratio = 3.4      # the wasm compiler takes this many times the native time
//! wasm_heap_ratio = 1.0       # its heap against the native one
//! wasm_private_mb = 670       # per wasm rustc process, besides the heap
//! wasm_shared_mb = 530        # once for a node: the compiled compiler
//! memory_cap_mb = 4096        # what a wasm instance holds (the heap)
//! native_memory_mb = 16384    # what a node needs for the native lane
//! cache_hit_share = 0.72      # of the compile seconds, taken away by a hit of the compile cache (0 = off)
//! typical_rustc_mb = 139      # heap of the median, the 90th and the 99th percentile call of rustc
//! p90_rustc_mb = 257
//! p99_rustc_mb = 902
//! [packages]                  # the crates over 1 GiB that `cargo ... -p <package>` compiles; `workspace` is a command without -p
//! azul-layout = ["azul_core", "azul_layout"]
//! [[crate]]
//! name = "azul_layout"
//! build = [5346, 264]         # [peak MiB, seconds]: optimised build (release, prod-release, e2e-dll)
//! dev = [4270, 73]            # debug build
//! check = [2447, 23]          # cargo check, clippy, doc
//! test = [7828, 130]          # cargo test
//! ```

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use crate::{cache_meta, inventory, shell::Command, workaround::profile_of};

/// A lanes file larger than this is not read.
const LARGEST_FILE: u64 = 1 << 20;
/// More crates than this in one file are refused.
const MOST_CRATES: usize = 2_000;
/// The ratios of a file are kept between these (thousandths): a typing mistake does not make a plan of nonsense.
const RATIO_RANGE: (u64, u64) = (100, 100_000);

/// The classes of what a step does with a crate, as the table says them.
pub static CLASSES: [&str; 4] = ["build", "dev", "check", "test"];

/// The entry of `[packages]` for a command without `-p`.
const WORKSPACE: &str = "workspace";

/// The numbers that ship with AzCI.
static BUILT_IN: &str = include_str!("../analysis/lanes.toml");

/// What the compile of one crate took, natively: peak mebibytes and seconds, by class.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CrateRow {
    pub classes: BTreeMap<String, (u64, u64)>,
}

/// Why a step may run natively and not in a guest. The list is closed: a step without a reason of it runs in a guest, and a
/// step that fails there with no reason to name is "unknown, needs a look" until someone has looked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Reason {
    /// A library that does not build or run in WASM: named with the run that showed it.
    WasmLibFails,
    /// A graphics test that is not lifted or emulated yet.
    Graphics,
    /// The SDK of Apple or Windows.
    OsSdk,
    /// A crate over the 4 GiB of a wasm instance.
    Memory,
    /// A feature of the kernel (a service, a container).
    Kernel,
}

impl Reason {
    pub const ALL: [Reason; 5] = [Reason::WasmLibFails, Reason::Graphics, Reason::OsSdk, Reason::Memory, Reason::Kernel];

    pub fn name(self) -> &'static str {
        match self {
            Reason::WasmLibFails => "wasm-lib-fails",
            Reason::Graphics => "graphics",
            Reason::OsSdk => "os-sdk",
            Reason::Memory => "memory",
            Reason::Kernel => "kernel",
        }
    }

    pub fn parse(text: &str) -> Option<Reason> {
        Reason::ALL.into_iter().find(|r| r.name() == text.trim())
    }

    pub fn list() -> String {
        Reason::ALL.iter().map(|r| r.name()).collect::<Vec<_>>().join(", ")
    }
}

/// A crate whose compile is over the cap of a wasm step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OverCap {
    pub name: String,
    pub class: String,
    /// The peak in the wasm lane: the native one times the memory ratio.
    pub peak_mb: u64,
    /// The native seconds of its compile.
    pub seconds: u64,
}

#[derive(Clone, Debug)]
pub struct LaneModel {
    /// Thousandths: 3400 is 3.4 times the native time.
    pub speed_milli: u64,
    /// The heap of a wasm compiler against the native one, thousandths.
    pub heap_milli: u64,
    /// Per wasm rustc process, besides the heap.
    pub private_mb: u64,
    /// Once for a node: the compiled compiler that its processes share.
    pub shared_mb: u64,
    pub cap_mb: u64,
    pub native_memory_mb: u64,
    /// The share of the compile seconds that a hit takes away, thousandths.
    pub cache_milli: u64,
    /// The cache also takes its share from the nodes of the native lane (hosted runners): both sides cached alike.
    pub cache_native: bool,
    /// The heap of the median, the 90th and the 99th percentile call of rustc, native.
    pub typical_mb: u64,
    pub p90_mb: u64,
    pub p99_mb: u64,
    /// `false`: a step over the cap cannot run.
    pub native_lane: bool,
    /// Why this model has a native lane at all (`native_lane_reason` of `[model]`).
    pub native_reason: Reason,
    pub source: String,
    crates: BTreeMap<String, CrateRow>,
    packages: BTreeMap<String, Vec<String>>,
}

fn milli(value: f64, what: &str, label: &str) -> Result<u64, String> {
    if !value.is_finite() {
        return Err(format!("{label}: {what} is not a number"));
    }
    let milli = (value * 1000.0).round();
    if milli < RATIO_RANGE.0 as f64 || milli > RATIO_RANGE.1 as f64 {
        return Err(format!("{label}: {what} is {value}, it is between 0.1 and 100"));
    }
    Ok(milli as u64)
}

/// A share between 0 and 1, in thousandths.
fn share_milli(value: f64, what: &str, label: &str) -> Result<u64, String> {
    if !value.is_finite() || !(0.0..=1.0).contains(&value) {
        return Err(format!("{label}: {what} is {value}, it is between 0 and 1"));
    }
    Ok((value * 1000.0).round() as u64)
}

fn number(value: &toml::Value) -> Option<f64> {
    value.as_float().or_else(|| value.as_integer().map(|n| n as f64))
}

fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 100 && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

impl LaneModel {
    pub fn built_in() -> LaneModel {
        LaneModel::parse(BUILT_IN, "the built-in lanes").expect("the built-in lanes file is valid")
    }

    /// The built-in numbers for a job of the repository at `root`. A command without `-p` compiles the crates of that repository, and the table
    /// knows only the ones that were measured: of the entry `workspace` it keeps what the packages of the repository compile, by its Cargo.lock.
    /// Of the others nothing is said, the job tries them: nobody has measured them, or they come from elsewhere, where a project may take only a
    /// small part of them (its features).
    pub fn of_repository(root: &Path) -> LaneModel {
        let mut model = LaneModel::built_in();
        let own = cache_meta::read_lock(root).map(|text| cache_meta::own_packages(&text)).unwrap_or_default();
        let listed = model.packages.iter().filter(|(package, _)| *package != WORKSPACE && own.contains(*package)).flat_map(|(_, crates)| crates.iter().cloned());
        let compiled: BTreeSet<String> = listed.chain(own.iter().map(|package| package.replace('-', "_"))).collect();
        if let Some(all) = model.packages.get_mut(WORKSPACE) {
            all.retain(|name| compiled.contains(name));
        }
        model
    }

    pub fn parse(text: &str, label: &str) -> Result<LaneModel, String> {
        if text.len() as u64 > LARGEST_FILE {
            return Err(format!("{label}: larger than {} MiB", LARGEST_FILE >> 20));
        }
        let table: toml::Table = text.parse().map_err(|e| format!("{label}: {e}"))?;
        match table.get("format").and_then(|v| v.as_integer()) {
            Some(1) => {}
            other => return Err(format!("{label}: format is {other:?}, this AzCI reads format 1")),
        }
        let model = table.get("model").and_then(|v| v.as_table()).ok_or_else(|| format!("{label}: there is no [model]"))?;
        let ratio = |key: &str| -> Result<u64, String> {
            let value = model.get(key).and_then(number).ok_or_else(|| format!("{label}: model.{key} is missing"))?;
            milli(value, &format!("model.{key}"), label)
        };
        let mebibytes = |key: &str| -> Result<u64, String> {
            let value = model.get(key).and_then(|v| v.as_integer()).ok_or_else(|| format!("{label}: model.{key} is missing"))?;
            u64::try_from(value).ok().filter(|v| (64..=(16 << 20)).contains(v)).ok_or_else(|| format!("{label}: model.{key} is {value}, it is a number of mebibytes"))
        };
        // a part of a process may be small, or 0
        let part = |key: &str| -> Result<u64, String> {
            let value = model.get(key).and_then(|v| v.as_integer()).ok_or_else(|| format!("{label}: model.{key} is missing"))?;
            u64::try_from(value).ok().filter(|v| *v <= (16 << 20)).ok_or_else(|| format!("{label}: model.{key} is {value}, it is a number of mebibytes"))
        };
        let cache = match model.get("cache_hit_share") {
            None => 0,
            Some(value) => share_milli(number(value).ok_or_else(|| format!("{label}: model.cache_hit_share is not a number"))?, "model.cache_hit_share", label)?,
        };
        let mut out = LaneModel {
            speed_milli: ratio("wasm_speed_ratio")?,
            heap_milli: ratio("wasm_heap_ratio")?,
            private_mb: part("wasm_private_mb")?,
            shared_mb: part("wasm_shared_mb")?,
            cap_mb: mebibytes("memory_cap_mb")?,
            native_memory_mb: mebibytes("native_memory_mb")?,
            cache_milli: cache,
            typical_mb: mebibytes("typical_rustc_mb")?,
            p90_mb: mebibytes("p90_rustc_mb")?,
            p99_mb: mebibytes("p99_rustc_mb")?,
            native_lane: true,
            native_reason: match model.get("native_lane_reason") {
                None => Reason::Memory,
                Some(value) => value.as_str().and_then(Reason::parse).ok_or_else(|| format!("{label}: model.native_lane_reason is not one of {}", Reason::list()))?,
            },
            cache_native: false,
            source: model.get("source").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            crates: BTreeMap::new(),
            packages: BTreeMap::new(),
        };
        let crates = table.get("crate").and_then(|v| v.as_array()).map_or(&[][..], Vec::as_slice);
        if crates.len() > MOST_CRATES {
            return Err(format!("{label}: more than {MOST_CRATES} crates"));
        }
        for (index, item) in crates.iter().enumerate() {
            let item = item.as_table().ok_or_else(|| format!("{label}: crate {} is not a table", index + 1))?;
            let name = item.get("name").and_then(|v| v.as_str()).filter(|n| valid_name(n)).ok_or_else(|| format!("{label}: crate {} has no valid name", index + 1))?;
            let mut row = CrateRow::default();
            for class in CLASSES {
                let Some(value) = item.get(class) else { continue };
                let pair: Option<Vec<u64>> = value.as_array().and_then(|a| a.iter().map(|n| n.as_integer().and_then(|n| u64::try_from(n).ok())).collect());
                match pair.as_deref() {
                    Some([peak, seconds]) => {
                        row.classes.insert(class.to_string(), (*peak, *seconds));
                    }
                    _ => return Err(format!("{label}: {name}.{class} is not [peak MiB, seconds]")),
                }
            }
            if out.crates.insert(name.to_string(), row).is_some() {
                return Err(format!("{label}: the crate {name} is listed twice"));
            }
        }
        if let Some(packages) = table.get("packages").and_then(|v| v.as_table()) {
            for (name, list) in packages {
                let list = list.as_array().ok_or_else(|| format!("{label}: packages.{name} is not a list of crates"))?;
                let names: Option<Vec<String>> = list.iter().map(|v| v.as_str().map(str::to_string)).collect();
                let names = names.ok_or_else(|| format!("{label}: packages.{name} is not a list of crates"))?;
                if let Some(unknown) = names.iter().find(|n| !out.crates.contains_key(*n)) {
                    return Err(format!("{label}: packages.{name} names {unknown}, which has no [[crate]]"));
                }
                out.packages.insert(name.clone(), names);
            }
        }
        Ok(out)
    }

    pub fn read(path: &Path) -> Result<LaneModel, String> {
        let name = path.display().to_string();
        let text = crate::fsio::read_text_capped(path, LARGEST_FILE)?;
        let label = path.file_name().map_or(name.clone(), |n| n.to_string_lossy().into_owned());
        LaneModel::parse(&text, &label)
    }

    /// The numbers of the command line over the ones of the file.
    pub fn with_ratios(mut self, speed: Option<f64>, heap: Option<f64>) -> Result<LaneModel, String> {
        if let Some(speed) = speed {
            self.speed_milli = milli(speed, "the speed ratio", "--wasm-speed-ratio")?;
        }
        if let Some(heap) = heap {
            self.heap_milli = milli(heap, "the heap ratio", "--wasm-heap-ratio")?;
        }
        Ok(self)
    }

    /// The share of the compile seconds that a hit of the cache takes away, from the command line.
    pub fn with_cache(mut self, share: Option<f64>) -> Result<LaneModel, String> {
        if let Some(share) = share {
            self.cache_milli = share_milli(share, "the cache hit share", "--cache-hit-share")?;
        }
        Ok(self)
    }

    /// With `--cache-both`: the nodes of the native lane take the cache hit share as well.
    pub fn with_cache_native(mut self, on: bool) -> LaneModel {
        self.cache_native = on;
        self
    }

    pub fn ratio_text(milli: u64) -> String {
        let text = format!("{}.{:03}", milli / 1000, milli % 1000);
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    }

    /// What a cargo command does with its crates, as the table says it.
    pub fn class_of(args: &[String]) -> &'static str {
        let command = Command { program: "cargo".to_string(), kind: crate::shell::Kind::Program, args: args.to_vec(), env: Vec::new(), wrappers: Vec::new() };
        match inventory::cargo_subcommand(&command) {
            Some("check" | "clippy" | "doc" | "fix") => "check",
            Some("test") => "test",
            _ => match profile_of(args).as_str() {
                "dev" => "dev",
                _ => "build",
            },
        }
    }

    /// The crates of the table that a cargo command compiles: by `-p`, or the workspace without it. `true`: the crate is one
    /// the command names itself (for `cargo test` its test target is built, the others are built as they are).
    pub fn crates_of(&self, args: &[String]) -> Vec<(String, bool)> {
        let mut packages: Vec<String> = Vec::new();
        let mut workspace = false;
        let mut at = 0;
        while at < args.len() {
            let arg = crate::shell::unquote(&args[at]);
            if arg == "--" {
                break;
            }
            if arg == "-p" || arg == "--package" {
                if let Some(value) = args.get(at + 1) {
                    packages.push(crate::shell::unquote(value).to_string());
                }
                at += 1;
            } else if let Some(value) = arg.strip_prefix("--package=") {
                packages.push(value.to_string());
            } else if arg == "--workspace" || arg == "--all" {
                workspace = true;
            }
            at += 1;
        }
        if workspace || packages.is_empty() {
            packages = vec![WORKSPACE.to_string()];
        }
        let mut crates: Vec<(String, bool)> = Vec::new();
        for package in packages {
            // a package that is no entry is a crate of its own name, with `-` as `_`
            let own = package.replace('-', "_");
            let listed = self.packages.get(&package).cloned().unwrap_or_else(|| vec![own.clone()]);
            for name in listed {
                let primary = name == own || package == WORKSPACE;
                if !self.crates.contains_key(&name) {
                    continue;
                }
                match crates.iter_mut().find(|(n, _)| *n == name) {
                    Some(found) => found.1 |= primary,
                    None => crates.push((name, primary)),
                }
            }
        }
        crates
    }

    /// The crates of the table that the cargo commands of a job compile, each once for each class: the heap in the wasm
    /// lane (the native peak times the heap ratio) and the native seconds.
    pub fn crates_in(&self, commands: &[Command]) -> Vec<OverCap> {
        let mut found: Vec<OverCap> = Vec::new();
        for command in commands.iter().filter(|c| inventory::is_cargo(c)) {
            if !inventory::cargo_subcommand(command).is_some_and(|s| inventory::COMPILES.contains(&s) || s == "install") {
                continue;
            }
            let class = LaneModel::class_of(&command.args);
            for (name, primary) in self.crates_of(&command.args) {
                // `cargo test -p x`: the test target of x, and x and its dependencies as a debug build
                let classes: &[&str] = match (class, primary) {
                    ("test", true) => &["test", "dev"],
                    ("test", false) => &["dev"],
                    ("build", _) => &["build"],
                    ("dev", _) => &["dev"],
                    _ => &["check"],
                };
                for &class in classes {
                    let Some(&(peak, seconds)) = self.crates.get(&name).and_then(|row| row.classes.get(class)) else { continue };
                    let peak_mb = peak * self.heap_milli / 1000;
                    if !found.iter().any(|f| f.name == name && f.class == class) {
                        found.push(OverCap { name: name.clone(), class: class.to_string(), peak_mb, seconds });
                    }
                }
            }
        }
        found
    }

    /// The crates over the cap that the cargo commands of a job compile.
    pub fn over_cap(&self, commands: &[Command]) -> Vec<OverCap> {
        self.crates_in(commands).into_iter().filter(|c| c.peak_mb > self.cap_mb).collect()
    }

    /// The largest heap of a crate of the table in the cargo commands of a job: what its biggest rustc needs.
    pub fn largest_mb(&self, commands: &[Command]) -> u64 {
        self.crates_in(commands).iter().map(|c| c.peak_mb).max().unwrap_or(0)
    }

    /// How many wasm rustc processes of this heap (native MiB) run at the same time on a node of `node_mb`: the shared part is
    /// there once, the rest for each process.
    pub fn rustc_fit(&self, node_mb: u64, native_heap_mb: u64) -> u64 {
        let each = native_heap_mb * self.heap_milli / 1000 + self.private_mb;
        node_mb.saturating_sub(self.shared_mb) / each.max(1)
    }

    /// What one job holds on a wasm node while it runs: `parallel` rustc processes of the typical heap, one of them as big as
    /// the largest crate it compiles. The shared part is counted once for the node, not here.
    pub fn job_memory_mb(&self, largest_native_mb: u64, parallel: u32) -> u64 {
        let typical = self.typical_mb * self.heap_milli / 1000 + self.private_mb;
        let biggest = largest_native_mb.max(self.typical_mb) * self.heap_milli / 1000 + self.private_mb;
        u64::from(parallel.saturating_sub(1)) * typical + biggest
    }

    /// What a node of this memory holds, in words.
    pub fn fit_text(&self, node_mb: u64) -> String {
        let heaviest = self.crates.values().flat_map(|row| row.classes.values()).map(|(peak, _)| *peak).max().unwrap_or(0);
        format!(
            "{} GiB: {} rustc of {} MiB (median), {} of {} MiB (90th), {} of {} MiB (99th), {} of {} MiB (the largest crate)",
            node_mb >> 10,
            self.rustc_fit(node_mb, self.typical_mb),
            self.typical_mb,
            self.rustc_fit(node_mb, self.p90_mb),
            self.p90_mb,
            self.rustc_fit(node_mb, self.p99_mb),
            self.p99_mb,
            self.rustc_fit(node_mb, heaviest),
            heaviest
        )
    }

    /// Native seconds of a part that runs in the wasm lane, as that lane takes them.
    pub fn wasm_seconds(&self, native_seconds: u64) -> u64 {
        let seconds = (u128::from(native_seconds) * u128::from(self.speed_milli)).div_ceil(1000);
        u64::try_from(seconds).unwrap_or(u64::MAX)
    }

    /// One line for the plan.
    pub fn line(&self) -> String {
        format!(
            "lanes: the wasm lane takes {} times the native time and {} times its heap plus {} MiB for each process and {} MiB for the node; a wasm step holds {} MiB of heap; the native lane (a node with {} MiB, native steps allowed, the lockdown) is {}; the cache takes {} percent of the compile seconds{}",
            LaneModel::ratio_text(self.speed_milli),
            LaneModel::ratio_text(self.heap_milli),
            self.private_mb,
            self.shared_mb,
            self.cap_mb,
            self.native_memory_mb,
            if self.native_lane { "on" } else { "off" },
            LaneModel::ratio_text(self.cache_milli * 100),
            if self.cache_native { " on every node, hosted runners too" } else { " on the nodes of the wasm lane" }
        ) + &format!("; the native lane is for one reason: {}", self.native_reason.name())
    }
}

#[cfg(test)]
#[path = "lanes_test.rs"]
mod tests;
