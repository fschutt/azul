//! What this machine may do as a runner: the rule that its owner signed for it (`mesh/net/rights.rs`), and the one place that holds a job
//! against it.
//!
//! The rule only narrows. A job runs when the settings allow it, and what a job opens (a secret, a host) is open when `azci.json` asks for it,
//! the person at the machine approved it and the settings allow it. No setting opens what one of the others keeps closed.
//!
//! A machine in no network has no rule. A machine of a network without settings of its own has the [`Rule::default`].
//!
//! The kinds of work are judged by the commands of a job (`step_class.rs`). What cannot be judged counts as a build and as a test, so a machine
//! that takes only one of them does not take it. Every no is a [`Refusal`] (`refusal.rs`).

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, HashSet},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use serde_json::Value;

use crate::{
    ci_ask,
    refusal::{Fault, Refusal, Work},
    shell::{self, Kind, Shell},
    step_class::{self, Class, Context, InScript, JobClass, Judgement, PathState},
    workflow::{What, Workflow},
};

/// From here on a machine takes heavy runs of others when nobody decided: 4 processors and 8 GB. A machine that is sold with 8 GB tells less.
pub const HEAVY_CORES: u32 = 4;
pub const HEAVY_MEMORY_GB: u64 = 8;
const HEAVY_MEMORY_MB: u64 = 7_000;
/// A label of a workflow job that names this many processors asks for a large machine.
const LARGE_CORES: u32 = 8;

/// What the owner of the network decided for one machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    pub builds: bool,
    pub tests: bool,
    /// `None`: the size of the machine decides, for jobs that come from another machine.
    pub heavy: Option<bool>,
    pub compute: bool,
    /// Confidential compute only while nothing else runs here.
    pub compute_idle: bool,
    /// The names of the secrets that a job here may have. `None`: `azci.json` and the approval on the machine decide.
    pub secrets: Option<BTreeSet<String>>,
    /// The ids of the machines and agents that may send jobs here. `None`: every member of the network.
    pub senders: Option<BTreeSet<String>>,
}

impl Default for Rule {
    fn default() -> Rule {
        Rule { builds: true, tests: true, heavy: None, compute: false, compute_idle: true, secrets: None, senders: None }
    }
}

/// How large a machine is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    pub cores: u32,
    pub memory_mb: u64,
}

impl Size {
    pub fn here() -> Size {
        let cores = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
        Size { cores: u32::try_from(cores).unwrap_or(u32::MAX), memory_mb: crate::plan::memory_mb() }
    }

    /// Whether a machine of this size takes heavy runs when nobody decided.
    pub fn takes_heavy(self) -> bool {
        self.cores >= HEAVY_CORES && self.memory_mb >= HEAVY_MEMORY_MB
    }
}

/// Who asks for a job.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin<'a> {
    /// This machine itself: a person or a program at it, and the watcher of a repository.
    Here,
    /// Another machine over ssh. Its login is known, no key of the network.
    Ssh,
    /// The member of the network with this id: its key signed the job.
    Member(&'a str),
}

/// What a caller of `runner::prepare` says about the job.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asked<'a> {
    /// The job is asked for by this one and judged now.
    By(Origin<'a>),
    /// A step of a job that was judged as a whole.
    Judged,
    /// The job runs on another machine, which judges it. This is its folder here.
    Elsewhere,
}

/// Whether a job is a heavy run: an optimized build, a build or a test of every package, an emulator, an image.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Weight {
    #[default]
    Light,
    /// This command starts what its words do not tell.
    Unclear(String),
    /// This command is one.
    Heavy(String),
}

impl Weight {
    /// The one that says more against the job.
    fn or(self, other: Weight) -> Weight {
        match (&self, &other) {
            (Weight::Heavy(_), _) | (_, Weight::Light) => self,
            (_, Weight::Heavy(_)) | (Weight::Light, Weight::Unclear(_)) => other,
            (Weight::Unclear(_), Weight::Unclear(_)) => self,
        }
    }
}

/// What a job is: for each kind the command that makes it one, or none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Kinds {
    pub builds: Option<String>,
    pub tests: Option<String>,
    pub weight: Weight,
    pub compute: Option<String>,
}

/// What the person at a machine says to native jobs of other machines: the owner of the network and this person both say yes, or none runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum OfMembers {
    Taken,
    /// Nobody said yes, or somebody took it back.
    NotTaken,
}

/// Whether a machine takes native jobs of other machines, as it says itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum NativeJobs {
    Taken,
    /// The settings of the network do not switch them on.
    OffInNetwork,
    /// They are on in the network, and the person at the machine did not say yes.
    OffHere,
}

