//! The workflows of a repository for a window that shows them (AzWorkspace): which files there are, what starts each of them, its jobs with their
//! steps in the order in which they run, and where each job would run.
//!
//! There is no rule in this file: [`workflow`](crate::workflow) reads the files and finds them, [`check`](crate::check) and [`verdict`](crate::verdict)
//! judge the jobs, and [`ci_run::fate_of`] says what a run does with each. [`open`] reads the disk; [`judge`] asks the tool store and GitHub on top of
//! that, as `azci check` does, when it is let ([`Sources`]). Neither starts a job: only [`start`] does, with the azci that is installed on this
//! computer. A worker makes the calls.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use crate::{
    action_fetch::{GitHub, Points, Source},
    apt,
    catalogue::Catalogue,
    check, ci_files,
    ci_run::{self, Fate},
    dircache::Listing,
    disk_guard,
    door_guest::{self, Feature},
    door_reach::Reach,
    export::Unknown,
    expr::{self, Tri},
    job::Store,
    job_run::{self, Act, Planned},
    mesh,
    replicate::Setup,
    terminal::plain,
    verdict::{self, JobVerdict, Lane},
    workflow::{Job, Workflow},
};

pub use crate::{
    approval::{Approval, HasFile, Holds},
    azci_approve::{propose_there, Proposal, Switch, Waits},
    azci_json::{name_of_workflow, reached, Answer, Ask, Callers, How, Reached, Ways},
    github::written_name,
    verdict::Cause,
    workflow::Os,
};

/// The most files of one repository that are read.
const MOST_FILES: usize = 200;
/// The longest name and reason that is handed out.
const LONGEST: usize = 200;
/// The most jobs of a file, and the most steps of a job, that are handed out. The rest is a number.
const MOST_ROWS: usize = 200;
/// The most names in a line: what a job waits for, what starts a workflow, the packages it needs.
const MOST_NAMES: usize = 10;
/// The most names of steps of a whole repository.
const MOST_STEPS: usize = 50_000;
/// A check asks nobody any more after this time.
const LIMIT: Duration = Duration::from_secs(60);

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
    /// How many steps there are beside these.
    pub more_steps: usize,
}

/// What a workflow file holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Flow {
    /// Its `name:`, else the name of the file.
    pub name: String,
    pub starts: Vec<Start>,
    /// In the order in which they run.
    pub jobs: Vec<JobRow>,
    /// How many jobs there are beside these.
    pub more_jobs: usize,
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
    Repository {
        root: PathBuf,
        files: Vec<FileRow>,
        /// How many files there are beside these.
        more_files: usize,
    },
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
    /// Here, without these steps: they publish something, and a run here does not.
    Part(Vec<String>),
    /// It could run on a computer like this one, but there is no engine for this system.
    NoEngine,
    /// On a machine that runs the programs of the job itself, and why.
    OwnMachine(Why),
    /// Nowhere, and why.
    Nowhere(Why),
    /// What it runs could not be found out.
    NotKnown(Why),
    LeftOut(Left),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Why {
    /// What the job needs.
    Needs(Cause),
    /// Anything else, as azci says it.
    Said(String),
}

/// Why a run leaves a job out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Left {
    /// Its `if:` is false, or the one of a job that it needs.
    Condition,
    /// It waits for this job, which does not run here.
    Needs(String),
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
    fn commit_of(&self, repository: &str, _reference: &str) -> Result<Points, String> {
        Err(format!("{repository} is not kept on this computer"))
    }

    fn files(&self, repository: &str, _commit: &str, _to: &Path) -> Result<(), String> {
        Err(format!("{repository} is not kept on this computer"))
    }
}

/// What tells a check that nobody waits for it any more.
#[derive(Clone, Debug, Default)]
pub struct Stop(Arc<AtomicBool>);

