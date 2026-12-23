//! The workflows of a repository for a window that shows them (AzWorkspace): which files there are, what starts each of them, its jobs with their
//! steps in the order in which they run, and where each job would run.
//!
//! There is no rule in this file: [`workflow`](crate::workflow) reads the files and finds them, [`check`](crate::check) and [`verdict`](crate::verdict)
//! judge the jobs, and [`ci_run::fate_of`] says what a run does with each. No job is started here. [`open`] reads the disk; [`judge`] asks the tool
//! store and GitHub on top of that, as `azci check` does, when it is let ([`Sources`]). A worker makes both calls.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
};

use crate::{
    action_fetch::{GitHub, Source},
    apt,
    catalogue::Catalogue,
    check, ci_files,
    ci_run::{self, Fate},
    dircache::Listing,
    door_guest,
    door_reach::Reach,
    expr::Tri,
    job::Store,
    replicate::Setup,
    terminal::plain,
    verdict::{self, JobVerdict, Lane},
    workflow::{Job, Workflow},
};

pub use crate::{verdict::Cause, workflow::Os};

/// The most files of one repository that are read.
const MOST_FILES: usize = 200;
/// The longest name and reason that is handed out.
const LONGEST: usize = 200;

/// What starts a workflow.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Start {
    Push,
    PullRequest,
    Schedule,
    ByHand,
    /// Another workflow calls it.
    Called,
    /// Any other event, by the name that GitHub gives it.
    Event(String),
}

impl Start {
    fn of(event: &str) -> Start {
        match event {
            "push" => Start::Push,
            "pull_request" | "pull_request_target" => Start::PullRequest,
            "schedule" => Start::Schedule,
            "workflow_dispatch" => Start::ByHand,
            "workflow_call" => Start::Called,
            other => Start::Event(short(other)),
        }
    }
}

/// One job of the file. A job with a matrix is one row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobRow {
    /// The name in the file, which [`Judged`] goes by.
    pub key: String,
    pub name: String,
    /// How many times it runs, by its matrix.
    pub times: usize,
    /// The names of the jobs it waits for.
    pub after: Vec<String>,
    /// The names of its steps.
    pub steps: Vec<String>,
}

/// What a workflow file holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Flow {
    /// Its `name:`, else the name of the file.
    pub name: String,
    pub starts: Vec<Start>,
    /// In the order in which they run.
    pub jobs: Vec<JobRow>,
}

/// What reading a workflow file came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Read {
    Flow(Flow),
    /// It cannot be read, and what the reader says about it.
    Broken(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileRow {
    pub path: PathBuf,
    /// The name of the file.
    pub file: String,
    pub read: Read,
}

/// What was opened.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Opened {
    Repository { root: PathBuf, files: Vec<FileRow> },
    File(FileRow),
    Not(NotOpened),
}

/// Why nothing was opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotOpened {
    /// There is no such file or folder any more.
    Gone,
    /// The system does not let this program read it.
    NoAccess,
    /// The folder has no workflow file.
    NoWorkflows,
    /// The file is no `.yml` and no `.yaml`.
    OtherFile,
    Failed(String),
}

/// Where a job runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    Here,
    /// On a machine that runs the programs of the job itself, and why.
    OwnMachine(Why),
    /// Nowhere, and why.
    Nowhere(Why),
    LeftOut(Left),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Why {
    /// What the job needs.
    Needs(Cause),
    /// The systems that the job names.
    Systems(Vec<Os>),
    /// Anything else, as azci says it.
    Said(String),
}

/// Why a run leaves a job out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Left {
    /// Its `if:` is false, or the one of a job that it needs.
    Condition,
    /// It publishes something, and a run here does not.
    Publishes,
}

/// The file as it is now, and what was found of its jobs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Judged {
    pub row: FileRow,
    pub jobs: Jobs,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Jobs {
    /// The place of each job, by its key.
    Placed(BTreeMap<String, Place>),
    /// The file cannot be read any more: its row says why.
    Broken,
    /// The jobs were not judged, and why.
    Failed(String),
}

