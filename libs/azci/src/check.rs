//! `azci check`: can this workflow run on the mesh at all?
//!
//! The answer comes from the workflow file, the tool list and the checkout. Nothing is run.
//! Every program a step starts, every action it uses and the system the job runs on is one
//! finding. A finding is `ok`, `patched` (a tool of ours with patches), `native` (only on a
//! node that allows native steps), `missing` (there is no build for WASM) or `unsure` (the
//! program is made up when the script runs). `unsure` is never turned into `ok`.
//!
//! A script a step calls (`./scripts/x.sh`, `bash x.sh`) is read in turn, five levels deep. Of a
//! Python script the programs that it starts by a name in its text are read (`python_reads`).

use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    rc::Rc,
};

use serde_json::{json, Value};

use crate::{
    docker_image, docker_run,
    door_guest::Feature,
    door_reach::Reach,
    action_check::{self, Seen},
    action_live::Actions,
    apt::{self, PackageUse},
    apt_index, apt_library,
    catalogue::{Catalogue, State},
    ci_files,
    ci_ref::RunRef,
    event::Event,
    expr::Tri,
    job_scripts::Scripts,
    kvm,
    lanes::Reason,
    native_linux,
    python_reads::{self, Programs, Python},
    ready::{self, Ask, Demand, Readiness, Scope},
    shell::{self, program_base, Command, Kind, Script, Shell},
    step_class::{self, Class, Context, Evidence, InScript, JobClass, Judgement, PathState},
    cargo_git,
    rust_target::{self, Checked, Work},
    tool_version::{self, Fit, Ours, Program},
    verdict,
    workflow::{self, ActionKind, Job, Os, Platform, Step, What, Workflow},
};

/// The groups of `ready_groups`, in the order they are shown.
const READY_GROUPS: [&str; 6] = ["ready", "ready after", "needs network", "needs secret", "needs context", "tools"];

/// Scripts called by scripts are read this deep.
const DEEPEST_SCRIPT: usize = 5;
/// More findings than this are not kept.
const MOST_FINDINGS: usize = 200_000;
/// The most characters of the name of what a finding is about, and of its note: a script can be one word.
const LONGEST_WHAT: usize = 1_000;
const LONGEST_NOTE: usize = 2_000;
/// The bytes of all that a check keeps of a file. When they are full the check ends, and says so ([`Report::is_cut`]).
const MOST_KEPT: usize = 256 << 20;
/// The most calls of scripts that one job of a check follows, all matrix cells of the job together; the calls after that stay unread.
const MOST_SCRIPT_CALLS: usize = 10_000;
/// So many commands are walked in a whole check. A script is walked again for each step and each cell that starts it, and a script of 20,000 lines that
/// 2,000 steps start would be walked for hours. The jobs of this repository have about 100,000.
const MOST_WALKED: usize = 1_000_000;
/// For a program that is started by its path, the commands before it are looked through for the one that made it: so many bytes of them for all
/// programs of all jobs. The scripts of a job can hold [`MOST_FINDINGS`] such lines together, and each would look at all of them before it.
const MOST_LOOKED_THROUGH: u64 = 2 << 30;
/// A script that one step calls this often or more is told in one diagnostic with its count.
const MANY_CALLS: usize = 10;
/// Diagnostics beyond this number are dropped.
const MOST_DIAGNOSTICS: usize = 1_000;
/// The most local composite actions that one job of a check opens, all matrix cells of the job together; the openings after that stay unread.
const MOST_ACTION_WALKS: usize = 2_000;

/// The line of a report whose check reached a limit.
const CUT: &str = "the file is too large for a check: something was not looked at, and azci run refuses it";

/// Keeps `text` once among the lines of a report: as many lines as the cap holds, then one line that says the rest are left out.
fn keep_line(lines: &mut Vec<String>, text: String) {
    if lines.contains(&text) {
        return;
    }
    if lines.len() < MOST_DIAGNOSTICS {
        lines.push(text);
    } else if lines.len() == MOST_DIAGNOSTICS {
        lines.push(format!("more than {MOST_DIAGNOSTICS} notes: the rest are left out"));
    }
}

/// The notes that the reader of the workflow made, as many as the cap holds, and a line that says how many were left out.
fn capped(notes: &[String]) -> Vec<String> {
    let mut out: Vec<String> = notes.iter().take(MOST_DIAGNOSTICS).cloned().collect();
    if notes.len() > MOST_DIAGNOSTICS {
        out.push(format!("{} more notes of the workflow reader are left out", notes.len() - MOST_DIAGNOSTICS));
    }
    out
}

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
    /// The step is `@linux PROGRAM ...`: only a node that put PROGRAM on its list can take the job.
    pub linux: Option<String>,
    /// Why a program that is known does not do here.
    pub apart: Option<Apart>,
}

/// Why a program that is known does not do in the WASM lane.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Apart {
    /// This job makes it, for its own system.
    FromJob(String),
    /// It checks the code for this target, and the store has no standard library for it.
    Target(String),
    /// It needs packages of this git repository, and the cargo of the store fetches none from git.
    Git(cargo_git::Repository),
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
pub(crate) fn step_label(step: &Step) -> String {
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
        files: None,
        actions: None,
        findings: Vec::new(),
        diagnostics: Vec::new(),
        is_cut: false,
        commands_walked: 0,
        scripts: BTreeMap::new(),
        walked: BTreeMap::new(),
        script_calls: BTreeMap::new(),
        scripts_cut: BTreeSet::new(),
        action_walks: BTreeMap::new(),
        open_actions: Vec::new(),
        installed: BTreeSet::new(),
        packages: Vec::new(),
        apt_commands: 0,
        evidence: Vec::new(),
        evidence_of_cell: 0,
        look: Cell::new(MOST_LOOKED_THROUGH),
        python: Python::default(),
        python_walked: BTreeSet::new(),
        locks: cargo_git::Locks::default(),
        functions: BTreeSet::new(),
        artifacts: false,
        made: Vec::new(),
        before: BTreeSet::new(),
        target: TargetOf::default(),
        targets: BTreeMap::new(),
        folder: cargo_git::Folder::default(),
        demands: Vec::new(),
        commands: Vec::new(),
        kept: 0,
        images: Ok(docker_image::Table::default()),
        reach: Reach::none(),
        scope: Scope::default(),
    };
    checker.program_verdict(program)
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
    /// What each step needs besides its programs: secrets, context, network, artifacts.
    pub demands: Vec<Demand>,
    /// The programs that the steps start, also in the scripts of the checkout that they start.
    pub commands: Vec<Ran>,
    /// The file is too large for a check: something was not looked at, and a job that reads as fine may not be.
    pub is_cut: bool,
    /// The jobs of this machine have a network: a door that decides about each host.
    pub has_door: bool,
    /// By the key of the job: the targets of its cargo commands.
    pub targets: BTreeMap<String, BTreeSet<Checked>>,
}

/// Whether the check knows what stands in for an action, or why nothing does.
pub fn knows_action(name: &str) -> bool {
    crate::ci_pages::serves(name) || ACTIONS.iter().any(|(known, _)| name == *known || name.strip_prefix(known).is_some_and(|rest| rest.starts_with('/')))
}

