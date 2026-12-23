//! What this machine may do as a runner: the rule that its owner signed for it (`mesh/net/rights.rs`), and the one place that holds a job
//! against it.
//!
//! The rule only narrows. A job runs when the settings allow it, and what a job opens (a secret, a host) is open when `azci.json` asks for it,
//! the person at the machine approved it and the settings allow it. No setting opens what one of the others keeps closed.
//!
//! A machine in no network has no rule. A machine of a network without settings of its own has the [`Rule::default`].
//!
//! The kinds of work are judged by the commands of a job (`step_class.rs`). What cannot be judged counts as a build and as a test, so a machine
//! that takes only one of them does not take it.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use crate::{
    ci_ask,
    shell::{self, Kind, Shell},
    step_class::{self, Class, Context, JobClass, PathState},
    workflow::Workflow,
};

/// From here on a machine takes heavy runs of others when nobody decided: 4 processors and 8 GB. A machine that is sold with 8 GB tells less.
pub const HEAVY_CORES: u32 = 4;
pub const HEAVY_MEMORY_MB: u64 = 7_000;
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

/// What a job is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Kinds {
    pub builds: bool,
    pub tests: bool,
    pub heavy: bool,
    pub compute: bool,
    /// The command behind each answer, for the refusal.
    pub why: String,
}

/// The rule of this machine as it holds now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Applied {
    pub rule: Rule,
    /// The number of the settings; 0 when the owner made none.
    pub version: u64,
    pub me: String,
    /// The machine that holds the owner key: it signs the settings, so nothing is gained by refusing it.
    pub keeper: String,
    /// The machine is an agent of the network.
    pub agent: bool,
}

impl Applied {
    fn by(&self) -> String {
        match self.version {
            0 => "the settings of the network".to_string(),
            version => format!("the settings of this machine (version {version})"),
        }
    }

    /// Whether this one may send a job here at all. Asked before anything of the job is fetched.
    pub fn takes_from(&self, origin: Origin<'_>) -> Result<(), String> {
        if self.agent && matches!(origin, Origin::Member(id) if id != self.me) {
            return Err("this machine is an agent of the network: it sends runs and takes none".to_string());
        }
        let Some(senders) = &self.rule.senders else { return Ok(()) };
        match origin {
            Origin::Here => Ok(()),
            Origin::Member(id) if id == self.me || id == self.keeper || senders.contains(id) => Ok(()),
            Origin::Member(_) => Err(format!("{} do not let this sender run anything here", self.by())),
            Origin::Ssh => Err(format!("{} name who may send runs, and a run over ssh has no key of the network", self.by())),
        }
    }

    /// Whether a job of these kinds runs here.
    pub fn takes(&self, kinds: &Kinds, origin: Origin<'_>, size: Size) -> Result<(), String> {
        self.takes_from(origin)?;
        let rule = &self.rule;
        let no = |what: &str| Err(format!("{} allow no {what} here ({})", self.by(), kinds.why));
        if !rule.builds && !rule.tests {
            return Err(format!("{} allow neither builds nor tests here", self.by()));
        }
        if kinds.compute && !rule.compute {
            return no("confidential compute");
        }
        if kinds.compute {
            compute_possible().map_err(|why| format!("no confidential compute on this machine: {why}"))?;
            return Err(format!("this azci starts no confidential job yet ({})", kinds.why));
        }
        if kinds.builds && !rule.builds {
            return no("builds");
        }
        if kinds.tests && !rule.tests {
            return no("tests");
        }
        match rule.heavy {
            Some(false) if kinds.heavy => no("heavy runs"),
            None if kinds.heavy && origin != Origin::Here && !size.takes_heavy() => {
                Err(format!("a heavy run of another machine needs {HEAVY_CORES} processors and 8 GB here ({})", kinds.why))
            }
            _ => Ok(()),
        }
    }

    /// Whether a job here may have the secret. The spelling counts: another one is another secret.
    pub fn may_see(&self, name: &str) -> Result<(), String> {
        match &self.rule.secrets {
            Some(names) if !names.contains(name) => Err(format!("the secret {name} is not one that {} allow", self.by())),
            _ => Ok(()),
        }
    }