/// Where a check takes what is not in the repository from: the list of the tools, and the actions of others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sources {
    /// The tool store and GitHub, as `azci check` does.
    Asked,
    /// What this computer keeps and what is in this program: nothing goes out.
    Kept,
}

/// Nobody is asked for an action that is not kept here.
struct Nobody;

impl Source for Nobody {
    fn commit_of(&self, repository: &str, _reference: &str) -> Result<String, String> {
        Err(format!("{repository} is not kept on this computer"))
    }

    fn files(&self, repository: &str, _commit: &str, _to: &Path) -> Result<(), String> {
        Err(format!("{repository} is not kept on this computer"))
    }
}

fn short(text: &str) -> String {
    crate::textfmt::one_line(&plain(text), LONGEST)
}

/// Whether the file is named like a workflow file.
#[must_use]
pub fn is_yml(path: &Path) -> bool {
    path.extension().is_some_and(|end| end.eq_ignore_ascii_case("yml") || end.eq_ignore_ascii_case("yaml"))
}

/// Opens what a person picked: a folder in a repository, or one workflow file.
pub fn open(path: &Path) -> Opened {
    let meta = match fs::metadata(path) {
        Ok(meta) => meta,
        Err(error) => return Opened::Not(not_opened(&error)),
    };
    if !meta.is_dir() {
        return if is_yml(path) { Opened::File(row(path)) } else { Opened::Not(NotOpened::OtherFile) };
    }
    // a folder that may not be read looks like an empty one to everything below
    if let Err(error) = fs::read_dir(path) {
        return Opened::Not(not_opened(&error));
    }
    let Some(root) = check::root_above(path) else { return Opened::Not(NotOpened::NoWorkflows) };
    if let Some(error) = crate::workflow::FOLDERS.iter().find_map(|folder| fs::read_dir(root.join(folder)).err().filter(|error| error.kind() != io::ErrorKind::NotFound)) {
        return Opened::Not(not_opened(&error));
    }
    let files: Vec<FileRow> = crate::workflow::find(&root).iter().take(MOST_FILES).map(|file| row(file)).collect();
    if files.is_empty() {
        return Opened::Not(NotOpened::NoWorkflows);
    }
    Opened::Repository { root, files }
}

fn not_opened(error: &io::Error) -> NotOpened {
    match error.kind() {
        io::ErrorKind::NotFound => NotOpened::Gone,
        io::ErrorKind::PermissionDenied => NotOpened::NoAccess,
        _ => NotOpened::Failed(short(&error.to_string())),
    }
}

/// The workflow file at `path`, read as a run of this file reads it.
fn read(path: &Path) -> Result<(Workflow, Option<PathBuf>), String> {
    let at = check::root_above(path).and_then(|root| ci_run::ref_of(&ci_run::Arguments::default(), &root, None, &ci_run::variable).ok()?.0);
    check::read_for(path, None, at.as_ref(), true)
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(String::new, |name| short(&name.to_string_lossy()))
}

fn row(path: &Path) -> FileRow {
    row_of(path, &read(path).map(|(workflow, _)| workflow))
}

fn row_of(path: &Path, found: &Result<Workflow, String>) -> FileRow {
    let file = file_name(path);
    let read = match found {
        Ok(workflow) => Read::Flow(flow_of(workflow, ci_files::name_of(path).map_or_else(|| file.clone(), |name| short(&name)))),
        // the row names the file already
        Err(why) => {
            let whole = format!("{}: ", path.display());
            Read::Broken(short(why.strip_prefix(&whole).or_else(|| why.strip_prefix(&format!("{file}: "))).unwrap_or(why)))
        }
    };
    FileRow { path: path.to_path_buf(), file, read }
}

