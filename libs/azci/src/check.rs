//! `azci check`: can this workflow run on the mesh at all?
//!
//! The answer comes from the workflow file, the tool list and the checkout. Nothing is run.
//! Every program a step starts, every action it uses and the system the job runs on is one
//! finding. A finding is `ok`, `patched` (a tool of ours with patches), `native` (only on a
//! node that allows native steps), `missing` (there is no build for WASM) or `unsure` (the
//! program is made up when the script runs). `unsure` is never turned into `ok`.
//!
//! A script a step calls (`./scripts/x.sh`, `bash x.sh`) is read in turn, five levels deep. A
//! Python script is not read: what it starts is not known.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

use serde_json::{json, Value};

use crate::{
    apt::{self, PackageUse},
    apt_index,
    catalogue::{Catalogue, State},
    event::Event,
    expr::Tri,
    kvm,
    lanes::Reason,
    ready::{self, Ask, Demand, Readiness, Scope},
    shell::{self, Command, Kind, Shell},
    step_class::{self, Class, Context, Evidence, JobClass, Judgement, PathState},
    workflow::{self, ActionKind, Job, Os, Step, What, Workflow},
};

/// The groups of `ready_groups`, in the order they are shown.
const READY_GROUPS: [&str; 6] = ["ready", "ready after", "needs network", "needs secret", "needs context", "tools"];

/// Scripts called by scripts are read this deep.
const DEEPEST_SCRIPT: usize = 5;
/// A script larger than this is not read.
const LARGEST_SCRIPT: u64 = 1 << 20;
/// More findings than this are not kept.
const MOST_FINDINGS: usize = 200_000;

/// How bad a finding is. The worst of a job's findings is the job's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Verdict {
    Ok,
    Patched,
    Unsure,
    Native,
    Missing,
}

impl Verdict {
    pub fn name(self) -> &'static str {
        match self {
            Verdict::Ok => "ok",
            Verdict::Patched => "patched",
            Verdict::Unsure => "unsure",
            Verdict::Native => "native",
            Verdict::Missing => "missing",
        }
    }

    const ALL: [Verdict; 5] =
        [Verdict::Ok, Verdict::Patched, Verdict::Native, Verdict::Missing, Verdict::Unsure];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Need {
    Program,
    Action,
    Script,
    Runner,
}

impl Need {
    fn name(self) -> &'static str {
        match self {
            Need::Program => "program",
            Need::Action => "action",
            Need::Script => "script",
            Need::Runner => "runner",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    /// The key of the job in the file.
    pub job: String,
    /// The id of the job after its matrix.
    pub cell: String,
    /// The step, if it is one.
    pub step: Option<usize>,
    pub kind: Need,
    pub what: String,
    pub verdict: Verdict,
    pub note: String,
    /// Why this cannot run in a guest, from the closed list; none for a thing that only lacks a tool.
    pub reason: Option<Reason>,
    /// The script or local action the finding was in.
    pub via: Option<String>,
    /// The step needs `/dev/kvm`: only a node with `kvm = true` can take the job.
    pub kvm: bool,
}

/// Whether a step can run in WASM, from what was found in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wasm {
    /// Every program of the step has a tool of the store, and every action is done by AzCI or has tools.
    Yes,
    /// A program needs a node of that system that allows native steps.
    Native,
    /// A program has no build for WASM, or the step needs a machine of its own (a Windows machine, docker).
    No,
    /// Something in the step is made up when the run starts.
    Unsure,
    /// The `if:` of the step is false for the run.
    Skipped,
}

impl Wasm {
    pub fn name(self) -> &'static str {
        match self {
            Wasm::Yes => "wasm",
            Wasm::Native => "native",
            Wasm::No => "no",
            Wasm::Unsure => "unsure",
            Wasm::Skipped => "skipped",
        }
    }
}

/// One step of a job, and whether it can run in WASM.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepWasm {
    /// From 0.
    pub step: usize,
    pub label: String,
    pub wasm: Wasm,
    /// What stops it: the thing and the note of the worst finding. Empty for a step that can run.
    pub why: String,
}

/// The longest label of a step.
const LONGEST_LABEL: usize = 60;

/// The name of a step, else the first line of its script, else the action it uses.
fn step_label(step: &Step) -> String {
    let text = if !step.name.is_empty() {
        step.name.clone()
    } else {
        match &step.what {
            What::Run { script, .. } => script.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or("").to_string(),
            What::Uses { action, .. } => format!("uses {action}"),
            What::Nothing => String::new(),
        }
    };
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() > LONGEST_LABEL {
        format!("{}...", text.chars().take(LONGEST_LABEL).collect::<String>())
    } else {
        text
    }
}

/// Every step of every job that is not skipped, by the id of the job: whether it can run in WASM. The worst finding of a step
/// decides; a step with no finding runs a program of the shell or something AzCI does itself.
fn steps_wasm(workflow: &Workflow, findings: &[Finding]) -> BTreeMap<String, Vec<StepWasm>> {
    let mut worst: BTreeMap<(&str, usize), &Finding> = BTreeMap::new();
    for finding in findings {
        let Some(step) = finding.step else { continue };
        let entry = worst.entry((finding.cell.as_str(), step)).or_insert(finding);
        if finding.verdict > entry.verdict {
            *entry = finding;
        }
    }
    let mut out = BTreeMap::new();
    for job in workflow.jobs.iter().filter(|job| job.condition != Tri::False) {
        let rows: Vec<StepWasm> = job
            .steps
            .iter()
            .enumerate()
            .map(|(index, step)| {
                let found = worst.get(&(job.id.as_str(), index));
                let wasm = if step.condition == Tri::False {
                    Wasm::Skipped
                } else {
                    match found.map(|f| f.verdict) {
                        None | Some(Verdict::Ok) | Some(Verdict::Patched) => Wasm::Yes,
                        Some(Verdict::Unsure) => Wasm::Unsure,
                        Some(Verdict::Native) => Wasm::Native,
                        Some(Verdict::Missing) => Wasm::No,
                    }
                };
                let why = match (wasm, found) {
                    (Wasm::Native | Wasm::No | Wasm::Unsure, Some(f)) => format!("{}: {}", f.what, f.note),
                    _ => String::new(),
                };
                StepWasm { step: index, label: step_label(step), wasm, why }
            })
            .collect();
        out.insert(job.id.clone(), rows);
    }
    out
}

/// What the tool list says about one program: for a command that is not in a workflow.
pub fn program_check(catalogue: &Catalogue, program: &str) -> (Verdict, String) {
    let checker = Checker {
        catalogue,
        root: None,
        findings: Vec::new(),
        diagnostics: Vec::new(),
        scripts: BTreeMap::new(),
        installed: BTreeSet::new(),
        packages: Vec::new(),
        apt_commands: 0,
        evidence: Vec::new(),
        functions: BTreeSet::new(),
        artifacts: false,
        demands: Vec::new(),
        scope: Scope::default(),
    };
    checker.program_verdict(program)
}

impl Row {
    /// The note, and the reason when there is one: `a Mac node [reason: os-sdk]`.
    pub fn shown_note(&self) -> String {
        match self.reason {
            Some(reason) => format!("{} [reason: {}]", self.note, reason.name()),
            None => self.note.clone(),
        }
    }
}

/// What one thing is worth on its own, in the table of what is wanted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub what: String,
    pub kind: Need,
    pub verdict: Verdict,
    pub note: String,
    pub reason: Option<Reason>,
    pub jobs: usize,
    pub steps: usize,
}

#[derive(Clone, Debug, Default)]
pub struct Report {
    pub file: String,
    pub source: String,
    pub tools: usize,
    pub defined_jobs: usize,
    pub expanded_jobs: usize,
    pub steps: usize,
    pub findings: Vec<Finding>,
    /// By the key of the job: the worst of its findings, over all its cells.
    pub jobs: BTreeMap<String, Verdict>,
    pub diagnostics: Vec<String>,
    /// Every package an `apt-get install` of a step names.
    pub packages: Vec<PackageUse>,
    /// `apt-get install` commands.
    pub apt_commands: usize,
    /// What each job is: a generator, a builder, a runner or a publisher.
    pub classes: Vec<JobClass>,
    /// By the key of the job: what it needs besides its programs (`ready.rs`).
    pub readiness: BTreeMap<String, Readiness>,
    /// The keys of the jobs whose `if:` is false for the run, and of the jobs that need them: they are not read.
    pub skipped: Vec<String>,
    /// What the run is taken to be, as the end of "A run is judged as ...".
    pub judged: String,
    /// By the id of the job: each step, and whether it can run in WASM.
    pub steps_wasm: BTreeMap<String, Vec<StepWasm>>,
}