    /// The names that a job here may not have, each with the reason.
    pub fn denied<'a>(&self, names: impl IntoIterator<Item = &'a str>) -> Vec<(String, String)> {
        names.into_iter().filter_map(|name| self.may_see(name).err().map(|why| (name.to_string(), why))).collect()
    }

    /// Refuses a job by the first name of `names` that it may not have.
    pub fn may_see_all<'a>(&self, names: impl IntoIterator<Item = &'a str>) -> Result<(), String> {
        names.into_iter().try_for_each(|name| self.may_see(name))
    }
}

/// The rule of this machine. `None` in no network. An error stands for settings that were there and cannot be read any more: every job is
/// refused with it until the owner sends them again.
pub fn here() -> Result<Option<Applied>, String> {
    #[cfg(feature = "mesh")]
    return crate::mesh::net::rights::here();
    #[cfg(not(feature = "mesh"))]
    Ok(None)
}

/// The rule of the machine that the secrets call `runner`: this one ([`crate::secrets::HERE`]) or a member. A machine that is no member has no
/// settings.
pub fn of_machine(runner: &str) -> Result<Option<Applied>, String> {
    if runner == crate::secrets::HERE {
        return here();
    }
    #[cfg(feature = "mesh")]
    return crate::mesh::net::rights::of_member(runner);
    #[cfg(not(feature = "mesh"))]
    Ok(None)
}

/// [`Applied::takes_from`] for this machine.
pub fn takes_from(origin: Origin<'_>) -> Result<(), String> {
    here()?.map_or(Ok(()), |applied| applied.takes_from(origin))
}

/// Holds the job with this command against the rule of this machine.
pub fn admit(asked: Asked<'_>, command: &str) -> Result<(), String> {
    match asked {
        Asked::By(origin) => here()?.map_or(Ok(()), |applied| applied.takes(&kinds_of(command), origin, Size::here())),
        Asked::Judged | Asked::Elsewhere => Ok(()),
    }
}

impl Applied {
    /// Holds the job `name` of the workflow `file` against the rule. `root` is the checkout with the scripts that the job starts.
    pub fn takes_job(&self, origin: Origin<'_>, file: &Path, name: &str, root: &Path) -> Result<(), String> {
        self.takes(&kinds_in_file(file, name, root)?, origin, Size::here())
    }
}

/// What a machine said it takes, for the run that chooses one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Takes {
    /// Why it takes no job of this sender; empty when it does.
    pub refuses: String,
    pub builds: bool,
    pub tests: bool,
    pub heavy: bool,
}

impl Default for Takes {
    /// A machine that has not answered yet.
    fn default() -> Takes {
        Takes { refuses: String::new(), builds: true, tests: true, heavy: true }
    }
}

impl Takes {
    /// The part of a pong about the settings ([`crate::mesh::net::rights::pong_part`]).
    pub fn of(part: &serde_json::Value) -> Takes {
        let on = |key: &str| part[key].as_bool().unwrap_or(false);
        let why = ["refuses", "why"].iter().find_map(|key| part[*key].as_str());
        let refuses = why.map(|why| crate::textfmt::one_line(why, 300)).or_else(|| (!part.is_object()).then(|| "it does not say what it takes".to_string()));
        Takes { refuses: refuses.unwrap_or_default(), builds: on("builds"), tests: on("tests"), heavy: on("heavy") }
    }

    pub fn takes(&self, kinds: &Kinds) -> Result<(), String> {
        let no = |what: &str| Err(format!("its settings allow no {what} ({})", kinds.why));
        match kinds {
            _ if !self.refuses.is_empty() => Err(self.refuses.clone()),
            _ if !self.builds && !self.tests => Err("its settings allow neither builds nor tests".to_string()),
            Kinds { compute: true, .. } => Err(format!("it starts no confidential job ({})", kinds.why)),
            Kinds { builds: true, .. } if !self.builds => no("builds"),
            Kinds { tests: true, .. } if !self.tests => no("tests"),
            Kinds { heavy: true, .. } if !self.heavy => no("heavy runs"),
            _ => Ok(()),
        }
    }
}