impl NativeJobs {
    pub fn of(in_network: bool, here: OfMembers) -> NativeJobs {
        match (in_network, here) {
            (false, _) => NativeJobs::OffInNetwork,
            (true, OfMembers::NotTaken) => NativeJobs::OffHere,
            (true, OfMembers::Taken) => NativeJobs::Taken,
        }
    }

    pub fn tag(self) -> &'static str {
        match self {
            NativeJobs::Taken => "taken",
            NativeJobs::OffInNetwork => "off-in-network",
            NativeJobs::OffHere => "off-here",
        }
    }

    pub fn of_tag(tag: &str) -> Option<NativeJobs> {
        [NativeJobs::Taken, NativeJobs::OffInNetwork, NativeJobs::OffHere].into_iter().find(|jobs| jobs.tag() == tag)
    }

    /// The line of `azci check`.
    pub fn text(self) -> &'static str {
        match self {
            NativeJobs::Taken => "native jobs of other machines: on",
            NativeJobs::OffInNetwork => "native jobs of other machines: off in the settings of the network",
            NativeJobs::OffHere => "native jobs of other machines: off on this machine (azci set native-from-members on)",
        }
    }
}

/// The rule of this machine as it holds now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Applied {
    pub rule: Rule,
    /// The native jobs of other machines run here. Off unless the owner of the network switched it on for this machine.
    pub native: bool,
    /// The number of the settings; 0 when the owner made none.
    pub version: u64,
    pub me: String,
    /// The machine that holds the owner key: it signs the settings, so nothing is gained by refusing it.
    pub keeper: String,
    /// The machine is an agent of the network.
    pub agent: bool,
}

impl Applied {
    /// Whether this one may send a job here at all. Asked before anything of the job is fetched.
    pub fn takes_from(&self, origin: Origin<'_>) -> Result<(), Refusal> {
        let settings = self.version;
        let own = |id: &str| id == self.me;
        match (&self.rule.senders, origin) {
            (_, Origin::Here) => Ok(()),
            (_, Origin::Member(id)) if own(id) => Ok(()),
            (_, Origin::Ssh | Origin::Member(_)) if self.agent => Err(Refusal::Agent),
            (None, Origin::Ssh | Origin::Member(_)) => Ok(()),
            (Some(senders), Origin::Member(id)) if id == self.keeper || senders.contains(id) => Ok(()),
            (Some(_), Origin::Member(_)) => Err(Refusal::Sender { settings }),
            (Some(_), Origin::Ssh) => Err(Refusal::NoKey { settings }),
        }
    }

    /// Whether a job of these kinds runs here.
    pub fn takes(&self, kinds: &Kinds, origin: Origin<'_>, size: Size) -> Result<(), Refusal> {
        self.takes_from(origin)?;
        let (rule, settings) = (&self.rule, self.version);
        if !rule.builds && !rule.tests {
            return Err(Refusal::Closed { settings });
        }
        if let Some(command) = &kinds.compute {
            return Err(match compute_hardware() {
                _ if !rule.compute => Refusal::Kind { work: Work::Compute, command: command.clone(), settings },
                Compute::Missing => Refusal::NoHardware,
                Compute::Possible => Refusal::NoConfidential,
            });
        }
        let heavy = match (rule.heavy, origin) {
            (Some(true), _) | (None, Origin::Here) => HeavyRuns::Taken,
            (Some(false), _) => HeavyRuns::Off,
            (None, Origin::Ssh | Origin::Member(_)) => HeavyRuns::by_size(size),
        };
        kinds.fit(rule.builds, rule.tests, heavy, settings)
    }

    /// Whether a native job of these kinds that `sender` sends runs here. `here`: what the person at this machine says to it.
    pub fn takes_native(&self, kinds: &Kinds, here: OfMembers, sender: &str, size: Size) -> Result<(), Refusal> {
        self.takes_from(Origin::Member(sender))?;
        match NativeJobs::of(self.native, here) {
            NativeJobs::OffInNetwork => return Err(Refusal::NativeOff { settings: self.version }),
            NativeJobs::OffHere => return Err(Refusal::NativeNotHere),
            NativeJobs::Taken => {}
        }
        self.takes(kinds, Origin::Member(sender), size)
    }

    /// Whether a job here may have the secret. The spelling counts: another one is another secret.
    pub fn may_see(&self, name: &str) -> Result<(), Refusal> {
        match &self.rule.secrets {
            Some(names) if !names.contains(name) => Err(Refusal::Secret { name: name.to_string(), settings: self.version }),
            Some(_) | None => Ok(()),
        }
    }

    /// Refuses a job by the first name of `names` that it may not have.
    pub fn may_see_all<'a>(&self, names: impl IntoIterator<Item = &'a str>) -> Result<(), Refusal> {
        names.into_iter().try_for_each(|name| self.may_see(name))
    }
}