enum Rule {
    /// AzCI does it itself.
    Builtin(&'static str),
    /// Tools of the list stand in for it.
    Tools(&'static [&'static str]),
    Native(&'static str),
    Missing(&'static str),
}

/// Actions by name. One for a name and the names below it: `actions/cache` is also
/// `actions/cache/restore`.
static ACTIONS: [(&str, Rule); 26] = [
    ("actions/checkout", Rule::Builtin("the checkout is copied into the job")),
    ("actions/cache", Rule::Builtin("a directory cache")),
    ("Swatinem/rust-cache", Rule::Builtin("a directory cache")),
    ("actions/upload-artifact", Rule::Builtin("artifacts go back to the submitter")),
    ("actions/download-artifact", Rule::Builtin("artifacts come from earlier jobs")),
    ("dtolnay/rust-toolchain", Rule::Tools(&["rustc", "cargo"])),
    ("actions-rust-lang/setup-rust-toolchain", Rule::Tools(&["rustc", "cargo"])),
    ("actions/setup-python", Rule::Tools(&["python"])),
    ("actions/setup-node", Rule::Tools(&["node"])),
    ("actions/setup-java", Rule::Missing("no Java for WASM")),
    ("actions/setup-dotnet", Rule::Missing("no .NET for WASM")),
    ("actions/setup-go", Rule::Missing("no Go for WASM")),
    ("ruby/setup-ruby", Rule::Missing("no Ruby for WASM")),
    ("fwilhe2/setup-kotlin", Rule::Missing("no Kotlin for WASM")),
    ("haskell-actions/setup", Rule::Missing("no Haskell for WASM")),
    ("ocaml/setup-ocaml", Rule::Missing("no OCaml for WASM")),
    ("mlugg/setup-zig", Rule::Missing("no Zig for WASM")),
    ("crystal-lang/install-crystal", Rule::Missing("no Crystal for WASM")),
    ("dlang-community/setup-dlang", Rule::Missing("no D for WASM")),
    ("msys2/setup-msys2", Rule::Missing("a Windows toolchain")),
    ("docker/setup-buildx-action", Rule::Missing("unsupported: docker")),
    ("docker/build-push-action", Rule::Missing("unsupported: docker")),
    ("docker/login-action", Rule::Missing("unsupported: docker")),
    (
        "browser-actions/setup-chrome",
        Rule::Native("a browser cannot run in WASM; run these on a node with Chrome (@native)"),
    ),
    ("actions/github-script", Rule::Missing("needs the GitHub client library; use curl and the REST API")),
    ("actions/setup-ruby", Rule::Missing("no Ruby for WASM")),
];

/// Programs that only a node of the right system has, with the node's opt-in.
static NATIVE: [(&str, &str); 25] = [
    ("brew", "Homebrew: a Mac node"),
    ("codesign", "signing: a Mac node"),
    ("xcrun", "Xcode tools: a Mac node"),
    ("xcodebuild", "Xcode: a Mac node"),
    ("xcode-select", "Xcode: a Mac node"),
    ("hdiutil", "disk images: a Mac node"),
    ("security", "the keychain: a Mac node"),
    ("lipo", "Apple linker tools: a Mac node"),
    ("install_name_tool", "Apple linker tools: a Mac node"),
    ("otool", "Apple linker tools: a Mac node"),
    ("dsymutil", "Apple linker tools: a Mac node"),
    ("plutil", "property lists: a Mac node"),
    ("spctl", "Gatekeeper: a Mac node"),
    ("pkgbuild", "installer packages: a Mac node"),
    ("productbuild", "installer packages: a Mac node"),
    ("pkgutil", "installer packages: a Mac node"),
    ("notarytool", "notarising: a Mac node"),
    ("stapler", "notarising: a Mac node"),
    ("sw_vers", "the system version: a Mac node"),
    ("osascript", "scripting: a Mac node"),
    ("iconutil", "icons: a Mac node"),
    ("sips", "images: a Mac node"),
    ("ditto", "copying: a Mac node"),
    ("launchctl", "services: a Mac node"),
    ("defaults", "preferences: a Mac node"),
];

/// Programs that cannot come as a tool of WASM, and why.
static UNAVAILABLE: [(&str, &str); 19] = [
    ("apt-get", "no apt in WASM; add the library as a tool, e.g. libssl"),
    ("apt", "no apt in WASM; add the library as a tool, e.g. libssl"),
    ("apt-cache", "no apt in WASM; add the library as a tool, e.g. libssl"),
    ("dpkg", "no apt in WASM; add the library as a tool, e.g. libssl"),
    ("dnf", "no package manager in WASM; add the library as a tool"),
    ("yum", "no package manager in WASM; add the library as a tool"),
    ("apk", "no package manager in WASM; add the library as a tool"),
    ("pacman", "no package manager in WASM; add the library as a tool"),
    ("snap", "no package manager in WASM; add the library as a tool"),
    ("docker", "unsupported: docker"),
    ("podman", "unsupported: docker"),
    ("systemctl", "a system service needs a real host"),
    ("service", "a system service needs a real host"),
    ("choco", "Windows only"),
    ("msbuild", "Windows only"),
    ("nuget", "Windows only"),
    ("signtool", "Windows only"),
    ("vswhere", "Windows only"),
    ("reg", "Windows only"),
];

/// Subcommands that cargo has itself. A subcommand that is not here is a program
/// `cargo-<name>`.
static CARGO_OWN: [&str; 40] = [
    "build", "b", "check", "c", "clean", "doc", "d", "new", "init", "add", "remove", "run", "r",
    "test", "t", "bench", "update", "search", "publish", "install", "uninstall", "fetch", "fix",
    "metadata", "tree", "vendor", "package", "login", "logout", "owner", "yank", "locate-project",
    "pkgid", "rustc", "rustdoc", "config", "version", "help", "generate-lockfile", "report",
];

/// The programs the subcommands of cargo need besides cargo.
static CARGO_NEEDS: [(&str, &str); 2] = [("fmt", "rustfmt"), ("clippy", "clippy-driver")];

struct Site {
    job: String,
    cell: String,
    step: Option<usize>,
    via: Option<String>,
}

struct Checker<'a> {
    catalogue: &'a Catalogue,
    root: Option<&'a Path>,
    findings: Vec<Finding>,
    diagnostics: Vec<String>,
    /// Scripts read once: their commands, or `None` when there is no such file.
    scripts: BTreeMap<String, Option<Vec<Command>>>,
    /// Crates a job installs with `cargo install`, by job id.
    installed: BTreeSet<(String, String)>,
    packages: Vec<PackageUse>,
    apt_commands: usize,
    /// What each command of each step is (`step_class`).
    evidence: Vec<Evidence>,
    /// Functions the script being read defines: a call of one is not a program.
    functions: BTreeSet<String>,
    /// The job being read downloads artifacts of earlier jobs.
    artifacts: bool,
    /// What the steps need besides programs (`ready.rs`).
    demands: Vec<Demand>,
    /// The platform, the cell and the inputs of the local action the step being read is in.
    scope: Scope,
}

/// Why a thing cannot run in a guest, from the closed list of `Reason`. A mac tool or a Mac node is `os-sdk`, a browser is
/// `graphics`, a Windows tool is `os-sdk`, a system service or a container is `kernel`. `None`: no reason, so it has to run in
/// a guest, and a missing tool is a tool to build.
pub fn reason_of(verdict: Verdict, what: &str, note: &str) -> Option<Reason> {
    let text = format!("{what} {note}").to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| text.contains(w));
    match verdict {
        Verdict::Native if has(&[kvm::MARK]) => Some(Reason::Kernel),
        Verdict::Native if has(&["browser", "chrome", "chromium", "firefox", "xvfb", "webdriver"]) => Some(Reason::Graphics),
        Verdict::Native => Some(Reason::OsSdk),
        Verdict::Missing if has(&["windows only", "a windows toolchain", "no windows node"]) => Some(Reason::OsSdk),
        Verdict::Missing if has(&["real host", "unsupported: docker"]) => Some(Reason::Kernel),
        _ => None,
    }
}

/// The reason a program of a script cannot run in a guest, by its name: for a step of a job that is run.
pub fn reason_of_program(program: &str) -> Option<(Reason, String)> {
    let name = base(program);
    if let Some((_, note)) = NATIVE.iter().find(|(p, _)| *p == name) {
        return reason_of(Verdict::Native, name, note).map(|r| (r, format!("{name}: {note}")));
    }
    if let Some((_, note)) = UNAVAILABLE.iter().find(|(p, _)| *p == name) {
        return reason_of(Verdict::Missing, name, note).map(|r| (r, format!("{name}: {note}")));
    }
    const BROWSERS: [&str; 7] = ["google-chrome", "chromium", "chrome", "chromedriver", "firefox", "geckodriver", "xvfb-run"];
    BROWSERS.contains(&name).then(|| (Reason::Graphics, format!("{name}: a browser or a display cannot run in WASM")))
}

/// The reason a command cannot run in a guest, by its program and its words: `qemu-system-x86_64 -enable-kvm` needs the kernel
/// of a node with `/dev/kvm`.
pub fn reason_of_command(command: &Command) -> Option<(Reason, String)> {
    match kvm::needs(command).into_iter().next() {
        Some(found) => Some((Reason::Kernel, found.note)),
        None => reason_of_program(&command.program),
    }
}