fn flow_of(workflow: &Workflow, name: String) -> Flow {
    let starts: BTreeSet<Start> = workflow.events.iter().map(|event| Start::of(event)).collect();
    let keys: BTreeMap<&str, &str> = workflow.jobs.iter().map(|job| (job.id.as_str(), job.key.as_str())).collect();
    let times = |key: &str| workflow.jobs.iter().filter(|job| job.key == key).count();
    let named = |job: &Job| if times(&job.key) == 1 { short(&job.name) } else { short(&job.key) };
    let jobs = in_order(workflow);
    let after = |job: &Job| {
        let needed: BTreeSet<&str> = job.needs.iter().filter_map(|id| keys.get(id.as_str()).copied()).collect();
        jobs.iter().filter(|other| needed.contains(other.key.as_str())).map(|other| named(other)).collect()
    };
    let rows = jobs.iter().map(|job| JobRow { key: job.key.clone(), name: named(job), times: times(&job.key), after: after(job), steps: steps_of(job) }).collect();
    Flow { name, starts: starts.into_iter().collect(), jobs: rows }
}

fn steps_of(job: &Job) -> Vec<String> {
    match &job.reusable {
        // a call that is left here was not read
        Some(called) => vec![short(called)],
        None => job.steps.iter().map(|step| short(&check::step_label(step))).collect(),
    }
}

/// The jobs of the file, each after the ones it waits for, and else in the order of the file. Jobs that wait for each other in a ring come last.
fn in_order(workflow: &Workflow) -> Vec<&Job> {
    let keys: BTreeMap<&str, &str> = workflow.jobs.iter().map(|job| (job.id.as_str(), job.key.as_str())).collect();
    let mut needs: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for job in &workflow.jobs {
        needs.entry(job.key.as_str()).or_default().extend(job.needs.iter().filter_map(|id| keys.get(id.as_str()).copied()));
    }
    let mut left = workflow.defined();
    let mut out: Vec<&Job> = Vec::with_capacity(left.len());
    let mut done: BTreeSet<&str> = BTreeSet::new();
    while !left.is_empty() {
        let is_free = |job: &&Job| needs.get(job.key.as_str()).is_none_or(|needs| needs.iter().all(|need| done.contains(need)));
        let next = left.remove(left.iter().position(is_free).unwrap_or(0));
        done.insert(next.key.as_str());
        out.push(next);
    }
    out
}

/// The store of azci on this computer, when there is one. It is not made for a look.
fn store_here() -> Option<Store> {
    Store::default_root().ok().filter(|root| root.is_dir()).map(|root| Store { root })
}

/// What a job of this computer reaches: what `azci.json` opens, or the hosts that its workflow names, when the engine that is here has a door.
fn reach_of(path: &Path, root: &Path) -> Result<Reach, String> {
    let Some(store) = store_here().filter(|store| door_guest::machine_has_one(store, false)) else { return Ok(Reach::none()) };
    let mut opened = crate::azci_approve::load(&store.root, root, None)?;
    if opened.file.is_none() {
        opened.rules.derived = crate::azci_derive::of_run(&store.root, root, &[path.to_path_buf()], None).hosts;
    }
    Ok(Reach::new(opened.rules).with_services(door_guest::machine_has(&store, "net-loopback", false)))
}

/// The list of the tools: the one of the store, else the copy that this computer keeps, else the one in this program.
fn tools_from(sources: Sources) -> Result<Catalogue, String> {
    let listed = match sources {
        Sources::Asked => check::catalogue_of(&[]),
        Sources::Kept => Setup::from_env().and_then(|setup| check::catalogue_from(&[], &Setup { own: None, master: None, ..setup }, &crate::bundled::Bundled)),
    };
    match listed {
        Ok(list) if !list.is_empty() => Ok(list),
        Ok(_) | Err(_) => Catalogue::from_manifest(crate::runtime::MANIFEST, "tools.json"),
    }
}