/// What this computer knows of a machine before a secret goes to it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Standing {
    /// This computer is in no network: nobody signed a rule for any machine.
    NoNetwork,
    /// The network of this computer does not have the machine: it gets no secret, whatever the settings of the members say.
    Stranger,
    Member(Applied),
}

impl Standing {
    /// Whether a job there may have the secret.
    pub fn may_see(&self, name: &str) -> Result<(), Refusal> {
        match self {
            Standing::NoNetwork => Ok(()),
            Standing::Stranger => Err(Refusal::Stranger { name: name.to_string() }),
            Standing::Member(applied) => applied.may_see(name),
        }
    }

    /// The names that a job there may not have, each with the reason.
    pub fn denied<'a>(&self, names: impl IntoIterator<Item = &'a str>) -> Vec<(String, Refusal)> {
        names.into_iter().filter_map(|name| self.may_see(name).err().map(|why| (name.to_string(), why))).collect()
    }
}

/// The rule of this machine. `None` in no network. An error stands for settings that were there and cannot be read any more: every job is
/// refused with it until the owner sends them again.
pub fn here() -> Result<Option<Applied>, Refusal> {
    #[cfg(feature = "mesh")]
    return crate::mesh::net::rights::here();
    #[cfg(not(feature = "mesh"))]
    Ok(None)
}

/// What the person at this machine says to native jobs of other machines.
pub fn native_of_members() -> Result<OfMembers, Refusal> {
    #[cfg(feature = "mesh")]
    return crate::mesh::net::rights::native_of_members_here();
    #[cfg(not(feature = "mesh"))]
    Ok(OfMembers::NotTaken)
}

/// Whether the machine with the id `sender` is in the network of this one now.
pub fn is_member(sender: &str) -> Result<(), Refusal> {
    #[cfg(feature = "mesh")]
    return crate::mesh::net::rights::is_member(sender);
    #[cfg(not(feature = "mesh"))]
    {
        let _ = sender;
        Err(Refusal::NoMember)
    }
}

/// Whether this machine takes native jobs of other machines; `None` in no network.
pub fn native_jobs_here() -> Result<Option<NativeJobs>, Refusal> {
    Ok(match here()? {
        Some(applied) => Some(NativeJobs::of(applied.native, native_of_members()?)),
        None => None,
    })
}

/// The machine that the secrets call `runner`: this one ([`crate::secrets::HERE`]) or another one.
pub fn of_machine(runner: &str) -> Result<Standing, Refusal> {
    if runner == crate::secrets::HERE {
        return Ok(here()?.map_or(Standing::NoNetwork, Standing::Member));
    }
    #[cfg(feature = "mesh")]
    return crate::mesh::net::rights::of_named(runner);
    #[cfg(not(feature = "mesh"))]
    Ok(Standing::NoNetwork)
}

/// Holds the job with this command against the rule of this machine.
pub fn admit(asked: Asked<'_>, command: &str) -> Result<(), Refusal> {
    match asked {
        Asked::By(origin) => here()?.map_or(Ok(()), |applied| applied.takes(&kinds_of(command), origin, Size::here())),
        Asked::Judged | Asked::Elsewhere => Ok(()),
    }
}

impl Applied {
    /// Holds the job `name` of the workflow `file` against the rule. `root` is the checkout with the scripts that the job starts.
    pub fn takes_job(&self, origin: Origin<'_>, file: &Path, name: &str, root: &Path) -> Result<(), Refusal> {
        self.takes(&kinds_in_file(file, name, root).map_err(Refusal::Unjudged)?, origin, Size::here())
    }
}

/// Whether a machine takes heavy runs of others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeavyRuns {
    Taken,
    /// The owner took them away.
    Off,
    /// Nobody decided, and the machine is too small.
    Small,
}

impl HeavyRuns {
    fn by_size(size: Size) -> HeavyRuns {
        if size.takes_heavy() { HeavyRuns::Taken } else { HeavyRuns::Small }
    }

    /// What this machine says of itself.
    pub fn of(rule: &Rule, size: Size) -> HeavyRuns {
        match rule.heavy {
            Some(true) => HeavyRuns::Taken,
            Some(false) => HeavyRuns::Off,
            None => HeavyRuns::by_size(size),
        }
    }

    pub fn tag(self) -> &'static str {
        match self {
            HeavyRuns::Taken => "taken",
            HeavyRuns::Off => "off",
            HeavyRuns::Small => "small",
        }
    }

    /// `None` for a word that this azci does not know.
    pub fn of_tag(tag: &str) -> Option<HeavyRuns> {
        [HeavyRuns::Taken, HeavyRuns::Off, HeavyRuns::Small].into_iter().find(|runs| runs.tag() == tag)
    }
}