fn base(program: &str) -> &str {
    program.rsplit('/').next().unwrap_or(program)
}

/// The text of a file of the checkout, if it is a text file of a sane size. A path that leaves the
/// checkout is not read.
fn checkout_text(root: Option<&Path>, path: &str) -> Option<String> {
    let root = root?;
    let path = path.trim_start_matches("./");
    let outside = Path::new(path).components().any(|c| !matches!(c, std::path::Component::Normal(_)));
    if outside || path.is_empty() {
        return None;
    }
    let file = root.join(path);
    if fs::metadata(&file).ok()?.len() > LARGEST_SCRIPT {
        return None;
    }
    fs::read_to_string(&file).ok()
}

fn checkout_path_state(root: Option<&Path>, path: &str) -> PathState {
    let Some(root) = root else { return PathState::Missing };
    let trimmed = path.trim_start_matches("./");
    let outside = Path::new(trimmed).components().any(|c| !matches!(c, std::path::Component::Normal(_)));
    if outside || trimmed.is_empty() {
        return PathState::Missing;
    }
    let file = root.join(trimmed);
    match fs::metadata(&file) {
        Ok(meta) if meta.is_file() => {
            if checkout_text(Some(root), trimmed).is_some() {
                PathState::Script
            } else {
                PathState::Binary
            }
        }
        _ => PathState::Missing,
    }
}

/// What every job is, from the evidence of its commands: the highest class of its steps.
fn classify_jobs(workflow: &Workflow, evidence: &[Evidence], verdicts: &BTreeMap<String, Verdict>) -> Vec<JobClass> {
    let mut out = Vec::new();
    for job in workflow.defined().into_iter().filter(|job| job.condition != Tri::False) {
        let mine: Vec<&Evidence> = evidence.iter().filter(|e| e.job == job.key).collect();
        let mut steps: BTreeMap<Option<Class>, usize> = BTreeMap::new();
        let mut unknown: Vec<(usize, String, String)> = Vec::new();
        for (index, step) in job.steps.iter().enumerate() {
            if step.condition == Tri::False {
                continue;
            }
            let here: Vec<&&Evidence> = mine.iter().filter(|e| e.step == Some(index)).collect();
            let known = here.iter().filter_map(|e| e.judgement.class).max();
            let unsure = here.iter().any(|e| e.judgement.class.is_none());
            let class = match (known, unsure) {
                (Some(c), _) if c >= Class::Runner => Some(c),
                (_, true) => None,
                (Some(c), false) => Some(c),
                (None, false) => Some(Class::Generator),
            };
            *steps.entry(class).or_insert(0) += 1;
            for e in here.iter().filter(|e| e.judgement.class.is_none()) {
                let row = (index + 1, e.text.clone(), e.judgement.why.clone());
                if !unknown.contains(&row) {
                    unknown.push(row);
                }
            }
        }
        // evidence of the job itself (a reusable workflow, a runner label)
        for e in mine.iter().filter(|e| e.step.is_none() && e.judgement.class.is_none()) {
            unknown.push((0, e.text.clone(), e.judgement.why.clone()));
        }
        let top = mine.iter().filter_map(|e| e.judgement.class).max();
        let any_unknown = !unknown.is_empty();
        let class = match top {
            Some(c) if c >= Class::Runner => Some(c),
            _ if any_unknown => None,
            Some(c) => Some(c),
            None => Some(Class::Generator),
        };
        let at_top: Vec<&&Evidence> = mine.iter().filter(|e| e.judgement.class == class && class.is_some()).collect();
        let reason = match class {
            None => {
                let (step, text, why) = &unknown[0];
                if *step == 0 { format!("{text}: {why}") } else { format!("step {step}: {text}: {why}") }
            }
            Some(_) if at_top.is_empty() => "no step builds, runs or sends anything".to_string(),
            Some(_) => {
                let best = at_top.iter().find(|e| !e.judgement.weak).or_else(|| at_top.first()).copied().copied();
                let e = best.expect("at_top is not empty");
                let via = e.via.as_ref().map(|v| format!(" (in {v})")).unwrap_or_default();
                match e.step {
                    Some(step) => format!("step {}: {}{via}", step + 1, e.judgement.why),
                    None => e.judgement.why.clone(),
                }
            }
        };
        let weak = !at_top.is_empty() && at_top.iter().all(|e| e.judgement.weak);
        let runners: Vec<&&Evidence> = mine.iter().filter(|e| e.judgement.class == Some(Class::Runner)).collect();
        let maybe_wasm = class == Some(Class::Runner) && !runners.is_empty() && runners.iter().all(|e| e.judgement.maybe_wasm);
        let crates: BTreeSet<String> = runners.iter().flat_map(|e| e.judgement.crates.iter().cloned()).collect();
        let cells: Vec<&Job> = workflow.jobs.iter().filter(|j| j.key == job.key).collect();
        // a guest is a Linux machine of the architecture of its node: a Linux job of either architecture could use one
        let guest_possible = cells.iter().any(|j| j.platform.os == Os::Linux);
        let os = match job.platform.os {
            Os::Linux => "linux",
            Os::Mac => "macos",
            Os::Windows => "windows",
            Os::Unknown => "unknown",
        };
        out.push(JobClass {
            job: job.key.clone(),
            class,
            reason,
            weak,
            maybe_wasm,
            crates,
            guest_possible,
            os: os.to_string(),
            steps: steps.into_iter().collect(),
            unknown,
            tools_ok: verdicts.get(&job.key).is_some_and(|v| matches!(v, Verdict::Ok | Verdict::Patched)),
        });
    }
    out
}

fn is_script_path(program: &str) -> bool {
    program.starts_with("./") || (program.contains('/') && !program.starts_with(['/', '~']))
}