/// Reads the workflow file at `path` again and says of each job where it runs.
#[must_use]
pub fn judge(path: &Path, sources: Sources) -> Judged {
    let (workflow, root) = match read(path) {
        Ok(found) => found,
        Err(why) => return Judged { row: row_of(path, &Err(why)), jobs: Jobs::Broken },
    };
    let reach = root.as_deref().map_or_else(|| Ok(Reach::none()), |root| reach_of(path, root));
    let source: &dyn Source = match sources {
        Sources::Asked => &GitHub::public(),
        Sources::Kept => &Nobody,
    };
    let jobs = match (tools_from(sources), reach) {
        (Ok(tools), Ok(reach)) => Jobs::Placed(places_of(path, &workflow, root.as_deref(), &tools, reach, source)),
        (Err(why), _) | (_, Err(why)) => Jobs::Failed(short(&why)),
    };
    Judged { row: row_of(path, &Ok(workflow)), jobs }
}

fn places_of(path: &Path, workflow: &Workflow, root: Option<&Path>, tools: &Catalogue, reach: Reach, source: &dyn Source) -> BTreeMap<String, Place> {
    let report = check::check_from(source, workflow, tools, root, reach);
    // the indexes of the packages are not fetched for a look: the table judges them, as it does for a run
    let verdicts = verdict::judge(workflow, &report, &apt::Table::builtin(), tools, None);
    let folder = path.parent().unwrap_or_else(|| Path::new("."));
    let listing = Listing::new(root.unwrap_or(folder));
    let place = |job: &&Job| {
        let verdict = verdicts.jobs.iter().find(|verdict| verdict.job == job.key);
        let cells: Vec<&Job> = workflow.jobs.iter().filter(|cell| cell.key == job.key).collect();
        (job.key.clone(), place_of(workflow, &cells, verdict, &listing))
    };
    workflow.defined().iter().map(place).collect()
}

/// The place of a job with all its cells: the one of the cell that asks for most.
fn place_of(workflow: &Workflow, cells: &[&Job], verdict: Option<&JobVerdict>, listing: &Listing) -> Place {
    let others: BTreeSet<Os> = cells.iter().filter(|job| job.condition != Tri::False && job.reusable.is_none()).map(|job| job.platform.os).filter(|os| *os != Os::Linux).collect();
    let weight = |place: &Place| match place {
        Place::LeftOut(Left::Condition) => 0,
        Place::LeftOut(Left::Publishes) => 1,
        Place::Here => 2,
        Place::OwnMachine(_) => 3,
        Place::Nowhere(_) => 4,
    };
    let of_cell = |job: &&Job| match ci_run::fate_of(workflow, job, verdict, listing) {
        Fate::Run => Place::Here,
        Fate::Skip(_) if job.condition == Tri::False => Place::LeftOut(Left::Condition),
        Fate::Skip(_) => Place::LeftOut(Left::Publishes),
        Fate::Lane(said) => Place::Nowhere(why_of(verdict, said)),
        Fate::Block(_) if !others.is_empty() => Place::OwnMachine(Why::Systems(others.iter().copied().collect())),
        Fate::Block(said) => match verdict.map(|verdict| verdict.lane) {
            Some(Lane::Native) => Place::OwnMachine(why_of(verdict, said)),
            Some(Lane::Tool | Lane::GitHubOnly) => Place::Nowhere(why_of(verdict, said)),
            // its programs are fine: the run itself refuses it
            Some(Lane::Wasm) | None => Place::Nowhere(Why::Said(short(&said))),
        },
    };
    cells.iter().map(of_cell).max_by_key(weight).unwrap_or(Place::Here)
}

/// The first blocker of the lane that decides, else what the run says.
fn why_of(verdict: Option<&JobVerdict>, said: String) -> Why {
    let deciding = verdict.and_then(|verdict| verdict.blockers.iter().find(|blocker| blocker.lane == verdict.lane));
    deciding.map_or_else(|| Why::Said(short(&said)), |blocker| Why::Needs(blocker.cause.clone()))
}

#[cfg(test)]
#[path = "workflows_view_test.rs"]
mod tests;