impl Kinds {
    /// Holds the kinds against the switches of the settings with the number `settings`.
    fn fit(&self, builds: bool, tests: bool, heavy: HeavyRuns, settings: u64) -> Result<(), Refusal> {
        let no = |work: Work, command: &str| Err(Refusal::Kind { work, command: command.to_string(), settings });
        if let (Some(command), false) = (&self.builds, builds) {
            return no(Work::Builds, command);
        }
        if let (Some(command), false) = (&self.tests, tests) {
            return no(Work::Tests, command);
        }
        match (&self.weight, heavy) {
            (Weight::Light, _) | (_, HeavyRuns::Taken) | (Weight::Unclear(_), HeavyRuns::Small) => Ok(()),
            (Weight::Heavy(command), HeavyRuns::Off) => no(Work::Heavy, command),
            (Weight::Unclear(command), HeavyRuns::Off) => Err(Refusal::Unclear { command: command.clone(), settings }),
            (Weight::Heavy(command), HeavyRuns::Small) => Err(Refusal::TooHeavy { command: command.clone() }),
        }
    }
}

/// What a machine said it takes, for the run that chooses one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Takes {
    /// It has not answered yet.
    #[default]
    NotAsked,
    /// It takes no job of this sender.
    None(Refusal),
    Some { builds: bool, tests: bool, heavy: HeavyRuns, native: NativeJobs, settings: u64 },
}

impl Takes {
    /// The part of a pong about the settings ([`crate::mesh::net::rights::pong_part`]).
    pub fn of(part: &Value) -> Takes {
        if !part["refuses"].is_null() {
            return Takes::None(Refusal::from_json(&part["refuses"]));
        }
        if !part["fault"].is_null() {
            return Takes::None(Fault::from_json(&part["fault"]).into());
        }
        match (part["builds"].as_bool(), part["tests"].as_bool(), part["heavy"].as_str().and_then(HeavyRuns::of_tag)) {
            (Some(builds), Some(tests), Some(heavy)) => Takes::Some { builds, tests, heavy, native: part["native"].as_str().and_then(NativeJobs::of_tag).unwrap_or(NativeJobs::OffInNetwork), settings: part["epoch"].as_u64().unwrap_or(0) },
            (_, _, _) => Takes::None(Refusal::Unknown),
        }
    }

    /// Whether it takes any job of this sender. A machine that has not answered may.
    pub fn any(&self) -> Result<(), Refusal> {
        match self {
            Takes::NotAsked => Ok(()),
            Takes::None(refusal) => Err(refusal.clone()),
            Takes::Some { builds: false, tests: false, settings, .. } => Err(Refusal::Closed { settings: *settings }),
            Takes::Some { .. } => Ok(()),
        }
    }

    /// Whether it takes native jobs of this sender. A machine that did not say so does not.
    pub fn takes_native(&self, kinds: &Kinds) -> Result<(), Refusal> {
        match self {
            Takes::NotAsked => return Err(Refusal::Unknown),
            Takes::None(refusal) => return Err(refusal.clone()),
            Takes::Some { native: NativeJobs::OffInNetwork, settings, .. } => return Err(Refusal::NativeOff { settings: *settings }),
            Takes::Some { native: NativeJobs::OffHere, .. } => return Err(Refusal::NativeNotHere),
            Takes::Some { native: NativeJobs::Taken, .. } => {}
        }
        self.takes(kinds)
    }

    pub fn takes(&self, kinds: &Kinds) -> Result<(), Refusal> {
        self.any()?;
        match (self, &kinds.compute) {
            (Takes::NotAsked | Takes::None(_), _) => Ok(()),
            (Takes::Some { .. }, Some(_)) => Err(Refusal::NoConfidential),
            (Takes::Some { builds, tests, heavy, settings, .. }, None) => kinds.fit(*builds, *tests, *heavy, *settings),
        }
    }
}

/// How long the rule of this machine is taken as it was read, while a run asks for it again and again.
const READ_AGAIN: Duration = Duration::from_secs(3);

/// The jobs of a run, each judged once, and the rule of this machine as a run asks for it.
#[derive(Default)]
pub struct Judge {
    known: RefCell<BTreeMap<(PathBuf, String), Result<Kinds, String>>>,
    rule: RefCell<Option<(Instant, Result<Option<Applied>, Refusal>)>>,
}

impl Judge {
    /// The kinds of the job `name` of the workflow `file` in the checkout `root`.
    pub fn kinds(&self, file: &Path, name: &str, root: &Path) -> Result<Kinds, Refusal> {
        let key = (file.to_path_buf(), name.to_string());
        self.known.borrow_mut().entry(key).or_insert_with(|| kinds_in_file(&root.join(file), name, root)).clone().map_err(Refusal::Unjudged)
    }

