//! One verdict for each job, and every reason for it.
//!
//! A job is ready for the WASM lane, needs a store tool, needs a native node or is GitHub-only. Whatever is not "ready" has at
//! least one blocker, and a blocker always names the step, the exact command or `uses:` action, why it blocks and what fixes it.
//! The lane of a job is the worst lane of its blockers, so a blocked job cannot be left without a reason.

use std::collections::{btree_map::Entry, BTreeMap, BTreeSet, HashMap};

use serde_json::{json, Value};

use crate::{
    apt::{self, Class, PackageUse},
    apt_index::{DeepSummary, Looked, Role},
    catalogue::Catalogue,
    check::{Apart, Finding, Need, Report, Verdict},
    ready::Ask,
    rust_target::Checked,
    workflow::{Os, What, Workflow},
};

/// The longest command shown for a step.
const LONGEST_COMMAND: usize = 110;
/// More blockers than this for one job are counted, not listed.
const MOST_BLOCKERS: usize = 50;
/// The programs of apt: their findings are replaced by what the packages say.
pub const APT_PROGRAMS: [&str; 5] = ["apt-get", "apt", "apt-cache", "dpkg", "dpkg-query"];

/// Where a job can run, from the best to the worst.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Lane {
    Wasm,
    Tool,
    Native,
    GitHubOnly,
}

impl Lane {
    pub fn name(self) -> &'static str {
        match self {
            Lane::Wasm => "wasm",
            Lane::Tool => "tool",
            Lane::Native => "native",
            Lane::GitHubOnly => "github-only",
        }
    }

    pub fn phrase(self) -> &'static str {
        match self {
            Lane::Wasm => "ready for the WASM lane",
            Lane::Tool => "needs a store tool",
            Lane::Native => "needs a native node",
            Lane::GitHubOnly => "GitHub-only",
        }
    }

    const ALL: [Lane; 4] = [Lane::Wasm, Lane::Tool, Lane::Native, Lane::GitHubOnly];
}

/// What a blocker is about, for a window that says it in its own language (`workflows_view.rs`). [`Blocker::why`] is the sentence of the command line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cause {
    /// The job runs on another system than Linux, or on one that the file does not say.
    System(Os),
    /// Only the machine itself runs this program or this action.
    Native(String),
    /// The store has no build of this program or this action.
    NoTool(String),
    /// A name or a list is made up while the step runs.
    MadeUp,
    /// This program is made by another job, for the system that the job ran on.
    FromJob { program: String, maker: String },
    /// A command checks Rust code for this target, and the store has no standard library for it.
    Target(String),
    /// A package of `Cargo.lock` comes from this git repository, and the cargo of the store fetches none from git.
    GitPackage { package: String, repository: String },
    Container,
    Services,
    /// A script, an action or a called workflow that was not read.
    NotRead(String),
    Packages(Vec<String>),
    Secret(String),
    /// A value that only a run on GitHub has.
    Context(String),
    /// This command needs the network.
    Network(String),
    /// This program reaches hosts that are closed for the job.
    Closed { program: String, hosts: String },
    Artifact(String),
    /// What another job gives, and no job of the file does.
    Output(String),
}

/// One thing that keeps a job from the WASM lane.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Blocker {
    pub lane: Lane,
    pub cause: Cause,
    /// From 0; `None` for a thing of the job as a whole (its runner).
    pub step: Option<usize>,
    /// The exact command, or `uses: action@version`.
    pub what: String,
    pub why: String,
    pub fix: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobVerdict {
    pub job: String,
    pub lane: Lane,
    pub blockers: Vec<Blocker>,
    /// More blockers than are listed.
    pub more: usize,
    /// The jobs it takes artifacts or outputs from.
    pub after: Vec<String>,
    /// The targets of its cargo commands, and what the WASM lane makes of each.
    pub targets: Vec<Checked>,
    /// What holds for each cell of its matrix, by the id of the cell; empty for a job without one.
    pub cells: BTreeMap<String, JobVerdict>,
}