impl Checker<'_> {
    fn add(&mut self, site: &Site, kind: Need, what: &str, verdict: Verdict, note: String) {
        if self.findings.len() >= MOST_FINDINGS {
            return;
        }
        self.findings.push(Finding {
            job: site.job.clone(),
            cell: site.cell.clone(),
            step: site.step,
            kind,
            what: what.to_string(),
            verdict,
            reason: reason_of(verdict, what, &note),
            kvm: verdict == Verdict::Native && note.contains(kvm::MARK),
            note,
            via: site.via.clone(),
        });
    }

    /// What the tool list says about one tool.
    fn tool(&self, name: &str) -> (Verdict, String) {
        match self.catalogue.get(name) {
            Some(entry) => match &entry.state {
                State::Built if entry.patches.is_empty() => {
                    (Verdict::Ok, format!("{} {}", entry.name, entry.version).trim().to_string())
                }
                State::Built => (
                    Verdict::Patched,
                    format!("{} has {} patches", entry.name, entry.patches.len()),
                ),
                State::NotBuilt(why) => (Verdict::Missing, why.clone()),
            },
            None => (Verdict::Missing, format!("tool {name} is not in the list")),
        }
    }

    fn program_verdict(&self, name: &str) -> (Verdict, String) {
        let name = base(name);
        if let Some((_, note)) = NATIVE.iter().find(|(program, _)| *program == name) {
            return (Verdict::Native, note.to_string());
        }
        if let Some((_, note)) = UNAVAILABLE.iter().find(|(program, _)| *program == name) {
            return (Verdict::Missing, note.to_string());
        }
        if name == "rustup" {
            let (a, note) = self.tool("rustc");
            let (b, _) = self.tool("cargo");
            return (a.max(b), format!("a toolchain tool stands in for rustup ({note})"));
        }
        if let Some(entry) = self.catalogue.tool_of(name) {
            return self.tool(&entry.name);
        }
        match Catalogue::name_for(name) {
            Some(tool) => (Verdict::Missing, format!("tool {tool} is not in the list")),
            None => (Verdict::Missing, "no tool provides it".to_string()),
        }
    }

    fn program(&mut self, site: &Site, name: &str) {
        let (verdict, note) = self.program_verdict(name);
        self.add(site, Need::Program, base(name), verdict, note);
    }

    fn cargo(&mut self, site: &Site, command: &Command) {
        self.program(site, "cargo");
        let Some(sub) = crate::inventory::cargo_subcommand(command) else { return };
        if sub == "install" {
            // `cargo install -p x` has no crate name; the words that are not options are
            let crates: Vec<&str> = command
                .args
                .iter()
                .map(String::as_str)
                .skip_while(|a| *a != "install")
                .skip(1)
                .filter(|a| !a.starts_with('-'))
                .collect();
            for name in crates {
                self.installed.insert((site.cell.clone(), name.to_string()));
            }
        }
        if let Some((_, needed)) = CARGO_NEEDS.iter().find(|(s, _)| *s == sub) {
            let (verdict, note) = self.program_verdict(needed);
            self.add(site, Need::Program, needed, verdict, note);
            return;
        }
        if CARGO_OWN.contains(&sub) {
            return;
        }
        let program = format!("cargo-{sub}");
        if self.installed.contains(&(site.cell.clone(), program.clone())) {
            self.add(
                site,
                Need::Program,
                &program,
                Verdict::Unsure,
                "installed by cargo install in the job; whether it builds for WASM is not known"
                    .to_string(),
            );
            return;
        }
        // `cargo +nightly miri` is the tool `miri`
        let (verdict, note) = match self.catalogue.get(sub) {
            Some(_) => self.program_verdict(sub),
            None => self.program_verdict(&program),
        };
        self.add(site, Need::Program, &program, verdict, note);
    }

    /// The file of a script of the checkout, read once.
    fn script_commands(&mut self, path: &str) -> Option<Vec<Command>> {
        let path = path.trim_start_matches("./").to_string();
        if let Some(known) = self.scripts.get(&path) {
            return known.clone();
        }
        let commands = self.read_script(&path);
        self.scripts.insert(path, commands.clone());
        commands
    }

    fn read_script(&self, path: &str) -> Option<Vec<Command>> {
        let root = self.root?;
        let outside = Path::new(path)
            .components()
            .any(|c| !matches!(c, std::path::Component::Normal(_)));
        if outside {
            return None;
        }
        let file = root.join(path);
        let size = fs::metadata(&file).ok()?.len();
        if size > LARGEST_SCRIPT {
            return None;
        }
        let text = fs::read_to_string(&file).ok()?;
        let first = text.lines().next().unwrap_or("");
        let shell = if first.starts_with("#!") && first.contains("python") {
            Shell::Interpreter("python")
        } else {
            Shell::Bash
        };
        Some(shell::commands(&text, shell))
    }

    fn script(&mut self, site: &Site, path: &str, depth: usize, seen: &mut Vec<String>) {
        let path = path.trim_start_matches("./");
        if seen.iter().any(|p| p == path) {
            return;
        }
        if self.root.is_none() {
            self.add(
                site,
                Need::Script,
                path,
                Verdict::Unsure,
                "the checkout is not known, so the script is not read".to_string(),
            );
            return;
        }
        match self.script_commands(path) {
            None => self.add(
                site,
                Need::Script,
                path,
                Verdict::Unsure,
                "not in the checkout: an earlier step may make it, or it is relative to another folder"
                    .to_string(),
            ),
            Some(commands) => {
                self.add(
                    site,
                    Need::Script,
                    path,
                    Verdict::Ok,
                    format!("read: {} commands", commands.len()),
                );
                if depth >= DEEPEST_SCRIPT {
                    self.diagnostics.push(format!("{path}: scripts call scripts deeper than {DEEPEST_SCRIPT}"));
                    return;
                }
                seen.push(path.to_string());
                let inner = Site {
                    job: site.job.clone(),
                    cell: site.cell.clone(),
                    step: site.step,
                    via: Some(path.to_string()),
                };
                if let Some(text) = checkout_text(self.root, path) {
                    self.variable_demands(&inner, &text);
                }
                let own = checkout_text(self.root, path).map(|text| step_class::functions_of(&text)).unwrap_or_default();
                let saved = std::mem::replace(&mut self.functions, own);
                for command in &commands {
                    self.command(&inner, command, depth + 1, seen);
                }
                self.functions = saved;
                seen.pop();
            }
        }
    }

    /// Keeps what a judgement of the class of a command says.
    fn note_class(&mut self, site: &Site, text: String, judgement: Judgement) {
        if self.evidence.len() >= MOST_FINDINGS {
            return;
        }
        self.evidence.push(Evidence {
            job: site.job.clone(),
            cell: site.cell.clone(),
            step: site.step,
            via: site.via.clone(),
            text,
            judgement,
        });
    }

    /// The class of a command: generator, builder, runner or publisher; or why it cannot be said.
    fn classify(&mut self, site: &Site, command: &Command) {
        let judgement = {
            let root = self.root;
            let path_state = |p: &str| checkout_path_state(root, p);
            let read_text = |p: &str| checkout_text(root, p);
            let earlier: Vec<(usize, String, Option<Class>)> = self
                .evidence
                .iter()
                .filter(|e| e.cell == site.cell && e.step.zip(site.step).is_some_and(|(a, b)| a <= b))
                .map(|e| (e.step.unwrap_or(0), e.text.clone(), e.judgement.class))
                .collect();
            let cx = Context {
                path_state: &path_state,
                read_text: &read_text,
                earlier: &earlier,
                functions: &self.functions,
                artifacts: self.artifacts,
                checkout: root.is_some(),
            };
            step_class::judge(command, &cx)
        };
        if let Some(judgement) = judgement {
            let text = command.text();
            self.note_class(site, text, judgement);
        }
    }

    fn push_demand(&mut self, demand: Demand) {
        if self.demands.len() < ready::MOST_DEMANDS {
            self.demands.push(demand);
        }
    }

    /// What the `${{ }}` of a text ask of the run.
    fn text_demands(&mut self, site: &Site, text: &str) {
        for demand in ready::demands_of_text(&self.scope, &site.job, site.step, text) {
            self.push_demand(demand);
        }
    }

    /// The `$GITHUB_*` variables of a script that a node does not set.
    fn variable_demands(&mut self, site: &Site, text: &str) {
        for name in ready::github_variables(text) {
            self.push_demand(Demand { job: site.job.clone(), step: site.step, kind: Ask::Context, what: format!("${name}") });
        }
    }

    /// The `env` of a step that needs the run.
    fn step_needs(&mut self, site: &Site, step: &workflow::Step) {
        for text in step.env_open.values() {
            let text = self.scope.fill(text);
            self.text_demands(site, &text);
        }
    }

    fn command(&mut self, site: &Site, command: &Command, depth: usize, seen: &mut Vec<String>) {
        self.classify(site, command);
        if let Some(what) = ready::network_of(command) {
            self.push_demand(Demand { job: site.job.clone(), step: site.step, kind: Ask::Network, what });
        }
        match command.kind {
            Kind::Dynamic => self.add(
                site,
                Need::Program,
                &command.program,
                Verdict::Unsure,
                "the program is made up when the script runs".to_string(),
            ),
            Kind::Builtin => {
                // `source x.sh` and `. x.sh` read another script
                if matches!(command.program.as_str(), "source" | ".") {
                    if let Some(file) = command.args.first().filter(|a| !a.contains('$')) {
                        self.script(site, file, depth, seen);
                    }
                }
            }
            Kind::Program => {
                let name = command.program.as_str();
                if is_script_path(name) {
                    self.script(site, name, depth, seen);
                    return;
                }
                let name = base(name);
                // `qemu-system-x86_64 -enable-kvm`, `bash -c 'qemu-kvm ...'`: the device is the reason, not a missing tool
                let mut explained = false;
                for found in kvm::needs(command) {
                    explained |= found.replaces && found.program == name;
                    let verdict = if found.want == kvm::Want::Kvm { Verdict::Native } else { Verdict::Missing };
                    self.add(site, Need::Program, &found.program, verdict, found.note);
                }
                if name == "cargo" {
                    self.cargo(site, command);
                    return;
                }
                if !explained {
                    self.program(site, name);
                }
                if matches!(name, "apt-get" | "apt") {
                    self.apt(site, command);
                }
                if matches!(name, "bash" | "sh") {
                    let file = command
                        .args
                        .iter()
                        .find(|a| !a.starts_with('-'))
                        .filter(|a| (a.ends_with(".sh") || a.contains('/')) && !a.contains('$'));
                    if let Some(file) = file {
                        let file = file.clone();
                        self.script(site, &file, depth, seen);
                    }
                }
            }
        }
    }

    /// The packages of `apt-get install`: the program itself is `missing`, the packages are counted
    /// by `azci check --apt`.
    fn apt(&mut self, site: &Site, command: &Command) {
        let Some((known, dynamic)) = apt::packages_of(&command.args) else { return };
        self.apt_commands += 1;
        let recommends = !apt::no_recommends(&command.args);
        for word in known.into_iter().map(|p| (p, false)).chain(dynamic.into_iter().map(|p| (p, true))) {
            if self.packages.len() >= MOST_FINDINGS {
                break;
            }
            self.packages.push(PackageUse {
                job: site.job.clone(),
                cell: site.cell.clone(),
                step: site.step,
                package: word.0,
                dynamic: word.1,
                recommends,
            });
        }
    }

    fn action(&mut self, site: &Site, workflow: &Workflow, action: &str, with: &BTreeMap<String, String>) {
        if !action.starts_with("./") {
            self.note_class(site, action.to_string(), step_class::judge_action(action));
        }
        if action.starts_with("./") {
            let Some(local) = workflow.action(action) else {
                self.note_class(site, action.to_string(), Judgement::unknown("a local action that is not read"));
                self.add(site, Need::Action, action, Verdict::Unsure, "not read".to_string());
                return;
            };
            match local.kind {
                ActionKind::Composite => {
                    self.add(site, Need::Action, action, Verdict::Ok, "a local composite action".to_string());
                    let inner = Site {
                        job: site.job.clone(),
                        cell: site.cell.clone(),
                        step: site.step,
                        via: Some(action.to_string()),
                    };
                    let inputs = workflow::bind_inputs(local, with);
                    self.scope.push(inputs);
                    for step in &local.steps {
                        if step.condition == Tri::False {
                            continue;
                        }
                        self.step_needs(&inner, step);
                        self.what(&inner, workflow, &step.what, step.condition, false);
                    }
                    self.scope.pop();
                }
                ActionKind::JavaScript => {
                    self.note_class(site, action.to_string(), Judgement::unknown("a JavaScript action of the repository: its code is not read"));
                    let (verdict, note) = self.tool("node");
                    let note = format!("a JavaScript action needs the node tool ({note})");
                    self.add(site, Need::Action, action, verdict.max(Verdict::Unsure), note);
                }
                ActionKind::Docker => {
                    self.note_class(site, action.to_string(), Judgement::unknown("a Docker action of the repository: not read"));
                    self.add(site, Need::Action, action, Verdict::Missing, "unsupported: docker".to_string());
                }
                ActionKind::Missing if action.starts_with("./.github/") => {
                    self.note_class(site, action.to_string(), Judgement::unknown("the action is not in the checkout"));
                    self.add(site, Need::Action, action, Verdict::Missing, "the action is not in the checkout".to_string());
                }
                ActionKind::Missing => {
                    self.note_class(site, action.to_string(), Judgement::unknown("the action is in another checkout that is not here"));
                    self.add(site, Need::Action, action, Verdict::Unsure, "the action is in another checkout that is not here".to_string());
                }
            }
            return;
        }
        let rule = ACTIONS
            .iter()
            .find(|(name, _)| action == *name || action.strip_prefix(*name).is_some_and(|rest| rest.starts_with('/')));
        let (verdict, note) = match rule.map(|(_, rule)| rule) {
            Some(Rule::Builtin(note)) => (Verdict::Ok, format!("built in: {note}")),
            Some(Rule::Tools(tools)) => {
                let answers: Vec<(Verdict, String)> = tools.iter().map(|t| self.tool(t)).collect();
                let worst = answers.iter().map(|(v, _)| *v).max().unwrap_or(Verdict::Ok);
                let notes: Vec<String> = answers.into_iter().map(|(_, n)| n).collect();
                (worst, notes.join(", "))
            }
            Some(Rule::Native(note)) => (Verdict::Native, note.to_string()),
            Some(Rule::Missing(note)) => (Verdict::Missing, note.to_string()),
            None => (Verdict::Missing, "an action from the marketplace: no known replacement".to_string()),
        };
        self.add(site, Need::Action, action, verdict, note);
    }

    fn what(&mut self, site: &Site, workflow: &Workflow, what: &What, _condition: Tri, windows: bool) {
        match what {
            What::Run { script, shell } => {
                let kind = Shell::of(shell.as_deref(), windows);
                let mut seen = Vec::new();
                let filled = self.scope.fill(script);
                self.text_demands(site, &filled);
                self.variable_demands(site, &filled);
                self.functions = step_class::functions_of(script);
                for command in shell::commands(script, kind) {
                    self.command(site, &command, 0, &mut seen);
                }
                self.functions.clear();
            }
            What::Uses { action, with, .. } => {
                let with = self.scope.fill_all(with);
                for demand in ready::action_demands(&site.job, site.step, action, &with) {
                    self.push_demand(demand);
                }
                for text in with.values() {
                    self.text_demands(site, text);
                }
                self.action(site, workflow, action, &with);
            }
            What::Nothing => {}
        }
    }

    fn job(&mut self, workflow: &Workflow, job: &Job) {
        let site = Site { job: job.key.clone(), cell: job.id.clone(), step: None, via: None };
        match job.platform.os {
            Os::Linux => {}
            Os::Mac => self.add(
                &site,
                Need::Runner,
                &format!("runs-on {}", job.platform.label),
                Verdict::Native,
                "a Mac node that allows native steps".to_string(),
            ),
            Os::Windows => self.add(
                &site,
                Need::Runner,
                &format!("runs-on {}", job.platform.label),
                Verdict::Missing,
                "no Windows node: a job that tests Windows needs a Windows machine".to_string(),
            ),
            Os::Unknown if job.reusable.is_none() => self.add(
                &site,
                Need::Runner,
                &format!("runs-on {}", job.runs_on),
                Verdict::Unsure,
                "runs-on is not known before the run".to_string(),
            ),
            Os::Unknown => {}
        }
        if job.container || job.services {
            self.add(
                &site,
                Need::Runner,
                "container or services",
                Verdict::Missing,
                "unsupported: docker".to_string(),
            );
        }
        self.artifacts = job.steps.iter().any(|s| matches!(&s.what, What::Uses { action, .. } if action.contains("download-artifact")));
        self.scope = Scope::of_in(workflow, job);
        for text in job.env_open.values() {
            let text = self.scope.fill(text);
            self.text_demands(&site, &text);
        }
        if job.reusable.is_some() {
            self.note_class(&site, job.reusable.clone().unwrap_or_default(), Judgement::unknown("a reusable workflow: its jobs are not read (use --called)"));
        }
        if let Some(path) = &job.reusable {
            self.add(
                &site,
                Need::Runner,
                path,
                Verdict::Unsure,
                "a reusable workflow: its jobs are not read".to_string(),
            );
        }
        let windows = job.platform.os == Os::Windows;
        for (index, step) in job.steps.iter().enumerate() {
            if step.condition == Tri::False {
                continue;
            }
            let site = Site {
                job: job.key.clone(),
                cell: job.id.clone(),
                step: Some(index),
                via: None,
            };
            self.step_needs(&site, step);
            self.what(&site, workflow, &step.what, step.condition, windows);
        }
    }
}