    /// Whether this machine runs the job for itself.
    pub fn here(&self, file: &Path, name: &str, root: &Path) -> Result<(), Refusal> {
        let mut rule = self.rule.borrow_mut();
        let fresh = rule.take().filter(|(read, _)| read.elapsed() < READ_AGAIN).unwrap_or_else(|| (Instant::now(), here()));
        match &rule.insert(fresh).1 {
            Ok(None) => Ok(()),
            Ok(Some(applied)) => applied.takes(&self.kinds(file, name, root)?, Origin::Here, Size::here()),
            Err(why) => Err(why.clone()),
        }
    }
}

/// Refuses the packed secrets of a job when one of them is not for this machine.
pub fn admit_secrets(packed: &[u8]) -> Result<(), Refusal> {
    if packed.is_empty() {
        return Ok(());
    }
    let Some(applied) = here()? else { return Ok(()) };
    let values = crate::secrets::unpack(packed).map_err(Refusal::Unjudged)?;
    applied.may_see_all(values.keys().map(String::as_str))
}

// ---------------------------------------------------------------------------------------------------------------
// the kinds of a job

/// Builtins of the shell that start what their words say.
static STARTS_MORE: [&str; 5] = ["source", ".", "trap", "alias", "bind"];
/// Words of `cargo` and its like that stand for an optimized or a complete build.
static HEAVY_WORDS: [&str; 5] = ["--release", "-r", "--workspace", "--all", "--profile"];
/// Verbs of `cargo` that optimize without a word for it.
static HEAVY_VERBS: [&str; 2] = ["install", "bench"];
/// Actions that build an image or a release, or start an emulator.
static HEAVY_ACTIONS: [&str; 4] = ["docker/build-push-action", "docker/bake-action", "taiki-e/upload-rust-binary-action", "reactivecircus/android-emulator-runner"];
/// Programs that start what a file of the project or an image says, or the program that their words name.
static RUNS_A_FILE: [&str; 38] = [
    "make", "gmake", "just", "task", "rake", "npm", "pnpm", "yarn", "bun", "docker", "podman", "buildah", "cmake", "ninja", "meson", "mvn", "mvnw",
    "gradle", "gradlew", "bazel", "bazelisk", "xcodebuild", "msbuild", "tox", "nox", "npx", "bundle", "uv", "xvfb-run", "xvfb-run.sh", "dbus-run-session",
    "strace", "ltrace", "valgrind", "gdb", "lldb", "perf", "hyperfine",
];
/// Verbs of `cargo` that start a program or an alias.
static CARGO_RUNS: [&str; 4] = ["run", "r", "xtask", "script"];
/// Shells whose first word is the script that they run.
static SHELLS: [&str; 6] = ["bash", "sh", "dash", "zsh", "source", "."];
/// How far scripts that start scripts are followed.
const MOST_DEPTH: usize = 4;
/// Words of `runs-on` that ask for a large machine.
static HEAVY_LABELS: [&str; 6] = ["heavy", "large", "xlarge", "2xlarge", "4xlarge", "gpu"];
/// Words of `runs-on` that ask for confidential compute.
static COMPUTE_LABELS: [&str; 2] = ["confidential", "confidential-compute"];

impl Kinds {
    fn note(&mut self, builds: bool, tests: bool, why: &str) {
        let why = crate::textfmt::one_line(why, 160);
        if builds && self.builds.is_none() {
            self.builds = Some(why.clone());
        }
        if tests && self.tests.is_none() {
            self.tests = Some(why);
        }
    }

    fn weigh(&mut self, weight: Weight) {
        self.weight = std::mem::take(&mut self.weight).or(weight);
    }

    fn class(&mut self, class: Option<Class>, why: &str) {
        match class {
            Some(Class::Generator) => {}
            // what sends a result out belongs to the building of it
            Some(Class::Builder | Class::Publisher) => self.note(true, false, why),
            Some(Class::Runner) => self.note(false, true, why),
            None => self.note(true, true, why),
        }
    }

    /// The kinds of both.
    fn and(self, other: Kinds) -> Kinds {
        Kinds { builds: self.builds.or(other.builds), tests: self.tests.or(other.tests), weight: self.weight.or(other.weight), compute: self.compute.or(other.compute) }
    }
}

/// A word of a command without the quotes around it.
fn bare(word: &str) -> &str {
    word.trim_matches(['"', '\''])
}

/// The first word that is no option.
fn verb(command: &shell::Command) -> &str {
    command.args.iter().map(|arg| bare(arg)).find(|arg| !arg.starts_with(['-', '+'])).unwrap_or("")
}