impl Stop {
    pub fn set(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    #[must_use]
    pub fn is_set(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

impl PartialEq for Stop {
    fn eq(&self, other: &Stop) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Stop {}

/// GitHub for one check: each action is asked for once, whatever the answer was, and nothing is asked after [`LIMIT`] or a stop.
struct Patient<'a> {
    github: GitHub,
    began: Instant,
    stop: &'a Stop,
    commits: RefCell<BTreeMap<(String, String), Result<Points, String>>>,
    failed: RefCell<BTreeMap<(String, String), String>>,
}

impl Patient<'_> {
    fn new(stop: &Stop) -> Patient<'_> {
        Patient { github: GitHub::public(), began: Instant::now(), stop, commits: RefCell::default(), failed: RefCell::default() }
    }

    fn may_ask(&self) -> Result<(), String> {
        if self.stop.is_set() || self.began.elapsed() > LIMIT { Err("the check took too long".to_string()) } else { Ok(()) }
    }
}

impl Source for Patient<'_> {
    fn commit_of(&self, repository: &str, reference: &str) -> Result<Points, String> {
        let key = (repository.to_string(), reference.to_string());
        if let Some(known) = self.commits.borrow().get(&key) {
            return known.clone();
        }
        self.may_ask()?;
        let answer = self.github.commit_of(repository, reference);
        self.commits.borrow_mut().insert(key, answer.clone());
        answer
    }

    fn files(&self, repository: &str, commit: &str, to: &Path) -> Result<(), String> {
        let key = (repository.to_string(), commit.to_string());
        if let Some(why) = self.failed.borrow().get(&key) {
            return Err(why.clone());
        }
        self.may_ask()?;
        self.github.files(repository, commit, to).inspect_err(|why| {
            self.failed.borrow_mut().insert(key, why.clone());
        })
    }
}

fn short(text: &str) -> String {
    // one more than there is room for: then the end is dots
    crate::textfmt::cut(&crate::textfmt::one_line(&plain(text), LONGEST + 1), LONGEST)
}

/// Whether the file is named like a workflow file.
#[must_use]
pub fn is_yml(path: &Path) -> bool {
    path.extension().is_some_and(|end| end == "yml" || end == "yaml")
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
    let found = crate::workflow::find(&root);
    if found.is_empty() {
        return Opened::Not(NotOpened::NoWorkflows);
    }
    let mut left = MOST_STEPS;
    let files = found.iter().take(MOST_FILES).map(|file| within(row(file), &mut left)).collect();
    Opened::Repository { root, files, more_files: found.len().saturating_sub(MOST_FILES) }
}

/// The row with no more steps than are `left` for the files that follow it too.
fn within(mut row: FileRow, left: &mut usize) -> FileRow {
    if let Read::Flow(flow) = &mut row.read {
        for job in &mut flow.jobs {
            job.more_steps += job.steps.len().saturating_sub(*left);
            job.steps.truncate(*left);
            *left -= job.steps.len();
        }
    }
    row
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
    let mut times: BTreeMap<&str, usize> = BTreeMap::new();
    for job in &workflow.jobs {
        *times.entry(job.key.as_str()).or_default() += 1;
    }
    let jobs = in_order(workflow);
    let named: BTreeMap<&str, String> = jobs.iter().map(|job| (job.key.as_str(), name_of_job(workflow, job))).collect();
    let row = |job: &&Job| {
        let needed: BTreeSet<&str> = job.needs.iter().filter_map(|id| keys.get(id.as_str()).copied()).collect();
        let after = jobs.iter().filter(|other| needed.contains(other.key.as_str())).take(MOST_NAMES).filter_map(|other| named.get(other.key.as_str()).cloned()).collect();
        let (steps, more_steps) = steps_of(job);
        JobRow { key: job.key.clone(), name: named[job.key.as_str()].clone(), times: times[job.key.as_str()], after, steps, more_steps }
    };
    let rows = jobs.iter().take(MOST_ROWS).map(row).collect();
    Flow { name, starts: starts.into_iter().take(MOST_NAMES).collect(), jobs: rows, more_jobs: jobs.len().saturating_sub(MOST_ROWS) }
}