/// Checks every job of `workflow` against `catalogue`. `root` is the checkout, where the
/// scripts are.
pub fn check(workflow: &Workflow, catalogue: &Catalogue, root: Option<&Path>) -> Report {
    let mut checker = Checker {
        catalogue,
        root,
        findings: Vec::new(),
        diagnostics: workflow.diagnostics.clone(),
        scripts: BTreeMap::new(),
        installed: BTreeSet::new(),
        packages: Vec::new(),
        apt_commands: 0,
        evidence: Vec::new(),
        functions: BTreeSet::new(),
        artifacts: false,
        demands: Vec::new(),
        scope: Scope::default(),
    };
    // a job whose `if:` is false for the run does not run: its steps are not read
    for job in workflow.jobs.iter().filter(|job| job.condition != Tri::False) {
        checker.job(workflow, job);
    }
    let readiness = ready::judge(workflow, &checker.demands);
    let mut jobs: BTreeMap<String, Verdict> = BTreeMap::new();
    for job in workflow.jobs.iter().filter(|job| job.condition != Tri::False) {
        jobs.entry(job.key.clone()).or_insert(Verdict::Ok);
    }
    let skipped: Vec<String> = workflow
        .defined()
        .into_iter()
        .filter(|job| workflow.jobs.iter().filter(|cell| cell.key == job.key).all(|cell| cell.condition == Tri::False))
        .map(|job| job.key.clone())
        .collect();
    for finding in &checker.findings {
        let worst = jobs.entry(finding.job.clone()).or_insert(Verdict::Ok);
        *worst = (*worst).max(finding.verdict);
    }
    let classes = classify_jobs(workflow, &checker.evidence, &jobs);
    let steps_wasm = steps_wasm(workflow, &checker.findings);
    Report {
        file: workflow.file.clone(),
        source: catalogue.source.clone(),
        tools: catalogue.len(),
        defined_jobs: workflow.defined_jobs,
        expanded_jobs: workflow.jobs.len(),
        steps: workflow.defined().iter().map(|j| j.steps.len()).sum(),
        findings: checker.findings,
        jobs,
        diagnostics: checker.diagnostics,
        packages: checker.packages,
        apt_commands: checker.apt_commands,
        classes,
        readiness,
        skipped,
        judged: ready::judged_as(&workflow.facts),
        steps_wasm,
    }
}

impl Report {
    /// 0: it can run. 3: a job cannot run anywhere.
    pub fn exit_code(&self) -> u8 {
        if self.jobs.values().any(|v| *v == Verdict::Missing) {
            3
        } else {
            0
        }
    }

    pub fn jobs_with(&self, verdict: Verdict) -> Vec<&str> {
        self.jobs
            .iter()
            .filter(|(_, v)| **v == verdict)
            .map(|(k, _)| k.as_str())
            .collect()
    }

    /// What is wanted: each thing that is missing, native or unsure, with the jobs and
    /// steps it holds up. The most jobs first.
    pub fn wanted(&self) -> Vec<Row> {
        let mut rows: BTreeMap<(Need, String, Verdict), (String, BTreeSet<&str>, BTreeSet<(&str, Option<usize>)>, Option<Reason>)> =
            BTreeMap::new();
        for finding in self.findings.iter().filter(|f| f.verdict >= Verdict::Unsure) {
            let entry = rows
                .entry((finding.kind, finding.what.clone(), finding.verdict))
                .or_insert_with(|| (finding.note.clone(), BTreeSet::new(), BTreeSet::new(), finding.reason));
            entry.1.insert(finding.job.as_str());
            if finding.step.is_some() {
                entry.2.insert((finding.job.as_str(), finding.step));
            }
        }
        let mut rows: Vec<Row> = rows
            .into_iter()
            .map(|((kind, what, verdict), (note, jobs, steps, reason))| Row {
                what,
                kind,
                verdict,
                note,
                reason,
                jobs: jobs.len(),
                steps: steps.len(),
            })
            .collect();
        rows.sort_by(|a, b| {
            b.jobs
                .cmp(&a.jobs)
                .then(b.steps.cmp(&a.steps))
                .then(a.what.cmp(&b.what))
        });
        rows
    }