impl JobVerdict {
    fn of(job: &str, mut blockers: Vec<Blocker>, after: Vec<String>) -> JobVerdict {
        let lane = blockers.iter().map(|b| b.lane).max().unwrap_or(Lane::Wasm);
        let more = blockers.len().saturating_sub(MOST_BLOCKERS);
        blockers.truncate(MOST_BLOCKERS);
        JobVerdict { job: job.to_string(), lane, blockers, more, after, targets: Vec::new(), cells: BTreeMap::new() }
    }

    /// What holds for one cell of the matrix: another one may ask for a program that is not here.
    pub fn of_cell(&self, cell: &str) -> &JobVerdict {
        self.cells.get(cell).unwrap_or(self)
    }
}

/// Which cells of a job a blocker is about.
#[derive(Clone, Debug, PartialEq, Eq)]
enum About {
    /// The job as a whole.
    Job,
    Cells(BTreeSet<String>),
}

impl About {
    fn has(&self, cell: &str) -> bool {
        match self {
            About::Job => true,
            About::Cells(cells) => cells.contains(cell),
        }
    }

    fn and(self, other: About) -> About {
        match (self, other) {
            (About::Cells(mut cells), About::Cells(more)) => {
                cells.extend(more);
                About::Cells(cells)
            }
            (About::Job, _) | (About::Cells(_), About::Job) => About::Job,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Verdicts {
    pub jobs: Vec<JobVerdict>,
    /// The jobs the `if:` of the run leaves out.
    pub skipped: Vec<String>,
    /// The apt packages that the steps on a native node need, once each.
    pub native_packages: BTreeSet<String>,
}

enum Kind {
    Files,
    Program,
    Native,
    Unknown,
}

/// What a package is: by its files when the indexes were read, else by the table.
fn kind_of(package: &str, table: &apt::Table, looked: &BTreeMap<&str, &Looked>) -> Kind {
    let by_table = || match table.lookup(package).0 {
        Class::Data => Kind::Files,
        Class::Tool => Kind::Program,
        Class::Toolchain | Class::Native => Kind::Native,
        Class::Unknown => Kind::Unknown,
    };
    match looked.get(package).map(|l| l.role) {
        Some(Role::Data) => Kind::Files,
        Some(Role::Store) | Some(Role::Meta) => Kind::Program,
        Some(Role::LinkOnly | Role::Library | Role::Partial | Role::Native) => Kind::Native,
        Some(Role::Unknown) | None => by_table(),
    }
}

/// The lines of a script that hold a command, and the first one that has each word.
struct Lines {
    all: Vec<String>,
    /// A word is there as it is written, and with a path in front also by its last part.
    first: HashMap<String, usize>,
}

impl Lines {
    fn of(script: &str) -> Lines {
        // a command that continues on the next line with a backslash is one command
        let joined = script.replace("\\\r\n", " ").replace("\\\n", " ");
        let all: Vec<String> = joined.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).map(str::to_string).collect();
        let mut first = HashMap::new();
        for (at, line) in all.iter().enumerate() {
            for word in words_of(line) {
                for name in [word, word.rsplit('/').next().unwrap_or(word)] {
                    if !first.contains_key(name) {
                        first.insert(name.to_string(), at);
                    }
                }
            }
        }
        Lines { all, first }
    }

    /// The line that starts `program` (`a|b`: one of them), before others one that also has the word `prefer`.
    fn with(&self, program: &str, prefer: Option<&str>) -> Option<&str> {
        let has = |line: &str| words_of(line).any(|w| program.split('|').any(|p| w == p || w.rsplit('/').next() == Some(p)));
        let preferred = prefer.and_then(|word| self.all.iter().find(|line| line.contains(word) && has(line)));
        let first = || program.split('|').filter_map(|name| self.first.get(name)).min().map_or(self.all.first(), |at| self.all.get(*at));
        preferred.or_else(first).map(String::as_str)
    }
}

fn words_of(line: &str) -> impl Iterator<Item = &str> {
    line.split(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_' || c == '.' || c == '/'))
}

/// What the steps of a workflow say. A job can have a finding for each line of a long script: the script is taken apart once for all that follow each other.
struct Steps<'a> {
    workflow: &'a Workflow,
    last: Option<(String, usize, Lines)>,
}

impl<'a> Steps<'a> {
    fn new(workflow: &'a Workflow) -> Steps<'a> {
        Steps { workflow, last: None }
    }

    /// The text of the step: the `uses:` line, or the line of the script that starts `program`.
    fn command(&mut self, cell: &str, step: Option<usize>, program: &str, prefer: Option<&str>) -> String {
        let Some(job) = self.workflow.jobs.iter().find(|j| j.id == cell) else { return program.to_string() };
        let Some((number, step)) = step.and_then(|i| job.steps.get(i).map(|step| (i, step))) else { return format!("runs-on: {}", job.runs_on) };
        match &step.what {
            What::Uses { action, version, .. } if version.is_empty() => short(&format!("uses: {action}")),
            What::Uses { action, version, .. } => short(&format!("uses: {action}@{version}")),
            What::Run { script, .. } => {
                if self.last.as_ref().is_none_or(|(of, at, _)| of != cell || *at != number) {
                    self.last = Some((cell.to_string(), number, Lines::of(script)));
                }
                short(self.last.as_ref().and_then(|(_, _, lines)| lines.with(program, prefer)).unwrap_or(&step.name))
            }
            What::Nothing => short(&step.name),
        }
    }
}

/// A command as a blocker shows it. No more of it is read than that: a line can be the whole script.
fn short(text: &str) -> String {
    let mut signs = text.split_whitespace().flat_map(|word| [" ", word]).flat_map(str::chars).skip(1);
    let shown: String = signs.by_ref().take(LONGEST_COMMAND).collect();
    if signs.next().is_some() { format!("{shown}...") } else { shown }
}

fn cause_of(workflow: &Workflow, f: &Finding) -> Cause {
    let what = || f.what.clone();
    match &f.apart {
        Some(Apart::FromJob(maker)) => return Cause::FromJob { program: what(), maker: maker.clone() },
        Some(Apart::Target(target)) => return Cause::Target(target.clone()),
        Some(Apart::Git(from)) => return Cause::GitPackage { package: from.package.clone(), repository: from.address.clone() },
        None => {}
    }
    match f.kind {
        Need::Runner => match (workflow.jobs.iter().find(|job| job.id == f.cell), f.what.as_str()) {
            (_, "container") => Cause::Container,
            (_, "services") => Cause::Services,
            (Some(job), path) if job.reusable.as_deref() == Some(path) => Cause::NotRead(what()),
            (Some(job), _) => Cause::System(job.platform.os),
            (None, _) => Cause::System(Os::Unknown),
        },
        Need::Script => Cause::NotRead(what()),
        Need::Program | Need::Action => match (f.verdict, &f.linux) {
            (_, Some(program)) => Cause::Native(program.clone()),
            (Verdict::Native, None) => Cause::Native(what()),
            (Verdict::Missing, None) => Cause::NoTool(what()),
            (Verdict::Ok | Verdict::Patched | Verdict::Unsure, None) if f.kind == Need::Action => Cause::NotRead(what()),
            (Verdict::Ok | Verdict::Patched | Verdict::Unsure, None) => Cause::MadeUp,
        },
    }
}

fn from_finding(steps: &mut Steps, f: &Finding) -> Blocker {
    let workflow = steps.workflow;
    let mut what = steps.command(&f.cell, f.step, &f.what, None);
    if let Some(via) = &f.via {
        what = format!("{what} (in {via})");
    }
    let named = |why: &str| match f.reason {
        Some(reason) => format!("{why} [reason: {}]", reason.name()),
        None => why.to_string(),
    };
    let apart = f.apart.as_ref().map(|apart| match apart {
        Apart::FromJob(maker) => (Lane::Native, format!("run the job on the native node that runs {maker}")),
        Apart::Target(_) => (Lane::Native, format!("run the job on a native node, or give the command --target {} to read the code for WebAssembly", crate::rust_target::STANDARD[0])),
        Apart::Git(_) => (Lane::Native, "run the job on a native node: the cargo of WASM jobs takes packages from a registry only".to_string()),
    });
    let (lane, fix) = apart.unwrap_or_else(|| match (f.verdict, f.kind) {
        (Verdict::Native, _) if f.linux.is_some() => {
            let program = f.linux.as_deref().unwrap_or_default();
            let (node, with) = if f.kvm { ("a Linux node with /dev/kvm (azci kvm test)", " --with kvm") } else { ("a Linux node", "") };
            (Lane::Native, format!("{node} runs it after its person put {program} on its list: {}{with}", crate::native_linux::allow_line(program)))
        }
        (_, _) if f.reason.is_some() => (Lane::Native, "run the job on a native node of that system (azci node add)".to_string()),
        (Verdict::Native, _) => (Lane::Native, "run the job on a native node of that system (azci node add)".to_string()),
        (Verdict::Missing, Need::Runner) => (Lane::Native, "a node of that system runs it (azci node add): the WASM lane has Linux only".to_string()),
        (Verdict::Missing, Need::Action) => (Lane::Tool, format!("the store has no WASM build for `{}`: add one, or replace the action with run lines that use store tools", f.what)),
        (Verdict::Missing, _) => (Lane::Tool, format!("add a WASM build of `{}` to the store, or replace the step", f.what)),
        _ => (Lane::Tool, "write the program's name in the script: a name made up when the script runs cannot be checked".to_string()),
    });
    Blocker { lane, cause: cause_of(workflow, f), step: f.step, what, why: named(&f.note), fix }
}

fn tool_for(package: &str, catalogue: &Catalogue, looked: &BTreeMap<&str, &Looked>) -> Option<String> {
    let direct = catalogue.tool_of(package).map(|t| t.name.clone());
    direct.or_else(|| {
        let programs = looked.get(package).map(|l| l.files.programs.clone()).unwrap_or_default();
        programs.iter().find_map(|p| catalogue.tool_of(p).map(|t| t.name.clone()))
    })
}

/// The blockers of the apt steps of one job: one for each step and kind of package.
fn apt_blockers(
    said: &mut Steps,
    job: &str,
    uses: &[&PackageUse],
    table: &apt::Table,
    catalogue: &Catalogue,
    looked: &BTreeMap<&str, &Looked>,
    native: &mut BTreeSet<String>,
) -> Vec<Blocker> {
    let mut steps: BTreeMap<Option<usize>, Vec<&PackageUse>> = BTreeMap::new();
    for item in uses.iter().filter(|u| u.job == job) {
        steps.entry(item.step).or_default().push(item);
    }
    let mut out = Vec::new();
    for (step, items) in steps {
        let cell = &items[0].cell;
        let what = said.command(cell, step, "apt-get|apt", Some("install"));
        let (mut files, mut programs, mut natives, mut unknown, mut dynamic) = (BTreeSet::new(), BTreeMap::new(), BTreeSet::new(), BTreeSet::new(), false);
        for item in &items {
            if item.dynamic {
                dynamic = true;
                continue;
            }
            match kind_of(&item.package, table, looked) {
                Kind::Files => {
                    files.insert(item.package.clone());
                }
                Kind::Program => {
                    programs.insert(item.package.clone(), tool_for(&item.package, catalogue, looked));
                }
                Kind::Native => {
                    natives.insert(item.package.clone());
                }
                Kind::Unknown => {
                    unknown.insert(item.package.clone());
                }
            }
        }
        let list = |set: &BTreeSet<String>| set.iter().cloned().collect::<Vec<_>>().join(", ");
        let names = |set: &BTreeSet<String>| Cause::Packages(set.iter().cloned().collect());
        let blocker = |lane, cause: Cause, why: String, fix: String| Blocker { lane, cause, step, what: what.clone(), why, fix };
        if !files.is_empty() {
            out.push(blocker(
                Lane::Tool,
                names(&files),
                format!("no apt in the WASM lane; {} are plain files", list(&files)),
                format!("give the files of {} as a store tool or as a folder of the checkout, and drop them from this apt step", list(&files)),
            ));
        }
        for (package, tool) in &programs {
            out.push(blocker(
                Lane::Tool,
                Cause::Packages(vec![package.clone()]),
                format!("no apt in the WASM lane; {package} is a program"),
                match tool {
                    Some(tool) => format!("the store tool `{tool}` replaces {package}: use it in the job instead of apt"),
                    None => format!("the store has no tool for {package}: add one, then use it instead of apt"),
                },
            ));
        }
        if !natives.is_empty() {
            native.extend(natives.iter().cloned());
            out.push(blocker(
                Lane::Native,
                names(&natives),
                format!("native-only packages ({}): headers and libraries for a native link, and the WASM lane does no native link", list(&natives)),
                format!("this step belongs to a native node; the node needs: {}", list(&natives)),
            ));
        }
        if !unknown.is_empty() {
            out.push(blocker(
                Lane::Tool,
                names(&unknown),
                format!("{} not in the table of packages, so what they hold is not known", list(&unknown)),
                format!("add {} to apt-packages.toml with its class, or name the store tool that gives it", list(&unknown)),
            ));
        }
        if dynamic {
            out.push(blocker(
                Lane::Tool,
                Cause::MadeUp,
                "the list of packages is made up when the script runs".to_string(),
                "write the package names in the step: then each one is checked".to_string(),
            ));
        }
    }
    out
}

/// The verdict of each job of the report, with every blocker named.
pub fn judge(workflow: &Workflow, report: &Report, table: &apt::Table, catalogue: &Catalogue, deep: Option<&DeepSummary>) -> Verdicts {
    let looked: BTreeMap<&str, &Looked> = deep.map(|d| d.packages.iter().map(|p| (p.name.as_str(), p)).collect()).unwrap_or_default();
    let uses: Vec<&PackageUse> = report.packages.iter().collect();
    let mut native_packages = BTreeSet::new();
    let mut jobs = Vec::new();
    let mut said = Steps::new(workflow);
    for key in report.jobs.keys() {
        let mut blockers: Vec<(Blocker, About)> = Vec::new();
        let apt_steps: BTreeSet<Option<usize>> = uses.iter().filter(|u| &u.job == key).map(|u| u.step).collect();
        for finding in report.findings.iter().filter(|f| &f.job == key && f.verdict >= Verdict::Unsure) {
            let is_apt = finding.kind == Need::Program && APT_PROGRAMS.contains(&finding.what.as_str());
            if is_apt && apt_steps.contains(&finding.step) && finding.what != "dpkg" {
                continue;
            }
            let mut blocker = from_finding(&mut said, finding);
            if is_apt {
                blocker.why = "no apt in the WASM lane: the store gives the programs".to_string();
                blocker.fix = "drop this step for the lane; use store tools for what the job needs".to_string();
            }
            blockers.push((blocker, About::Cells(BTreeSet::from([finding.cell.clone()]))));
        }
        blockers.extend(apt_blockers(&mut said, key, &uses, table, catalogue, &looked, &mut native_packages).into_iter().map(|blocker| (blocker, About::Job)));
        let readiness = report.readiness.get(key);
        for demand in report.demands.iter().filter(|d| &d.job == key) {
            // an apt step reaches the network, and its own blockers say what to do about it
            let first = demand.what.split_whitespace().next().unwrap_or("");
            if demand.kind == Ask::Network && APT_PROGRAMS.contains(&first) {
                continue;
            }
            let cell = workflow.jobs.iter().find(|j| &j.key == key).map_or_else(|| key.clone(), |j| j.id.clone());
            let named = if demand.kind == Ask::Secret { format!("secrets.{}", demand.what) } else { demand.what.clone() };
            let what = match demand.step {
                Some(_) => said.command(&cell, demand.step, &demand.what, None),
                None => format!("{named} (read by the job itself, not by a step)"),
            };
            let blocker = match demand.kind {
                Ask::Secret => Some((
                    Lane::GitHubOnly,
                    Cause::Secret(demand.what.clone()),
                    format!("reads the secret {} of the repository, which a node does not have", demand.what),
                    format!("name it when you start the run (--secret {}), or leave this job to GitHub", demand.what),
                )),
                Ask::Context => Some((
                    Lane::GitHubOnly,
                    Cause::Context(demand.what.clone()),
                    format!("reads {}, which only a run on GitHub has", demand.what),
                    format!("take {} out of the step, or leave this job to GitHub", demand.what),
                )),
                // a host that a line in azci.json would open (`check.rs`)
                Ask::Network if demand.what.ends_with(crate::door_reach::NOT_OPEN) => {
                    let (program, hosts) = demand.what.trim_end_matches(crate::door_reach::NOT_OPEN).split_once(" (").unwrap_or((&demand.what, "a host"));
                    Some((
                        Lane::Native,
                        Cause::Closed { program: program.to_string(), hosts: hosts.to_string() },
                        format!("{program} reaches {hosts}, which is closed for this job"),
                        "name it for this job in network.jobs of azci.json on the main branch and approve that: azci config approve".to_string(),
                    ))
                }
                // the door is there, and the words of the command do not say the host
                Ask::Network if report.has_door => Some((
                    Lane::Native,
                    Cause::Network(demand.what.clone()),
                    format!("starts {}, and which host it reaches is not known before it runs", demand.what),
                    "write the https address into the command, or run the job on a native node".to_string(),
                )),
                Ask::Network => Some((
                    Lane::Native,
                    Cause::Network(demand.what.clone()),
                    format!("starts {}, and the engine of this machine gives a job no network", demand.what),
                    "fetch the engine that this azci names, or run the job on a native node".to_string(),
                )),
                Ask::Artifact | Ask::Output => {
                    let label = if demand.kind == Ask::Output {
                        format!("needs.{}", demand.what)
                    } else if demand.what == "*" {
                        "the artifacts of the run: no job of this file makes it".to_string()
                    } else {
                        format!("artifact {}: no job of this file makes it", demand.what)
                    };
                    readiness.is_some_and(|r| r.context.contains(&label)).then(|| {
                        (
                            Lane::GitHubOnly,
                            if demand.kind == Ask::Output { Cause::Output(demand.what.clone()) } else { Cause::Artifact(demand.what.clone()) },
                            format!("takes {label}"),
                            "a job of this file has to make it, or the run has to bring it from GitHub".to_string(),
                        )
                    })
                }
            };
            if let Some((lane, cause, why, fix)) = blocker {
                blockers.push((Blocker { lane, cause, step: demand.step, what, why, fix }, About::Job));
            }
        }
        // the same reason in several cells is one reason
        let mut places: BTreeMap<(Option<usize>, String, String), usize> = BTreeMap::new();
        let mut each: Vec<(Blocker, About)> = Vec::new();
        for (blocker, about) in blockers {
            match places.entry((blocker.step, blocker.what.clone(), blocker.why.clone())) {
                Entry::Occupied(at) => {
                    let known = &mut each[*at.get()].1;
                    *known = std::mem::replace(known, About::Job).and(about);
                }
                Entry::Vacant(free) => {
                    free.insert(each.len());
                    each.push((blocker, about));
                }
            }
        }
        each.sort_by(|(a, _), (b, _)| a.step.cmp(&b.step).then(b.lane.cmp(&a.lane)));
        let after: Vec<String> = readiness.map(|r| r.after.iter().cloned().collect()).unwrap_or_default();
        let ids: Vec<&String> = workflow.jobs.iter().filter(|job| &job.key == key).map(|job| &job.id).collect();
        let of_cell = |id: &String| JobVerdict::of(key, each.iter().filter(|(_, about)| about.has(id)).map(|(blocker, _)| blocker.clone()).collect(), after.clone());
        let cells = if ids.len() > 1 { ids.into_iter().map(|id| (id.clone(), of_cell(id))).collect() } else { BTreeMap::new() };
        let targets = report.targets.get(key).map(|found| found.iter().cloned().collect()).unwrap_or_default();
        jobs.push(JobVerdict { cells, targets, ..JobVerdict::of(key, each.into_iter().map(|(blocker, _)| blocker).collect(), after) });
    }
    Verdicts { jobs, skipped: report.skipped.clone(), native_packages }
}

/// The jobs that are blocked and have a blocker that is not fully named. Empty when every reason is whole.
pub fn unnamed(verdicts: &Verdicts) -> Vec<String> {
    let mut out = Vec::new();
    for job in &verdicts.jobs {
        if job.lane != Lane::Wasm && job.blockers.is_empty() {
            out.push(format!("{}: {} without a blocker", job.job, job.lane.phrase()));
        }
        for blocker in &job.blockers {
            let whole = !blocker.what.trim().is_empty() && !blocker.why.trim().is_empty() && !blocker.fix.trim().is_empty();
            if !whole || blocker.why.contains("something else") || blocker.lane == Lane::Wasm {
                out.push(format!("{}: a blocker is not named whole ({:?})", job.job, blocker.what));
            }
        }
    }
    out
}

impl Verdicts {
    pub fn count(&self, lane: Lane) -> usize {
        self.jobs.iter().filter(|j| j.lane == lane).count()
    }

    pub fn text(&self, header: &str) -> String {
        let mut lines = vec![header.to_string()];
        let mut sums: Vec<String> = Lane::ALL.iter().map(|l| format!("{} {}", self.count(*l), l.phrase())).collect();
        if !self.skipped.is_empty() {
            sums.push(format!("{} left out by an `if:` of the run", self.skipped.len()));
        }
        lines.push(sums.join(", "));
        for lane in Lane::ALL {
            let jobs: Vec<&JobVerdict> = self.jobs.iter().filter(|j| j.lane == lane).collect();
            if jobs.is_empty() {
                continue;
            }
            lines.push(String::new());
            lines.push(format!("{} ({})", lane.phrase(), jobs.len()));
            for job in jobs {
                let after = if job.after.is_empty() { String::new() } else { format!("  (after {})", job.after.join(", ")) };
                lines.push(format!("  {}{after}", job.job));
                for blocker in &job.blockers {
                    let step = blocker.step.map_or("job".to_string(), |s| format!("step {}", s + 1));
                    lines.push(format!("    {step}: {}", blocker.what));
                    lines.push(format!("      why: {}", blocker.why));
                    lines.push(format!("      fix: {}", blocker.fix));
                }
                if job.more > 0 {
                    lines.push(format!("    and {} more blockers (--json lists all of the first {MOST_BLOCKERS})", job.more));
                }
            }
        }
        if !self.skipped.is_empty() {
            lines.push(String::new());
            lines.push(format!("left out by an `if:` of the run, or because a job they need is: {}", self.skipped.join(", ")));
        }
        if !self.native_packages.is_empty() {
            let list = self.native_packages.iter().cloned().collect::<Vec<_>>().join(" ");
            lines.push(String::new());
            lines.push("a native node needs these apt packages, once for all the jobs above:".to_string());
            lines.push(format!("  apt-get install -y {list}"));
        }
        lines.join("\n")
    }

    pub fn json(&self) -> Value {
        json!({
            "jobs": self.jobs.iter().map(|j| json!({
                "job": j.job,
                "verdict": j.lane.name(),
                "says": j.lane.phrase(),
                "after": j.after,
                "rust_targets": j.targets.iter().map(Checked::json).collect::<Vec<_>>(),
                "blockers": j.blockers.iter().map(|b| json!({
                    "lane": b.lane.name(), "step": b.step.map(|s| s + 1), "what": b.what, "why": b.why, "fix": b.fix,
                })).collect::<Vec<_>>(),
                "more_blockers": j.more,
            })).collect::<Vec<_>>(),
            "totals": Lane::ALL.iter().map(|l| (l.name(), self.count(*l))).collect::<BTreeMap<_, _>>(),
            "skipped": self.skipped,
            "native_packages": self.native_packages,
        })
    }
}

#[cfg(test)]
#[path = "verdict_test.rs"]
mod tests;