/// A program that a step starts.
#[derive(Clone, Debug)]
pub struct Ran {
    /// The key of the job.
    pub job: String,
    pub step: Option<usize>,
    /// The script of the checkout that it stands in.
    pub via: Option<String>,
    pub command: Command,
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
static ACTIONS: [(&str, Rule); 29] = [
    ("actions/checkout", Rule::Builtin("the checkout is copied into the job")),
    ("actions/cache", Rule::Builtin("a directory cache")),
    ("Swatinem/rust-cache", Rule::Builtin("a directory cache")),
    ("actions/upload-artifact/merge", Rule::Missing("azci does not put artifacts together")),
    ("actions/upload-artifact", Rule::Builtin("artifacts go back to the submitter")),
    ("actions/download-artifact", Rule::Builtin("artifacts come from earlier jobs")),
    ("actions/upload-pages-artifact", Rule::Builtin("the pages are an artifact of the run")),
    ("actions/configure-pages", Rule::Builtin("the address of the pages is the one that azproxy serves")),
    ("dtolnay/rust-toolchain", Rule::Tools(&["rustc", "cargo"])),
    ("actions-rs/toolchain", Rule::Tools(&["rustc", "cargo"])),
    ("actions-rust-lang/setup-rust-toolchain", Rule::Tools(&["rustc", "cargo"])),
    ("actions/setup-python", Rule::Tools(&["python"])),
    ("actions/setup-node", Rule::Tools(&["node"])),
    ("actions/setup-java", Rule::Missing("no Java for WASM")),
    ("actions/setup-dotnet", Rule::Missing("no .NET for WASM")),
    ("actions/setup-go", Rule::Tools(&["go"])),
    ("ruby/setup-ruby", Rule::Tools(&["ruby"])),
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
    ("actions/setup-ruby", Rule::Tools(&["ruby"])),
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
static UNAVAILABLE: [(&str, &str); 17] = [
    ("apt-get", "no apt in WASM; add the library as a tool, e.g. libssl"),
    ("apt", "no apt in WASM; add the library as a tool, e.g. libssl"),
    ("apt-cache", "no apt in WASM; add the library as a tool, e.g. libssl"),
    ("dpkg", "no apt in WASM; add the library as a tool, e.g. libssl"),
    ("dnf", "no package manager in WASM; add the library as a tool"),
    ("yum", "no package manager in WASM; add the library as a tool"),
    ("apk", "no package manager in WASM; add the library as a tool"),
    ("pacman", "no package manager in WASM; add the library as a tool"),
    ("snap", "no package manager in WASM; add the library as a tool"),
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

/// The most targets of one job that are kept.
const MOST_TARGETS: usize = 32;

/// What says the target of a cargo command that does not name one.
#[derive(Default)]
struct TargetOf {
    platform: Option<Platform>,
    /// `CARGO_BUILD_TARGET` of the step or its job.
    env: Option<String>,
    /// `build.target` of the checkout.
    config: Option<String>,
}

struct Site {
    job: String,
    cell: String,
    step: Option<usize>,
    via: Option<String>,
}

struct Checker<'a> {
    /// What the jobs of this machine reach.
    reach: Reach,
    catalogue: &'a Catalogue,
    root: Option<&'a Path>,
    /// Where the actions of the marketplace come from; `None` when they are not looked at.
    actions: Option<&'a dyn Actions>,
    findings: Vec<Finding>,
    diagnostics: Vec<String>,
    /// Something was left out because a limit of the whole check was reached.
    is_cut: bool,
    /// Against [`MOST_WALKED`].
    commands_walked: usize,
    /// The files of the checkout that the commands start; `None` when the checkout is not known.
    files: Option<Scripts>,
    /// Scripts read once: their commands, or `None` when there is no such file.
    scripts: BTreeMap<String, Option<Rc<[Command]>>>,
    /// The scripts that a step has walked, by job, matrix cell, step and path: the smallest depth they were walked at, and how many
    /// times the step called them. A call of a script that was walked is counted, and the script is walked once.
    walked: BTreeMap<(String, String, Option<usize>, String), (usize, usize)>,
    /// How many calls of scripts each job has followed.
    script_calls: BTreeMap<String, usize>,
    /// The steps of the jobs and cells that called a script after the bound: each has one finding for it.
    scripts_cut: BTreeSet<(String, String, Option<usize>)>,
    /// How many local composite actions each job has opened.
    action_walks: BTreeMap<String, usize>,
    /// The local actions that are being read, the outermost first.
    open_actions: Vec<String>,
    /// Crates a job installs with `cargo install`, by job id.
    installed: BTreeSet<(String, String)>,
    packages: Vec<PackageUse>,
    apt_commands: usize,
    /// What each command of each step is (`step_class`).
    evidence: Vec<Evidence>,
    /// The first one of the cell being read.
    evidence_of_cell: usize,
    /// So many bytes of it may still be looked through for what made a program ([`MOST_LOOKED_THROUGH`]).
    look: Cell<u64>,
    python: Python,
    /// The Python scripts that a step has started, by cell, step and path.
    python_walked: BTreeSet<(String, Option<usize>, String)>,
    /// The `Cargo.lock` files.
    locks: cargo_git::Locks,
    /// Functions the script being read defines: a call of one is not a program.
    functions: BTreeSet<String>,
    /// The job being read downloads artifacts of earlier jobs.
    artifacts: bool,
    /// The artifacts of all jobs, and the keys of the jobs that the job being read waits for.
    made: Vec<ready::Made>,
    before: BTreeSet<String>,
    /// What says the target of a cargo command that does not name one.
    target: TargetOf,
    /// By the key of the job.
    targets: BTreeMap<String, BTreeSet<Checked>>,
    /// The folder that the command being read runs in.
    folder: cargo_git::Folder,
    /// What the steps need besides programs (`ready.rs`).
    demands: Vec<Demand>,
    commands: Vec<Ran>,
    /// The bytes of the texts that are kept here, against [`MOST_KEPT`].
    kept: usize,
    /// The images that the tools of the store stand in for.
    images: Result<docker_image::Table, String>,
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
        Verdict::Native if has(&[kvm::MARK, native_linux::NOTE_MARK]) => Some(Reason::Kernel),
        Verdict::Native if has(&GRAPHICS_WORDS) => Some(Reason::Graphics),
        Verdict::Native => Some(Reason::OsSdk),
        Verdict::Missing if has(&OS_SDK_NOTES) => Some(Reason::OsSdk),
        Verdict::Missing if has(&KERNEL_NOTES) => Some(Reason::Kernel),
        _ => None,
    }
}

/// Words of a native finding that say it needs a display or a browser.
static GRAPHICS_WORDS: [&str; 6] = ["browser", "chrome", "chromium", "firefox", "xvfb", "webdriver"];
/// Notes of a missing finding that say it needs another system.
static OS_SDK_NOTES: [&str; 3] = ["windows only", "a windows toolchain", "no windows node"];
/// Notes of a missing finding that say it needs a kernel of its own.
static KERNEL_NOTES: [&str; 3] = ["real host", "unsupported: docker", "asks for the kernel of the machine"];
/// Programs of a browser or a display.
static BROWSERS: [&str; 7] = ["google-chrome", "chromium", "chrome", "chromedriver", "firefox", "geckodriver", "xvfb-run"];

/// The reason a program of a script cannot run in a guest, by its name: for a step of a job that is run.
pub fn reason_of_program(program: &str) -> Option<(Reason, String)> {
    let name = program_base(program);
    if let Some((_, note)) = NATIVE.iter().find(|(p, _)| *p == name) {
        return reason_of(Verdict::Native, name, note).map(|r| (r, format!("{name}: {note}")));
    }
    if let Some((_, note)) = UNAVAILABLE.iter().find(|(p, _)| *p == name) {
        return reason_of(Verdict::Missing, name, note).map(|r| (r, format!("{name}: {note}")));
    }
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

/// The step and the text of the last of these commands that `is` looks for. Each one that is looked at takes its bytes out of `look`, and at 0 none is
/// looked at any more.
fn last_before(commands: &[Evidence], look: &Cell<u64>, is: &dyn Fn(&str, Option<Class>) -> bool) -> Option<(usize, String)> {
    for command in commands.iter().rev() {
        look.set(look.get().saturating_sub(64 + command.text.len() as u64));
        if look.get() == 0 {
            return None;
        }
        if let Some(step) = command.step.filter(|_| is(&command.text, command.judgement.class)) {
            return Some((step, command.text.clone()));
        }
    }
    None
}

/// What every job is, from the evidence of its commands: the highest class of its steps.
fn classify_jobs(workflow: &Workflow, evidence: &[Evidence], is_cut: bool, verdicts: &BTreeMap<String, Verdict>) -> Vec<JobClass> {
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
        // nobody knows what a check that was cut left out
        let mut found: BTreeSet<Option<Class>> = mine.iter().map(|e| e.counted).collect();
        if is_cut {
            found.insert(None);
        }
        out.push(JobClass {
            job: job.key.clone(),
            found,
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
        self.add_linux(site, kind, what, verdict, note, None);
    }

    /// Takes `bytes` and the names of `site` out of what the check may keep. `false`: there is no room.
    fn keeps(&mut self, site: &Site, bytes: usize) -> bool {
        if self.kept <= MOST_KEPT {
            self.kept += 64 + site.job.len() + site.cell.len() + site.via.as_ref().map_or(0, String::len) + bytes;
        }
        !self.is_full()
    }

    /// Whether the texts that are kept take all of the room.
    fn is_full(&mut self) -> bool {
        self.is_cut |= self.kept > MOST_KEPT;
        self.kept > MOST_KEPT
    }

    /// Whether a list with `length` entries takes no more. Whoever reads the report knows then that something is missing in it.
    fn is_at(&mut self, length: usize, most: usize) -> bool {
        self.is_cut |= length >= most;
        length >= most
    }

    /// [`Checker::add`] for a finding that may be a program of a `@linux` step.
    fn add_linux(&mut self, site: &Site, kind: Need, what: &str, verdict: Verdict, note: String, linux: Option<String>) {
        let (short, line) = (crate::textfmt::cut(what, LONGEST_WHAT), crate::textfmt::cut(&note, LONGEST_NOTE));
        if self.is_at(self.findings.len(), MOST_FINDINGS) || !self.keeps(site, short.len() + line.len()) {
            return;
        }
        self.findings.push(Finding {
            job: site.job.clone(),
            cell: site.cell.clone(),
            step: site.step,
            kind,
            what: short,
            verdict,
            reason: reason_of(verdict, what, &note),
            kvm: verdict == Verdict::Native && note.contains(kvm::MARK),
            linux,
            apart: None,
            note: line,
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

    /// What the inputs of an action ask of the program that it sets up: a version, and for Ruby a bundler cache.
    fn setup_inputs(&self, program: Program, with: &BTreeMap<String, String>) -> Vec<(Verdict, String)> {
        let mut found = Vec::new();
        let Some(entry) = self.catalogue.get(program.tool()).filter(|entry| !entry.version.is_empty()) else { return found };
        let have = Ours::of_tool(program, &entry.version);
        let fit = tool_version::fit(program, &tool_version::asked(program, with, self.root), &have);
        match &fit {
            Fit::Same | Fit::Instead { .. } | Fit::NotStated => {}
            Fit::Other { .. } => found.extend(tool_version::refusal(program, &fit, std::slice::from_ref(&have)).map(|why| (Verdict::Missing, why))),
            // what is not known refuses nothing: the job runs, and the run says it (`tool_version::Told`)
            Fit::InTheRun { asked } => found.push((Verdict::Patched, format!("{} {asked} is known when the job runs; azci has {}", program.input(), have.text(program)))),
            Fit::FileNotRead { file, why } => found.push((Verdict::Patched, format!("the version in {file} was not read ({why}); azci has {}", have.text(program)))),
            Fit::OursNotKnown { asked } => found.push((Verdict::Patched, format!("{} {asked} is asked; azci has {}", program.input(), have.text(program)))),
        }
        if program == Program::Ruby && with.get("bundler-cache").is_some_and(|v| v.trim() == "true") {
            found.push((Verdict::Missing, "bundler-cache: true runs bundle install, which azci leaves to a step of the job".to_string()));
        }
        found
    }

    fn program_verdict(&self, name: &str) -> (Verdict, String) {
        let name = program_base(name);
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
        let name = program_base(name);
        let maker = if verdict == Verdict::Missing { self.maker_of(site, name) } else { None };
        let Some(maker) = maker else { return self.add(site, Need::Program, name, verdict, note) };
        let note = format!("the job {maker} builds it for its own system and hands it on as an artifact");
        self.add_apart(site, name, note, Apart::FromJob(maker));
    }

    /// A program for a native node, and why.
    fn add_apart(&mut self, site: &Site, name: &str, note: String, apart: Apart) {
        let at = self.findings.len();
        self.add(site, Need::Program, name, Verdict::Native, note);
        if let Some(finding) = self.findings.get_mut(at) {
            finding.apart = Some(apart);
        }
    }

    /// The targets that a command of cargo is about.
    fn rust_targets(&mut self, site: &Site, command: &Command, work: Work) {
        // a job of another system does not run here at all
        let Some(platform) = self.target.platform.as_ref().filter(|platform| platform.os == Os::Linux) else { return };
        let asked = rust_target::asked(command, self.target.env.as_deref(), self.target.config.as_deref(), platform);
        for checked in asked.into_iter().map(|asked| rust_target::checked(work, asked)) {
            if let Checked::NotHere { asked } = &checked {
                let note = format!("it reads the code for {asked}, and the Rust of the store has the standard library of {} only", rust_target::STANDARD.join(" and "));
                self.add_apart(site, "cargo", note, Apart::Target(crate::textfmt::cut(asked, LONGEST_WHAT)));
            }
            let kept = self.targets.entry(site.job.clone()).or_default();
            if kept.len() < MOST_TARGETS {
                kept.insert(checked);
            }
        }
    }

    /// The git repositories that a command of cargo takes packages from.
    fn git_packages(&mut self, site: &Site, command: &Command, sub: &str) {
        // a job of another system does not run here at all
        let here = self.target.platform.as_ref().is_some_and(|platform| platform.os == Os::Linux);
        let Some(root) = self.root.filter(|_| here) else { return };
        let repositories = match self.locks.needed(root, &self.folder, command, sub) {
            Ok(repositories) => repositories,
            Err(why) => return self.add(site, Need::Program, "cargo", Verdict::Unsure, format!("whether its packages come from git is not known: {why}")),
        };
        for from in repositories {
            let more = if from.packages > 1 { format!(" and {} more", from.packages - 1) } else { String::new() };
            let note = format!("{}{more} of Cargo.lock come from {}, and the cargo of the store takes packages from a registry only", from.package, from.address);
            self.add_apart(site, "cargo", note, Apart::Git(from));
        }
    }

    /// The job that makes a program which this job took from an artifact before.
    fn maker_of(&self, site: &Site, program: &str) -> Option<String> {
        let mut taken = self.demands.iter().filter(|demand| demand.job == site.job && demand.kind == Ask::Artifact);
        taken.find_map(|demand| self.made.iter().find(|made| self.before.contains(&made.maker) && made.maker != site.job && made.holds(&demand.what, program)).map(|made| made.maker.clone()))
    }

    fn cargo(&mut self, site: &Site, command: &Command) {
        self.program(site, "cargo");
        let Some(sub) = crate::inventory::cargo_subcommand(command) else { return };
        if let Some(work) = Work::of(sub) {
            self.rust_targets(site, command, work);
        }
        self.git_packages(site, command, sub);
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
                if !self.keeps(site, name.len()) {
                    break;
                }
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
    fn script_commands(&mut self, path: &str) -> Option<Rc<[Command]>> {
        let path = path.trim_start_matches("./").to_string();
        if let Some(known) = self.scripts.get(&path) {
            return known.clone();
        }
        let commands = self.read_script(&path);
        self.kept += commands.iter().flat_map(|commands| commands.iter()).map(size_of_command).sum::<usize>();
        self.scripts.insert(path, commands.clone());
        commands
    }

    fn read_script(&self, path: &str) -> Option<Rc<[Command]>> {
        let text = self.files.as_ref()?.text(path)?;
        let first = text.lines().next().unwrap_or("");
        let shell = if first.starts_with("#!") && first.contains("python") {
            Shell::Interpreter("python")
        } else {
            Shell::Bash
        };
        Some(shell::commands(&text, shell).into())
    }

    /// Keeps a line for the report once.
    fn tell(&mut self, text: String) {
        keep_line(&mut self.diagnostics, text);
    }

    /// Reads a script. Its `cd` holds inside of it only.
    fn script(&mut self, site: &Site, path: &str, depth: usize, seen: &mut Vec<String>) {
        let folder = self.folder.clone();
        self.walk_script(site, path, depth, seen);
        self.folder = folder;
    }

    fn walk_script(&mut self, site: &Site, path: &str, depth: usize, seen: &mut Vec<String>) {
        let path = &shell::one_spelling(path);
        if !self.keeps(site, path.len()) {
            return;
        }
        if seen.iter().any(|p| p == path) {
            return;
        }
        let calls = self.script_calls.entry(site.job.clone()).or_insert(0);
        *calls += 1;
        if *calls > MOST_SCRIPT_CALLS {
            if *calls == MOST_SCRIPT_CALLS + 1 {
                self.tell(format!("{}: scripts were called more than {MOST_SCRIPT_CALLS} times: the calls after that stay unread", site.job));
            }
            if self.scripts_cut.insert((site.job.clone(), site.cell.clone(), site.step)) {
                self.add(site, Need::Script, path, Verdict::Unsure, format!("the job calls scripts more than {MOST_SCRIPT_CALLS} times, and this call was not read"));
                self.note_class(site, path.to_string(), Judgement::unknown("the job calls more scripts than are read"));
            }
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
                // a script is walked once for each step: a call of it counts, and walks it again only from a smaller depth
                let key = (site.job.clone(), site.cell.clone(), site.step, path.to_string());
                let entry = self.walked.entry(key).or_insert((usize::MAX, 0));
                entry.1 += 1;
                let first = entry.0 == usize::MAX;
                if entry.0 <= depth {
                    return;
                }
                entry.0 = depth;
                if first {
                    self.add(
                        site,
                        Need::Script,
                        path,
                        Verdict::Ok,
                        format!("read: {} commands", commands.len()),
                    );
                }
                if depth >= DEEPEST_SCRIPT {
                    self.tell(format!("{path}: scripts call scripts deeper than {DEEPEST_SCRIPT}"));
                    self.note_class(site, path.to_string(), Judgement::unknown("scripts that start scripts are not read as deep as this one stands"));
                    return;
                }
                seen.push(path.to_string());
                let inner = Site {
                    job: site.job.clone(),
                    cell: site.cell.clone(),
                    step: site.step,
                    via: Some(path.to_string()),
                };
                let text = self.files.as_ref().and_then(|files| files.text(path));
                if let Some(text) = &text {
                    self.variable_demands(&inner, text);
                }
                let own = text.as_deref().map(step_class::functions_of).unwrap_or_default();
                let saved = std::mem::replace(&mut self.functions, own);
                for command in commands.iter() {
                    self.command(&inner, command, depth + 1, seen);
                }
                self.functions = saved;
                seen.pop();
            }
        }
    }

    /// Keeps what a judgement of the class of a command says.
    fn note_class(&mut self, site: &Site, text: String, judgement: Judgement) {
        let counted = judgement.class;
        self.note_counted(site, text, judgement, counted);
    }

    fn note_counted(&mut self, site: &Site, text: String, judgement: Judgement, counted: Option<Class>) {
        if self.is_at(self.evidence.len(), MOST_FINDINGS) || !self.keeps(site, text.len()) {
            return;
        }
        self.evidence.push(Evidence {
            job: site.job.clone(),
            cell: site.cell.clone(),
            step: site.step,
            via: site.via.clone(),
            text,
            judgement,
            counted,
        });
    }

    /// The class of a command: generator, builder, runner or publisher; or why it cannot be said.
    fn classify(&mut self, site: &Site, command: &Command) {
        let judgement = {
            let files = self.files.as_ref();
            let path_state = |path: &str| files.map_or(PathState::Missing, |files| files.state(path));
            let programs_in = |language: &str, path: &str| files.map_or(InScript::NotThere, |files| files.programs_in(language, path));
            // the jobs are looked at one after the other: what is there of this one stands at the end
            let earlier = |is: &dyn Fn(&str, Option<Class>) -> bool| last_before(&self.evidence[self.evidence_of_cell..], &self.look, is);
            let cx = Context {
                path_state: &path_state,
                programs_in: &programs_in,
                earlier: &earlier,
                functions: &self.functions,
                artifacts: self.artifacts,
                checkout: files.is_some(),
            };
            step_class::judge(command, &cx)
        };
        if let Some(judgement) = judgement {
            let counted = crate::rights::counted(command, &judgement);
            self.note_counted(site, command.text(), judgement, counted);
        }
    }

    fn push_demand(&mut self, demand: Demand) {
        // the door of a job gives it a token for GitHub
        let given = demand.kind == Ask::Secret && demand.what == crate::action_context::TOKEN && self.reach.has_a_door();
        if given || self.is_full() || self.is_at(self.demands.len(), ready::MOST_DEMANDS) {
            return;
        }
        self.kept += demand.job.len() + demand.what.len();
        self.demands.push(demand);
    }

    /// What the `${{ }}` of a text ask of the run.
    fn text_demands(&mut self, site: &Site, text: &str) {
        for demand in ready::demands_of_text(&self.scope, &site.job, site.step, text) {
            self.push_demand(demand);
        }
    }

    /// The `$GITHUB_*` variables of a script that a node does not set.
    fn variable_demands(&mut self, site: &Site, text: &str) {
        for name in self.scope.missing_variables(text) {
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
        if self.is_full() || self.is_at(self.commands_walked, MOST_WALKED) {
            return;
        }
        self.commands_walked += 1;
        self.classify(site, command);
        if command.kind == Kind::Program && !self.is_at(self.commands.len(), MOST_FINDINGS) && self.keeps(site, size_of_command(command)) {
            self.commands.push(Ran { job: site.job.clone(), step: site.step, via: site.via.clone(), command: command.clone() });
        }
        if let Some(what) = ready::network_of(command).filter(|_| !self.reach.serves(&site.job, command)) {
            let closed = self.reach.closed(&site.job, command);
            let what = if closed.is_empty() { what } else { format!("{what} ({}{}", closed.join(", "), crate::door_reach::NOT_OPEN) };
            self.push_demand(Demand { job: site.job.clone(), step: site.step, kind: Ask::Network, what });
        }
        // of the programs that start another one, this is the one that a guest does not have by itself
        if command.wrappers.iter().any(|wrapper| wrapper == "xargs") {
            self.program(site, "xargs");
        }
        match command.kind {
            Kind::Dynamic => self.add(site, Need::Program, &command.program, Verdict::Unsure, command.unknown().unwrap_or_default().to_string()),
            Kind::Builtin => {
                // `source x.sh` and `. x.sh` read another script
                if let Script::File(file) = command.script() {
                    if !file.contains('$') {
                        self.script(site, file, depth, seen);
                    }
                }
                if command.program == "cd" {
                    self.folder = self.folder.enter(command.args.first().map_or("", String::as_str));
                }
            }
            Kind::Program => {
                let name = command.program.as_str();
                if is_script_path(name) {
                    self.script(site, name, depth, seen);
                    return;
                }
                if name == native_linux::MARK {
                    // `@linux PROGRAM ...` runs the program of the list of the node that takes the job
                    match native_linux::program_in(&command.args) {
                        Some(program) => {
                            // a guest that starts from an iso or a disk, or asks for KVM, needs the device on that node too
                            let guest = kvm::needs(command).iter().any(|found| found.want == kvm::Want::Kvm);
                            let note = if guest { native_linux::check_note_kvm(&program) } else { native_linux::check_note(&program) };
                            self.add_linux(site, Need::Program, &program, Verdict::Native, note, Some(program.clone()));
                        }
                        None => self.add(site, Need::Program, name, Verdict::Unsure, "the program of the step is made up when the script runs".to_string()),
                    }
                    return;
                }
                let name = program_base(name);
                // `qemu-system-x86_64 -enable-kvm`, `bash -c 'qemu-kvm ...'`: the device is the reason, not a missing tool
                let mut explained = false;
                for found in kvm::needs(command) {
                    explained |= found.replaces && found.program == name;
                    let verdict = if found.want == kvm::Want::Kvm { Verdict::Native } else { Verdict::Missing };
                    self.add(site, Need::Program, &found.program, verdict, found.note);
                }
                if docker_run::is_docker(command) {
                    self.docker(site, command, depth, seen);
                    return;
                }
                if name == "cargo" {
                    self.cargo(site, command);
                    return;
                }
                if !explained {
                    // a tool that covers one use of a program (`luajit -bl FILE`, the verbs of gpg) provides the program for that use
                    match crate::catalogue::outside_of_tool(name, &command.args) {
                        Some(note) => self.add(site, Need::Program, name, Verdict::Missing, note.to_string()),
                        None => self.program(site, name),
                    }
                }
                if matches!(name, "apt-get" | "apt") {
                    self.apt(site, command);
                }
                if matches!(name, "python" | "python3") {
                    self.python(site, command);
                }
                if let Script::File(file) = command.script() {
                    if (file.ends_with(".sh") || file.contains('/')) && !file.contains('$') {
                        self.script(site, file, depth, seen);
                    }
                }
            }
        }
    }

    /// The tools of the store that stand in for an image.
    fn image_tools(&mut self, site: &Site, tools: &[String]) {
        for tool in tools {
            let program = Catalogue::programs_of(tool).first().copied().unwrap_or(tool.as_str()).to_string();
            self.program(site, &program);
        }
    }

    /// `docker run IMAGE COMMAND`: the tools that stand in for the image, and what the command needs besides.
    fn docker(&mut self, site: &Site, command: &Command, depth: usize, seen: &mut Vec<String>) {
        let asked = self.images.clone().and_then(|table| docker_run::needs(&table, command));
        match asked {
            Err(why) => self.add(site, Need::Program, "docker", Verdict::Missing, why),
            Ok(needs) => {
                if let Some(name) = &needs.open {
                    self.add(site, Need::Program, "docker", Verdict::Unsure, format!("the image {name} is made up when the script runs"));
                }
                if let Some(note) = needs.note {
                    self.tell(format!("{}: {note}", site.job));
                }
                self.image_tools(site, &needs.tools);
                for inner in needs.commands {
                    self.command(site, &inner, depth, seen);
                }
            }
        }
    }

    /// The programs that a Python script of the checkout starts, as far as the tool list has them: the reading is a guess, so a program that
    /// is not there is no blocker.
    fn python(&mut self, site: &Site, command: &Command) {
        let words = command.args.iter().map(|word| shell::unquote(word));
        let scripts: Vec<String> = words.filter(|word| word.ends_with(".py") && !word.contains('$')).map(|word| word.trim_start_matches("./").to_string()).collect();
        for file in scripts {
            let Some(files) = &self.files else { return };
            // as a script of the shell, it is walked once for each step
            if !self.python_walked.insert((site.cell.clone(), site.step, file.clone())) {
                continue;
            }
            if !self.keeps(site, file.len()) {
                return;
            }
            let programs = match self.python.programs(files, &file) {
                Programs::Known(programs) => programs,
                Programs::TooMany => {
                    self.tell(format!("the jobs start more than {} Python scripts: which programs the ones after that start is not known", python_reads::MOST_SCRIPTS));
                    return;
                }
            };
            let inner = Site { job: site.job.clone(), cell: site.cell.clone(), step: site.step, via: Some(file) };
            for program in programs.iter() {
                let (verdict, note) = self.program_verdict(program);
                if verdict <= Verdict::Patched {
                    self.add(&inner, Need::Program, program, verdict, note);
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
            if self.is_at(self.packages.len(), MOST_FINDINGS) || !self.keeps(site, word.0.len()) {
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

    /// An action of the marketplace: its files are read at the commit that its version names.
    fn marketplace(&mut self, site: &Site, workflow: &Workflow, action: &str, version: &str, with: &BTreeMap<String, String>) -> (Verdict, String) {
        let Some(from) = self.actions else { return (Verdict::Missing, "an action from the marketplace: no known replacement".to_string()) };
        let seen = match action_check::look(from, action, version) {
            Ok(seen) => seen,
            Err(why) => return (Verdict::Unsure, why),
        };
        let (Seen::Script { title, .. } | Seen::Steps { title, .. } | Seen::Docker { title }) = &seen;
        if !crate::action_fetch::is_commit(version) {
            self.tell(format!("{title}: the name {version} can move to other code; the commit in its place cannot"));
        }
        let title = title.clone();
        match seen {
            Seen::Docker { .. } => (Verdict::Missing, format!("{title}: unsupported: docker")),
            Seen::Script { programs, before_the_job, .. } => {
                if before_the_job && !self.open_actions.is_empty() {
                    return (Verdict::Missing, format!("{title}: it has a program that runs before the job, and it is used inside another action"));
                }
                let (verdict, note) = self.tool("node");
                self.add(site, Need::Program, "node", verdict, note.clone());
                for program in programs {
                    // a program that the store does not have may be one that the action can do without
                    let (found, note) = self.program_verdict(&program);
                    if found <= Verdict::Patched {
                        self.add(site, Need::Program, &program, found, note);
                    }
                }
                (verdict, format!("{title}: a JavaScript action, run on node ({note})"))
            }
            Seen::Steps { steps, inputs, .. } => {
                let name = format!("{action}@{version}");
                if self.open_actions.contains(&name) || self.open_actions.len() >= crate::action_live::DEEPEST {
                    return (Verdict::Missing, format!("{title}: actions use actions more than {} deep, or in a ring", crate::action_live::DEEPEST));
                }
                let walks = self.action_walks.entry(site.job.clone()).or_insert(0);
                *walks += 1;
                if *walks > MOST_ACTION_WALKS {
                    return (Verdict::Unsure, "the job opened more actions than are read".to_string());
                }
                let bound = inputs.into_iter().filter_map(|(name, default)| Some((name.clone(), with.get(&name).cloned().or(default)?))).collect();
                let inner = Site { job: site.job.clone(), cell: site.cell.clone(), step: site.step, via: Some(name.clone()) };
                self.scope.push(bound);
                self.open_actions.push(name);
                for step in &steps {
                    if step.condition == Tri::False || self.scope.is_for_another_system(step) {
                        continue;
                    }
                    self.what(&inner, workflow, &step.what, step.condition, false);
                }
                self.open_actions.pop();
                self.scope.pop();
                (Verdict::Ok, format!("{title}: a composite action"))
            }
        }
    }

    fn action(&mut self, site: &Site, workflow: &Workflow, action: &str, version: &str, with: &BTreeMap<String, String>) {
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
                    if self.open_actions.iter().any(|open| open == action) {
                        self.tell(format!("{action}: an action that uses itself, or opens an action that opens it: it is read once"));
                        self.add(site, Need::Action, action, Verdict::Unsure, "an action that uses itself is read once".to_string());
                        return;
                    }
                    if self.open_actions.len() >= crate::export::DEEPEST_ACTION {
                        self.tell(format!("{action}: local actions that open local actions are read {} levels deep", crate::export::DEEPEST_ACTION));
                        self.add(site, Need::Action, action, Verdict::Unsure, "nested deeper than the levels that are read".to_string());
                        return;
                    }
                    let walks = self.action_walks.entry(site.job.clone()).or_insert(0);
                    *walks += 1;
                    if *walks > MOST_ACTION_WALKS {
                        if *walks == MOST_ACTION_WALKS + 1 {
                            self.tell(format!("{}: local actions were opened more than {MOST_ACTION_WALKS} times: the openings after that stay unread", site.job));
                        }
                        self.add(site, Need::Action, action, Verdict::Unsure, "the job opened more local actions than are read".to_string());
                        return;
                    }
                    self.add(site, Need::Action, action, Verdict::Ok, "a local composite action".to_string());
                    let inner = Site {
                        job: site.job.clone(),
                        cell: site.cell.clone(),
                        step: site.step,
                        via: Some(action.to_string()),
                    };
                    let inputs = workflow::bind_inputs(local, with);
                    self.scope.push(inputs);
                    self.open_actions.push(action.to_string());
                    for step in &local.steps {
                        if step.condition == Tri::False {
                            continue;
                        }
                        self.step_needs(&inner, step);
                        self.what(&inner, workflow, &step.what, step.condition, false);
                    }
                    self.open_actions.pop();
                    self.scope.pop();
                }
                ActionKind::JavaScript => {
                    self.note_class(site, action.to_string(), Judgement::unknown("a JavaScript action of the repository: its code is not read"));
                    let (verdict, note) = self.tool("node");
                    self.add(site, Need::Program, "node", verdict, note.clone());
                    self.add(site, Need::Action, action, verdict, format!("a JavaScript action of the repository, run on node ({note})"));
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
                let mut answers: Vec<(Verdict, String)> = tools.iter().map(|t| self.tool(t)).collect();
                if let Some(program) = rule.and_then(|(name, _)| Program::of_action(name)) {
                    answers.extend(self.setup_inputs(program, with));
                }
                let worst = answers.iter().map(|(v, _)| *v).max().unwrap_or(Verdict::Ok);
                let notes: Vec<String> = answers.into_iter().map(|(_, n)| n).collect();
                (worst, notes.join(", "))
            }
            Some(Rule::Native(note)) => (Verdict::Native, note.to_string()),
            Some(Rule::Missing(note)) => (Verdict::Missing, note.to_string()),
            None if self.reach.has_pages() && crate::ci_pages::serves(action) => match &site.via {
                None => (Verdict::Ok, "built in: azci deploys the pages after the jobs".to_string()),
                Some(_) => (Verdict::Missing, "azci deploys the pages for a step of the job, and this one is inside of another action".to_string()),
            },
            // the job reads no file of these, and so the check does not either
            None if crate::job_run::does_itself(action) => (Verdict::Ok, "built in".to_string()),
            None => self.marketplace(site, workflow, action, version, with),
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
            What::Uses { action, version, with } => {
                let with = self.scope.fill_all(with);
                for demand in ready::action_demands(&site.job, site.step, action, &with) {
                    self.push_demand(demand);
                }
                for text in with.values() {
                    self.text_demands(site, text);
                }
                self.action(site, workflow, action, version, &with);
            }
            What::Nothing => {}
        }
    }

    fn job(&mut self, workflow: &Workflow, job: &Job) {
        let site = Site { job: job.key.clone(), cell: job.id.clone(), step: None, via: None };
        self.evidence_of_cell = self.evidence.len();
        match job.platform.os {
            Os::Linux => {}
            Os::Mac => self.add(
                &site,
                Need::Runner,
                &format!("runs-on {}", job.platform.label),
                Verdict::Native,
                "a Mac node that allows native steps. Its box is weaker than the one on Linux: no limit of the processors, a sandbox instead of a container, and no `ps` and `nohup`. Without a user of its own only the sandbox keeps a job from your files and from the passwords in your other programs, and a program that it starts can go on running after the job. So it runs only after your yes for its repository".to_string(),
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
        if let Some(image) = &job.image {
            match self.images.clone().and_then(|table| docker_run::of_job(&table, &image.name, &image.flags)) {
                _ if image.name.contains("${{") => self.add(&site, Need::Runner, "container", Verdict::Missing, format!("the image {} is not known before the run", image.name)),
                Ok((tools, note)) => {
                    if let Some(note) = note {
                        self.tell(format!("{}: {note}", site.job));
                    }
                    self.image_tools(&site, &tools);
                }
                Err(why) => self.add(&site, Need::Runner, "container", Verdict::Missing, why),
            }
        }
        match crate::services::tools(&job.services) {
            Ok(_) if job.services.is_empty() => {}
            Ok(_) if !self.reach.has_services() => self.add(&site, Need::Runner, "services", Verdict::Missing, crate::services::NO_NETWORK.to_string()),
            Ok(tools) => tools.iter().for_each(|tool| {
                let (verdict, note) = self.tool(tool);
                self.add(&site, Need::Runner, "services", verdict, note);
            }),
            Err(why) => self.add(&site, Need::Runner, "services", Verdict::Missing, why),
        }
        self.artifacts = job.steps.iter().any(|s| matches!(&s.what, What::Uses { action, .. } if action.contains("download-artifact")));
        self.before = if self.made.is_empty() { BTreeSet::new() } else { ready::needs_closure(workflow, &job.key) };
        self.scope = Scope::of_in(workflow, job);
        for text in job.image.iter().flat_map(|image| &image.flags) {
            let text = self.scope.fill(text);
            self.text_demands(&site, &text);
        }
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
        self.target.platform = Some(job.platform.clone());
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
            self.folder = step.working_directory.as_deref().map_or_else(cargo_git::Folder::default, |to| cargo_git::Folder::default().enter(to));
            let env = |of: &BTreeMap<String, String>| of.get("CARGO_BUILD_TARGET").cloned();
            self.target.env = env(&step.env).or_else(|| env(&step.env_open)).or_else(|| env(&job.env)).or_else(|| env(&job.env_open));
            self.what(&site, workflow, &step.what, step.condition, windows);
        }
    }
}

/// Checks every job of `workflow` against `catalogue`. `root` is the checkout, where the
/// scripts are. An action of the marketplace has no replacement then.
pub fn check(workflow: &Workflow, catalogue: &Catalogue, root: Option<&Path>) -> Report {
    check_with(workflow, catalogue, root, None)
}

/// [`check`], with the actions of the marketplace that this machine keeps, and fetches when it does not have them.
pub fn check_here(workflow: &Workflow, catalogue: &Catalogue, root: Option<&Path>) -> Report {
    check_reaching(workflow, catalogue, root, Reach::none())
}

/// [`check_here`] for a machine whose jobs reach something: a command that goes there is no reason to leave the job out.
pub fn check_reaching(workflow: &Workflow, catalogue: &Catalogue, root: Option<&Path>, reach: Reach) -> Report {
    check_from(&crate::action_fetch::GitHub::public(), workflow, catalogue, root, reach)
}

/// [`check_reaching`], with the place that the actions come from which this machine does not keep.
pub fn check_from(source: &dyn crate::action_fetch::Source, workflow: &Workflow, catalogue: &Catalogue, root: Option<&Path>, reach: Reach) -> Report {
    let shelf = crate::job::Store::default_root().ok().map(|store| action_check::shelf(crate::action_js::shelf_root(&store), source));
    check_all(workflow, catalogue, root, shelf.as_ref().map(|shelf| shelf as &dyn Actions), reach)
}

/// [`check`], with the place that the actions of the marketplace come from: they are fetched and read.
pub fn check_with(workflow: &Workflow, catalogue: &Catalogue, root: Option<&Path>, actions: Option<&dyn Actions>) -> Report {
    check_all(workflow, catalogue, root, actions, Reach::none())
}

fn check_all(workflow: &Workflow, catalogue: &Catalogue, root: Option<&Path>, actions: Option<&dyn Actions>, reach: Reach) -> Report {
    let mut checker = Checker {
        reach,
        catalogue,
        root,
        files: root.map(Scripts::of),
        actions,
        findings: Vec::new(),
        diagnostics: capped(&workflow.diagnostics),
        is_cut: false,
        commands_walked: 0,
        scripts: BTreeMap::new(),
        walked: BTreeMap::new(),
        script_calls: BTreeMap::new(),
        scripts_cut: BTreeSet::new(),
        action_walks: BTreeMap::new(),
        open_actions: Vec::new(),
        installed: BTreeSet::new(),
        packages: Vec::new(),
        apt_commands: 0,
        evidence: Vec::new(),
        evidence_of_cell: 0,
        look: Cell::new(MOST_LOOKED_THROUGH),
        python: Python::default(),
        python_walked: BTreeSet::new(),
        locks: cargo_git::Locks::default(),
        functions: BTreeSet::new(),
        artifacts: false,
        made: ready::made(workflow),
        before: BTreeSet::new(),
        target: TargetOf { config: root.and_then(rust_target::of_config), ..TargetOf::default() },
        targets: BTreeMap::new(),
        folder: cargo_git::Folder::default(),
        demands: Vec::new(),
        commands: Vec::new(),
        kept: 0,
        images: root.map_or_else(|| Ok(docker_image::Table::built_in()), docker_image::Table::of),
        scope: Scope::default(),
    };
    // a job whose `if:` is false for the run does not run: its steps are not read
    for job in workflow.jobs.iter().filter(|job| job.condition != Tri::False) {
        checker.job(workflow, job);
    }
    // a script that a step called often is told once, with its count
    let repeated: Vec<String> = checker
        .walked
        .iter()
        .filter(|(_, (_, calls))| *calls >= MANY_CALLS)
        .map(|((job, _, step, path), (_, calls))| {
            let place = step.map_or("the job".to_string(), |index| format!("step {}", index + 1));
            format!("{path}: called {calls} times in {place} of {job}: it is read once")
        })
        .collect();
    for line in repeated.into_iter().chain(checker.files.as_ref().and_then(Scripts::cut)) {
        checker.tell(line);
    }
    if checker.look.get() == 0 {
        checker.tell(format!("the jobs start more programs by their path than azci looks at: {} MiB of the commands before them were looked through, and what made the others is not known", MOST_LOOKED_THROUGH >> 20));
    }
    let readiness = ready::judge(workflow, &checker.demands);
    let has_door = checker.reach.has_a_door();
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
    let is_cut = checker.is_cut;
    if is_cut {
        // before all other notes, of which some can be left out
        checker.diagnostics.insert(0, CUT.to_string());
    }
    let classes = classify_jobs(workflow, &checker.evidence, is_cut, &jobs);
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
        demands: checker.demands,
        commands: checker.commands,
        is_cut,
        has_door,
        targets: checker.targets,
    }
}

/// The bytes that a kept command takes, each word with a place in the memory of its own.
fn size_of_command(command: &Command) -> usize {
    let words = command.args.iter().chain(&command.env).chain(&command.wrappers);
    size_of::<Command>() + command.program.len() + words.map(|word| size_of::<String>() + 16 + word.len()).sum::<usize>()
}

impl Report {
    /// 0: it can run. 3: a job cannot run anywhere, or the file is too large for a check, and then `azci run` starts none of it.
    pub fn exit_code(&self) -> u8 {
        if self.is_cut || self.jobs.values().any(|v| *v == Verdict::Missing) {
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
        apt::Summary::of(&self.packages, self.apt_commands, table)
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

/// The programs the jobs start that the store has no build of and that have no reason to stay native: the tools that could be built
/// for WASIX. `(program, jobs that need it, what the store says)`, the most jobs first.
pub fn lacking(report: &Report) -> Vec<(String, usize, String)> {
    report
        .wanted()
        .into_iter()
        .filter(|row| row.kind == Need::Program && row.verdict == Verdict::Missing && row.reason.is_none())
        .filter(|row| !verdict::APT_PROGRAMS.contains(&row.what.as_str()))
        .map(|row| (row.what, row.jobs, row.note))
        .collect()
}

/// The programs a run started, from a file with one name on a line, or `job<TAB>name`.
pub fn read_trace(text: &str) -> BTreeSet<String> {
    text.lines()
        .take(100_000)
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| line.rsplit('\t').next().unwrap_or(line).trim())
        .map(|name| program_base(name).to_string())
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
    /// The workflow files named; none, with no `ci:` word, means `ci:push`.
    files: Vec<String>,
    /// `ci:push`, `ci:pr`, ...: the files of the checkout that this event starts.
    ci: Option<String>,
    json: bool,
    manifests: Vec<String>,
    observed: Option<String>,
    write_lock: Option<String>,
    /// `--plan`: then the plan of each file, with these options of `plan`.
    plan: bool,
    forward: Vec<String>,
    /// The jobs of the workflows a job calls are checked too (`--no-called` leaves them out).
    called: bool,
    /// `--event`: the run of a named file is this event (`workflow_dispatch`).
    event: Option<String>,
    /// `--input name=value`: what a dispatch was given.
    inputs: Vec<String>,
    /// `--bust-cache`: the restore steps of the step cache that would miss (names, or `all`).
    bust: Vec<String>,
}

fn parse(args: &[String]) -> Result<Arguments, String> {
    let mut out = Arguments {
        files: Vec::new(),
        ci: None,
        json: false,
        manifests: Vec::new(),
        observed: None,
        write_lock: None,
        plan: false,
        forward: Vec::new(),
        called: true,
        event: None,
        inputs: Vec::new(),
        bust: Vec::new(),
    };
    let mut args = crate::args::Cursor::new(args);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--json" => out.json = true,
            "--manifest" => out.manifests.push(args.value("--manifest")?),
            "--observed" => out.observed = Some(args.value("--observed")?),
            "--write-lock" => out.write_lock = Some(args.value("--write-lock")?),
            "--plan" => out.plan = true,
            "--bust-cache" => out.bust = crate::step_plan::bust_names(&args.value("--bust-cache")?)?,
            other if other.starts_with("--bust-cache=") => out.bust = crate::step_plan::bust_names(&other["--bust-cache=".len()..])?,
            "--no-called" => {
                out.called = false;
                out.forward.push(arg.clone());
            }
            "--event" => {
                let name = args.value("--event")?;
                out.forward.push(arg.clone());
                out.forward.push(name.clone());
                out.event = Some(name);
            }
            "--input" => {
                let input = args.value("--input")?;
                out.forward.push(arg.clone());
                out.forward.push(input.clone());
                out.inputs.push(input);
            }
            // the options of `plan` that `--plan` passes on
            "--network" | "--costs" | "--savings" | "--job-cores" | "--model" => {
                out.forward.push(arg.clone());
                out.forward.push(args.value(arg)?);
            }
            "--explain" | "--skip-unrunnable" | "--assume-runnable" => out.forward.push(arg.clone()),
            other if other.starts_with("--") => return Err(format!("unknown option {other}")),
            word if word.starts_with("ci:") => {
                if out.ci.is_some() {
                    return Err("name one ci:<event> word".to_string());
                }
                out.ci = Some(word.to_string());
            }
            other => out.files.push(other.to_string()),
        }
    }
    if out.ci.is_some() && !out.files.is_empty() {
        return Err("name workflow files or a ci:<event> word, not both".to_string());
    }
    if out.ci.is_some() && out.event.is_some() {
        return Err("a ci:<event> word is the event: --event goes with a named file".to_string());
    }
    if out.write_lock.is_some() && out.observed.is_none() {
        return Err("--write-lock needs --observed <file>: the lock is made from what a run started".to_string());
    }
    Ok(out)
}

/// The tools of the store that the steps of one cell need, each with the first step that needs it (from 0): the ones that its programs come
/// from, and the ones that stand in for an action that sets a program up.
pub fn tools_of_cell(report: &Report, catalogue: &Catalogue, cell: &str) -> BTreeMap<String, usize> {
    let mut out: BTreeMap<String, usize> = BTreeMap::new();
    let mut need = |tool: &str, step: Option<usize>| {
        let step = step.unwrap_or(0);
        let first = out.entry(tool.to_string()).or_insert(step);
        *first = step.min(*first);
    };
    for finding in report.findings.iter().filter(|f| f.cell == cell && f.verdict <= Verdict::Patched) {
        match finding.kind {
            Need::Program => {
                if let Some(entry) = catalogue.tool_of(&finding.what) {
                    need(&entry.name, finding.step);
                }
            }
            Need::Action => action_tools(&finding.what).iter().for_each(|tool| need(tool, finding.step)),
            Need::Script | Need::Runner => {}
        }
    }
    let brought: Vec<(&str, usize)> = out.iter().flat_map(|(tool, step)| Catalogue::brings(tool).iter().map(|other| (*other, *step))).collect();
    for (tool, step) in brought {
        // a guest has no other compiler than the one of the store, whether its row is known here or not
        if tool == "rustc" || catalogue.get(tool).is_some() {
            let first = out.entry(tool.to_string()).or_insert(step);
            *first = step.min(*first);
        }
    }
    out
}

/// Why an action is not run here, when the table refuses it: it installs a program for another machine, or needs one of its own.
pub fn refusal_of_action(action: &str) -> Option<&'static str> {
    let rule = ACTIONS.iter().find(|(name, _)| action == *name || action.strip_prefix(*name).is_some_and(|rest| rest.starts_with('/')));
    match rule {
        Some((_, Rule::Missing(why) | Rule::Native(why))) => Some(why),
        _ => None,
    }
}

/// The tools of the store that stand in for an action that sets a program up (`actions/setup-python`); none for the other actions.
pub fn action_tools(action: &str) -> &'static [&'static str] {
    match ACTIONS.iter().find(|(name, _)| action == *name) {
        Some((_, Rule::Tools(tools))) => tools,
        _ => &[],
    }
}

/// The tool list of this machine: the manifests named (and then no store is asked for more), else your own store, else the live
/// store (the master, `tools.azlin.io`), else the local cache with the reason the live store was not used. The first line of a
/// report says which one it was and how many tools it holds.
pub fn catalogue_of(manifests: &[String]) -> Result<Catalogue, String> {
    let setup = crate::replicate::Setup::from_env()?;
    if manifests.is_empty() {
        crate::replicate::refresh_list(&setup, &mut |line| eprintln!("tools: {line}"));
    }
    catalogue_from(manifests, &setup, &crate::bundled::Bundled)
}

pub fn catalogue_from(manifests: &[String], setup: &crate::replicate::Setup, transport: &dyn azlin_secrets::Transport) -> Result<Catalogue, String> {
    let mut catalogue = Catalogue::default();
    for file in manifests {
        let text = fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
        let name = Path::new(file).file_name().map_or(file.clone(), |n| n.to_string_lossy().into_owned());
        catalogue.overlay(Catalogue::from_manifest(&text, &name)?);
    }
    // the index of a live store behind a web address is kept with its ETag: a run asks whether it changed and a store that says it did not
    // sends no bytes
    let from = |store: &crate::location::Location, name: &str, keep: Option<std::path::PathBuf>| -> Result<Catalogue, String> {
        let tools = crate::replicate::tools_of_kept(store, transport, setup.scratch.join("own"), keep.clone())?;
        let mut catalogue = Catalogue::from_store(&tools, &format!("{name} ({} tools)", tools.len()));
        // a job takes a tool on the signed list only: a tool that the list lacks is no tool of this machine, though the store still has it
        let guard = crate::replicate::guard_by(setup, crate::tools_list::Rules::with_days(crate::tools_list::LIST_DAYS));
        for (name, why) in crate::replicate::refused_tools(store, transport, setup.scratch.join("own"), keep, &guard)? {
            catalogue.refuse(&name, &why);
        }
        Ok(catalogue)
    };
    if let Some(own) = &setup.own {
        catalogue.overlay(from(own, "your tool store", None)?);
    } else if manifests.is_empty() {
        let live = setup.master.as_ref().map(|master| (master, from(master, "the live tool store", Some(crate::replicate::kept_index(&setup.cache)))));
        match live {
            Some((master, Ok(live))) if !live.is_empty() => {
                let mut named = live;
                if let crate::location::Location::Web(url) = master {
                    named.source = named.source.replacen("the live tool store", &format!("the live tool store {}", url.trim_start_matches("https://")), 1);
                }
                catalogue.overlay(named);
            }
            other => {
                let why = match other {
                    Some((_, Ok(_))) => "it has no tools".to_string(),
                    Some((_, Err(why))) => why,
                    None => "no live store is named".to_string(),
                };
                if setup.cache.is_file() {
                    let cache = crate::location::Location::Database(crate::tools::Database::File(setup.cache.clone()));
                    let mut cached = from(&cache, "the local tool cache", None)?;
                    cached.source = format!("{}; the live store was not used: {why}", cached.source);
                    catalogue.overlay(cached);
                } else {
                    catalogue.source = format!("no tool list: the live store was not used ({why}) and there is no local cache");
                }
            }
        }
    }
    Ok(catalogue)
}

/// With no tool list every program would be reported as missing: no verdict is better than a wrong one.
pub fn require_tool_list(catalogue: &Catalogue) -> Result<(), String> {
    if catalogue.is_empty() {
        return Err(format!(
            "{}\nNext: connect to the internet for the live tool store, or name a tool list with --manifest tools.json",
            catalogue.source_or_none()
        ));
    }
    Ok(())
}

pub fn repo_root() -> Option<std::path::PathBuf> {
    root_above(&std::env::current_dir().ok()?)
}

/// The folder with the workflows that `folder` is in: itself, or one above it.
pub fn root_above(folder: &Path) -> Option<std::path::PathBuf> {
    folder.ancestors().find(|folder| crate::workflow::FOLDERS.iter().any(|place| folder.join(place).is_dir())).map(Path::to_path_buf)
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

/// The image of the apt jobs: the `runs-on` of the first job that installs a package (`ubuntu-22.04` when it names none of the four).
fn image_label(workflow: &Workflow, report: &Report) -> &'static str {
    let runs_on = report
        .packages
        .first()
        .and_then(|p| workflow.jobs.iter().find(|j| j.id == p.cell || j.key == p.job))
        .map(|j| j.runs_on.to_ascii_lowercase())
        .unwrap_or_default();
    let arm = runs_on.contains("arm");
    match (runs_on.contains("24.04") || runs_on.contains("latest"), arm) {
        (true, false) => "ubuntu-24.04",
        (true, true) => "ubuntu-24.04-arm",
        (false, true) => "ubuntu-22.04-arm",
        (false, false) => "ubuntu-22.04",
    }
}

/// A line of the apt step: on the output, or on the error output when the output is the one JSON document of `--json`.
fn apt_say(json: bool, line: &str) {
    if json {
        eprintln!("apt: {line}");
    } else {
        crate::say(&format!("apt: {line}"));
    }
}

/// The package and contents indexes of the image, from the library of the call: it reads them at the first ask (or reads their parsed
/// forms from the folder of the indexes) and answers every later file from memory. The closures and the files of the packages are in them.
fn deep_apt(
    library: &mut Option<apt_library::Library>,
    report: &Report,
    catalogue: &Catalogue,
    table: &apt::Table,
    label: &str,
    json: bool,
) -> Result<apt_index::DeepSummary, String> {
    let image = apt_index::image_of(label).ok_or_else(|| format!("{label}: no index for this image"))?;
    if library.is_none() {
        let (seconds, note) = apt_library::limit_of(std::env::var(apt_library::LIMIT_VARIABLE).ok().as_deref());
        if let Some(note) = note {
            apt_say(json, &note);
        }
        let say: std::rc::Rc<dyn Fn(&str)> = std::rc::Rc::new(move |line: &str| apt_say(json, line));
        *library = Some(apt_library::Library::new(apt_folder()?, seconds, say));
    }
    let Some(library) = library.as_mut() else {
        return Err("the library of the package indexes is gone".to_string());
    };
    let loaded = library.load(label)?;
    let any_with = report.packages.iter().any(|p| p.recommends);
    let deep = apt_index::Deep { index: &loaded.index, files: &loaded.files, catalogue, table, recommends: any_with };
    Ok(apt_index::DeepSummary::of(&deep, &report.packages, image.name, &loaded.release))
}

/// A workflow file read for a run: the event, the ref, and the called workflows when `called` says so. The folder of the
/// checkout comes with it.
pub fn read_for(file: &Path, event: Option<&Event>, at: Option<&RunRef>, called: bool) -> Result<(Workflow, Option<std::path::PathBuf>), String> {
    let mut options = crate::workflow::options_with(file, event);
    if let Some(at) = at {
        at.put(&mut options.facts);
    }
    let root = options.root.clone();
    let mut workflow = crate::workflow::read_file(file, &options)?;
    if called {
        workflow.include_called(&options);
    }
    Ok((workflow, root))
}

/// Whether these arguments are ones of `azci check`, read by its own parser; nothing is run.
#[cfg(test)]
pub fn accepts(args: &[String]) -> Result<(), String> {
    parse(args).map(|_| ())
}

/// The lines that tell which machine has `/dev/kvm`, for a report with a step that starts a guest: `ask` gives the nodes that answer and
/// the names of those that stay silent. A report with no such step has no block.
fn kvm_block(
    report: &Report,
    store: Option<&crate::job::Store>,
    ask: impl FnOnce(&crate::job::Store) -> (Vec<crate::plan::NodeReport>, Vec<String>),
) -> Option<Vec<String>> {
    let store = store.filter(|_| report.findings.iter().any(|f| f.kvm))?;
    let (reports, silent) = ask(store);
    Some(crate::plan::kvm_lines(&reports, &silent))
}

/// The line about native jobs of a third party, for a report with a native step. A node whose `ci.toml` asks for such jobs (`option`) is told
/// with every report that the option has no effect.
fn third_party_line(report: &Report, option: bool) -> Option<String> {
    if option {
        return Some(crate::native_policy::third_party_option_line("ci.toml"));
    }
    let native = report.findings.iter().any(|f| f.verdict == Verdict::Native);
    crate::native_policy::takes_others(crate::native_policy::lane_without_a_box()).err().filter(|_| native)
}

/// What is wrong in the `[agent]` table of `ci.toml` in the AzCI folder `root`, and that nobody is woken because of it.
fn agent_notes(root: &Path) -> Vec<String> {
    let (config, mut notes) = crate::agentcfg::Config::load(root);
    notes.extend(config.resume_fault.map(|why| format!("nobody is woken when a job ends: {why}")));
    notes
}

/// That the engine and the copying of files run without a lock here, or why no job runs: on Windows, or with `engine_lock = "off"`.
fn lock_note(store: &crate::job::Store) -> Option<String> {
    match crate::engine_lock::Lock::of(store) {
        Ok(lock) => lock.warning().map(str::to_string),
        Err(why) => Some(why),
    }
}

/// `azci check [file.yml ... | ci:<event>] [--json] [--manifest tools.json] [--plan]`. With no file and no `ci:` word the event is
/// `ci:push`.
pub fn command(args: &[String]) -> Result<u8, String> {
    let options = parse(args)?;
    // first of all, so that an error further down does not hide it
    let open = match (crate::job::Store::open_default(), crate::runner::checkout_root()) {
        (Ok(store), Ok(repo)) => crate::tag_wait::Open::of(&store, &repo),
        // a file that is checked outside of a checkout has no watcher
        (Err(_), Ok(_) | Err(_)) | (Ok(_), Err(_)) => crate::tag_wait::Open::default(),
    };
    for line in open.lines().iter().filter(|_| !options.json) {
        crate::say(line);
    }
    let word = options.ci.clone().or_else(|| options.files.is_empty().then(|| ci_files::DEFAULT_WORD.to_string()));
    let mut notes: Vec<String> = Vec::new();
    let mut at: Option<RunRef> = None;
    let (files, event): (Vec<std::path::PathBuf>, Option<Event>) = match &word {
        Some(word) => {
            let root = repo_root().ok_or("no .github/workflows here; name a workflow file")?;
            let name = ci_files::event_of(word)?;
            at = crate::ci_run::ref_of(&crate::ci_run::Arguments::default(), &root, Some(&name), &crate::ci_run::variable)?.0;
            let mut selection = ci_files::select(&root, &name, at.as_ref())?;
            notes = selection.notes;
            // a check starts nothing: a file of which nobody knows whether it is started is looked at, and its line says why
            selection.files.extend(std::mem::take(&mut selection.open).into_iter().map(|(file, _)| file));
            selection.files.sort();
            if selection.files.is_empty() {
                return Err(format!("{word} starts no workflow file here:\n  {}", notes.join("\n  ")));
            }
            (selection.files, Event::from_args(Some(&name), &options.inputs)?)
        }
        None => (options.files.iter().map(std::path::PathBuf::from).collect(), Event::from_args(options.event.as_deref(), &options.inputs)?),
    };
    let catalogue = catalogue_of(&options.manifests)?;
    require_tool_list(&catalogue)?;
    let table = apt::Table::builtin();
    // the workarounds that are built in, and those in the folder of the store: a folder that cannot be read is an error
    let store = crate::job::Store::open_default().ok();
    let workarounds = crate::workaround_cmd::load(store.as_ref())?;
    let agent = store.as_ref().map_or_else(Vec::new, |store| agent_notes(&store.root));
    notes.extend(agent.iter().cloned());
    notes.extend(store.as_ref().and_then(lock_note));
    let third_party = store.as_ref().is_some_and(|store| crate::mesh::settings::load(store).jobs_third_party == Some(true));
    let observed = match &options.observed {
        Some(file) => {
            let text = fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
            Some(read_trace(&text))
        }
        None => None,
    };
    // an engine that is not here yet is not fetched for a check: the one that a run fetches is judged
    let has = |feature: Feature| store.as_ref().is_some_and(|store| crate::door_guest::machine_has(store, feature, false).in_a_run());
    let (doors, loopback) = (has(Feature::Door), has(Feature::Loopback));
    let (mut code, mut documents) = (0u8, Vec::new());
    let mut step_cache = crate::step_plan::open_cache(store.as_ref().ok_or_else(|| "this machine has no folder for azci".to_string()).and_then(crate::file_worker::Worker::of));
    let mut lacking_all: BTreeMap<String, (usize, String)> = BTreeMap::new();
    // the package indexes of the call: read at the first file that installs packages, shared by the files after it
    let mut library: Option<apt_library::Library> = None;
    // what the workflows of a checkout without an azci.json name, read once
    let mut derived: BTreeMap<std::path::PathBuf, BTreeSet<(crate::azci_json::Who, String)>> = BTreeMap::new();
    // what is wrong with the compiler of this Mac: asked at the first file that has a job for a Mac
    let mut compiler: Option<Option<String>> = None;
    for file in &files {
        let (workflow, root) = read_for(file, event.as_ref(), at.as_ref(), options.called)?;
        let reach = match (&store, &root) {
            (Some(store), Some(root)) => {
                // a file that cannot be read is said here, before a run ends with it
                let mut opened = crate::azci_approve::load(&store.root, root, event.as_ref().is_some_and(|event| event.name.starts_with("pull_request")).then_some(at.as_ref()))?;
                if opened.takes_derived() && doors {
                    let pull = event.as_ref().is_some_and(|event| event.name.starts_with("pull_request")).then_some(at.as_ref());
                    opened.rules.derived = derived.entry(root.clone()).or_insert_with(|| crate::azci_derive::of_run(&store.root, root, &files, pull).hosts).clone();
                }
                for line in opened.notes {
                    if !notes.contains(&line) {
                        notes.push(line);
                    }
                }
                if doors { Reach::new(opened.rules, crate::azci_json::name_of_workflow(root, file)).with_services(loopback) } else { Reach::none() }
            }
            _ => Reach::none(),
        };
        let report = check_reaching(&workflow, &catalogue, root.as_deref(), reach);
        code = code.max(report.exit_code());
        let mut document = report.json();
        if !agent.is_empty() {
            document["agent"] = json!(agent);
        }
        if open != crate::tag_wait::Open::default() {
            document["open_problems"] = open.json();
        }
        let summary = report.apt(&table);
        document["apt"] = summary.json();
        // a job that installs packages: the indexes of its image say what the packages hold; offline, the table is used
        let mut apt_note = None;
        let deep = if report.packages.is_empty() {
            None
        } else {
            match deep_apt(&mut library, &report, &catalogue, &table, image_label(&workflow, &report), options.json) {
                Ok(deep) => {
                    document["apt_deep"] = deep.json();
                    Some(deep)
                }
                Err(why) => {
                    apt_note = Some(format!("the package indexes were not read ({why}): the table of package classes is used"));
                    None
                }
            }
        };
        let verdicts = verdict::judge(&workflow, &report, &table, &catalogue, deep.as_ref());
        let unnamed = verdict::unnamed(&verdicts);
        if !unnamed.is_empty() {
            return Err(format!("internal: a blocker has no reason: {}", unnamed.join("; ")));
        }
        document["verdicts"] = verdicts.json();
        let lacks = lacking(&report);
        document["missing_tools"] = json!(lacks.iter().map(|(program, jobs, note)| json!({"program": program, "jobs": jobs, "store_has_it": false, "note": note})).collect::<Vec<_>>());
        for (program, jobs, note) in lacks {
            let entry = lacking_all.entry(program).or_insert((0, note));
            entry.0 += jobs;
        }
        let (workaround_text, workaround_value) = crate::workaround_cmd::for_check(&workflow, &report, root.as_deref(), &workarounds, 12);
        document["workarounds"] = workaround_value;
        // the restore steps of the step cache: what a restore would say, from the index of the entries
        let step_lines = match root.as_deref() {
            Some(checkout) => {
                let run_info = crate::step_plan::Run::for_event(checkout, event.as_ref().map(|e| e.name.as_str()), at.as_ref().map(RunRef::full), options.bust.clone());
                crate::step_plan::lines_for(&workflow, checkout, &mut *step_cache, &run_info)
            }
            None => Vec::new(),
        };
        if !step_lines.is_empty() {
            document["step_cache"] = json!(step_lines);
        }
        let header = format!(
            "{}: {} jobs ({} after the matrices), {} steps; judged as {}. Tools: {} ({} tools).",
            report.file, report.defined_jobs, report.expanded_jobs, report.steps, report.judged, report.source, report.tools
        );
        let mut text = verdicts.text(&header);
        text.push('\n');
        // a step that starts a guest needs a node with /dev/kvm: the nodes are asked, and each says what it answered
        if let Some(lines) = kvm_block(&report, store.as_ref(), crate::plan::kvm_nodes) {
            document["kvm_nodes"] = json!(lines);
            text.push_str(&format!("\n{}\n", lines.join("\n")));
        }
        // a job for a Mac runs with the developer tools of this one
        if cfg!(target_os = "macos") && workflow.jobs.iter().any(|job| job.platform.os == Os::Mac) {
            if let Some(line) = compiler.get_or_insert_with(crate::mac_compiler::fault_here) {
                document["mac_compiler"] = json!(line);
                text.push_str(&format!("\nnote: {line}"));
            }
        }
        text.extend(report.wasm_line().map(|line| format!("\n{line}")));
        match crate::rights::native_jobs_here() {
            Ok(Some(jobs)) => {
                document["native_from_members"] = json!(jobs.tag());
                text.push_str(&format!("\n{}", jobs.text()));
            }
            Ok(None) => {}
            Err(why) => text.push_str(&format!("\nnative jobs of other machines: off: {why}")),
        }
        if let Some(line) = crate::job::Store::default_root().ok().and_then(|root| crate::own_lane::room_line(&root)).filter(|_| !options.json) {
            crate::say(&line);
        }
        if let Some(line) = third_party_line(&report, third_party) {
            text.push_str(&format!("\nnote: {line}"));
            document["third_party"] = json!(line);
        }
        for line in notes.iter().chain(apt_note.iter()).chain(report.diagnostics.iter()) {
            text.push_str(&format!("\nnote: {line}"));
        }
        if !workaround_text.trim().is_empty() {
            text.push_str(&format!("\n{}", workaround_text.trim_end()));
        }
        for line in &step_lines {
            text.push_str(&format!("\n{line}"));
        }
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
    if let Some(library) = &library {
        apt_say(options.json, &library.summary());
    }
    if !options.json && crate::cgroup::Source::of_linux().is_none() {
        crate::say(crate::cgroup::WITHOUT);
    }
    if !options.json && !lacking_all.is_empty() {
        let mut rows: Vec<(&String, &(usize, String))> = lacking_all.iter().collect();
        rows.sort_by(|a, b| b.1 .0.cmp(&a.1 .0).then(a.0.cmp(b.0)));
        let mut lines = vec!["tools the jobs need that the store lacks (each could be built for WASIX):".to_string(), format!("  {:<22} {:>4}  {}", "program", "jobs", "the store")];
        lines.extend(rows.iter().map(|(program, (jobs, note))| format!("  {program:<22} {jobs:>4}  no: {note}")));
        crate::say(&lines.join("\n"));
    }
    if let (Some(file), Some(observed)) = (&options.write_lock, &observed) {
        let lock = lock(observed, &catalogue);
        let text = serde_json::to_string_pretty(&lock).map_err(|e| e.to_string())?;
        crate::step_place::write_to(Path::new(file), &format!("{text}\n"))?;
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