/// How long the rule of this machine is taken as it was read, while a run asks for it again and again.
const READ_AGAIN: Duration = Duration::from_secs(3);

/// The jobs of a run, each judged once, and the rule of this machine as a run asks for it.
#[derive(Default)]
pub struct Judge {
    known: RefCell<BTreeMap<(PathBuf, String), Result<Kinds, String>>>,
    rule: RefCell<Option<(Instant, Result<Option<Applied>, String>)>>,
}

impl Judge {
    /// The kinds of the job `name` of the workflow `file` in the checkout `root`.
    pub fn kinds(&self, file: &Path, name: &str, root: &Path) -> Result<Kinds, String> {
        let key = (file.to_path_buf(), name.to_string());
        self.known.borrow_mut().entry(key).or_insert_with(|| kinds_in_file(&root.join(file), name, root)).clone()
    }

    /// Whether this machine runs the job for itself.
    pub fn here(&self, file: &Path, name: &str, root: &Path) -> Result<(), String> {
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
pub fn admit_secrets(packed: &[u8]) -> Result<(), String> {
    if packed.is_empty() {
        return Ok(());
    }
    let Some(applied) = here()? else { return Ok(()) };
    let values = crate::secrets::unpack(packed)?;
    applied.may_see_all(values.keys().map(String::as_str))
}

// ---------------------------------------------------------------------------------------------------------------
// the kinds of a job

/// Builtins of the shell that start what their words say.
static STARTS_MORE: [&str; 5] = ["source", ".", "trap", "alias", "bind"];
/// Words of `cargo` and its like that stand for an optimized or a complete build.
static HEAVY_WORDS: [&str; 5] = ["--release", "-r", "--workspace", "--all", "--profile"];
/// Words of `runs-on` that ask for a large machine.
static HEAVY_LABELS: [&str; 6] = ["heavy", "large", "xlarge", "2xlarge", "4xlarge", "gpu"];
/// Words of `runs-on` that ask for confidential compute.
static COMPUTE_LABELS: [&str; 2] = ["confidential", "confidential-compute"];

impl Kinds {
    fn note(&mut self, builds: bool, tests: bool, why: &str) {
        let new = (builds && !self.builds) || (tests && !self.tests);
        (self.builds, self.tests) = (self.builds || builds, self.tests || tests);
        if new {
            self.say(why);
        }
    }

    fn note_heavy(&mut self, why: &str) {
        if !self.heavy {
            self.heavy = true;
            self.say(why);
        }
    }

    fn say(&mut self, why: &str) {
        let why = crate::textfmt::one_line(why, 160);
        if self.why.is_empty() {
            self.why = why;
        } else if !self.why.contains(&why) {
            self.why = format!("{}; {why}", self.why);
        }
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
}

/// Whether one command is a heavy run: an optimized build, a build or a test of every package, an emulator, an image.
fn is_heavy(command: &shell::Command) -> bool {
    let name = shell::program_base(&command.program);
    let has = |words: &[&str]| command.args.iter().any(|arg| words.contains(&arg.split_once('=').map_or(arg.as_str(), |(word, _)| word)));
    match name {
        "cargo" | "cross" => has(&HEAVY_WORDS),
        "docker" | "podman" | "buildah" => has(&["build", "buildx", "bake"]),
        _ => name.starts_with("qemu-system") || name == "emulator",
    }
}

fn heavy_commands(script: &str, shell: Shell, kinds: &mut Kinds) {
    for command in shell::commands(script, shell).iter().filter(|command| is_heavy(command)) {
        kinds.note_heavy(&command.text());
    }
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
    let context = Context { path_state: &|_| PathState::Missing, read_text: &|_| None, earlier: &[], functions: &functions, artifacts: false, checkout: false };
    for command in shell::commands(text, Shell::Bash) {
        let said = command.text();
        match step_class::judge(&command, &context) {
            Some(judgement) => kinds.class(judgement.class, &said),
            None if command.kind == Kind::Builtin && !STARTS_MORE.contains(&command.program.as_str()) => {}
            None if functions.contains(&command.program) => {}
            None => kinds.class(None, &said),
        }
    }
    heavy_commands(text, Shell::Bash, &mut kinds);
    kinds
}

/// The kinds of the job `name` of the workflow `file` with every job that it calls. `root` is the checkout with the scripts that it starts.
pub fn kinds_in_file(file: &Path, name: &str, root: &Path) -> Result<Kinds, String> {
    // nothing is known about the run: a step that may be left out counts
    let options = crate::workflow::Options { root: Some(root.to_path_buf()), ..Default::default() };
    let mut workflow = crate::workflow::read_file(file, &options)?;
    workflow.include_called(&options);
    let keys: BTreeSet<String> = crate::export::chosen(&workflow, &[name.to_string()])?.iter().map(|job| job.key.clone()).collect();
    let mut all = Kinds::default();
    for key in &keys {
        let one = kinds_of_job(&workflow, key, root)?;
        (all.builds, all.tests, all.heavy, all.compute) = (all.builds || one.builds, all.tests || one.tests, all.heavy || one.heavy, all.compute || one.compute);
        if !one.why.is_empty() {
            all.say(&one.why);
        }
    }
    Ok(all)
}

/// The kinds of the job `key` of a workflow. Every cell of its matrix and every step that is not left out counts.
pub fn kinds_of_job(workflow: &Workflow, key: &str, root: &Path) -> Result<Kinds, String> {
    let report = crate::check::check(workflow, &crate::catalogue::Catalogue::default(), Some(root));
    let class = report.classes.iter().find(|class| class.job == key).ok_or_else(|| format!("the workflow has no job {key} that runs"))?;
    let mut kinds = kinds_of_class(class);
    for job in workflow.jobs.iter().filter(|job| job.key == key) {
        labels(&job.runs_on, &mut kinds);
        for step in &job.steps {
            if let crate::workflow::What::Run { script, shell, .. } = &step.what {
                heavy_commands(script, Shell::of(shell.as_deref(), false), &mut kinds);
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
            kinds.compute = true;
            kinds.say(&format!("runs-on {word}"));
        }
        let parts: Vec<&str> = word.split(['-', '_']).collect();
        let cores = parts.iter().enumerate().find_map(|(at, part)| {
            let digits = part.strip_suffix("cores").or_else(|| part.strip_suffix("core")).or_else(|| matches!(parts.get(at + 1), Some(&"cores" | &"core")).then_some(*part))?;
            digits.parse::<u32>().ok()
        });
        if cores.is_some_and(|cores| cores >= LARGE_CORES) || parts.iter().any(|part| HEAVY_LABELS.contains(part)) {
            kinds.note_heavy(&format!("runs-on {word}"));
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// what the hardware can

/// Whether this machine has the hardware for confidential compute: a processor that starts sealed guests, or a guest that is one.
pub fn compute_possible() -> Result<(), String> {
    compute_possible_in(Path::new("/"))
}

/// [`compute_possible`] with the system below `root`.
pub fn compute_possible_in(root: &Path) -> Result<(), String> {
    let on = |file: &str| std::fs::read_to_string(root.join(file)).is_ok_and(|text| matches!(text.trim(), "Y" | "y" | "1"));
    let host = root.join("dev/kvm").exists() && (on("sys/module/kvm_amd/parameters/sev_snp") || on("sys/module/kvm_intel/parameters/tdx"));
    let guest = ["dev/sev-guest", "dev/tdx_guest"].iter().any(|file| root.join(file).exists());
    if host || guest {
        Ok(())
    } else {
        Err("its processor has no AMD SEV-SNP and no Intel TDX that is switched on".to_string())
    }
}

#[cfg(test)]
#[path = "rights_test.rs"]
mod tests;