    /// The apt packages by package and by job, with the classes of `table`.
    pub fn apt(&self, table: &apt::Table) -> apt::Summary {
        apt::Summary::of(&self.packages, self.apt_commands, &self.other_blockers(), table)
    }

    /// The keys of the jobs something else than apt keeps from running: a missing or native finding
    /// that is not apt.
    pub fn other_blockers(&self) -> BTreeSet<String> {
        let apt_programs = ["apt-get", "apt", "apt-cache", "dpkg", "dpkg-query"];
        self.findings
            .iter()
            .filter(|f| matches!(f.verdict, Verdict::Missing | Verdict::Native))
            .filter(|f| !(f.kind == Need::Program && apt_programs.contains(&f.what.as_str())))
            .map(|f| f.job.clone())
            .collect()
    }

    /// The things found `ok`, by name, with how many steps use each.
    pub fn used_ok(&self) -> Vec<(String, usize)> {
        let mut steps: BTreeMap<&str, BTreeSet<(&str, Option<usize>)>> = BTreeMap::new();
        for finding in self.findings.iter().filter(|f| f.verdict <= Verdict::Patched) {
            if matches!(finding.kind, Need::Program | Need::Action) {
                steps
                    .entry(finding.what.as_str())
                    .or_default()
                    .insert((finding.job.as_str(), finding.step));
            }
        }
        let mut out: Vec<(String, usize)> =
            steps.into_iter().map(|(what, set)| (what.to_string(), set.len())).collect();
        out.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        out
    }

    /// Jobs whose tools are ok or patched and that need nothing else: the ones that can start alone.
    pub fn ready_jobs(&self) -> Vec<&str> {
        self.ready_groups().remove("ready").unwrap_or_default()
    }

    /// The jobs by what holds them up: the tools first (a job whose tools are not ok is in `tools`), then what `ready.rs`
    /// found.
    pub fn ready_groups(&self) -> BTreeMap<&'static str, Vec<&str>> {
        let mut groups: BTreeMap<&'static str, Vec<&str>> = READY_GROUPS.iter().map(|g| (*g, Vec::new())).collect();
        let none = Readiness::default();
        for (key, verdict) in &self.jobs {
            let group = if *verdict > Verdict::Patched { "tools" } else { self.readiness.get(key).unwrap_or(&none).group() };
            groups.entry(group).or_default().push(key.as_str());
        }
        groups
    }

    /// `ready`, `ready after <job>`, `needs network (...)` and so on, for a job.
    pub fn ready_label(&self, key: &str) -> String {
        match (self.jobs.get(key), self.readiness.get(key)) {
            (Some(verdict), _) if *verdict > Verdict::Patched => format!("tools: {}", verdict.name()),
            (_, Some(readiness)) => readiness.label(),
            _ => "ready".to_string(),
        }
    }

    /// The table of `--ready`: every job, the tools and what else it needs.
    pub fn ready_text(&self) -> String {
        let groups = self.ready_groups();
        let mut lines = vec![format!("{:<36} {:<8} {}", "job", "tools", "needs")];
        for group in READY_GROUPS {
            for key in groups.get(group).into_iter().flatten() {
                let verdict = self.jobs.get(*key).map_or("?", |v| v.name());
                lines.push(format!("{:<36} {:<8} {}", key, verdict, self.ready_label(key)));
            }
        }
        lines.push(String::new());
        lines.push(format!(
            "tool store: {} ({} tools). It gives programs; the guest of a job has no network of its own.",
            self.source, self.tools
        ));
        lines.push("ready: the tools are ok and nothing else is needed. cargo build and cargo test are not counted as network:".to_string());
        lines.push("the registry comes from the cargo home of the node. What a Python program opens is not read.".to_string());
        lines.push(format!("A run is judged as {}.", self.judged));
        lines.join("\n")
    }

    fn ready_summary(&self, limit: usize) -> Vec<String> {
        let groups = self.ready_groups();
        let mut lines = vec!["can a job start alone? (the tools first, then what else it needs)".to_string()];
        for group in READY_GROUPS {
            let jobs = groups.get(group).cloned().unwrap_or_default();
            let mut names: Vec<&str> = jobs.iter().take(limit).copied().collect();
            let more = jobs.len().saturating_sub(names.len());
            if more > 0 {
                names.push("...");
            }
            lines.push(format!("  {:<14} {:>3} jobs  {}", group, jobs.len(), names.join(", ")));
        }
        lines
    }

    pub fn text(&self, limit: usize) -> String {
        let mut lines = vec![format!(
            "{}: {} jobs ({} after the matrices), {} steps. Tools: {} ({} tools).",
            self.file, self.defined_jobs, self.expanded_jobs, self.steps, self.source, self.tools
        )];
        if !self.skipped.is_empty() {
            lines.push(format!(
                "{} {} skipped by the `if` for this run (not read): {}",
                self.skipped.len(),
                if self.skipped.len() == 1 { "job is" } else { "jobs are" },
                names_of(&self.skipped, 6)
            ));
        }
        lines.push(String::new());
        let rows = self.wanted();
        for verdict in Verdict::ALL {
            let jobs = self.jobs_with(verdict);
            if verdict == Verdict::Unsure {
                let steps: Vec<&Row> = rows.iter().filter(|r| r.verdict == Verdict::Unsure).collect();
                let count: usize = steps.iter().map(|r| r.steps).sum();
                lines.push(format!("unsure   {count:>3} steps"));
                for row in steps.iter().take(limit) {
                    lines.push(format!("  {:<28} {:>3} steps  {}", row.what, row.steps, row.shown_note()));
                }
                continue;
            }
            lines.push(format!("{:<8} {:>3} jobs", verdict.name(), jobs.len()));
            if verdict == Verdict::Ok || verdict == Verdict::Patched {
                continue;
            }
            for row in rows.iter().filter(|r| r.verdict == verdict).take(limit) {
                lines.push(format!(
                    "  {:<28} {:>3} jobs {:>3} steps  {}",
                    row.what, row.jobs, row.steps, row.shown_note()
                ));
            }
        }
        lines.push(String::new());
        lines.extend(self.ready_summary(limit));
        lines.extend(self.wasm_line());
        let patched: BTreeSet<&str> = self
            .findings
            .iter()
            .filter(|f| f.verdict == Verdict::Patched)
            .map(|f| f.what.as_str())
            .collect();
        if !patched.is_empty() {
            let names: Vec<&str> = patched.into_iter().collect();
            lines.push(format!("patched tools in use: {}", names.join(", ")));
        }
        for line in &self.diagnostics {
            lines.push(format!("note: {line}"));
        }
        lines.push(String::new());
        lines.push("step classes (generator, builder, runner, publisher):".to_string());
        for line in step_class::totals(&self.classes).text().lines() {
            lines.push(format!("  {line}"));
        }
        lines.push(String::new());
        lines.push("azci check --ready      each job: ready, ready after, needs network, secret or context".to_string());
        lines.push("azci check --wanted     the missing tools, by what they block".to_string());
        lines.push("azci check --classes    the class of each job, and why".to_string());
        lines.join("\n")
    }

    fn ready_json(&self) -> Value {
        let none = Readiness::default();
        let by_job: BTreeMap<&str, Value> = self
            .jobs
            .iter()
            .map(|(key, verdict)| {
                let mut value = self.readiness.get(key).unwrap_or(&none).json();
                value["tools"] = json!(verdict.name());
                let tools_ok = *verdict <= Verdict::Patched;
                value["ready"] = json!(tools_ok && self.readiness.get(key).map_or(true, Readiness::ready));
                value["state"] = json!(self.ready_label(key));
                (key.as_str(), value)
            })
            .collect();
        json!({
            "ready": self.ready_jobs(),
            "groups": self.ready_groups(),
            "jobs": by_job,
            "assumes": format!("the run is {}; cargo build and cargo test are not counted as network: the registry comes from the cargo home of the node; what a Python program opens is not read", self.judged),
        })
    }

    /// The table of `--wanted`: the things that are missing or native, most jobs first.
    pub fn wanted_text(&self, limit: usize) -> String {
        let mut lines = vec![format!(
            "{:<30} {:>9} {:>9}  {:<7} {}",
            "wanted", "blocks", "", "state", "note"
        )];
        let rows: Vec<Row> = self
            .wanted()
            .into_iter()
            .filter(|r| r.verdict == Verdict::Missing || r.verdict == Verdict::Native)
            .collect();
        for row in rows.iter().take(limit) {
            lines.push(format!(
                "{:<30} {:>4} jobs {:>4} steps  {:<7} {}",
                row.what,
                row.jobs,
                row.steps,
                row.verdict.name(),
                row.shown_note()
            ));
        }
        if rows.len() > limit {
            lines.push(format!("and {} more (--json lists all)", rows.len() - limit));
        }
        lines.join("\n")
    }

    /// By the key of the job: every program, action or runner that is not ok, with the verdict, the reason and the steps
    /// it was found in. The rows of `wanted` count the jobs; this says which ones.
    fn blockers_json(&self) -> Value {
        type Key<'a> = (&'a str, &'a str, &'a str, Option<&'static str>);
        let mut by_job: BTreeMap<&str, BTreeMap<Key, BTreeSet<Option<usize>>>> = BTreeMap::new();
        for finding in self.findings.iter().filter(|f| f.verdict >= Verdict::Unsure) {
            let key = (finding.kind.name(), finding.what.as_str(), finding.verdict.name(), finding.reason.map(|r| r.name()));
            by_job.entry(finding.job.as_str()).or_default().entry(key).or_default().insert(finding.step);
        }
        let jobs: BTreeMap<&str, Vec<Value>> = by_job
            .into_iter()
            .map(|(job, found)| {
                let rows = found
                    .into_iter()
                    .map(|((kind, what, verdict, reason), steps)| {
                        json!({"kind": kind, "what": what, "verdict": verdict, "reason": reason, "steps": steps.iter().flatten().count()})
                    })
                    .collect();
                (job, rows)
            })
            .collect();
        json!(jobs)
    }

    /// By the id of the job: each step with whether it can run in WASM, and why not.
    fn steps_wasm_json(&self) -> Value {
        let jobs: BTreeMap<&str, Vec<Value>> = self
            .steps_wasm
            .iter()
            .map(|(id, steps)| {
                let rows = steps
                    .iter()
                    .map(|s| json!({"step": s.step + 1, "label": s.label, "wasm": s.wasm.name(), "why": s.why}))
                    .collect();
                (id.as_str(), rows)
            })
            .collect();
        json!(jobs)
    }

    /// How many steps of the jobs that are not skipped can run in WASM, and how many cannot.
    pub fn wasm_counts(&self) -> BTreeMap<&'static str, usize> {
        let mut counts: BTreeMap<&'static str, usize> = BTreeMap::new();
        for steps in self.steps_wasm.values() {
            for step in steps {
                *counts.entry(step.wasm.name()).or_default() += 1;
            }
        }
        counts
    }

    /// One line: how many steps of the jobs can run in WASM. `None` when there is no step.
    pub fn wasm_line(&self) -> Option<String> {
        let counts = self.wasm_counts();
        let total: usize = counts.values().sum();
        if total == 0 {
            return None;
        }
        let of = |name: &str| counts.get(name).copied().unwrap_or(0);
        Some(format!(
            "steps: {} of {} can run in WASM, {} only on a node that allows native steps, {} cannot, {} are unsure, {} are skipped by their `if`",
            of("wasm"),
            total,
            of("native"),
            of("no"),
            of("unsure"),
            of("skipped")
        ))
    }

    pub fn json(&self) -> Value {
        let rows: Vec<Value> = self
            .wanted()
            .iter()
            .map(|r| {
                json!({
                    "what": r.what, "kind": r.kind.name(), "verdict": r.verdict.name(),
                    "note": r.note, "reason": r.reason.map(|r| r.name()), "jobs": r.jobs, "steps": r.steps,
                })
            })
            .collect();
        let jobs: BTreeMap<&str, Vec<&str>> =
            Verdict::ALL.iter().map(|v| (v.name(), self.jobs_with(*v))).collect();
        json!({
            "file": self.file,
            "blockers": self.blockers_json(),
            "tools": {"source": self.source, "count": self.tools},
            "jobs": {"defined": self.defined_jobs, "expanded": self.expanded_jobs, "steps": self.steps},
            "can_run": self.exit_code() == 0,
            "by_verdict": jobs,
            "wanted": rows,
            "ok": self.used_ok().into_iter().map(|(w, n)| json!({"what": w, "steps": n})).collect::<Vec<_>>(),
            "classes": step_class::json_of(&self.classes),
            "ready": self.ready_json(),
            "skipped": self.skipped,
            "steps_wasm": self.steps_wasm_json(),
            "diagnostics": self.diagnostics,
        })
    }
}