/// The name that the file gives a job. When each cell of its matrix has a name of its own it is the key.
fn name_of_job(workflow: &Workflow, job: &Job) -> String {
    let has_one = workflow.jobs.iter().filter(|cell| cell.key == job.key).all(|cell| cell.name == job.name);
    short(if has_one { &job.name } else { &job.key })
}

/// The names of the steps, and how many there are beside these.
fn steps_of(job: &Job) -> (Vec<String>, usize) {
    match &job.reusable {
        // a call that is left here was not read
        Some(called) => (vec![short(called)], 0),
        None => (job.steps.iter().take(MOST_ROWS).map(|step| short(&check::step_label(step))).collect(), job.steps.len().saturating_sub(MOST_ROWS)),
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

/// What a run here hands to its jobs.
struct Given {
    /// What a job of this computer reaches: what `azci.json` opens, or the hosts that its workflow names, when its engine has a door.
    reach: Reach,
    /// The secrets that the approved `azci.json` takes from a store.
    secrets: BTreeSet<String>,
}

impl Given {
    fn nothing() -> Given {
        Given { reach: Reach::none(), secrets: BTreeSet::new() }
    }
}

fn given_to(path: &Path, root: &Path) -> Result<Given, String> {
    // a store that is not there yet is not made for a look
    let store = Store { root: Store::default_root()? };
    let mut opened = crate::azci_approve::load(&store.root, root, None)?;
    let secrets = opened.rules.from_stores().into_iter().map(|(name, ..)| name).filter(|name| !opened.rules.keys.contains(name)).collect();
    if !door_guest::machine_has(&store, Feature::Door, false).in_a_run() {
        return Ok(Given { reach: Reach::none(), secrets });
    }
    if opened.takes_derived() {
        opened.rules.derived = crate::azci_derive::of_run(&store.root, root, &[path.to_path_buf()], None).hosts;
    }
    let pages = opened.rules.deploy().is_some();
    let reach = Reach::new(opened.rules, name_of_workflow(root, path)).with_services(door_guest::machine_has(&store, Feature::Loopback, false).in_a_run()).with_pages(pages);
    Ok(Given { reach, secrets })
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

/// Whether the results of new commits are written beside them, on the server of the repository. The service of azci on this computer does it
/// (`azci run ci:push --on-push`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[must_use]
pub enum Results {
    /// The repository is on no server that shows such results.
    #[default]
    NoServer,
    At { host: String, switch: Switch },
    /// What was approved or switched for the repository cannot be read, and why.
    NotRead(String),
}

fn results_in(store: &Path, root: &Path) -> Result<Results, String> {
    // without a remote, or with one on a server of no known kind, nobody can be told
    let Ok(address) = crate::git::Repository::at(root).and_then(|repository| repository.address("origin")) else { return Ok(Results::NoServer) };
    let settings = crate::mesh::settings::text_in(store)?.unwrap_or_default();
    let Ok(place) = crate::forge_source::Place::of(&address, &settings) else { return Ok(Results::NoServer) };
    let is_on = crate::azci_approve::load(store, root, None)?.commit_status.is_on();
    Ok(Results::At { host: place.host, switch: if is_on { Switch::On } else { Switch::Off } })
}

/// How the results of the repository `root` are switched.
pub fn results(root: &Path) -> Results {
    Store::default_root().and_then(|store| results_in(&store, root)).unwrap_or_else(|why| Results::NotRead(short(&why)))
}

/// Keeps what a person switched for the repository `root`. It counts from the next commit on.
pub fn switch_results(root: &Path, to: Switch) -> Result<(), String> {
    crate::azci_approve::Switches::of(&Store::default_root()?, root)?.switch_commit_status(to)
}

/// Whether the azci.json of a repository waits for a person.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[must_use]
pub enum Approving {
    /// It does not, or nobody asked yet.
    #[default]
    Nothing,
    Waits(Box<Proposal>),
    /// It cannot be said, and why.
    NotKnown(String),
}

/// What the main branch of the repository `root` opens and nobody has approved. Its server is asked.
pub fn approving(root: &Path) -> Approving {
    match Store::default_root().and_then(|store| crate::azci_approve::propose(&store, root)) {
        Ok(proposal) if proposal.waits() == Waits::No => Approving::Nothing,
        Ok(proposal) => Approving::Waits(Box::new(proposal)),
        Err(why) => Approving::NotKnown(short(&why)),
    }
}

/// What came of a yes.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Approved {
    /// It counts. `silent`: the machines of the network that did not answer. They take it from the next one that they talk to.
    Yes { silent: Vec<String> },
    /// Nothing was approved, and why.
    No(String),
}

/// Signs what a person was shown, in this process: only the button calls this that the person presses. For a network the owner key signs, for this computer
/// alone its own key: both out of their files or the keyring `keys`. When the approval changed meanwhile, nothing is signed.
#[cfg(feature = "mesh")]
pub fn approve(proposal: &Proposal, keys: Arc<dyn azul_storage::keyring::KeyringStore>) -> Approved {
    use crate::mesh::net::util::Home;
    let signed = || {
        let home = Home::for_signing(Home::dir_in(&|name| std::env::var(name).ok())?, keys);
        approve_by(&crate::agent::strict_caller(), &Store::open_at(Store::default_root()?)?, &home, proposal)
    };
    signed().unwrap_or_else(|why| Approved::No(short(&why)))
}

#[cfg(feature = "mesh")]
fn approve_by(caller: &crate::agent::Caller, store: &Store, home: &crate::mesh::net::util::Home, proposal: &Proposal) -> Result<Approved, String> {
    use crate::mesh::net::approved::Kept;
    // an agent that opened the window can press its buttons too
    if caller.is_agent() {
        return Err("an agent opened this program: open it yourself and allow it there".to_string());
    }
    Ok(match crate::azci_approve::accept(store, home, proposal)? {
        Kept::Here => Approved::Yes { silent: Vec::new() },
        Kept::Network { silent } => Approved::Yes { silent },
    })
}

/// Reads the workflow file at `path` again and says of each job where it runs. `stop`: nobody waits for the answer any more.
#[must_use]
pub fn judge(path: &Path, sources: Sources, stop: &Stop) -> Judged {
    judge_by(path, sources, stop, || tools_from(sources))
}

/// [`judge`] with the list of the tools that `tools` gives.
fn judge_by(path: &Path, sources: Sources, stop: &Stop, tools: impl FnOnce() -> Result<Catalogue, String>) -> Judged {
    let (workflow, root) = match read(path) {
        Ok(found) => found,
        Err(why) => return Judged { row: row_of(path, &Err(why)), jobs: Jobs::Broken },
    };
    let given = match (sources, root.as_deref()) {
        (Sources::Asked, Some(root)) => given_to(path, root),
        // what is kept says the same on every computer
        (Sources::Kept, _) | (_, None) => Ok(Given::nothing()),
    };
    let source: &dyn Source = match sources {
        Sources::Asked => &Patient::new(stop),
        Sources::Kept => &Nobody,
    };
    let jobs = match (tools(), given) {
        (Ok(tools), Ok(given)) => places_of(&workflow, root.as_deref(), &tools, given, source),
        (Err(why), _) | (_, Err(why)) => Jobs::Failed(short(&why)),
    };
    Judged { row: row_of(path, &Ok(workflow)), jobs }
}

fn places_of(workflow: &Workflow, root: Option<&Path>, tools: &Catalogue, given: Given, source: &dyn Source) -> Jobs {
    let Given { reach, secrets } = given;
    // azci answers for GitHub where the jobs have a door: a step that writes there runs then
    let has_gh = tools.get("gh").is_some_and(|tool| tool.state == crate::catalogue::State::Built);
    let listing = root.map_or_else(Listing::none, Listing::new).answering(reach.has_a_door(), has_gh).with_pages(reach.has_pages());
    let mut report = check::check_from(source, workflow, tools, root, reach);
    if report.is_cut {
        return Jobs::Failed("too large for a check".to_string());
    }
    ci_run::without_what_is_given(workflow, &mut report, &|name| secrets.contains(name));
    ci_run::without_what_stays_out(workflow, &mut report, &listing);
    // the indexes of the packages are not fetched for a look: the table judges them, as it does for a run
    let verdicts = verdict::judge(workflow, &report, &apt::Table::builtin(), tools, None);
    let of_key: BTreeMap<&str, &JobVerdict> = verdicts.jobs.iter().map(|verdict| (verdict.job.as_str(), verdict)).collect();
    let verdict = |job: &Job| of_key.get(job.key.as_str()).copied();
    let alone: Vec<Fate> = workflow.jobs.iter().map(|job| ci_run::fate_of(workflow, job, verdict(job), &listing)).collect();
    // a run leaves out what waits for a job that it leaves out
    let waits: Vec<ci_run::Waits<'_>> = workflow.jobs.iter().map(|job| ci_run::Waits { id: &job.id, needs: &job.needs, always: job.status_check }).collect();
    let together = ci_run::settled(&waits, alone.clone());
    let left_out: BTreeMap<&str, &Job> = workflow.jobs.iter().zip(&together).filter(|(_, fate)| **fate != Fate::Run).map(|(job, _)| (job.id.as_str(), job)).collect();
    let engine = engine_here();
    let mut places: BTreeMap<String, Place> = BTreeMap::new();
    for ((job, alone), together) in workflow.jobs.iter().zip(alone).zip(&together) {
        let place = match (alone, together) {
            (Fate::Run, Fate::Run) => match engine {
                Engine::Any => here(workflow, job, &listing),
                Engine::NoneForThisSystem => Place::NoEngine,
            },
            (Fate::Run, Fate::Skip(_) | Fate::LeaveOut(..) | Fate::Block(_)) => {
                let need = job.needs.iter().find_map(|need| left_out.get(need.as_str()));
                Place::LeftOut(Left::Needs(need.map_or_else(String::new, |job| short(&job.name))))
            }
            (fate, _) => place_of(job, verdict(job), fate),
        };
        // a job with a matrix has the place of the cell that asks for most
        let known = places.entry(job.key.clone()).or_insert_with(|| place.clone());
        if weight(&place) > weight(known) {
            *known = place;
        }
    }
    Jobs::Placed(places)
}

/// The place of a job that runs: here, and the names of the steps that stay out.
fn here(workflow: &Workflow, job: &Job, listing: &Listing) -> Place {
    // the pages of a run that has a site for them go there after the jobs
    let goes_later = |step: &Planned| listing.has_pages() && matches!(step.act, Act::LeftOut(crate::end::Cause::DeploysPages, _));
    // no run knows a variable of the server, so it leaves the step out; what an `if:` asks of an earlier step is known by then
    let asks_the_server = |step: &Planned| {
        let condition = step.source.as_ref().filter(|step| step.condition == Tri::Unknown).and_then(|step| step.condition_source.as_deref());
        condition.is_some_and(|text| expr::unknown_in_condition(text, &job.known.0).iter().any(|name| name.to_ascii_lowercase().starts_with("vars.")))
    };
    let is_out = |step: &Planned| (ci_run::stays_out(&step.act, listing) && !goes_later(step)) || asks_the_server(step);
    let plan = job_run::plan_with(workflow, job, Unknown::Skip, listing);
    let out: Vec<String> = plan.iter().flat_map(|plan| &plan.steps).filter(|step| is_out(step)).take(MOST_NAMES).map(|step| short(&step.label)).collect();
    if out.is_empty() { Place::Here } else { Place::Part(out) }
}

/// Whether there is an engine for the jobs on this system.
enum Engine {
    /// It is here, or a run fetches it.
    Any,
    NoneForThisSystem,
}

fn engine_here() -> Engine {
    let own = std::env::var_os("AZCI_WASMER").is_some();
    if own || crate::runtime::target(std::env::consts::OS, std::env::consts::ARCH).is_some() { Engine::Any } else { Engine::NoneForThisSystem }
}

/// How much a place asks for.
fn weight(place: &Place) -> usize {
    match place {
        Place::LeftOut(Left::Condition) => 0,
        Place::LeftOut(Left::Needs(_)) => 1,
        Place::Here => 2,
        Place::Part(_) => 3,
        Place::NoEngine => 4,
        Place::OwnMachine(_) => 5,
        Place::NotKnown(_) => 6,
        Place::Nowhere(_) => 7,
    }
}

/// The place of one cell of a job that does not run here, by itself.
fn place_of(job: &Job, verdict: Option<&JobVerdict>, fate: Fate) -> Place {
    match fate {
        Fate::Run => Place::Here,
        Fate::Skip(_) => Place::LeftOut(Left::Condition),
        Fate::LeaveOut(_, said) => by_lane(why_of(verdict, &said), Place::Nowhere),
        Fate::Block(_) if matches!(job.platform.os, Os::Mac | Os::Windows) && job.reusable.is_none() => Place::OwnMachine(Why::Needs(Cause::System(job.platform.os))),
        Fate::Block(said) => match verdict.map(|verdict| verdict.lane) {
            Some(Lane::Native) => by_lane(why_of(verdict, &said), Place::OwnMachine),
            Some(Lane::Tool | Lane::GitHubOnly) => by_lane(why_of(verdict, &said), Place::Nowhere),
            // its programs are fine: the run itself refuses it
            Some(Lane::Wasm) | None => Place::Nowhere(Why::Said(short(&said))),
        },
    }
}

/// The place `of_lane`, unless the reason is that something is not known.
fn by_lane(why: Why, of_lane: fn(Why) -> Place) -> Place {
    match why {
        Why::Needs(Cause::NotRead(_) | Cause::MadeUp | Cause::System(Os::Unknown)) => Place::NotKnown(why),
        Why::Needs(_) | Why::Said(_) => of_lane(why),
    }
}

/// The first blocker of the lane that decides, else what the run says.
fn why_of(verdict: Option<&JobVerdict>, said: &str) -> Why {
    let deciding = verdict.and_then(|verdict| verdict.blockers.iter().find(|blocker| blocker.lane == verdict.lane));
    deciding.map_or_else(|| Why::Said(short(said)), |blocker| Why::Needs(shown(&blocker.cause)))
}

/// The cause with every text of the file cut and made plain.
fn shown(cause: &Cause) -> Cause {
    match cause {
        Cause::System(os) => Cause::System(*os),
        Cause::Native(name) => Cause::Native(short(name)),
        Cause::NoTool(name) => Cause::NoTool(short(name)),
        Cause::MadeUp => Cause::MadeUp,
        Cause::Target(name) => Cause::Target(short(name)),
        Cause::GitPackage { package, repository } => Cause::GitPackage { package: short(package), repository: short(repository) },
        Cause::FromJob { program, maker } => Cause::FromJob { program: short(program), maker: short(maker) },
        Cause::Container => Cause::Container,
        Cause::Services => Cause::Services,
        Cause::NotRead(name) => Cause::NotRead(short(name)),
        Cause::Packages(names) => Cause::Packages(names.iter().take(MOST_NAMES).map(|name| short(name)).collect()),
        Cause::Secret(name) => Cause::Secret(short(name)),
        Cause::Context(name) => Cause::Context(short(name)),
        Cause::Network(name) => Cause::Network(short(name)),
        Cause::Closed { program, hosts } => Cause::Closed { program: short(program), hosts: short(hosts) },
        Cause::Artifact(name) => Cause::Artifact(short(name)),
        Cause::Output(name) => Cause::Output(short(name)),
    }
}

/// The azci that starts the runs of this window: the one of its own package, or the one that is installed on this computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Program {
    At(PathBuf),
    NotInstalled,
}

/// Looks for azci beside this program (its package brings the azci of its own version), then where the install script puts it, then where a package manager
/// does. `PATH` is not asked: the `bin` of a checkout can stand in it, for example `~/src/theirs/bin`, and an `azci` in there is a program of its author.
#[must_use]
pub fn program() -> Program {
    let own = std::env::current_exe().and_then(fs::canonicalize).ok();
    program_in(own.as_deref().and_then(Path::parent), &|name| std::env::var_os(name))
}

/// The folders of Homebrew and of the packages of a system.
#[cfg(not(windows))]
static OF_PACKAGES: [&str; 4] = ["/opt/homebrew/bin", "/home/linuxbrew/.linuxbrew/bin", "/usr/local/bin", "/usr/bin"];

fn program_in(package: Option<&Path>, variable: &dyn Fn(&str) -> Option<std::ffi::OsString>) -> Program {
    let name = format!("azci{}", std::env::consts::EXE_SUFFIX);
    let below = |base: &str, folder: &str| variable(base).map(|base| PathBuf::from(base).join(folder));
    let installed = if cfg!(windows) { below("LOCALAPPDATA", "Programs/azlin") } else { below("HOME", ".local/bin") };
    #[cfg(windows)]
    let managed = [below("USERPROFILE", "scoop/shims"), below("ProgramData", "chocolatey/bin")].into_iter().flatten();
    #[cfg(not(windows))]
    let managed = OF_PACKAGES.iter().map(PathBuf::from);
    let installed = variable("AZLIN_INSTALL_DIR").map(PathBuf::from).into_iter().chain(installed);
    let mut places = package.map(Path::to_path_buf).into_iter().chain(installed).chain(managed);
    // a place that is not named in full is another one in every folder
    places.find_map(|folder| Some(folder.join(&name)).filter(|file| folder.is_absolute() && is_program(file))).map_or(Program::NotInstalled, Program::At)
}

fn is_program(file: &Path) -> bool {
    let Ok(meta) = fs::metadata(file) else { return false };
    #[cfg(unix)]
    let may_run = std::os::unix::fs::PermissionsExt::mode(&meta.permissions()) & 0o111 != 0;
    #[cfg(not(unix))]
    let may_run = true;
    meta.is_file() && may_run
}

/// What came of starting a workflow.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Started {
    /// It has begun: the code of its run, for [`runs_view`](crate::runs_view).
    Runs(String),
    NotInstalled,
    /// The file is in no repository, and azci runs a workflow in its repository.
    NoRepository,
    /// It did not begin, and why.
    Not(String),
}

/// Runs the workflow file at `path` with the azci of this computer, as `azci run FILE` in its repository does. It goes on without this process.
pub fn start(path: &Path) -> Started {
    let Program::At(exe) = program() else { return Started::NotInstalled };
    let Some(root) = check::root_above(path) else { return Started::NoRepository };
    let Some(file) = path.strip_prefix(&root).ok().and_then(Path::to_str) else { return Started::NoRepository };
    // `azci run` takes a name that begins with a dash for an option
    let file = &if file.starts_with('-') { format!("./{file}") } else { file.to_string() };
    let begun = Store::default_root().and_then(Store::open_at).and_then(|store| {
        // without another machine nobody else takes the jobs: a disk that is too full is said now, and not after the wait of the run
        if mesh::verbs::member_names().is_empty() {
            disk_guard::admit(&store)?;
        }
        ci_run::start_file(&exe, &store, &root, file)
    });
    begun.map_or_else(|why| Started::Not(short(&why)), Started::Runs)
}

#[cfg(test)]
#[path = "workflows_view_test.rs"]
mod tests;