/// What a judged command counts as. The judge calls some commands harmless that start what it did not read; here nobody knows what those do.
pub fn counted(command: &shell::Command, judgement: &Judgement) -> Option<Class> {
    match judgement.class {
        // it compiles what it packs
        Some(Class::Generator) if matches!(shell::program_base(&command.program), "cargo" | "cross") && verb(command) == "package" => Some(Class::Builder),
        Some(Class::Generator) if judgement.weak && !sets_up(command) => None,
        class => class,
    }
}

/// Whether a command puts packages or a toolchain in place, or is a small tool of the shell.
fn sets_up(command: &shell::Command) -> bool {
    let name = shell::program_base(&command.program);
    let verb = verb(command);
    match name {
        "npm" | "yarn" | "pnpm" | "bun" => !matches!(verb, "run" | "run-script" | "exec" | "x" | "dlx"),
        "pip" | "pip3" | "gem" | "bundle" | "bundler" => verb != "exec",
        _ if step_class::INSTALLER_PROGRAMS.contains(&name) => !matches!(verb, "run" | "exec" | "tool" | "x"),
        _ if name.starts_with("python") => command.args.windows(2).any(|two| two[0] == "-m" && bare(&two[1]) == "pip"),
        // a cmdlet of PowerShell
        _ if name.contains('-') => matches!(name, "Invoke-WebRequest" | "Invoke-RestMethod") || !(name.starts_with("Start-") || name.starts_with("Invoke-")),
        _ => false,
    }
}

/// Whether the words of one command make it a heavy run.
fn is_heavy(command: &shell::Command) -> bool {
    let name = shell::program_base(&command.program);
    let has = |words: &[&str]| command.args.iter().map(|arg| bare(arg)).any(|arg| words.contains(&arg.split_once('=').map_or(arg, |(word, _)| word)));
    match name {
        "cargo" | "cross" => has(&HEAVY_WORDS) || HEAVY_VERBS.contains(&verb(command)),
        "docker" | "podman" | "buildah" => has(&["build", "buildx", "bake"]),
        "go" => has(&["./..."]),
        "swift" | "dotnet" | "zig" => command.args.iter().any(|arg| arg.to_ascii_lowercase().contains("release")),
        _ => name.starts_with("qemu-system") || matches!(name, "emulator" | "qemu-kvm" | "kvm"),
    }
}

/// Where a script runs.
#[derive(Clone, Copy)]
struct Place<'a> {
    /// The text of a file of the checkout.
    read: &'a dyn Fn(&str) -> Option<String>,
    /// How many scripts started this one.
    depth: usize,
    /// It runs in another folder than the one that `read` looks in.
    moved: bool,
}

/// The scripts that were weighed for a job, each with how many scripts started it. One that is started again weighs the same, also in another step: a script can
/// start another one in each of its 20,000 lines, that one a third, and 2,000 steps can start the first.
type Seen = BTreeSet<(String, usize)>;

/// Adds the weight of a script with the scripts that it starts. One that starts in another folder is not read: it counts as every kind.
fn weigh_script(script: &str, shell: Shell, mut place: Place<'_>, seen: &mut Seen, kinds: &mut Kinds) {
    let functions = step_class::functions_of(script);
    for command in shell::commands(script, shell) {
        place.moved |= matches!(shell::program_base(&command.program), "cd" | "pushd" | "chdir" | "Set-Location" | "Push-Location");
        weigh_command(&command, &functions, place, seen, kinds);
    }
}

/// The file that a command starts.
fn started(command: &shell::Command) -> Option<&str> {
    let name = shell::program_base(&command.program);
    if SHELLS.contains(&name) {
        return command.args.first().map(|word| bare(word)).filter(|word| !word.starts_with('-'));
    }
    Some(command.program.as_str()).filter(|program| program.contains('/'))
}