/// The first `most` of a list of names, and how many more there are.
fn names_of(names: &[String], most: usize) -> String {
    let shown: Vec<&str> = names.iter().take(most).map(String::as_str).collect();
    match names.len().saturating_sub(most) {
        0 => shown.join(", "),
        more => format!("{}, and {more} more", shown.join(", ")),
    }
}

/// The programs a run started, from a file with one name on a line, or `job<TAB>name`.
pub fn read_trace(text: &str) -> BTreeSet<String> {
    text.lines()
        .take(100_000)
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| line.rsplit('\t').next().unwrap_or(line).trim())
        .map(|name| base(name).to_string())
        .filter(|name| !name.is_empty())
        .collect()
}

/// What the static reading and a run disagree about: the programs the run started that
/// the reading did not find, and the programs the reading found that the run never started.
pub fn compare(report: &Report, observed: &BTreeSet<String>) -> (Vec<String>, Vec<String>) {
    let found: BTreeSet<String> = report
        .findings
        .iter()
        .filter(|f| f.kind == Need::Program)
        .map(|f| f.what.clone())
        .collect();
    let missed = observed.difference(&found).cloned().collect();
    let unused = found.difference(observed).cloned().collect();
    (missed, unused)
}

/// The tool lock of a run: for each program the run started, the tool that stands for it.
/// The entry hashes need the signed index of the store, which is not there yet, so they are
/// `null`.
pub fn lock(observed: &BTreeSet<String>, catalogue: &Catalogue) -> Value {
    let mut tools: BTreeMap<String, String> = BTreeMap::new();
    let mut unresolved = Vec::new();
    for program in observed {
        match catalogue.tool_of(program) {
            Some(entry) if entry.state == State::Built => {
                tools.insert(entry.name.clone(), entry.version.clone());
            }
            _ => unresolved.push(program.clone()),
        }
    }
    json!({
        "v": 1,
        "tools": tools.iter().map(|(name, version)| json!({"name": name, "version": version, "hash": null})).collect::<Vec<_>>(),
        "programs": observed,
        "unresolved": unresolved,
        "note": "entry hashes need the signed index of the tool store",
    })
}

struct Arguments {
    files: Vec<String>,
    json: bool,
    wanted: bool,
    all: bool,
    manifests: Vec<String>,
    observed: Option<String>,
    write_lock: Option<String>,
    /// `--plan`: then the plan of each file, with these options of `plan`.
    plan: bool,
    forward: Vec<String>,
    /// `--apt`: the apt packages by package and by job.
    apt: bool,
    apt_table: Option<String>,
    /// `--deep`: read the package and contents indexes of the image.
    deep: bool,
    image: Option<String>,
    /// `--called`: the jobs of the workflows a job calls are checked too.
    called: bool,
    /// `--classes`: the class of each job and its reason.
    classes: bool,
    /// `--ready`: each job, and what it needs besides its tools.
    ready: bool,
    /// `--event`: the run is this event (`workflow_dispatch`).
    event: Option<String>,
    /// `--input name=value`: what a dispatch was given.
    inputs: Vec<String>,
}

fn parse(args: &[String]) -> Result<Arguments, String> {
    let mut out = Arguments {
        files: Vec::new(),
        json: false,
        wanted: false,
        all: false,
        manifests: Vec::new(),
        observed: None,
        write_lock: None,
        plan: false,
        forward: Vec::new(),
        apt: false,
        apt_table: None,
        deep: false,
        image: None,
        called: false,
        classes: false,
        ready: false,
        event: None,
        inputs: Vec::new(),
    };
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let mut value = |what: &str| args.next().cloned().ok_or_else(|| format!("{what} needs a value"));
        match arg.as_str() {
            "--json" => out.json = true,
            "--wanted" => out.wanted = true,
            "--all" => out.all = true,
            "--manifest" => out.manifests.push(value("--manifest")?),
            "--observed" => out.observed = Some(value("--observed")?),
            "--write-lock" => out.write_lock = Some(value("--write-lock")?),
            "--plan" => out.plan = true,
            "--apt" => out.apt = true,
            "--apt-table" => out.apt_table = Some(value("--apt-table")?),
            "--deep" => {
                out.deep = true;
                out.apt = true;
            }
            "--image" => out.image = Some(value("--image")?),
            "--called" => out.called = true,
            "--classes" => out.classes = true,
            "--ready" => out.ready = true,
            "--event" => {
                let name = value("--event")?;
                out.forward.push(arg.clone());
                out.forward.push(name.clone());
                out.event = Some(name);
            }
            "--input" => {
                let input = value("--input")?;
                out.forward.push(arg.clone());
                out.forward.push(input.clone());
                out.inputs.push(input);
            }
            // the options of `plan` that `--plan` passes on
            "--network" | "--costs" | "--savings" | "--job-cores" | "--model" => {
                out.forward.push(arg.clone());
                out.forward.push(value(arg)?);
            }
            "--explain" | "--skip-unrunnable" | "--assume-runnable" | "--no-called" => out.forward.push(arg.clone()),
            other if other.starts_with("--") => return Err(format!("unknown option {other}")),
            other => out.files.push(other.to_string()),
        }
    }
    if out.write_lock.is_some() && out.observed.is_none() {
        return Err("--write-lock needs --observed <file>: the lock is made from what a run started".to_string());
    }
    Ok(out)
}