fn weigh_command(command: &shell::Command, functions: &BTreeSet<String>, place: Place<'_>, seen: &mut Seen, kinds: &mut Kinds) {
    let text = crate::textfmt::one_line(&command.text(), 160);
    let name = shell::program_base(&command.program);
    // `command cargo build` starts cargo
    if let ("command" | "builtin", Some((program, args))) = (name, command.args.split_first()) {
        if !program.starts_with('-') && place.depth < MOST_DEPTH {
            let inner = shell::Command { program: program.clone(), kind: Kind::Program, args: args.to_vec(), env: Vec::new(), wrappers: Vec::new() };
            return weigh_command(&inner, functions, Place { depth: place.depth + 1, ..place }, seen, kinds);
        }
    }
    if is_heavy(command) {
        return kinds.weigh(Weight::Heavy(text));
    }
    // its body is a part of the script
    if functions.contains(&command.program) {
        return;
    }
    let started = started(command);
    let interpreter = ["python", "node", "ruby", "perl", "php", "deno"].iter().any(|language| name.starts_with(language));
    let inline = command.args.iter().any(|arg| matches!(arg.as_str(), "-m" | "-c" | "-e"));
    let interpreted = Some(verb(command)).filter(|script| interpreter && !inline && !script.is_empty());
    if place.moved && started.or(interpreted).is_some_and(|path| !path.starts_with('/')) {
        kinds.note(true, true, &text);
        return kinds.weigh(Weight::Unclear(text));
    }
    if started.is_some_and(|path| !seen.insert((path.to_string(), place.depth))) {
        return;
    }
    if let Some(script) = started.filter(|_| place.depth < MOST_DEPTH).and_then(|path| (place.read)(path)).filter(|script| is_shell(script)) {
        return weigh_script(&script, Shell::Bash, Place { depth: place.depth + 1, ..place }, seen, kinds);
    }
    let open = match command.kind {
        Kind::Dynamic => true,
        Kind::Builtin => STARTS_MORE.contains(&command.program.as_str()),
        Kind::Program => {
            let builder = matches!(name, "cargo" | "cross");
            let made_up = command.args.iter().any(|arg| arg.contains(['$', '`']));
            let context = Context { path_state: &|_| PathState::Missing, programs_in: &|_, _| InScript::NotThere, earlier: &|_| None, functions, artifacts: false, checkout: false };
            let known = step_class::judge(command, &context).is_some_and(|judgement| counted(command, &judgement).is_some());
            started.is_some() || RUNS_A_FILE.contains(&name) || (builder && made_up) || (name == "cargo" && CARGO_RUNS.contains(&verb(command))) || !known
        }
    };
    if open {
        kinds.weigh(Weight::Unclear(text));
    }
}

/// Whether the text of a file is a script of a shell, as far as its first line tells.
fn is_shell(text: &str) -> bool {
    let first = text.lines().next().unwrap_or("");
    !first.starts_with("#!") || first.split(['/', ' ']).any(|word| SHELLS.contains(&word))
}

/// The kinds of a job that is one command. A script of the checkout is not read: it counts as both.
pub fn kinds_of(command: &str) -> Kinds {
    let mut kinds = Kinds::default();
    // the word in front of a program of this machine says where it runs, not what it is
    let text = command.trim().strip_prefix(crate::native_linux::MARK).unwrap_or(command);
    if ci_ask::is_ask(text) {
        // judged by its workflow, once that is here (`kinds_of_job`)
        kinds.note(true, true, "a job of a workflow");
        return kinds;
    }
    let functions = step_class::functions_of(text);
    let context = Context { path_state: &|_| PathState::Missing, programs_in: &|_, _| InScript::NotThere, earlier: &|_| None, functions: &functions, artifacts: false, checkout: false };
    for command in shell::commands(text, Shell::Bash) {
        let said = command.text();
        match step_class::judge(&command, &context) {
            Some(judgement) => kinds.class(counted(&command, &judgement), &said),
            None if command.kind == Kind::Builtin && !STARTS_MORE.contains(&command.program.as_str()) => {}
            None if functions.contains(&command.program) => {}
            None => kinds.class(None, &said),
        }
    }
    weigh_script(text, Shell::Bash, Place { read: &|_| None, depth: 0, moved: false }, &mut Seen::new(), &mut kinds);
    kinds
}

/// The kinds of the job `name` of the workflow `file` with every job that it calls. `root` is the checkout with the scripts that it starts.
pub fn kinds_in_file(file: &Path, name: &str, root: &Path) -> Result<Kinds, String> {
    // nothing is known about the run: a step that may be left out counts
    let options = crate::workflow::Options { root: Some(root.to_path_buf()), ..Default::default() };
    let mut workflow = crate::workflow::read_file(file, &options)?;
    workflow.include_called(&options);
    let keys: BTreeSet<String> = crate::export::chosen(&workflow, &[name.to_string()])?.iter().map(|job| job.key.clone()).collect();
    keys.iter().try_fold(Kinds::default(), |all, key| Ok(all.and(kinds_of_job(&workflow, key, root)?)))
}

/// The most bytes of a script that is read.
const LARGEST_SCRIPT: u64 = 1 << 20;