/// The tool list: the manifests named, then what the tool store has.
pub fn catalogue_of(manifests: &[String]) -> Result<Catalogue, String> {
    let mut catalogue = Catalogue::default();
    for file in manifests {
        let text = fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
        let name = Path::new(file).file_name().map_or(file.clone(), |n| n.to_string_lossy().into_owned());
        catalogue.overlay(Catalogue::from_manifest(&text, &name)?);
    }
    let setup = crate::replicate::Setup::from_env()?;
    let store = match setup.own {
        Some(own) => Some((own, "your tool store")),
        None if setup.cache.is_file() => Some((
            crate::location::Location::Database(crate::tools::Database::File(setup.cache.clone())),
            "the local tool cache",
        )),
        None => None,
    };
    if let Some((store, name)) = store {
        let tools = crate::replicate::tools_of(&store, &crate::bundled::Bundled, setup.scratch.join("own"))?;
        catalogue.overlay(Catalogue::from_store(&tools, name));
    }
    Ok(catalogue)
}

pub fn repo_root() -> Option<std::path::PathBuf> {
    let here = std::env::current_dir().ok()?;
    here.ancestors()
        .find(|folder| folder.join(".github/workflows").is_dir())
        .map(Path::to_path_buf)
}

/// The folder of the downloaded package indexes, next to the tool cache.
fn apt_folder() -> Result<std::path::PathBuf, String> {
    if let Ok(folder) = std::env::var("AZCI_APT_CACHE") {
        if !folder.is_empty() {
            return Ok(std::path::PathBuf::from(folder));
        }
    }
    let setup = crate::replicate::Setup::from_env()?;
    Ok(setup.cache.with_file_name("apt"))
}

/// Deep apt inspection of the packages of a report: the indexes of the image are fetched (or found by
/// digest in the folder), the closures are read, the contents index gives the files.
fn deep_apt(
    report: &Report,
    catalogue: &Catalogue,
    table: &apt::Table,
    image: Option<&str>,
) -> Result<apt_index::DeepSummary, String> {
    let label = image.unwrap_or("ubuntu-22.04");
    let image = apt_index::image_of(label).ok_or_else(|| format!("--image {label}: use ubuntu-22.04, ubuntu-24.04, ubuntu-22.04-arm or ubuntu-24.04-arm"))?;
    let folder = apt_folder()?;
    let mirror = apt_index::load_mirror(image, &folder, &mut |line| crate::say(&format!("apt: {line}")))?;
    let index = apt_index::read_packages(&mirror.packages)?;
    let roots = |recommends: bool| -> BTreeSet<String> {
        report
            .packages
            .iter()
            .filter(|p| !p.dynamic && p.recommends == recommends)
            .map(|p| p.package.clone())
            .collect()
    };
    let with = roots(true);
    let mut wanted = apt_index::Deep::wanted(&index, &with, true);
    wanted.extend(apt_index::Deep::wanted(&index, &roots(false), false));
    let files = apt_index::read_contents_files(&mirror.contents, &wanted)?;
    let any_with = report.packages.iter().any(|p| p.recommends);
    let deep = apt_index::Deep { index: &index, files, catalogue, table, recommends: any_with };
    let release: Vec<&str> = mirror.release.split('+').map(|d| d.get(..12).unwrap_or(d)).collect();
    Ok(apt_index::DeepSummary::of(&deep, &report.packages, &report.other_blockers(), image.name, &format!("Release {}", release.join("+"))))
}

/// `azci check [file.yml ...] [--wanted] [--json] [--all] [--manifest tools.json]
/// [--observed trace] [--write-lock file]`
pub fn command(args: &[String]) -> Result<u8, String> {
    let options = parse(args)?;
    let files: Vec<std::path::PathBuf> = if options.files.is_empty() {
        let root = repo_root().ok_or("no .github/workflows here; name a workflow file")?;
        crate::workflow::find(&root)
    } else {
        options.files.iter().map(std::path::PathBuf::from).collect()
    };
    if files.is_empty() {
        return Err("no workflow files".to_string());
    }
    let catalogue = catalogue_of(&options.manifests)?;
    if catalogue.is_empty() {
        crate::say("note: there is no tool list (no store, no cache, no --manifest), so no program has a tool");
    }
    let table = match &options.apt_table {
        Some(file) => apt::Table::read(Path::new(file))?,
        None => apt::Table::builtin(),
    };
    // the workarounds that are built in, and those in the folder of the store: a folder that cannot be read is an error
    let store = crate::job::Store::open_default().ok();
    let workarounds = crate::workaround_cmd::load(store.as_ref())?;
    let observed = match &options.observed {
        Some(file) => {
            let text = fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
            Some(read_trace(&text))
        }
        None => None,
    };
    let event = Event::from_args(options.event.as_deref(), &options.inputs)?;
    let (mut code, mut documents) = (0u8, Vec::new());
    for file in &files {
        let workflow_options = crate::workflow::options_with(file, event.as_ref());
        let root = workflow_options.root.clone();
        let mut workflow = crate::workflow::read_file(file, &workflow_options)?;
        if options.called {
            workflow.include_called(&workflow_options);
        }
        let report = check(&workflow, &catalogue, root.as_deref());
        code = code.max(report.exit_code());
        let mut document = report.json();
        let summary = report.apt(&table);
        document["apt"] = summary.json();
        let (workaround_text, workaround_value) = crate::workaround_cmd::for_check(
            &workflow,
            &report,
            root.as_deref(),
            &workarounds,
            if options.all { usize::MAX } else { 12 },
        );
        document["workarounds"] = workaround_value;
        let mut text = if options.apt {
            let mut text = summary.text();
            if options.deep && !summary.jobs.is_empty() {
                let deep = deep_apt(&report, &catalogue, &table, options.image.as_deref())?;
                document["apt_deep"] = deep.json();
                text.push_str("\n\n");
                text.push_str(&deep.text());
            }
            text
        } else if options.wanted {
            report.wanted_text(if options.all { usize::MAX } else { 40 })
        } else if options.classes {
            step_class::text(&report.classes, usize::MAX)
        } else if options.ready {
            report.ready_text()
        } else {
            let mut text = report.text(if options.all { usize::MAX } else { 12 });
            if !summary.jobs.is_empty() {
                text.push_str(&format!(
                    "\napt: {} packages in {} jobs; {} jobs need only data or tools, {} a toolchain, {} native-only packages, {} unknown. azci check --apt lists them",
                    summary.packages.len(),
                    summary.jobs.len(),
                    summary.in_group(apt::Group::Store),
                    summary.in_group(apt::Group::Toolchain),
                    summary.in_group(apt::Group::Native),
                    summary.in_group(apt::Group::Unknown)
                ));
            }
            text.push('\n');
            text.push_str(workaround_text.trim_end());
            text
        };
        if let Some(observed) = &observed {
            let (missed, unused) = compare(&report, observed);
            document["observed"] = json!({"programs": observed.len(), "missed": missed, "never_started": unused});
            text.push_str(&format!(
                "\nobserved {} programs: the reading missed {} ({}); {} it found did not start",
                observed.len(),
                missed.len(),
                missed.join(" "),
                unused.len()
            ));
        }
        documents.push(document);
        if !options.json {
            crate::say(&text);
        }
    }
    if let (Some(file), Some(observed)) = (&options.write_lock, &observed) {
        let lock = lock(observed, &catalogue);
        let text = serde_json::to_string_pretty(&lock).map_err(|e| e.to_string())?;
        fs::write(file, format!("{text}\n")).map_err(|e| format!("{file}: {e}"))?;
        crate::say(&format!("wrote {file}"));
    }
    if options.json {
        let document = if documents.len() == 1 { documents.remove(0) } else { Value::Array(documents) };
        crate::say(&serde_json::to_string_pretty(&document).map_err(|e| e.to_string())?);
    }
    if options.plan {
        // the same files, the same tool lists, then where the jobs would go
        let mut plan_args: Vec<String> = options.forward.clone();
        for manifest in &options.manifests {
            plan_args.push("--manifest".to_string());
            plan_args.push(manifest.clone());
        }
        plan_args.extend(files.iter().map(|f| f.display().to_string()));
        let store = crate::job::Store::open_default()?;
        crate::say("");
        code = code.max(crate::plan::command(&store, &plan_args)?);
    }
    Ok(code)
}

#[cfg(test)]
#[path = "check_test.rs"]
mod tests;