/// The kinds of the job `key` of a workflow. Every cell of its matrix and every step that is not left out counts.
pub fn kinds_of_job(workflow: &Workflow, key: &str, root: &Path) -> Result<Kinds, String> {
    let report = crate::check::check(workflow, &crate::catalogue::Catalogue::default(), Some(root));
    let class = report.classes.iter().find(|class| class.job == key).ok_or_else(|| format!("the workflow has no job {key} that runs"))?;
    let mut kinds = kinds_of_class(class);
    let mut seen = Seen::new();
    // the scripts of the steps themselves: each cell of a matrix has the same ones
    let mut weighed: HashSet<(&str, Shell, bool)> = HashSet::new();
    let read = |path: &str| {
        let path = Path::new(path.trim_start_matches("./"));
        let inside = path.components().all(|part| matches!(part, std::path::Component::Normal(_)));
        if inside { crate::step_read::text_inside(root, path.to_str()?, LARGEST_SCRIPT) } else { None }
    };
    for job in workflow.jobs.iter().filter(|job| job.key == key) {
        labels(&job.runs_on, &mut kinds);
        for step in &job.steps {
            match &step.what {
                What::Run { script, shell } => match Shell::of(shell.as_deref(), false) {
                    shell @ (Shell::Bash | Shell::Pwsh) => {
                        let folder = step.working_directory.as_deref().or(step.raw.directory.as_deref()).unwrap_or("");
                        let moved = !matches!(folder.trim_end_matches('/'), "" | ".");
                        if weighed.insert((script.as_str(), shell, moved)) {
                            weigh_script(script, shell, Place { read: &read, depth: 0, moved }, &mut seen, &mut kinds);
                        }
                    }
                    Shell::Interpreter(name) => kinds.weigh(Weight::Unclear(format!("a script for {name}"))),
                },
                What::Uses { action, .. } if HEAVY_ACTIONS.contains(&action.as_str()) => {
                    kinds.note(true, false, action);
                    kinds.weigh(Weight::Heavy(format!("the action {action}")));
                }
                What::Uses { action, .. } => match step_class::judge_action(action).class {
                    // the steps of an action of the checkout are not weighed
                    Some(Class::Generator | Class::Publisher) if !action.starts_with("./") => {}
                    Some(_) | None => kinds.weigh(Weight::Unclear(format!("the action {action}"))),
                },
                What::Nothing => {}
            }
        }
    }
    Ok(kinds)
}

fn kinds_of_class(class: &JobClass) -> Kinds {
    let mut kinds = Kinds::default();
    for found in &class.found {
        kinds.class(*found, &format!("{}: {}", class.job, class.reason));
    }
    kinds
}

/// What the labels of a job ask for.
fn labels(runs_on: &str, kinds: &mut Kinds) {
    for word in runs_on.split(|c: char| c.is_whitespace() || ",[]\"'".contains(c)).filter(|word| !word.is_empty()) {
        let word = word.to_ascii_lowercase();
        if COMPUTE_LABELS.contains(&word.as_str()) {
            kinds.compute = Some(format!("runs-on {word}"));
        }
        let parts: Vec<&str> = word.split(['-', '_']).collect();
        let cores = parts.iter().enumerate().find_map(|(at, part)| {
            let digits = part.strip_suffix("cores").or_else(|| part.strip_suffix("core")).or_else(|| matches!(parts.get(at + 1), Some(&"cores" | &"core")).then_some(*part))?;
            digits.parse::<u32>().ok()
        });
        if cores.is_some_and(|cores| cores >= LARGE_CORES) || parts.iter().any(|part| HEAVY_LABELS.contains(part)) {
            kinds.weigh(Weight::Heavy(format!("runs-on {word}")));
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// what the hardware can

/// Whether a machine has the hardware for confidential compute.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Compute {
    Possible,
    Missing,
}

impl Compute {
    pub fn tag(self) -> &'static str {
        match self {
            Compute::Possible => "possible",
            Compute::Missing => "missing",
        }
    }

    /// `None` for a word that this azci does not know.
    pub fn of_tag(tag: &str) -> Option<Compute> {
        [Compute::Possible, Compute::Missing].into_iter().find(|compute| compute.tag() == tag)
    }
}

/// Whether this machine has a processor that starts sealed guests (AMD SEV-SNP, Intel TDX), or is such a guest itself.
pub fn compute_hardware() -> Compute {
    compute_hardware_in(Path::new("/"))
}

/// [`compute_hardware`] with the system below `root`.
pub fn compute_hardware_in(root: &Path) -> Compute {
    let on = |file: &str| std::fs::read_to_string(root.join(file)).is_ok_and(|text| matches!(text.trim(), "Y" | "y" | "1"));
    let host = root.join("dev/kvm").exists() && (on("sys/module/kvm_amd/parameters/sev_snp") || on("sys/module/kvm_intel/parameters/tdx"));
    let guest = ["dev/sev-guest", "dev/tdx_guest"].iter().any(|file| root.join(file).exists());
    if host || guest { Compute::Possible } else { Compute::Missing }
}

#[cfg(test)]
#[path = "rights_test.rs"]
mod tests;
