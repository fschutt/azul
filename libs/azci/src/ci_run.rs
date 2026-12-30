//! `azci run [ci:push | ci:pr | FILE...] [--ref REF] [--parallel N] [--dry] [--json]`: the CI files that an event starts,
//! run as jobs.
//!
//! The plan comes from the files of the checkout (or of `--ref`) and from what `azci check` says of each job. A job that can run
//! in the WASM lane is started as `azci job FILE JOB`, a job of its own with its own code. Every job whose `needs` are done
//! starts at the same time, as many as there are free slots on the node. The jobs it waits for are real jobs of this run, so
//! what they upload is given to it. A job that reads what only GitHub has, needs a store tool that is not there or a machine of
//! another system is not run, and the summary says which and why. A step that publishes is left out, and the other steps of its job run.
//!
//! A job that is the same as one that passed on this node before (the same print: its workflow file, the files it reads, its tools
//! and the engine) is not started again: the summary says "unchanged since run CODE". `--no-cache` starts every job. A job that
//! publishes or deploys always runs. Each job line says what the caches gave it.
//!
//! The summary at the end has one line for each job: what became of it, the seconds, the job code and the reason. How a job and the run
//! end, and the exit code of each end, is said in `end.rs`.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fmt,
    fs::{self, File},
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    rc::Rc,
    time::{Duration, Instant},
};

use serde_json::{json, Value};

use crate::{
    approval::{Hosts, Loaded, Withheld},
    apt,
    azci_approve::{Files, Sent},
    azci_json::Who,
    branches::Stands,
    check, ci_files,
    ci_ref::{self, RunRef},
    ci_remote::{self, Away, Snapshot},
    event::Event,
    export::Unknown,
    expr::Tri,
    file_worker::Worker,
    ci_cache::{self, Memory},
    ci_handover, ci_pages, ci_secrets, own_lane,
    dircache::{Listing, Shelf},
    door_guest::{Feature, Has},
    end::{self, Basis, Cause, Judged, Left, Part, Silent, Standing, Verdict},
    job::{Code, Status, Store},
    job_run::{self, Act},
    own_size::Size,
    refusal::Refusal,
    runner, system,
    plan,
    process_id::{self, Note, Runs},
    rust_target::Checked,
    standing::KeptFor,
    terminal::plain,
    tool_version::{self, Ours, Program},
    verdict::{self, JobVerdict, Lane},
    workflow::{Job, Os, Workflow},
};

pub use crate::end::Final;

/// The most jobs of one run, and the most that start at one time.
const MOST_JOBS: usize = 5000;
const MOST_SLOTS: usize = 256;
/// The most of the report of a job that the driver reads, and of a file that holds a process id or a code.
const MOST_REPORT_BYTES: u64 = 16 * 1024 * 1024;
const MOST_CONTROL_BYTES: u64 = 64;
/// The log of a job is read by line: a line is kept up to this size, the last lines are kept, and so are the lines about caches.
const MOST_LINE_BYTES: u64 = 4096;
const LAST_LINES: usize = 64;
const MOST_CACHE_LINE_BYTES: usize = 16 * 1024 * 1024;
/// The most bytes that a question to another machine has for the approved lines of azci.json. The whole question may have 64 KB.
const MOST_SENT: usize = 40 << 10;
/// How long the driver sleeps when no job has changed its state.
const PAUSE: Duration = Duration::from_millis(500);

// ---------------------------------------------------------------------------------------------------------------
// what is decided before anything runs

/// What becomes of a job, from the files alone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fate {
    Run,
    /// The workflow leaves it out: its `if:` is false, or the one of a job that it needs.
    Skip(String),
    /// azci leaves it out, and GitHub would run it.
    LeaveOut(Cause, String),
    /// It cannot run on this machine, and what it needs.
    Block(String),
}

impl Fate {
    /// The end of a job that is not started; `None` for one that runs.
    fn end(&self) -> Option<Final> {
        match self {
            Fate::Run => None,
            Fate::Skip(why) => Some(Final::Skipped(why.clone())),
            Fate::LeaveOut(cause, why) => Some(Final::LeftOut(*cause, why.clone())),
            Fate::Block(why) => Some(Final::Blocked(why.clone())),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub file: PathBuf,
    /// The name in the file, and the id after the matrix.
    pub key: String,
    pub cell: String,
    /// The name of the job in the run: its id, with the file in front when two files of the run have a job of that id ([`tell_apart`]).
    pub id: String,
    /// The ids it waits for.
    pub needs: Vec<String>,
    /// Its `if:` names a status function: it runs although a job it needs did not pass.
    pub always: bool,
    pub fate: Fate,
    /// The store tools its programs come from.
    pub tools: Vec<String>,
    /// The name, version, state and patches of each of those tools, for the print.
    pub tool_marks: Vec<String>,
    /// The directory caches its steps use.
    pub caches: Vec<CacheUse>,
    /// It may be left out when it is unchanged: it does not publish or deploy.
    pub cacheable: bool,
    /// The files of the checkout the job reads.
    pub reads: ci_cache::Reads,
    /// The print of the job: the same print on a node means the same job. Set before the run starts.
    pub print: Option<String>,
    /// The secrets that its `env:` reads (`ci_secrets.rs`).
    pub secrets: Vec<String>,
    /// Why it runs on the machine that starts the run and on no other.
    pub stays: Option<String>,
    /// It deploys the pages of the workflow (`ci_pages.rs`).
    pub pages: Option<ci_pages::Deploy>,
    /// The targets of its cargo commands, and what the WASM lane makes of each.
    pub targets: Vec<Checked>,
}

/// One `actions/cache` step of a job, as planned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CacheUse {
    pub key: String,
    pub restore_keys: Vec<String>,
    pub paths: Vec<String>,
}

/// The files of the checkout that the steps of a job read: the whole tree when a step takes it all or runs a local action, the paths of
/// a `sparse-checkout` when every checkout step has them, and no file when the job takes no checkout.
fn reads_of(planned: Option<&job_run::Plan>) -> ci_cache::Reads {
    let Some(plan) = planned else { return ci_cache::Reads::Whole };
    let mut paths: Vec<String> = Vec::new();
    let mut checkouts = 0;
    for step in &plan.steps {
        match &step.act {
            Act::Checkout { sparse, .. } if sparse.is_empty() => return ci_cache::Reads::Whole,
            // the files of this checkout in a folder of their own
            Act::CheckoutOther(other) if other.local.is_some() => return ci_cache::Reads::Whole,
            Act::Checkout { sparse, .. } => {
                checkouts += 1;
                paths.extend(sparse.iter().cloned());
            }
            // an action can do the checkout itself
            Act::Opens(_) | Act::Foreign => return ci_cache::Reads::Whole,
            _ => {}
        }
    }
    if checkouts == 0 {
        ci_cache::Reads::NoFile
    } else {
        paths.sort();
        paths.dedup();
        ci_cache::Reads::Paths(paths)
    }
}

/// A job that publishes, deploys or releases is never left out for being unchanged.
fn names_a_publisher(job: &Job) -> bool {
    let name = format!("{} {}", job.id, job.key).to_ascii_lowercase();
    ["publish", "deploy", "release"].iter().any(|w| name.contains(w))
}

fn os_word(job: &Job) -> String {
    match job.platform.os {
        Os::Linux => "Linux".to_string(),
        Os::Mac => "macOS".to_string(),
        Os::Windows => "Windows".to_string(),
        Os::Unknown => format!("`{}`", job.runs_on),
    }
}

/// The first blocker of a verdict, with the step and the command, as one sentence.
pub fn first_blocker(verdict: &JobVerdict) -> String {
    match verdict.blockers.first() {
        Some(b) => {
            let step = b.step.map_or("the job".to_string(), |s| format!("step {}", s + 1));
            let more = verdict.blockers.len() + verdict.more - 1;
            let tail = if more > 0 { format!(" (and {more} more: azci check shows each)") } else { String::new() };
            format!("{step} `{}`: {}{tail}", b.what, b.why)
        }
        None => "no reason was given".to_string(),
    }
}

/// The reason of a job whose own `if:` leaves it out.
static NOT_FOR_THE_EVENT: &str = "its `if:` is false for this event";
/// Whether a step only sends something out and does not run here: it needs no tool, no secret and no host.
pub(crate) fn stays_out(act: &Act, listing: &Listing) -> bool {
    match act {
        Act::LeftOut(cause, _) => cause.sends(),
        // azci answers for GitHub: the step runs
        Act::Asks(.., gh) => !listing.answers(*gh),
        Act::Run { .. }
        | Act::Download { .. }
        | Act::Upload { .. }
        | Act::Cache { .. }
        | Act::Toolchain { .. }
        | Act::Checkout { .. }
        | Act::CheckoutOther(_)
        | Act::StandIn { .. }
        | Act::Skip(_)
        | Act::Own(..)
        | Act::NoRun(_)
        | Act::Fails(_)
        | Act::Opens(_)
        | Act::Restore { .. }
        | Act::SaveStep { .. }
        | Act::Foreign
        | Act::Action(_) => false,
    }
}

/// Takes the secrets that a run hands to its jobs out of the report of a check: where every job that asks for one reads it in a way that works here.
pub fn without_what_is_given(workflow: &Workflow, report: &mut check::Report, is_given: &dyn Fn(&str) -> bool) {
    report.demands.retain(|asked| {
        let jobs = || workflow.jobs.iter().filter(|job| job.key == asked.job);
        asked.kind != crate::ready::Ask::Secret || !is_given(&asked.what) || !jobs().all(|job| ci_secrets::read_by(job).contains(&asked.what))
    });
}

/// Takes what the steps that send something out ask for out of the report of a check: they do not run here, and the other steps of their job do.
/// The findings of a step stay when one cell of the matrix runs it.
pub fn without_what_stays_out(workflow: &Workflow, report: &mut check::Report, listing: &Listing) {
    let mut out: std::collections::BTreeMap<(String, usize), bool> = std::collections::BTreeMap::new();
    for job in &workflow.jobs {
        let Ok(plan) = job_run::plan_with(workflow, job, Unknown::Skip, listing) else { continue };
        for step in &plan.steps {
            if let Some(at) = step.raw {
                let all = out.entry((job.key.clone(), at)).or_insert(true);
                *all = *all && stays_out(&step.act, listing);
            }
        }
    }
    let stays = |job: &str, step: Option<usize>| step.is_some_and(|step| out.get(&(job.to_string(), step)) == Some(&true));
    report.findings.retain(|found| !stays(&found.job, found.step));
    report.demands.retain(|demand| !stays(&demand.job, demand.step));
    report.packages.retain(|package| !stays(&package.job, package.step));
}

/// What becomes of one job: left out, blocked, or run.
pub fn fate_of(workflow: &Workflow, job: &Job, verdict: Option<&JobVerdict>, listing: &Listing) -> Fate {
    fate_on(Os::Linux, workflow, job, verdict, listing)
}

/// The same for a machine with the system `here`.
pub fn fate_on(here: Os, workflow: &Workflow, job: &Job, verdict: Option<&JobVerdict>, listing: &Listing) -> Fate {
    if matches!(job.condition, Tri::False) {
        return Fate::Skip(NOT_FOR_THE_EVENT.to_string());
    }
    if job.condition == Tri::Unknown {
        // a job that is meant for one branch does not run for a commit whose branch nobody named
        if let Some(name) = job.asks.iter().find(|name| ci_ref::about(name) && workflow.facts.get(name).is_unknown()) {
            let says = match name.to_ascii_lowercase().as_str() {
                "github.ref" | "github.ref_name" | "github.ref_type" | "github.event.ref" => ": --as refs/heads/NAME says it",
                "github.base_ref" | "github.head_ref" | "github.event.pull_request.base.ref" | "github.event.pull_request.head.ref" => ": --as refs/pull/NUMBER/merge --base BRANCH --head BRANCH says it",
                _ => "",
            };
            return Fate::Block(format!("its `if:` asks for {name}, and that is not known for this commit{says}"));
        }
        if let Some(name) = job.asks_of_ref.first() {
            return Fate::Block(format!("its `if:` asks for {name}, which follows from the branch or tag, and that is not known before the run"));
        }
    }
    if let Some(file) = &job.reusable {
        // a call that was read is replaced by the jobs of the called file: a call that is left here is unread
        let prefix = format!("{}: ", job.id);
        let cause = workflow.diagnostics.iter().find_map(|d| d.strip_prefix(prefix.as_str())).unwrap_or("that file is not read");
        return Fate::Block(format!("it calls {file}, whose jobs are not in this run: {cause}"));
    }
    if let Err(why) = job_run::plan_with(workflow, job, Unknown::Skip, listing) {
        return Fate::Block(why);
    }
    if job.platform.os != here {
        return Fate::Block(format!("it runs on {}: that needs a node of that system", os_word(job)));
    }
    match verdict {
        Some(v) if v.lane == Lane::Wasm => Fate::Run,
        Some(v) if v.lane == Lane::GitHubOnly => Fate::LeaveOut(Cause::OnlyOnGitHub, format!("{}: {}", v.lane.phrase(), first_blocker(v))),
        Some(v) => Fate::Block(format!("{}: {}", v.lane.phrase(), first_blocker(v))),
        None => Fate::Run,
    }
}

/// Whether the step takes files that can be others the next time although nothing here has changed: a branch of another repository, or a
/// `ref` that is not known here.
fn moves(act: &Act) -> bool {
    match act {
        Act::CheckoutOther(other) => other.local.is_none() && !other.is_one_commit(),
        Act::Checkout { unknown, .. } => unknown.is_some(),
        // a tag of an action moves, also that of an action inside of it, and what an action asks a server is another answer each time
        Act::Foreign => true,
        _ => false,
    }
}

/// Whether a job reads the event of its run (the title of a pull request, the message of the commit): the print of the job does not know it.
fn reads_the_event(job: &Job, planned: Option<&job_run::Plan>) -> bool {
    let speaks = |text: &str| {
        let text = text.to_ascii_lowercase();
        let named = text.match_indices("github.event").any(|(at, word)| {
            let rest = &text[at + word.len()..];
            !rest.starts_with("_name") && !rest.starts_with(".inputs") && !rest.starts_with(".ref ")
        });
        named || ["github_event_path", "tojson(github)", "github['event", "github[\"event"].iter().any(|word| text.contains(word))
    };
    let steps = planned.iter().flat_map(|plan| &plan.steps).filter_map(|step| step.source.as_ref()).map(|step| serde_yaml::to_string(&step.raw.step).unwrap_or_default());
    let flags = job.image.iter().flat_map(|image| image.flags.iter().chain([&image.name]));
    steps.chain(job.env_open.values().cloned()).chain(job.outputs.iter().map(|(_, text)| text.clone())).chain([job.condition_text.clone()]).chain(flags.cloned()).any(|text| speaks(&text))
}

/// An id is unique in its file only. Where two files of a run have a job of one id, each gets its file in front (`ci.yml/build`): the folder of
/// the artifacts, the log and the jobs that wait go by the name of the job in the run. A job waits for jobs of its own file, whatever
/// the others are called.
pub fn tell_apart(entries: &mut [Entry]) {
    let mut files_of: std::collections::HashMap<String, BTreeSet<PathBuf>> = std::collections::HashMap::new();
    let mut paths_of: std::collections::HashMap<std::ffi::OsString, BTreeSet<PathBuf>> = std::collections::HashMap::new();
    for entry in entries.iter() {
        files_of.entry(entry.id.clone()).or_default().insert(entry.file.clone());
        paths_of.entry(entry.file.file_name().unwrap_or_default().to_os_string()).or_default().insert(entry.file.clone());
    }
    for entry in entries.iter_mut() {
        let name = entry.file.file_name().unwrap_or_default();
        // two files of one name in two folders: the whole path
        let file = if paths_of.get(name).is_some_and(|paths| paths.len() > 1) { entry.file.display().to_string() } else { name.to_string_lossy().into_owned() };
        let in_run = |id: &str| match files_of.get(id) {
            Some(files) if files.len() == 1 && files.contains(&entry.file) => id.to_string(),
            // a job of another file only: the one that is waited for is not in this run
            _ => format!("{file}/{id}"),
        };
        let (id, needs) = (in_run(&entry.id), entry.needs.iter().map(|need| in_run(need)).collect());
        (entry.id, entry.needs) = (id, needs);
    }
}

/// The entries of one file of the plan.
pub fn entries_of(file: &Path, workflow: &Workflow, report: &check::Report, verdicts: &verdict::Verdicts, catalogue: &crate::catalogue::Catalogue, listing: &Listing) -> Vec<Entry> {
    workflow
        .jobs
        .iter()
        .map(|job| {
            let verdict = verdicts.jobs.iter().find(|v| v.job == job.key);
            let tools: BTreeSet<String> = check::tools_of_cell(report, catalogue, &job.id).into_keys().collect();
            let tool_marks: BTreeSet<String> = tools
                .iter()
                .filter_map(|name| catalogue.get(name))
                .map(|tool| format!("{} {} {:?} {}", tool.name, tool.version, tool.state, tool.patches.join("|")))
                .collect();
            let planned = job_run::plan_with(workflow, job, Unknown::Skip, listing).ok();
            let caches: Vec<CacheUse> = planned
                .iter()
                .flat_map(|p| &p.steps)
                .filter_map(|s| match &s.act {
                    Act::Cache { key, restore_keys, paths, restore: true, .. } => Some(CacheUse { key: key.clone(), restore_keys: restore_keys.clone(), paths: paths.clone() }),
                    _ => None,
                })
                .collect();
            let cacheable = job.reusable.is_none()
                && !names_a_publisher(job)
                && !reads_the_event(job, planned.as_ref())
                && planned.as_ref().is_some_and(|p| !p.steps.iter().any(|s| matches!(s.act, Act::LeftOut(..) | Act::Asks(..)) || moves(&s.act)));
            Entry {
                file: file.to_path_buf(),
                key: job.key.clone(),
                cell: job.id.clone(),
                id: job.id.clone(),
                needs: job.needs.clone(),
                always: job.status_check,
                fate: fate_of(workflow, job, verdict.map(|verdict| verdict.of_cell(&job.id)), listing),
                stays: job_run::stays_with_the_repository(workflow, job, planned.as_ref(), &tools, listing.scripts()),
                tools: tools.into_iter().collect(),
                tool_marks: tool_marks.into_iter().collect(),
                caches,
                cacheable,
                reads: reads_of(planned.as_ref()),
                print: None,
                secrets: ci_secrets::read_by(job).into_iter().collect(),
                pages: ci_pages::deploy_of(workflow, job),
                targets: verdict.map(|verdict| verdict.targets.clone()).unwrap_or_default(),
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------------------------
// the driver: every job whose needs are done starts at once, up to the free slots

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Done {
    pub end: Final,
    /// What a job passed without, as azci.json says.
    pub without: Vec<Left>,
    /// What the end rests on besides the steps that ran.
    pub basis: Basis,
    pub seconds: u64,
    /// The code of the job that ran it.
    pub job: Option<Code>,
    pub node: String,
    /// What else is worth a word (a second try, where the pages are).
    pub note: String,
    /// What the caches gave the job: tools, compiled modules, directory caches.
    pub cache: String,
    /// The folder of what the job uploaded.
    pub art: Option<PathBuf>,
}

impl Done {
    pub fn without_running(end: Final) -> Done {
        Done { end, without: Vec::new(), basis: Basis::default(), seconds: 0, job: None, node: String::new(), note: String::new(), cache: String::new(), art: None }
    }

    /// Whether the job left the deploy of the pages to the end of the run ([`ci_pages::publish`]): until then the old ones are on their host.
    pub fn has_pages_ahead(&self) -> bool {
        self.end.left_with(&self.without).iter().any(|left| left.cause == Cause::DeploysPages)
    }

    /// Judges the job again with another list of what it left out.
    pub fn judge_again(&mut self, change: impl FnOnce(&mut Vec<Left>)) {
        let (end, without) = (std::mem::replace(&mut self.end, Final::Passed), std::mem::take(&mut self.without));
        (self.end, self.without) = end.judged_again(without, change);
    }
}

/// What the node had to do with the end of a job that has no result of its own. Only a job that never began goes to a machine again: every other one waits for
/// a person who starts it again.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Fault {
    /// The job never began there (the node is full, its disk is low): it goes to a node again, and that does not count as a try.
    TurnedAway(String),
    /// The job began there, and its end cannot be used: the node lost it, stopped it, or gave an answer that does not hold.
    Lost(String),
    /// The job began there or may have begun, and the node has not answered for a while.
    StoppedAnswering(Silent),
}

impl Fault {
    pub fn text(&self) -> String {
        match self {
            Fault::TurnedAway(why) | Fault::Lost(why) => why.clone(),
            Fault::StoppedAnswering(silent) => silent.text(),
        }
    }
}

/// A job that has been started.
pub trait Running {
    /// `Some` once it has ended.
    fn poll(&mut self) -> Option<Done>;
    /// After `poll` gave an end: `Some` when the end says nothing about the job, because the node turned it away or lost it.
    fn fault(&self) -> Option<Fault> {
        None
    }
}

/// Why a machine of a run never takes one of its jobs.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum NotHere {
    /// Its settings, or what it is, do not allow the job.
    Refused(Refusal),
    /// It has the name that means this machine.
    Name,
    /// Its azci is of another version.
    OtherAzci,
    /// Its engine is another one.
    OtherEngine { theirs: String, mine: String },
    /// The job needs the machine that started the run.
    Stays(String),
    /// git does not track the workflow of the job, so the file does not go to another machine.
    NotTracked(String),
    /// The stores of the secrets gave none for it.
    NoSecrets(String),
}

impl fmt::Display for NotHere {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotHere::Refused(refusal) => refusal.fmt(f),
            NotHere::Name => write!(f, "its name is the word for this machine: it has to join under another name"),
            NotHere::OtherAzci => write!(f, "its azci takes no jobs of a workflow run (another version: azci update)"),
            NotHere::OtherEngine { theirs, mine } => write!(f, "it runs {theirs:?} and this machine {mine:?}"),
            NotHere::Stays(why) => f.write_str(why),
            NotHere::NotTracked(file) => write!(f, "{file} is not a file that git tracks here, so it does not go to another machine"),
            NotHere::NoSecrets(why) => f.write_str(why),
        }
    }
}

impl NotHere {
    pub fn to_json(&self) -> serde_json::Value {
        use serde_json::json;
        match self {
            NotHere::Refused(refusal) => json!({"not": "refused", "refusal": refusal.to_json()}),
            NotHere::Name => json!({"not": "name"}),
            NotHere::OtherAzci => json!({"not": "other-azci"}),
            NotHere::OtherEngine { theirs, mine } => json!({"not": "other-engine", "theirs": theirs, "mine": mine}),
            NotHere::Stays(why) => json!({"not": "stays", "detail": why}),
            NotHere::NotTracked(file) => json!({"not": "not-tracked", "detail": file}),
            NotHere::NoSecrets(why) => json!({"not": "no-secrets", "detail": why}),
        }
    }
}

impl From<Refusal> for NotHere {
    fn from(refusal: Refusal) -> NotHere {
        NotHere::Refused(refusal)
    }
}

/// Something that starts jobs: the way to one node.
pub trait Launcher {
    /// `needed`: the ids of the jobs it waited for, all passed.
    fn start(&mut self, entry: &Entry, needed: &[String]) -> Result<Box<dyn Running>, String>;
    /// Whether the node can ever run this job, or why it cannot.
    fn takes(&self, _entry: &Entry) -> Result<(), NotHere> {
        Ok(())
    }
    /// Whether the node takes a job now, or why it does not (it does not answer, its disk is low).
    fn open(&mut self) -> Result<(), String> {
        Ok(())
    }
    /// What the node is, and as its pressure how busy it is with work of others: what the scheduler chooses by.
    fn report(&self) -> plan::NodeReport;
}

/// A node of the run and how many jobs it takes at once.
pub struct Node<'a> {
    pub name: String,
    pub slots: usize,
    pub launcher: &'a mut dyn Launcher,
}

enum State {
    Waiting,
    Running(usize, Box<dyn Running>),
    Done(Done),
}

enum Wait {
    Ready,
    Pending,
    /// It does not start, and this is its end.
    Never(Final),
}

fn wait_of(entries: &[Entry], state: &[State], at: usize) -> Wait {
    let entry = &entries[at];
    let mut pending = false;
    for need in &entry.needs {
        let Some(index) = entries.iter().position(|e| e.id == *need) else {
            // nothing is known of that job, so the run is not green
            return Wait::Never(Final::Blocked(format!("it needs {need}, which is not in this run")));
        };
        match &state[index] {
            // on GitHub the pages are there by now, so also a job that always runs would look at the old ones and call them good
            State::Done(done) if done.has_pages_ahead() => return Wait::Never(Final::LeftOut(Cause::NeedsLeftOut, format!("it needs {need}, whose pages are not deployed while jobs run"))),
            State::Done(done) if entry.always || done.end.starts_the_next() => {}
            State::Done(done) => return Wait::Never(done.end.of_the_next(format!("it needs {need}, which {}", done.end.past()))),
            State::Waiting | State::Running(..) => pending = true,
        }
    }
    if pending {
        Wait::Pending
    } else {
        Wait::Ready
    }
}

/// How long a job that is ready waits while every node that could take it is closed, before the run says that it could not run.
pub const PATIENCE: Duration = Duration::from_secs(600);
/// How long a node that turned a job away is left alone.
pub const REST: Duration = Duration::from_secs(10);
/// How often one job may be turned away.
const MOST_TURNS: u32 = 60;

/// The limits of [`drive_patient`].
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub patience: Duration,
    pub rest: Duration,
    /// The most jobs of the run at one time, on all nodes together.
    pub at_once: usize,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { patience: PATIENCE, rest: REST, at_once: usize::MAX }
    }
}

/// Runs the plan. The scheduler (`plan::best`) picks the node for a job among those that have a free slot; `knows` says how well a node knows the job.
/// `memory` is asked first for a job with a print (when `use_memory`): one that passed unchanged is not started, and one that
/// that passes is remembered. `pause` is called when no job has changed its state. The answers are in the order of `entries`.
#[cfg(test)]
pub fn drive(entries: &[Entry], nodes: &mut [Node], knows: &dyn Fn(&Entry, &str) -> u8, memory: &dyn Memory, use_memory: bool, pause: &mut dyn FnMut()) -> Vec<Done> {
    drive_with(entries, nodes, knows, memory, use_memory, &mut |_| pause())
}

/// [`drive`] whose `pause` is told how many jobs run: the research scheduler sizes the host's pool by it (`[sched] on`).
#[cfg(test)]
pub fn drive_with(entries: &[Entry], nodes: &mut [Node], knows: &dyn Fn(&Entry, &str) -> u8, memory: &dyn Memory, use_memory: bool, pause: &mut dyn FnMut(usize)) -> Vec<Done> {
    drive_patient(entries, nodes, knows, memory, use_memory, Limits::default(), pause)
}

/// How many jobs wait in a chain behind each job: the job with the longest chain starts first, so that the end of the run does not
/// wait for it. Jobs in a ring stop at the number of jobs.
pub fn chains(entries: &[Entry]) -> Vec<usize> {
    let place: std::collections::HashMap<&str, usize> = entries.iter().enumerate().map(|(at, e)| (e.id.as_str(), at)).collect();
    let mut behind = vec![0usize; entries.len()];
    for _ in 0..entries.len() {
        let mut moved = false;
        for at in 0..entries.len() {
            let mine = behind[at] + 1;
            for need in &entries[at].needs {
                if let Some(before) = place.get(need.as_str()).copied().filter(|before| *before != at) {
                    if behind[before] < mine && mine <= entries.len() {
                        behind[before] = mine;
                        moved = true;
                    }
                }
            }
        }
        if !moved {
            break;
        }
    }
    behind
}

/// The node for the scheduler, with the `used` places that jobs of this run have there.
fn report_of(node: &Node, used: usize, knows: u8) -> plan::NodeReport {
    let mut report = node.launcher.report();
    report.name.clone_from(&node.name);
    report.press(0.0, used, node.slots);
    report.knows = knows;
    // whether it takes the job, and now, was asked before
    report.state = plan::State::Open;
    report
}

/// What happened to a job before the try that counts.
#[derive(Default)]
struct Tries {
    /// How often a node turned it away.
    turns: u32,
    /// The memory was asked for it.
    asked: bool,
    /// Since when it is ready and every node that could take it is closed.
    closed_since: Option<Instant>,
}

/// [`drive_with`] with its limits named: the wait for a node that opens, the wait before a node that turned a job away is asked again,
/// and the jobs at one time.
///
/// Every job ends in exactly one [`Done`], and the only way to `Passed` is a `Running` that says so without a fault. A job that a node turned
/// away goes to a node again. A job that began, or may have begun, never starts a second time by itself: a person starts it again.
pub fn drive_patient(
    entries: &[Entry],
    nodes: &mut [Node],
    knows: &dyn Fn(&Entry, &str) -> u8,
    memory: &dyn Memory,
    use_memory: bool,
    Limits { patience, rest, at_once }: Limits,
    pause: &mut dyn FnMut(usize),
) -> Vec<Done> {
    let mut state: Vec<State> = entries
        .iter()
        .map(|entry| entry.fate.end().map_or(State::Waiting, |end| State::Done(Done::without_running(end))))
        .collect();
    let mut tries: Vec<Tries> = entries.iter().map(|_| Tries::default()).collect();
    let behind = chains(entries);
    let mut order: Vec<usize> = (0..entries.len()).collect();
    order.sort_by_key(|at| (std::cmp::Reverse(behind[*at]), *at));
    let mut used = vec![0usize; nodes.len()];
    let mut resting: Vec<Option<(Instant, String)>> = nodes.iter().map(|_| None).collect();
    loop {
        let mut moved = false;
        for at in 0..state.len() {
            let ended = match &mut state[at] {
                State::Running(node, run) => run.poll().map(|done| (*node, done, run.fault())),
                _ => None,
            };
            let Some((node, mut done, fault)) = ended else { continue };
            moved = true;
            used[node] = used[node].saturating_sub(1);
            let name = nodes[node].name.clone();
            done.node = name.clone();
            state[at] = match fault {
                None => {
                    // what GitHub or a host answered can be another thing the next time
                    if use_memory && done.end.may_be_remembered() && done.without.is_empty() && !done.basis.asked {
                        memory.remember(&name, &entries[at], &done);
                    }
                    State::Done(done)
                }
                Some(Fault::TurnedAway(why)) => {
                    resting[node] = Some((Instant::now() + rest, why.clone()));
                    tries[at].turns += 1;
                    if tries[at].turns > MOST_TURNS {
                        done.end = Final::Blocked(format!("no machine took it: {name}: {why}"));
                        State::Done(done)
                    } else {
                        State::Waiting
                    }
                }
                Some(Fault::Lost(why)) => {
                    done.end = Final::Lost(format!("{name}: {why}. The job had begun there and is not started again by itself"));
                    State::Done(done)
                }
                Some(Fault::StoppedAnswering(silent)) => {
                    done.end = Final::StoppedAnswering(silent);
                    State::Done(done)
                }
            };
        }
        // a job is ready, and no node that could take it is open
        let mut closed = false;
        for &at in &order {
            if !matches!(state[at], State::Waiting) {
                continue;
            }
            match wait_of(entries, &state, at) {
                Wait::Pending => continue,
                Wait::Never(end) => {
                    state[at] = State::Done(Done::without_running(end));
                    moved = true;
                    continue;
                }
                Wait::Ready => {}
            }
            // a job that is the same as one that passed needs no slot and is not started
            if use_memory && entries[at].print.is_some() && !tries[at].asked {
                tries[at].asked = true;
                let taken = nodes.iter().find_map(|n| memory.recall(&n.name, &entries[at]).map(|r| (n.name.clone(), r)));
                if let Some((name, recalled)) = taken {
                    if memory.adopt(&entries[at], &recalled).is_ok() {
                        let mut done = Done::without_running(Final::Unchanged(recalled.run));
                        done.node = name;
                        done.job = recalled.job;
                        done.art = recalled.art;
                        done.basis = recalled.basis;
                        done.seconds = recalled.seconds;
                        state[at] = State::Done(done);
                        moved = true;
                        continue;
                    }
                }
            }
            let (mut able, mut refused) = (Vec::new(), Vec::new());
            for (k, node) in nodes.iter().enumerate() {
                match node.launcher.takes(&entries[at]) {
                    Ok(()) => able.push(k),
                    Err(why) => refused.push(format!("{}: {why}", node.name)),
                }
            }
            if able.is_empty() {
                state[at] = State::Done(Done::without_running(Final::Blocked(format!("no machine takes it: {}", refused.join("; ")))));
                moved = true;
                continue;
            }
            if used.iter().sum::<usize>() >= at_once.max(1) {
                break;
            }
            let (mut free, mut shut) = (Vec::new(), Vec::new());
            let with_room: Vec<usize> = able.iter().copied().filter(|k| used[*k] < nodes[*k].slots).collect();
            for k in with_room {
                if resting[k].as_ref().is_some_and(|(until, _)| Instant::now() >= *until) {
                    resting[k] = None;
                }
                match resting[k].as_ref().map_or_else(|| nodes[k].launcher.open(), |(_, why)| Err(why.clone())) {
                    Ok(()) => free.push(k),
                    Err(why) => shut.push(format!("{}: {why}", nodes[k].name)),
                }
            }
            if free.is_empty() {
                // a node that is full with jobs of this run has room later; nodes that are all closed may stay so
                if able.iter().any(|k| used[*k] > 0) {
                    tries[at].closed_since = None;
                    continue;
                }
                let since = *tries[at].closed_since.get_or_insert_with(|| {
                    eprintln!("AzCI: {}", plain(&format!("{} waits for a machine, at most {}: {}", entries[at].id, clock(patience.as_secs()), shut.join("; "))));
                    Instant::now()
                });
                if since.elapsed() < patience {
                    closed = true;
                    continue;
                }
                let why = format!("no machine took a job for {}: {}", clock(patience.as_secs()), shut.join("; "));
                state[at] = State::Done(Done::without_running(Final::Blocked(why)));
                moved = true;
                continue;
            }
            tries[at].closed_since = None;
            let reports: Vec<plan::NodeReport> = free.iter().map(|k| report_of(&nodes[*k], used[*k], knows(&entries[at], &nodes[*k].name))).collect();
            let node = match plan::best(&plan::PlanJob::plain(&entries[at].id), &reports) {
                Ok((one, _)) => free[one],
                Err(why) => {
                    state[at] = State::Done(Done::without_running(Final::Blocked(format!("no machine takes it: {}", why.join("; ")))));
                    moved = true;
                    continue;
                }
            };
            let needed: Vec<String> = entries[at].needs.clone();
            match nodes[node].launcher.start(&entries[at], &needed) {
                Ok(run) => {
                    used[node] += 1;
                    state[at] = State::Running(node, run);
                }
                Err(why) => {
                    let mut done = Done::without_running(Final::Blocked(format!("it did not start: {why}")));
                    done.node = nodes[node].name.clone();
                    state[at] = State::Done(done);
                }
            }
            moved = true;
        }
        if state.iter().all(|s| matches!(s, State::Done(_))) {
            break;
        }
        if !moved {
            // jobs that wait for each other, and none that runs, never end
            if !closed && !state.iter().any(|s| matches!(s, State::Running(..))) {
                for s in state.iter_mut().filter(|s| matches!(s, State::Waiting)) {
                    *s = State::Done(Done::without_running(Final::Blocked("the jobs wait for each other in a ring".to_string())));
                }
                break;
            }
            pause(used.iter().sum());
        }
    }
    state
        .into_iter()
        .map(|s| match s {
            State::Done(done) => done,
            State::Waiting | State::Running(..) => Done::without_running(Final::Blocked("it did not end".to_string())),
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------------------------
// what is said

/// `41 s`, `3 m 05 s`.
pub fn clock(seconds: u64) -> String {
    if seconds < 100 {
        format!("{seconds} s")
    } else {
        format!("{} m {:02} s", seconds / 60, seconds % 60)
    }
}

/// How many jobs ended in each way: `3 passed, 0 unchanged, 1 failed, 0 skipped, 0 blocked`, and every other end that is there.
fn counts(ends: &[Standing]) -> String {
    let always = [Standing::Passed, Standing::Unchanged, Standing::Failed, Standing::Skipped, Standing::Blocked];
    let others = Standing::ALL.into_iter().filter(|one| !always.contains(one) && ends.contains(one));
    let told = |one: Standing| format!("{} {}", ends.iter().filter(|end| **end == one).count(), one.word());
    always.into_iter().chain(others).map(told).collect::<Vec<_>>().join(", ")
}

/// The text of the summary: one line for each job, then the counts.
pub fn summary(run: Code, event: &str, entries: &[Entry], done: &[Done], slots: usize, wall_s: u64) -> String {
    let width = entries.iter().map(|e| e.id.chars().count()).max().unwrap_or(4).min(48);
    let mut lines = vec![format!("run {run}: {} jobs for {event}, {slots} at a time", entries.len())];
    for (entry, done) in entries.iter().zip(done) {
        let node = if done.node.is_empty() { String::new() } else { format!(" on {}", done.node) };
        let cache = if done.cache.is_empty() { String::new() } else { format!("[{}]", done.cache) };
        let log = done.job.map_or(String::new(), |n| format!("(azci logs {n})"));
        let targets = entry.targets.iter().filter_map(Checked::text).collect::<Vec<_>>().join("; ");
        let without = if done.without.is_empty() { String::new() } else { format!("passed without: {}", end::told(&done.without)) };
        let parts = match &done.end {
            Final::Passed => vec![format!("{}{node}", done.job.map_or(String::new(), |n| format!("job {n}"))), done.basis.text(), without, targets, done.note.clone(), cache],
            Final::Unchanged(since) => vec![format!("unchanged since run {since}{node}"), done.basis.text(), targets],
            Final::Partly(_) => vec![done.end.reason(), log, done.basis.text(), targets, done.note.clone(), cache],
            Final::Failed(why) | Final::TimedOut(why) | Final::Lost(why) | Final::Blocked(why) => vec![why.clone(), log, done.note.clone(), cache],
            Final::StoppedAnswering(_) => vec![done.end.reason(), log, done.note.clone(), cache],
            Final::Cancelled => vec![log],
            Final::Skipped(why) | Final::LeftOut(_, why) => vec![why.clone()],
        };
        let detail = parts.iter().map(|part| part.trim()).filter(|part| !part.is_empty()).collect::<Vec<_>>().join("  ");
        let time = if matches!(done.end, Final::Unchanged(_)) || (done.job.is_none() && done.seconds == 0) { "-".to_string() } else { clock(done.seconds) };
        lines.push(format!("  {:<width$}  {:<9}  {:>8}  {}", entry.id, done.end.word(), time, detail));
    }
    lines.push(format!("{} in {}", counts(&done.iter().map(|one| one.end.standing()).collect::<Vec<_>>()), clock(wall_s)));
    plain(&lines.join("\n"))
}

/// How the run ended, out of its jobs and of what is no job of it (`own`): a workflow that nobody knows of whether it had to run, a file that was
/// asked for and is not there, the word of the one who cancelled it.
pub fn verdict_of(entries: &[Entry], done: &[Done], own: impl IntoIterator<Item = Part>) -> Verdict {
    end::judge(entries.iter().zip(done).flat_map(|(entry, done)| done.end.parts(&entry.id, &done.without)).chain(own))
}

/// The summary of the run for a program. `left`: what was left out of the run and is no job of it; `missing`: the files that were asked for and are
/// not there.
#[allow(clippy::too_many_arguments)]
pub fn summary_json(run: Code, event: &str, entries: &[Entry], done: &[Done], verdict: &Verdict, left: &[Left], missing: &[String], wall_s: u64) -> Value {
    let jobs: Vec<Value> = entries
        .iter()
        .zip(done)
        .map(|(e, d)| {
            let mut row = json!({
                "id": e.id, "key": e.key, "file": e.file.display().to_string(),
                "seconds": d.seconds, "job": d.job.map(|c| c.to_string()), "node": d.node, "note": d.note, "cache": d.cache,
                "rust_targets": e.targets.iter().map(Checked::json).collect::<Vec<_>>(),
            });
            d.end.put_into(&mut row, &d.without);
            d.basis.put_into(&mut row);
            row
        })
        .collect();
    json!({
        "v": SUMMARY,
        "run": run.to_string(),
        "event": event,
        "state": verdict.word(),
        "exit": verdict.exit_code(),
        "left_out": end::left_to_json(left),
        "missing": missing,
        "seconds": wall_s,
        "jobs": jobs,
    })
}

/// The version of the summary of a run.
const SUMMARY: u64 = 2;

/// A job as the others wait for it.
pub struct Waits<'a> {
    pub id: &'a str,
    pub needs: &'a [String],
    pub always: bool,
}

/// What becomes of each job once the jobs it needs are counted: a job goes the way of the first one that it needs and that does not run.
pub fn effective(entries: &[Entry]) -> Vec<Fate> {
    let waits: Vec<Waits<'_>> = entries.iter().map(|e| Waits { id: &e.id, needs: &e.needs, always: e.always }).collect();
    settled(&waits, entries.iter().map(|e| e.fate.clone()).collect())
}

/// [`effective`] for the jobs `waits`, whose fates alone are `fates`.
pub fn settled(waits: &[Waits<'_>], mut fates: Vec<Fate>) -> Vec<Fate> {
    let mut places: BTreeMap<&str, usize> = BTreeMap::new();
    for (at, job) in waits.iter().enumerate() {
        places.entry(job.id).or_insert(at);
    }
    loop {
        let mut changed = false;
        for (at, job) in waits.iter().enumerate() {
            if fates[at] != Fate::Run {
                continue;
            }
            for need in job.needs {
                let broken = match places.get(need.as_str()).map(|i| &fates[*i]) {
                    None => Some(Fate::Block(format!("it needs {need}, which is not in this run"))),
                    Some(Fate::Run) => None,
                    Some(Fate::Skip(_) | Fate::LeaveOut(..) | Fate::Block(_)) if job.always => None,
                    Some(Fate::Skip(_)) => Some(Fate::Skip(format!("it needs {need}, which was skipped"))),
                    Some(Fate::LeaveOut(..)) => Some(Fate::LeaveOut(Cause::NeedsLeftOut, format!("it needs {need}, which was left out"))),
                    Some(Fate::Block(_)) => Some(Fate::Block(format!("it needs {need}, which could not run"))),
                };
                if let Some(fate) = broken {
                    fates[at] = fate;
                    changed = true;
                    break;
                }
            }
        }
        if !changed {
            return fates;
        }
    }
}

/// One job of a group that starts together, as the plan places it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DryJob {
    pub id: String,
    pub node: String,
    pub slot: usize,
    /// What the directory caches would find: `dir cache hit`, `no directory cache`, ...
    pub cache: String,
    /// The job is never left out as unchanged (it publishes or deploys).
    pub always_runs: bool,
}

/// One line of the plan, in the order it is said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DryStep {
    /// The same job passed on a node: it is not started and takes no slot.
    Unchanged { id: String, since: String },
    /// The jobs that start together.
    Start { number: usize, jobs: Vec<DryJob> },
    /// The jobs that are left wait for each other.
    Ring,
    Skipped { id: String, why: String },
    LeftOut { id: String, cause: Cause, why: String },
    Blocked { id: String, why: String },
}

/// The plan as it would run: the jobs that start together, in groups of the free slots, with the node and the slot of each and what
/// the caches are expected to give; and what is left out. `use_memory` is false with `--no-cache`.
pub fn dry_plan(entries: &[Entry], slots: usize, nodes: &[&str], memory: &dyn Memory, use_memory: bool) -> Vec<DryStep> {
    let fates = effective(entries);
    let mut steps = Vec::new();
    let mut placed: BTreeSet<&str> = BTreeSet::new();
    let mut waiting: Vec<&Entry> = entries.iter().zip(&fates).filter(|(_, f)| **f == Fate::Run).map(|(e, _)| e).collect();
    let mut number = 0;
    while !waiting.is_empty() {
        let is_done = |need: &str| placed.contains(need) || entries.iter().zip(&fates).any(|(e, f)| e.id == need && *f != Fate::Run);
        let ready: Vec<&Entry> = waiting.iter().copied().filter(|e| e.needs.iter().all(|n| is_done(n))).collect();
        if ready.is_empty() {
            steps.push(DryStep::Ring);
            break;
        }
        // a job that is unchanged is not started: it takes no slot
        let (same, to_run): (Vec<&Entry>, Vec<&Entry>) =
            ready.iter().copied().partition(|e| use_memory && e.print.is_some() && nodes.iter().any(|n| memory.recall(n, e).is_some()));
        for e in &same {
            let since = nodes.iter().find_map(|n| memory.recall(n, e)).map(|r| r.run.to_string()).unwrap_or_default();
            steps.push(DryStep::Unchanged { id: e.id.clone(), since });
        }
        for group in to_run.chunks(slots.max(1)) {
            number += 1;
            let jobs = group
                .iter()
                .enumerate()
                .map(|(slot, e)| {
                    let best = nodes.iter().rev().max_by_key(|node| ci_cache::knows(memory, e, node));
                    let node = best.copied().unwrap_or("here");
                    let cache = ci_cache::hits_word(&memory.dir_hits(node, e));
                    DryJob {
                        id: e.id.clone(),
                        node: node.to_string(),
                        slot: slot + 1,
                        cache: if cache.is_empty() { "no directory cache".to_string() } else { cache },
                        always_runs: !e.cacheable,
                    }
                })
                .collect();
            steps.push(DryStep::Start { number, jobs });
        }
        for e in &ready {
            placed.insert(e.id.as_str());
        }
        waiting.retain(|e| !placed.contains(e.id.as_str()));
    }
    for (entry, fate) in entries.iter().zip(&fates) {
        let id = entry.id.clone();
        match fate {
            Fate::Skip(why) => steps.push(DryStep::Skipped { id, why: why.clone() }),
            Fate::LeaveOut(cause, why) => steps.push(DryStep::LeftOut { id, cause: *cause, why: why.clone() }),
            Fate::Block(why) => steps.push(DryStep::Blocked { id, why: why.clone() }),
            Fate::Run => {}
        }
    }
    steps
}

/// The plan as text.
pub fn dry_text(event: &str, entries: &[Entry], slots: usize, nodes: &[&str], memory: &dyn Memory, use_memory: bool) -> String {
    let mut lines = vec![format!("{} jobs for {event}; {slots} at a time on {}", entries.len(), nodes.join(", "))];
    for step in dry_plan(entries, slots, nodes, memory, use_memory) {
        lines.push(match step {
            DryStep::Unchanged { id, since } => format!("  unchanged  {id}: since run {since}, not started"),
            DryStep::Start { number, jobs } => {
                let parts: Vec<String> = jobs
                    .iter()
                    .map(|j| {
                        let always = if j.always_runs { ", never left out as unchanged" } else { "" };
                        format!("{} (node {}, slot {}, {}{always})", j.id, j.node, j.slot, j.cache)
                    })
                    .collect();
                format!("  start {number}: {}", parts.join(", "))
            }
            DryStep::Ring => "  the remaining jobs wait for each other in a ring".to_string(),
            DryStep::Skipped { id, why } => format!("  skipped  {id}: {why}"),
            DryStep::LeftOut { id, why, .. } => format!("  left out  {id}: {why}"),
            DryStep::Blocked { id, why } => format!("  blocked  {id}: {why}"),
        });
    }
    plain(&lines.join("\n"))
}

/// The plan as JSON, the same lines as [`dry_text`] in the same order.
pub fn dry_json(event: &str, entries: &[Entry], slots: usize, nodes: &[&str], memory: &dyn Memory, use_memory: bool) -> Value {
    let plan: Vec<Value> = dry_plan(entries, slots, nodes, memory, use_memory)
        .into_iter()
        .map(|step| match step {
            DryStep::Unchanged { id, since } => json!({"kind": Standing::Unchanged.word(), "id": id, "since": since}),
            DryStep::Start { number, jobs } => json!({
                "kind": "start",
                "number": number,
                "jobs": jobs.iter().map(|j| json!({"id": j.id, "node": j.node, "slot": j.slot, "cache": j.cache, "always_runs": j.always_runs})).collect::<Vec<_>>(),
            }),
            DryStep::Ring => json!({"kind": "ring"}),
            DryStep::Skipped { id, why } => json!({"kind": Standing::Skipped.word(), "id": id, "reason": why}),
            DryStep::LeftOut { id, cause, why } => json!({"kind": Standing::LeftOut.word(), "id": id, "cause": cause.word(), "reason": why}),
            DryStep::Blocked { id, why } => json!({"kind": Standing::Blocked.word(), "id": id, "reason": why}),
        })
        .collect();
    json!({"v": 1, "dry": true, "event": event, "jobs": entries.len(), "slots": slots, "nodes": nodes, "plan": plan})
}

// ---------------------------------------------------------------------------------------------------------------
// the real launcher: one `azci job` for each job

/// Whether a file of the run itself has this name in the folder of the run. The report of a job is `NAME.json` there and its log `NAME.log`, so a job
/// `started-by` would write over the note of whose job started the run, and a job `dispatch` into the log of the start.
fn is_of_the_run(name: &str) -> bool {
    let own = ["run.json", "run.pid", "event.json", "watch.log", "dispatch.log", crate::runs_view::ABOUT_FILE, crate::ci_outputs::LIST, INPUTS_FILE, STARTER_FILE];
    own.iter().any(|file| file.split('.').next() == Some(name))
}

/// Whether Windows takes this name for a device, whatever follows a dot in it.
fn is_a_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name);
    let numbered = |kind: &str| stem.strip_prefix(kind).is_some_and(|n| n.len() == 1 && n.chars().all(|c| c.is_ascii_digit()));
    matches!(stem, "con" | "prn" | "aux" | "nul") || numbered("com") || numbered("lpt")
}

/// A name that is safe as a file name, and one name for one id, also on the disks of macOS and Windows, where `Build` and `build` are one file.
/// An id in small letters that is such a name keeps it. Any other id becomes its first 64 safe characters, a dash and 8 hex digits of the digest
/// of the whole id: one with a capital letter or a character that a file name refuses, one of more than 80 characters, one with a dot at an
/// end, a name of the run itself, a device of Windows, and one that looks as if it had got such digits already.
pub fn slug(id: &str) -> String {
    let text: String = id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' { c } else { '_' }).collect();
    let small = !text.chars().any(|c| c.is_ascii_uppercase());
    let has_digits = text.rsplit_once('-').is_some_and(|(_, end)| end.len() == 8 && end.chars().all(|c| c.is_ascii_hexdigit()));
    let own = text == id && small && !text.is_empty() && text.chars().count() <= 80 && !text.starts_with('.') && !text.ends_with('.');
    if own && !has_digits && !is_of_the_run(&text) && !is_a_device(&text) {
        return text;
    }
    let head: String = text.chars().take(64).enumerate().map(|(i, c)| if i == 0 && c == '.' { '_' } else { c }).collect();
    format!("{head}-{}", &crate::dircache::hex_of(id.as_bytes())[..8])
}

/// A regular file of at most `most` bytes, as text: empty when it is missing, a link or another kind of entry.
fn read_capped(path: &Path, most: u64) -> String {
    if !fs::symlink_metadata(path).is_ok_and(|m| m.is_file()) {
        return String::new();
    }
    let mut bytes = Vec::new();
    if let Ok(file) = File::open(path) {
        let _ = file.take(most).read_to_end(&mut bytes);
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// What the end of a job reads of its log, however long the log is.
#[derive(Default)]
pub struct LogRead {
    /// The lines about tools and compiled modules (the caches of the job).
    pub about_caches: String,
    /// The last lines.
    pub last: String,
}

/// Reads a log by line: memory holds the lines about caches (up to 16 MiB), the last 64 lines, and one line at a time.
pub fn read_log(path: &Path) -> LogRead {
    if !fs::symlink_metadata(path).is_ok_and(|m| m.is_file()) {
        return LogRead::default();
    }
    let Ok(file) = File::open(path) else { return LogRead::default() };
    let mut reader = BufReader::new(file);
    let mut about = String::new();
    let mut last: VecDeque<String> = VecDeque::new();
    let mut raw = Vec::new();
    loop {
        raw.clear();
        match reader.by_ref().take(MOST_LINE_BYTES).read_until(b'\n', &mut raw) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let line = String::from_utf8_lossy(&raw).into_owned();
        if about.len() < MOST_CACHE_LINE_BYTES && ci_cache::LOG_NEEDLES.iter().any(|needle| line.contains(needle)) {
            about.push_str(&line);
            if !line.ends_with('\n') {
                about.push('\n');
            }
        }
        if last.len() == LAST_LINES {
            last.pop_front();
        }
        last.push_back(line);
    }
    LogRead { about_caches: about, last: last.into_iter().collect() }
}

/// How a job ended, from the exit code of `azci job` and its JSON report ([`end::of_job`]). A job that ended without a report names the last line of
/// its log: that line says why.
pub fn outcome_of(exit: Option<i32>, report: &str, log: &str) -> Judged {
    let doc = crate::ci_ask::report_in(report);
    let judged = end::of_job(exit, &doc);
    let last = log.lines().rev().map(str::trim).find(|line| !line.is_empty());
    if let (Final::Failed(_), Some(line), true) = (&judged.end, last, report.trim().is_empty()) {
        let line: String = plain(line.trim_start_matches("AzCI: ")).chars().take(300).collect();
        let how = exit.map_or("a signal".to_string(), |c| format!("exit {c}"));
        return Judged::failed(format!("azci job ended with {how}: {line}"));
    }
    let Some(less) = Size::of_json(&doc["less"]).at_a_failure() else { return judged };
    let end = match judged.end {
        Final::Failed(why) => Final::Failed(format!("{why}; {less}")),
        Final::TimedOut(why) => Final::TimedOut(format!("{why}; {less}")),
        other @ (Final::Passed | Final::Partly(_) | Final::Cancelled | Final::Lost(_) | Final::StoppedAnswering(_) | Final::Skipped(_) | Final::LeftOut(..) | Final::Blocked(_) | Final::Unchanged(_)) => other,
    };
    Judged { end, ..judged }
}

/// The name that a job which `entry` waits for has in the file of the two: the one in the run can have the file in front ([`tell_apart`]).
fn name_in_file<'a>(entry: &Entry, need: &'a str) -> &'a str {
    let whole = entry.file.display().to_string();
    let short = entry.file.file_name().unwrap_or_default().to_string_lossy();
    [whole.as_str(), &short].iter().find_map(|file| need.strip_prefix(file)?.strip_prefix('/')).unwrap_or(need)
}

/// The words after `azci` that run one job of a run, on this machine and on the one that takes it.
pub struct JobLine<'a> {
    pub file: &'a Path,
    pub key: &'a str,
    pub id: &'a str,
    /// Where the artifacts go.
    pub art: &'a Path,
    pub no_cache: bool,
    pub tools: &'a [String],
    /// The files of the tools, on a machine that got them with the job: then `tools` is empty.
    pub files: &'a [crate::tool_use::Used],
    /// The jobs it waited for and the folder of the artifacts of each, by their names in the file.
    pub given: &'a [(String, PathBuf)],
    /// The jobs it waited for, all of them: they ran in this run, so nothing of them is assumed.
    pub ran: &'a [String],
    pub bust: &'a [String],
    /// The commit that the job runs at on this machine itself, with `--native`.
    pub native_at: Option<&'a str>,
}

impl JobLine<'_> {
    pub fn arguments(&self) -> Vec<std::ffi::OsString> {
        let mut out: Vec<std::ffi::OsString> = Vec::new();
        out.extend(["job".into(), self.file.into(), self.key.into(), "--cell".into(), self.id.into(), "--json".into(), "--collect".into(), self.art.into()]);
        if self.no_cache {
            out.push("--no-cache".into());
        }
        for tool in self.tools {
            out.extend(["--tool".into(), tool.into()]);
        }
        for used in self.files {
            out.extend(["--tool-file".into(), used.to_text().into()]);
        }
        for (need, dir) in self.given {
            out.extend(["--assume".into(), format!("{need}={}", dir.display()).into()]);
        }
        for need in self.ran {
            out.extend(["--ran".into(), need.into()]);
        }
        if !self.bust.is_empty() {
            out.push(format!("--bust-cache={}", self.bust.join(",")).into());
        }
        // the rules of azci.json and the secrets come over the standard input
        out.push("--from-run".into());
        if let Some(sha) = self.native_at {
            out.extend(["--native".into(), "--at".into(), sha.into()]);
        }
        out
    }
}

/// Starts `azci job` for each job, in the folder of the checkout, with a log and a report of its own in the folder of the run.
pub struct Spawner {
    pub exe: PathBuf,
    pub root: PathBuf,
    pub dir: PathBuf,
    /// Every directory cache restore is a miss (`--no-cache`).
    pub no_cache: bool,
    /// The event of the run (`push`, `pull_request`): the job sees it as `GITHUB_EVENT_NAME`.
    pub event: Option<String>,
    /// The ref of the run (`refs/heads/master`): the job sees it as `GITHUB_REF` and its short name as `GITHUB_REF_NAME`.
    pub reference: Option<RunRef>,
    /// The restore steps of the step cache that miss in this run: names, or `all` (`--bust-cache`).
    pub bust: Vec<String>,
    /// The host's pool while `[sched] on` (`fifo:PATH`): handed to each job as `AZCI_JOBSERVER`. `None`: nothing is handed.
    pub jobserver: Option<String>,
    /// The store whose disk is looked at before a job starts.
    pub store: Option<Store>,
    /// The secrets of the run: a job gets the ones it reads.
    pub secrets: ci_secrets::Held,
    /// What counts of azci.json, worked out before the first job: each job gets it from here and none reads it again.
    pub loaded: Rc<Loaded>,
    /// The secrets that a job reads and does not get, by the id of the job.
    pub withheld: BTreeMap<String, Vec<Withheld>>,
    /// The file with the inputs of the dispatch.
    pub inputs: Option<PathBuf>,
    /// The commit of a run with `--native`: its jobs run on this machine itself.
    pub native_at: Option<String>,
    pub judge: Rc<crate::rights::Judge>,
}

struct Child1 {
    child: Child,
    began: Instant,
    report: PathBuf,
    log: PathBuf,
    code: PathBuf,
    art: PathBuf,
    store: Option<Store>,
    dir: PathBuf,
    id: String,
}

impl Running for Child1 {
    fn poll(&mut self) -> Option<Done> {
        let status = self.child.try_wait().ok().flatten()?;
        let report = read_capped(&self.report, MOST_REPORT_BYTES);
        let log = read_log(&self.log);
        let Judged { mut end, without, basis } = outcome_of(status.code(), &report, &log.last);
        // the one who cancels the run ends the process, and it has no word for that any more
        if status.code().is_none() && not_cancelled(&self.dir).is_err() {
            end = Final::Cancelled;
        }
        let job = Code::parse(read_capped(&self.code, MOST_CONTROL_BYTES).trim());
        let doc: Value = crate::ci_ask::report_in(&report);
        let cache = ci_cache::cache_note(&log.about_caches, &doc);
        let own = job.zip(self.store.as_ref()).and_then(|(code, store)| store.job(code).ok());
        // a native job whose process was killed leaves its compilers running
        if let Some(job) = &own {
            own_lane::stop(job);
        }
        // a job that passed ran steps: without its code their log cannot be found
        let whole = own.is_some() || !end.starts_the_next();
        crate::ci_outputs::keep_log(&self.dir, &self.id, Some(&self.log), own.as_ref(), whole);
        let art = fs::read_dir(&self.art).is_ok_and(|mut d| d.next().is_some()).then(|| self.art.clone());
        Some(Done { end, without, basis, seconds: self.began.elapsed().as_secs(), job, node: String::new(), note: String::new(), cache, art })
    }
}

/// Where a job of the run in `dir` puts what it uploads.
pub fn art_of(dir: &Path, id: &str) -> PathBuf {
    dir.join("art").join(slug(id))
}

impl Spawner {
    fn art(&self, id: &str) -> PathBuf {
        art_of(&self.dir, id)
    }
}

/// Whether the run in `dir` was cancelled: no job of it starts any more.
pub fn not_cancelled(dir: &Path) -> Result<(), String> {
    if dir.join("cancelled").exists() { Err("the run was cancelled".to_string()) } else { Ok(()) }
}

/// Notes where a job of the run in `dir` runs, for `azci status RUN` while it goes on.
pub fn note_place(dir: &Path, id: &str, node: &str) -> Result<(), String> {
    crate::fsio::write_whole(&dir.join(format!("{}.on", slug(id))), json!({"id": id, "node": node}).to_string())
}

/// The name of this machine in the notes of a run. No other machine of the network can have it.
const HERE: &str = "here";

/// Whether a job of a run was given to another machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WentAway {
    /// Every job that started did so on this machine.
    NoJob,
    /// This one was given to this machine, and it may have begun there.
    Job { id: String, machine: String },
    /// The notes of the run cannot be read, and why.
    NotKnown(String),
}

impl WentAway {
    /// What follows after "azci ended before the run": empty when no job is on another machine.
    pub fn text(&self) -> String {
        match self {
            WentAway::NoJob => String::new(),
            WentAway::Job { id, machine } => format!(", and its job {id} may have begun on {machine}"),
            WentAway::NotKnown(why) => format!(", and whether a job of it began on another machine is not known ({why})"),
        }
    }
}

/// Whether a job of the run in `dir` was given to another machine ([`note_place`]). One that every machine turned away counts too when the run ended
/// before it found another place for it.
pub fn went_away(dir: &Path) -> WentAway {
    let read = || -> Result<Vec<PathBuf>, std::io::Error> { fs::read_dir(dir)?.map(|entry| entry.map(|entry| entry.path())).collect() };
    let mut notes = match read() {
        Ok(files) => files,
        Err(why) => return WentAway::NotKnown(why.to_string()),
    };
    notes.retain(|file| file.extension().is_some_and(|end| end == "on"));
    notes.sort();
    let mut found = WentAway::NoJob;
    for file in notes {
        let place: Value = serde_json::from_str(&read_capped(&file, 4096)).unwrap_or(Value::Null);
        match (place["id"].as_str(), place["node"].as_str()) {
            (Some(_), Some(HERE)) => {}
            (Some(id), Some(machine)) => return WentAway::Job { id: plain(id), machine: plain(machine) },
            (None, _) | (_, None) => found = WentAway::NotKnown(format!("{} cannot be read", file.display())),
        }
    }
    found
}

impl Launcher for Spawner {
    fn takes(&self, entry: &Entry) -> Result<(), NotHere> {
        self.judge.here(&entry.file, &entry.key, &self.root)?;
        self.secrets.serves(entry)
    }

    fn open(&mut self) -> Result<(), String> {
        match &self.store {
            Some(store) => crate::disk_guard::admit(store),
            None => Ok(()),
        }
    }

    fn report(&self) -> plan::NodeReport {
        plan::bare_report()
    }

    fn start(&mut self, entry: &Entry, needed: &[String]) -> Result<Box<dyn Running>, String> {
        not_cancelled(&self.dir)?;
        let name = slug(&entry.id);
        let art = self.art(&entry.id);
        // a second try starts with an empty folder: what the first one left is no artifact of this one
        if fs::symlink_metadata(&art).is_ok() {
            fs::remove_dir_all(&art).map_err(|e| format!("{}: {e}", art.display()))?;
        }
        fs::create_dir_all(&art).map_err(|e| format!("{}: {e}", art.display()))?;
        let create = |suffix: &str| crate::private::create(&self.dir.join(format!("{name}.{suffix}"))).map_err(|e| format!("{name}.{suffix}: {e}"));
        let (log, report) = (create("log")?, create("json")?);
        let code = self.dir.join(format!("{name}.code"));
        let _ = fs::remove_file(&code);
        note_place(&self.dir, &entry.id, HERE)?;
        // the job gets its own hosts, and no list with those of the others
        let mut own = self.loaded.of_job(&Who::job(&self.root, &entry.file, &entry.key));
        own.withheld = self.withheld.get(&entry.id).cloned().unwrap_or_default();
        let handed = own.with_secrets(&self.secrets.pack_for(entry))?;
        let ran: Vec<String> = needed.iter().map(|need| name_in_file(entry, need).to_string()).collect();
        let given: Vec<(String, PathBuf)> = ran.iter().cloned().zip(needed.iter().map(|need| self.art(need))).filter(|(_, dir)| dir.is_dir()).collect();
        let line = JobLine { file: &entry.file, key: &entry.key, id: &entry.cell, art: &art, no_cache: self.no_cache, tools: &entry.tools, files: &[], given: &given, ran: &ran, bust: &self.bust, native_at: self.native_at.as_deref() };
        let mut command = own_lane::program(&self.exe, self.native_at.is_some());
        command.args(line.arguments());
        if let Some(event) = &self.event {
            command.env("GITHUB_EVENT_NAME", event);
        }
        if let Some(auth) = &self.jobserver {
            command.env(crate::sched::JOBSERVER_VARIABLE, auth);
        }
        // what the terminal of the person says about another ref is not handed on
        for name in ci_ref::VARIABLES {
            command.env_remove(name);
        }
        command.env(crate::github::OF_A_RUN, "1");
        if let Some(file) = &self.inputs {
            command.env(crate::github::INPUTS_FILE, file);
        }
        if let Some(at) = &self.reference {
            command.envs(at.variables());
        }
        command
            .env("AZCI_CI_CODE_FILE", &code)
            .env(crate::stats::READY_VARIABLE, crate::stats::ready_text(&self.dir, &needed.iter().map(|need| self.dir.join(format!("{}.json", slug(need)))).collect::<Vec<_>>()))
            .current_dir(&self.root)
            .stdin(Stdio::piped())
            .stdout(Stdio::from(report))
            .stderr(Stdio::from(log));
        // a group of its own: Ctrl-C in this terminal does not stop the jobs that run
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        let mut child = command.spawn().map_err(|e| format!("{}: {e}", self.exe.display()))?;
        if let Some(mut stdin) = child.stdin.take() {
            // drop: `azci job` reads it before anything else and refuses a part of it; one that ended at once says why in its log
            let _ = std::io::Write::write_all(&mut stdin, &handed);
        }
        process_id::note_down(&self.dir.join(format!("{name}.pid")), child.id());
        Ok(Box::new(Child1 { child, began: Instant::now(), report: self.dir.join(format!("{name}.json")), log: self.dir.join(format!("{name}.log")), code, art, store: self.store.clone(), dir: self.dir.clone(), id: entry.id.clone() }))
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the command

const USAGE: &str = "usage: azci run [ci:push | ci:pr | ci:EVENT | FILE.yml...] [--input NAME=VALUE]... [--ref REF] [--as FULLREF [--base BRANCH] [--head BRANCH] [--action WORD]] [--node NAME|here] [--native] [--file NAME]... [--parallel N] [--secret NAME]... [--logs-to PLACE] [--artifacts-to PLACE] [--pages-to NETWORK[/HOST] [--pages-percent N]] [--no-cache] [--bust-cache NAME,NAME|all] [--dry] [--json] [--manifest FILE]";

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Arguments {
    pub word: Option<String>,
    pub files: Vec<String>,
    pub reference: Option<String>,
    /// `--as REF [--base BRANCH] [--head BRANCH]`: the ref that the commit is run for, in full.
    pub at: Option<RunRef>,
    pub node: Option<String>,
    pub parallel: Option<usize>,
    pub dry: bool,
    pub json: bool,
    /// No job is left out as unchanged, and no directory cache restore finds an entry.
    pub no_cache: bool,
    pub manifests: Vec<String>,
    /// The code of the run, when the watcher has made its folder already.
    pub run: Option<Code>,
    /// `--bust-cache`: the restore steps of the step cache that miss in this run (names, or `all`).
    pub bust: Vec<String>,
    /// `--secret NAME` and where the values are looked for.
    pub wanted: crate::secrets::Wanted,
    /// `--logs-to PLACE` and `--artifacts-to PLACE`.
    pub logs_to: Option<String>,
    pub artifacts_to: Option<String>,
    /// `--pages-to NETWORK[/HOST]` and `--pages-percent N`.
    pub pages_to: Option<String>,
    pub pages_percent: Option<u8>,
    /// `--input NAME=VALUE`: the run is one of `workflow_dispatch`, with these inputs.
    pub inputs: Vec<String>,
    /// The run was started by a call of a job (`start_dispatch`): it is one of `workflow_dispatch` also without an input.
    pub dispatch: bool,
    /// `--native`: the jobs run on this machine itself (`own_lane.rs`).
    pub native: bool,
    /// `--file NAME`, with ci:EVENT: only these of the files that the event starts, by their names.
    pub of_files: Vec<String>,
}

impl Arguments {
    /// Whether a job that passed unchanged is left out of the run. `--no-cache` and `--bust-cache` ask every job to run.
    pub fn leaves_out_unchanged_jobs(&self) -> bool {
        !self.no_cache && self.bust.is_empty()
    }
}

pub fn parse(args: &[String]) -> Result<Arguments, String> {
    let mut out = Arguments::default();
    let (mut base, mut head, mut action) = (None, None, None);
    let mut it = crate::args::Cursor::new(args);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--secret" => out.wanted.names.push(it.value("--secret")?),
            "--repo" => out.wanted.repository = Some(it.value("--repo")?),
            "--env" => out.wanted.environment = Some(it.value("--env")?),
            "--store" => out.wanted.store = Some(it.value("--store")?),
            "--pages-to" => out.pages_to = Some(it.value("--pages-to")?),
            "--pages-percent" => {
                let text = it.value("--pages-percent")?;
                out.pages_percent = Some(text.parse().ok().filter(|n| *n <= 100).ok_or_else(|| format!("--pages-percent {text:?}: a number from 0 to 100"))?);
            }
            "--input" => out.inputs.push(it.value("--input")?),
            "--logs-to" => out.logs_to = Some(it.value("--logs-to")?),
            "--artifacts-to" => out.artifacts_to = Some(it.value("--artifacts-to")?),
            "--ref" => out.reference = Some(it.value("--ref")?),
            "--as" => out.at = Some(RunRef::parse(&it.value("--as")?).map_err(|why| format!("--as: {why}"))?),
            "--base" => base = Some(it.value("--base")?),
            "--head" => head = Some(it.value("--head")?),
            "--action" => action = Some(it.value("--action")?),
            "--node" => out.node = Some(it.value("--node")?),
            "--parallel" => {
                let text = it.value("--parallel")?;
                let count: usize = text.parse().ok().filter(|n| *n > 0).ok_or_else(|| format!("--parallel {text:?}: a number from 1 to {MOST_SLOTS}"))?;
                out.parallel = Some(count);
            }
            "--run" => out.run = Some(Code::read(&it.value("--run")?)?),
            "--no-cache" => out.no_cache = true,
            "--native" => out.native = true,
            "--file" => out.of_files.push(it.value("--file")?),
            "--bust-cache" => out.bust = crate::step_plan::bust_names(&it.value("--bust-cache")?)?,
            other if other.starts_with("--bust-cache=") => out.bust = crate::step_plan::bust_names(&other["--bust-cache=".len()..])?,
            "--dry" => out.dry = true,
            "--json" => out.json = true,
            "--manifest" => out.manifests.push(it.value("--manifest")?),
            other if other.starts_with("--") => return Err(format!("unknown option {other}\n{USAGE}")),
            word if word.starts_with("ci:") => {
                if out.word.replace(word.to_string()).is_some() {
                    return Err("name one ci:EVENT word".to_string());
                }
            }
            file => out.files.push(file.to_string()),
        }
    }
    if !out.inputs.is_empty() && out.files.is_empty() {
        return Err("--input goes with the workflow file that takes it".to_string());
    }
    if out.pages_percent.is_some() && out.pages_to.is_none() {
        return Err("--pages-percent goes with --pages-to".to_string());
    }
    if out.native && !out.wanted.names.is_empty() {
        return Err("--secret is for a job in the WASM lane: a native job gets no secret".to_string());
    }
    if out.native && out.node.as_deref().is_some_and(|node| node != "here") {
        return Err("--native runs the jobs on this machine: another machine has a list of its own".to_string());
    }
    if !out.of_files.is_empty() && !out.files.is_empty() {
        return Err("--file chooses among the files that ci:EVENT starts".to_string());
    }
    if out.word.is_some() && !out.files.is_empty() {
        return Err("name workflow files or a ci:EVENT word, not both".to_string());
    }
    if base.is_some() || head.is_some() || action.is_some() {
        let at = out.at.take().filter(|at| at.what() == ci_ref::Kind::Pull).ok_or("--base, --head and --action go with --as refs/pull/NUMBER/merge")?;
        let at = at.between(base.as_deref(), head.as_deref())?;
        out.at = Some(match action {
            Some(word) => at.doing(&word).map_err(|why| format!("--action: {why}"))?,
            None => at,
        });
    }
    Ok(out)
}

/// A new run: a code that no job and no run has, and the folder of the run.
pub fn new_run(store: &Store) -> Result<(Code, PathBuf), String> {
    let root = store.root.join("ci");
    fs::create_dir_all(&root).map_err(|e| format!("{}: {e}", root.display()))?;
    for _ in 0..16 {
        let taken = |code: Code| root.join(code.to_string()).exists() || store.job(code).is_ok();
        let code = Code::draw(&taken)?;
        let dir = root.join(code.to_string());
        match fs::create_dir(&dir) {
            Ok(()) => return Ok((code, dir)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("{}: {e}", dir.display())),
        }
    }
    Err("no new code for the run".to_string())
}

/// The ref that a run is for: the one that `--as` says, else the one that `--ref` names without a doubt, else, in a job on GitHub, the one of
/// its variables, else the branch of the checkout. A commit has no ref. A pull request that is run by hand goes into the main branch of the
/// clone: that is a guess, and the line that comes with it says so.
pub fn ref_of(options: &Arguments, repo: &Path, event: Option<&str>, variable: &dyn Fn(&str) -> Option<String>) -> Result<(Option<RunRef>, Option<String>), String> {
    if let Some(at) = &options.at {
        return Ok((Some(at.clone()), None));
    }
    let own = match &options.reference {
        Some(name) => ci_ref::of_name(repo, name)?,
        // the checkout of a job on GitHub is on no branch, and its variables say the ref
        None if variable("GITHUB_ACTIONS").is_some_and(|value| value == "true") => ci_ref::given(variable).or_else(|| ci_ref::of_checkout(repo)),
        None => ci_ref::of_checkout(repo),
    };
    if !event.is_some_and(|name| name.starts_with("pull_request")) || own.as_ref().is_some_and(|at| at.what() == ci_ref::Kind::Pull) {
        return Ok((own, None));
    }
    let at = ci_ref::as_pull_request(repo, own.as_ref());
    let says = "--as refs/pull/NUMBER/merge --base BRANCH";
    let line = match at.as_ref().and_then(RunRef::base) {
        Some(base) => format!("taken as a pull request into {base}, the main branch of origin: {says} names another"),
        None => format!("the branch that the pull request goes into is not known: {says} says it"),
    };
    Ok((at, Some(line)))
}

/// A variable of this process.
pub fn variable(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

/// The files `git` has at `reference`, as a checkout of their own in `dir`. Returns the folder.
pub(crate) fn checkout_of(repo: &Path, reference: &str, dir: &Path) -> Result<PathBuf, String> {
    let repository = crate::git::Repository::at(repo)?;
    let sha = repository.commit_of(reference).map_err(|why| format!("--ref {reference}: {why}\nNext: azci run ci:push --ref a branch, a tag or a commit that this repository has"))?;
    // before the files are written: a commit whose workflow files nobody reads has no run
    crate::ci_files::in_commit(&repository, &sha)?;
    let tree = dir.join("tree");
    repository.add_worktree(&tree, &sha)?;
    Ok(tree)
}

/// The checkout that `checkout_of` made goes again.
fn forget_checkout(repo: &Path, tree: &Path) {
    let gone = crate::own_lane::remove_tree(tree).and_then(|()| Ok(crate::git::Repository::at(repo)?.forget_worktree(tree)?));
    if let Err(why) = gone {
        crate::say(&format!("the checkout of the run is still there: {why}"));
    }
}

/// In the folder of a run: the inputs of its dispatch.
static INPUTS_FILE: &str = "inputs.json";

/// The file beside it: whose job asked for the run.
static STARTER_FILE: &str = "started-by.json";

/// Whose job started the run in `dir`; `None`: a person or the watcher did.
fn starter(dir: &Path) -> Result<Option<KeptFor>, String> {
    let file = dir.join(STARTER_FILE);
    if dir.as_os_str().is_empty() || !file.exists() {
        return Ok(None);
    }
    serde_json::from_str(&crate::fsio::read_text_capped(&file, 1 << 16)?).map(Some).map_err(|e| format!("{}: {e}", file.display()))
}

/// How a run stands that a job started: at most as high as that job. A job of a side branch that starts a release workflow on main hands it its inputs, so the
/// run gets the rights of the side branch, and what it keeps is kept for that branch.
fn held_down(stands: Stands, kept_for: KeptFor, starter: Option<KeptFor>) -> (Stands, KeptFor) {
    match starter {
        Some(by) if !by.is_main() => (if stands.gives_secrets() { Stands::StartedBelow } else { stands }, by),
        Some(_) | None => (stands, kept_for),
    }
}

/// The inputs that [`start_dispatch`] left for the run in `dir`.
fn given_inputs(dir: &Path) -> Result<Option<Vec<String>>, String> {
    let file = dir.join(INPUTS_FILE);
    if dir.as_os_str().is_empty() || !file.exists() {
        return Ok(None);
    }
    let text = crate::fsio::read_text_capped(&file, 32 << 20)?;
    serde_json::from_str(&text).map(Some).map_err(|_| format!("{}: that is no list of inputs", file.display()))
}

/// Whether a run is one of a pull request: by its event, or by the ref that it is for.
pub fn is_pull(event: Option<&str>, at: Option<&RunRef>) -> bool {
    event.is_some_and(|name| name.starts_with("pull_request")) || at.is_some_and(|at| at.what() == ci_ref::Kind::Pull)
}

/// In the folder of the first run of a family: a line for each run that its jobs started.
static STARTS_FILE: &str = "starts";
/// The variable that names that first run.
pub static FAMILY: &str = "AZCI_CI_FAMILY";
/// The most runs that the jobs of one family start, however many jobs there are.
const MOST_STARTS: usize = 20;

/// The folder of the repository itself, for a checkout that is a worktree of it.
pub fn main_worktree(root: &Path) -> PathBuf {
    crate::git::Repository::at(root).ok().and_then(|repository| repository.main_checkout()).unwrap_or_else(|| root.to_path_buf())
}

/// Starts the run of a workflow file as a call of a job asks for it (`gh workflow run`), and does not wait for it. `depth` says how many runs
/// started one another before this one, `family` names the first of them. The inputs go over a file: they are on no command line. `by`: whose job it is.
#[allow(clippy::too_many_arguments)]
pub fn start_dispatch(store: &Store, root: &Path, file: &str, reference: &str, inputs: &[(String, String)], by: &KeptFor, depth: usize, family: Option<&str>) -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    start_with(&exe, store, root, file, reference, inputs, by, depth, family)
}

/// [`start_dispatch`] with the program named.
#[allow(clippy::too_many_arguments)]
fn start_with(exe: &Path, store: &Store, root: &Path, file: &str, reference: &str, inputs: &[(String, String)], by: &KeptFor, depth: usize, family: Option<&str>) -> Result<String, String> {
    if let Some(folder) = family.and_then(Code::parse).map(|code| store.root.join("ci").join(code.to_string())).filter(|folder| folder.is_dir()) {
        crate::fsio::locked(&folder.join(STARTS_FILE), || {
            let list = folder.join(STARTS_FILE);
            if read_capped(&list, 1 << 16).lines().count() >= MOST_STARTS {
                return Err(format!("the jobs of one run start at most {MOST_STARTS} runs"));
            }
            crate::private::append(&list).and_then(|mut out| std::io::Write::write_all(&mut out, format!("{file}\n").replace('\r', "").as_bytes())).map_err(|e| crate::fsio::io_error(&list, &e))
        })?;
    }
    let list: Vec<String> = inputs.iter().map(|(name, value)| format!("{name}={value}")).collect();
    // said before anything starts
    Event::from_args(Some("workflow_dispatch"), &list)?;
    let (run, dir) = new_run(store)?;
    crate::private::write(&dir.join(INPUTS_FILE), json!(list).to_string()).and_then(|()| crate::private::write(&dir.join(STARTER_FILE), json!(by).to_string())).map_err(|e| format!("the run {run}: {e}"))?;
    // the worktree of this run goes when this run ends: the new one starts in the repository itself
    let root = &main_worktree(root);
    let branch = crate::github::ref_name(reference);
    let more = json!({"event_name": "workflow_dispatch"});
    let env = [("AZCI_HOME", store.root.clone().into_os_string()), (crate::door_guest::DEPTH, depth.to_string().into()), (FAMILY, family.unwrap_or(&run.to_string()).into())];
    launch(exe, root, file, (run, &dir), Some(branch.trim_start_matches("refs/remotes/origin/")), more, &["--ref", reference], &env, Patience::HalfAMinute)
}

/// How long the start of a run is waited for. Before its plan a run fetches what this computer does not have yet: the engine, the list of the tools.
#[derive(Clone, Copy)]
enum Patience {
    /// The job that asked goes on; what is not known by then is taken for begun.
    HalfAMinute,
    /// Until it has a plan or has ended.
    WhileItLives,
}

/// Starts `exe run FILE` in the repository `root`, as a person at this computer types it, and does not wait for its end. The answer is the code
/// of the run, once it has a plan.
///
/// # Errors
///
/// The run did not start, and what it said.
pub fn start_file(exe: &Path, store: &Store, root: &Path, file: &str) -> Result<String, String> {
    let (run, dir) = new_run(store)?;
    // the run starts in the repository: a store that is not named in full would be another one there
    let home = std::path::absolute(&store.root).map_err(|e| crate::fsio::io_error(&store.root, &e))?;
    launch(exe, root, file, (run, &dir), None, json!({}), &[], &[("AZCI_HOME", home.into_os_string())], Patience::WhileItLives)
}

/// Starts `exe run FILE` for the run whose folder is made already, and waits with `patience` until it has a plan.
#[allow(clippy::too_many_arguments)]
fn launch(exe: &Path, root: &Path, file: &str, (run, dir): (Code, &Path), branch: Option<&str>, more: Value, args: &[&str], env: &[(&str, std::ffi::OsString)], patience: Patience) -> Result<String, String> {
    let failed = |e: std::io::Error| format!("the run {run}: {e}");
    let log = crate::private::create(&dir.join("dispatch.log")).map_err(failed)?;
    // whoever looks for the run finds it from now on
    let mut about = json!({"origin": crate::github::origin(root), "files": [file], "name": job_run::workflow_name(&root.join(file).display().to_string()), "starting": true});
    for (key, value) in more.as_object().into_iter().flatten() {
        about[key] = value.clone();
    }
    crate::runs_view::note_run(dir, file, root, branch, &[], about);
    // a note that cannot be read says nothing
    let begun = || {
        let about = crate::runs_view::about(dir);
        about.is_object() && about["starting"] != true
    };
    let mut command = Command::new(exe);
    // the file first: by it `azci run` knows a run of workflows from a job of one command
    command.args(["run", file, "--run", &run.to_string()]).args(args);
    // what this process knows of its own run is not about the new one
    for (name, _) in crate::environment::variables() {
        if name.starts_with("GITHUB_") || name.starts_with("AZCI_CI_") || name == crate::github::EVENT_FILE || name == crate::sched::JOBSERVER_VARIABLE || name == crate::stats::READY_VARIABLE {
            command.env_remove(&name);
        }
    }
    command.envs(env.iter().map(|(name, value)| (name, value))).current_dir(root).stdin(Stdio::null()).stdout(log.try_clone().map_err(failed)?).stderr(log);
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    // no console window of its own beside the window that started it
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000);
    let mut child = command.spawn().map_err(|e| {
        crate::runs_view::forget(dir);
        format!("{}: {e}", exe.display())
    })?;
    // a run that ends before it has a plan did not start, and nobody is told that it did
    let began = Instant::now();
    let waits = || match patience {
        Patience::HalfAMinute => began.elapsed() < Duration::from_secs(30),
        Patience::WhileItLives => true,
    };
    while !begun() && waits() {
        if child.try_wait().map_err(failed)?.is_some() && !begun() {
            crate::runs_view::forget(dir);
            let log = read_capped(&dir.join("dispatch.log"), 1 << 20);
            let why = log.lines().rev().map(str::trim).find(|line| !line.is_empty()).unwrap_or("it said nothing");
            return Err(format!("the run {run} did not start: {}", plain(&crate::textfmt::cut(why, 300))));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::spawn(move || child.wait());
    Ok(run.to_string())
}

/// `azci run ci:EVENT ...` and `azci run FILE.yml ...`
pub fn run_command(store: &Store, args: &[String], given: &crate::secrets::Given) -> Result<u8, String> {
    let mut options = parse(args)?;
    options.wanted.given = given.clone();
    // a place that is none is said before anything runs
    let place = |text: &Option<String>| text.as_deref().map(crate::ci_outputs::place_of).transpose();
    let places = (place(&options.logs_to)?, place(&options.artifacts_to)?);
    let repo = check::repo_root().ok_or("no .github/workflows here; name a workflow file")?;
    let word = options.word.clone().or_else(|| options.files.is_empty().then(|| ci_files::DEFAULT_WORD.to_string()));
    // found in the repository that the run is started in: the checkout of a commit is on no branch
    let event = word.as_deref().map(ci_files::event_of).transpose()?;
    // git starts programs that the settings of a repository name, when it looks at files, writes them or misses a commit: nothing of it before the
    // repository is let in
    if options.native {
        own_lane::admitted(&store.root, &repo)?;
    }
    let (at, line) = ref_of(&options, &repo, event.as_deref(), &variable)?;
    if let Some(line) = line {
        eprintln!("AzCI: {line}");
    }
    // a native job runs a commit: its files, the workflow too, are read from a checkout of it and never from the folder of the person
    let mut options = options;
    if options.native && options.reference.is_none() {
        let changed = own_lane::changed_files(&repo)?;
        if changed > 0 {
            eprintln!("AzCI: {changed} changed files are not in this run: a native job runs the commit");
        }
        options.reference = Some(own_lane::head_of(&repo)?);
    }
    // a plan that is only shown leaves no folder behind, unless a checkout of a ref needs one
    let (run, dir) = match options.run {
        Some(run) => {
            let dir = store.root.join("ci").join(run.to_string());
            fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            (Some(run), dir)
        }
        None if options.dry && options.reference.is_none() => (None, PathBuf::new()),
        None => {
            let (run, dir) = new_run(store)?;
            (Some(run), dir)
        }
    };
    // held while the run goes on: a run whose lock is free and that has no summary was killed
    let _going = if options.dry {
        None
    } else {
        process_id::note_down(&dir.join("run.pid"), std::process::id());
        Some(crate::fsio::lock_file_for(&dir.join(LOCK), Duration::from_secs(5))?.ok_or("another process drives this run already")?)
    };
    if let Some(inputs) = given_inputs(&dir)? {
        (options.inputs, options.dispatch) = (inputs, true);
    }
    let (root, tree) = match &options.reference {
        Some(reference) => {
            let tree = checkout_of(&repo, reference, &dir)?;
            (tree.clone(), Some(tree))
        }
        None => (repo.clone(), None),
    };
    let result = run_in(store, &options, word.as_deref(), &root, at.as_ref(), run, &dir, (places.0.as_ref(), places.1.as_ref()));
    // a tag that waits for a person is settled by this run, see tag_wait.rs
    if let (Ok(_), false, Some(reference), Some(name)) = (&result, options.dry, &options.reference, options.at.as_ref().map(RunRef::full).filter(|name| name.starts_with(crate::tag_wait::TAGS))) {
        let commit = crate::git::line_in(&repo, &["rev-parse", "--verify", &format!("{reference}^{{commit}}")]).map_err(|why| why.to_string());
        if let Err(why) = commit.and_then(|commit| crate::tag_wait::built_by_hand(store, &repo, name, commit.trim())) {
            eprintln!("AzCI: {name} may still be shown as waiting for a decision: {why}");
        }
    }
    if let Some(tree) = tree {
        forget_checkout(&repo, &tree);
    }
    result
}

/// What the compile cache did since `since_s`, as the one line a build ends with; `None` when it did no compile and no hit.
fn compile_cache_line(since_s: u64) -> Option<String> {
    let config = crate::rustc_cache::Config::from_env().ok()?;
    let rows = config.meta_log().read(crate::clock::now_s());
    crate::cache_meta::summary_line(&crate::cache_meta::summarize(&rows, since_s))
}

/// When a job runs cargo and the checkout has a Cargo.lock: the expected compile time of its crates from the rows and the entries
/// of the compile cache, and the CPU class it is for. `None` for a plan that runs no cargo.
pub fn expected_compile(root: &Path, entries: &[Entry]) -> Option<(crate::cache_meta::Expected, String)> {
    let fates = effective(entries);
    let runs_cargo = entries.iter().zip(&fates).any(|(e, f)| *f == Fate::Run && e.tools.iter().any(|t| t == "cargo" || t == "rustc"));
    if !runs_cargo {
        return None;
    }
    let packages = crate::cache_meta::lock_packages(&crate::cache_meta::read_lock(root)?).ok()?;
    let config = crate::rustc_cache::Config::from_env().ok()?;
    // looking at the plan makes no folder: the entries are read only where the cache already is
    let kept = if config.dir.join(format!("v{}", crate::cache::FORMAT)).is_dir() {
        crate::cache::LocalStore::open(&config.dir, config.limit_bytes).map(|l| l.read_entries()).unwrap_or_default()
    } else {
        Vec::new()
    };
    let stats = crate::cache_meta::aggregate(&config.meta_log().read(crate::clock::now_s()), &kept);
    let cpu = crate::cache_meta::cpu_class();
    Some((crate::cache_meta::expected_compile(&packages, &stats, &cpu), cpu))
}

/// Whether `--file` asks for this file: every file when it was not given.
pub fn named_by(names: &[String], file: &Path) -> bool {
    names.is_empty() || file.file_name().is_some_and(|there| names.iter().any(|name| there == name.as_str()))
}

/// A workflow file that was named, in the checkout `root` that the run uses: with `--ref` it is the file as it is there, and not the one of the
/// folder that the command was typed in. A file outside of the repository stays as it was named.
fn file_in(root: &Path, repo: &Path, file: &Path) -> PathBuf {
    let whole = |path: &Path| fs::canonicalize(path).unwrap_or_else(|_| std::env::current_dir().map_or_else(|_| path.to_path_buf(), |here| here.join(path)));
    match whole(file).strip_prefix(whole(repo)) {
        Ok(inside) if root != repo => root.join(inside),
        _ => file.to_path_buf(),
    }
}

/// What a run says about the network of its jobs in WASM; `None` when they have one.
fn no_door_line(has: &Has) -> Option<String> {
    match has {
        Has::Here => None,
        Has::WithTheRun => Some("the engine is not on this machine yet: a run fetches it".to_string()),
        Has::No => Some("the engine of this machine gives a job in WASM no network, and an action the API of GitHub at most: the rule that opens the hosts of azci.json or of the workflows is not in force there yet".to_string()),
        Has::NotKnown(why) => Some(format!("whether a job in WASM has a network is not known, so it gets none: {why}")),
    }
}

#[allow(clippy::too_many_arguments)]
fn run_in(store: &Store, options: &Arguments, word: Option<&str>, root: &Path, at: Option<&RunRef>, run: Option<Code>, dir: &Path, (logs_to, artifacts_to): (Option<&crate::location::Folder>, Option<&crate::location::Folder>)) -> Result<u8, String> {
    let from = check::repo_root().unwrap_or_else(|| root.to_path_buf());
    // what the run leaves out and is no job of it
    let mut left: Vec<Left> = Vec::new();
    let of_file = |file: &Path| file.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let named_files: Vec<PathBuf> = options.files.iter().map(|file| file_in(root, &from, Path::new(file))).collect();
    let (files, event, label): (Vec<PathBuf>, Option<Event>, String) = match word {
        Some(word) => {
            let name = ci_files::event_of(word)?;
            let selection = ci_files::select(root, &name, at)?;
            let mut selection = selection;
            selection.files.retain(|file| named_by(&options.of_files, file));
            selection.open.retain(|(file, _)| named_by(&options.of_files, file));
            if selection.files.is_empty() {
                return Err(format!("{word} starts no workflow file here:\n  {}", selection.notes.join("\n  ")));
            }
            for (_, line) in &selection.kept_out {
                eprintln!("AzCI: {line}");
            }
            left.extend(selection.open.iter().map(|(file, why)| Left { number: None, step: of_file(file), cause: Cause::BranchUnknown, what: why.clone(), agreed: end::Agreed::No }));
            left.iter().for_each(|one| eprintln!("AzCI: left out: {}", one.told()));
            let event = Event::from_args(Some(&name), &[])?;
            (selection.files, event, word.to_string())
        }
        // inputs make it the run of a dispatch
        None if !options.inputs.is_empty() || options.dispatch => (named_files.clone(), Event::from_args(Some("workflow_dispatch"), &options.inputs)?, options.files.join(", ")),
        None => (named_files.clone(), None, options.files.join(", ")),
    };
    let mut repo_of_lane = String::new();
    let native = if options.native {
        let event = event.as_ref().map(|e| e.name.as_str());
        own_lane::takes_event(event, at.map(RunRef::full))?;
        repo_of_lane = own_lane::admitted(&store.root, root)?.repo;
        let sha = own_lane::head_of(root)?;
        own_lane::own_commit(root, &sha)?;
        Some(sha)
    } else {
        None
    };
    let catalogue = check::catalogue_of(&options.manifests)?;
    check::require_tool_list(&catalogue)?;
    let table = apt::Table::builtin();
    // the door of a job answers for GitHub and reaches what azci.json opens, when the engine of this machine has a way to it
    let door = native.is_none().then(|| crate::door_guest::machine_has(store, Feature::Door, !options.dry));
    let doors = door.as_ref().is_some_and(Has::in_a_run);
    // the engine has a network inside of a job, for its services
    let loopback = doors && crate::door_guest::machine_has(store, Feature::Loopback, !options.dry).in_a_run();
    let listing = Listing::new(root).read_by(&Worker::of(store));
    // a commit that this clone has from a pull request only is one of somebody else, whatever the run calls it
    let foreign = || native.is_none() && own_lane::head_of(root).is_ok_and(|sha| own_lane::own_commit(root, &sha).is_err());
    let pull = is_pull(event.as_ref().map(|event| event.name.as_str()), at) || foreign();
    // the commit of the files that run, before a job can make another one
    let head = own_lane::head_of(root);
    let changed = own_lane::changed_files(root);
    let agent = crate::agent::strict_caller().is_agent();
    // a workflow that the commit does not have like this is one of somebody else, whatever the files beside it are
    let has_flows = |sha: &str| files.iter().all(|file| own_lane::is_of_commit(root, &read_from(root, file, options, word), sha));
    let files_are = match (&head, &changed) {
        // nobody writes to the files of `--ref`; an agent can still write to those of a folder after this look at them
        (Ok(sha), Ok(0)) if (options.reference.is_some() || native.is_some()) && has_flows(sha) => Files::Of(sha.clone()),
        (Ok(sha), Ok(0)) if !agent && has_flows(sha) => Files::InFolder(sha.clone()),
        _ => Files::Other,
    };
    let (mut opened, stands) = crate::azci_approve::for_run(&store.root, root, pull.then_some(at), &files_are)?;
    let kept_for = KeptFor::of(&stands, at, head.as_deref().ok());
    let (stands, kept_for) = held_down(stands, kept_for, starter(dir)?);
    opened.kept_for = kept_for;
    // a person who names a secret on the command line gives it to this run, whatever branch it is
    let by_person = !agent && std::io::IsTerminal::is_terminal(&std::io::stdin());
    let is_free = stands.gives_secrets() || by_person;
    let site_key = opened.rules.deploy().map(|to| to.secret.clone()).filter(|_| !pull && options.pages_to.is_none());
    let from_names: Vec<String> = if pull { Vec::new() } else { opened.rules.from_stores().into_iter().map(|(name, ..)| name).collect() };
    let given = crate::azci_approve::give(&mut opened, &stands, &options.wanted.names, by_person, &from_names);
    // the inputs that a job hands to the run it starts are no typed ones: the run stands no higher than that job (`held_down`)
    let inputs = if options.dispatch { &[][..] } else { &options.inputs[..] };
    let typed = crate::secrets::Typed::of(&options.wanted, inputs, &options.manifests);
    let wanted = crate::secrets::Wanted { names: options.wanted.names.iter().filter(|name| given.contains(*name)).cloned().collect(), store: options.wanted.store.clone().filter(|_| is_free), needs: crate::secrets::Needs::of_a_run(&stands, &files_are, typed), repository: options.wanted.repository.clone().or_else(|| crate::secrets::scope_of_repository(&opened.repository)), purpose: crate::secrets::For::Workflow { what: label.clone(), repository: opened.repository.clone() }, ..options.wanted.clone() };
    opened.notes.iter().for_each(|line| eprintln!("AzCI: {}", plain(line)));
    if native.is_some() {
        own_lane::in_its_box(&repo_of_lane, &opened.rules)?;
    }
    let own_door = native.is_some() && crate::door_guest::native_has_one();
    if let Some(line) = door.as_ref().and_then(no_door_line) {
        eprintln!("AzCI: {}", plain(&line));
    }
    if native.is_some() && !own_door {
        eprintln!("AzCI: the jobs have no network: azci has no door for native jobs on this machine (a proxy is set in its variables, or the roots that it trusts are not found)");
    } else if (doors || own_door) && opened.takes_derived() {
        let read: Vec<PathBuf> = files.iter().map(|file| read_from(root, file, options, word)).collect();
        let derived = crate::azci_derive::of_run(&store.root, root, &read, pull.then_some(at));
        derived.told().for_each(|line| eprintln!("AzCI: {}", plain(line)));
        (opened.rules.derived, opened.hosts) = (derived.hosts, Hosts::Read);
    }
    // with the token of the user the calls go to GitHub, and a script writes there only when azci.json says so
    let answers = (doors || own_door) && (!given.contains(crate::action_context::TOKEN) || opened.rules.github() == crate::azci_json::Answer::GitHub);
    let has_gh = if native.is_some() { own_lane::folder_of("gh").is_some() } else { catalogue.get("gh").is_some_and(|tool| tool.state == crate::catalogue::State::Built) };
    let listing = listing.answering(answers, has_gh);
    // nobody knows who wrote a pull request: it gets the secrets that a person names on the command line and no other
    let from_stores = if pull { Vec::new() } else { opened.rules.from_stores() };
    // `--pages-to` of this one run counts more than what azci.json says for all
    let pages_to = options.pages_to.as_deref().filter(|_| is_free);
    if options.pages_to.is_some() && pages_to.is_none() {
        left.push(Left { number: None, step: "--pages-to".to_string(), cause: Cause::NoDeployStep, what: format!("the pages stay here: {stands}"), agreed: end::Agreed::No });
        eprintln!("AzCI: the pages stay here: {stands}");
    }
    let site = if pull || options.pages_to.is_some() { None } else { opened.rules.deploy().cloned() };
    let listing = listing.with_pages(pages_to.is_some() || site.is_some());
    let started_at = native.clone().or_else(|| head.clone().ok()).or_else(|| crate::github::Facts::of(root).field("sha").map(str::to_string));
    // the workflow that makes the pages
    let mut uploads: Option<String> = None;
    let mut entries: Vec<Entry> = Vec::new();
    // the members are asked once for each processor that this machine lacks
    let mut who: BTreeMap<crate::workflow::Arch, String> = BTreeMap::new();
    // what the restore steps of the step cache would say: only a plan that is shown asks the index of the entries
    let mut step_lines: Vec<String> = Vec::new();
    let mut versions = tool_version::Told::default();
    let mut step_cache = options.dry.then(|| {
        let run_info = crate::step_plan::Run::for_event(root, event.as_ref().map(|e| e.name.as_str()), at.map(RunRef::full), options.bust.clone()).kept_for(&opened.kept_for);
        (crate::step_plan::open_cache(Worker::of(store)), run_info)
    });
    for file in &files {
        // the file of the commit that is run, and not of the folder that the command was typed in
        let read = read_from(root, file, options, word);
        let (workflow, _) = check::read_for(&read, event.as_ref(), at, true)?;
        let reach = if doors { crate::door_reach::Reach::new(opened.rules.clone(), crate::azci_json::name_of_workflow(root, &read)) } else { crate::door_reach::Reach::none() };
        let mut report = check::check_reaching(&workflow, &catalogue, Some(root), reach.with_pages(listing.has_pages()).with_services(loopback));
        if report.is_cut {
            return Err(format!("{}: too large for a check, and a job of it that cannot run here would start", of_file(file)));
        }
        // a secret that is handed over is no reason to leave the job to GitHub, where the job reads it in a way that works here
        without_what_is_given(&workflow, &mut report, &|name| !opened.rules.keys.contains(name) && ((own_door && name == crate::action_context::TOKEN) || given.contains(name)));
        without_what_stays_out(&workflow, &mut report, &listing);
        let verdicts = verdict::judge(&workflow, &report, &table, &catalogue, None);
        uploads = uploads.or_else(|| workflow.jobs.iter().any(ci_pages::uploads).then(|| of_file(file)));
        let from = entries.len();
        entries.extend(entries_of(file, &workflow, &report, &verdicts, &catalogue, &listing));
        for (_, job) in entries[from..].iter().zip(&workflow.jobs).filter(|(entry, _)| loopback && entry.fate == Fate::Run) {
            crate::services::told(&job.services).iter().for_each(|line| eprintln!("AzCI: {}: {}", job.id, plain(line)));
        }
        if native.is_some() {
            for (entry, job) in entries[from..].iter_mut().zip(&workflow.jobs) {
                entry.fate = own_lane::fate(&workflow, job, verdicts.jobs.iter().find(|v| v.job == job.key), &listing);
                if let (Fate::Block(why), Some(_)) = (&mut entry.fate, own_lane::other_processor(job)) {
                    let arch = job.platform.arch;
                    let who = who.entry(arch).or_insert_with(|| crate::processor::who_has(store, arch));
                    why.push_str(&format!(". {who}. Without --native its steps run in WASM, where the processor does not matter"));
                }
                // the programs are those of this machine
                entry.tools.clear();
                entry.targets.clear();
                entry.stays = Some("a native job runs on the machine that starts the run".to_string());
                // its place has every file of the commit, whatever its checkout step names, or without one
                entry.reads = ci_cache::Reads::Whole;
            }
        }
        for (entry, job) in entries[from..].iter_mut().zip(&workflow.jobs).filter(|(entry, _)| entry.fate == Fate::Run) {
            if let Err(why) = opened.rules.may_enter(&job.environment) {
                entry.fate = Fate::Block(why);
            }
        }
        let ours = |program: Program| if native.is_some() { own_lane::own_versions(program) } else { catalogue.get(program.tool()).filter(|entry| !entry.version.is_empty()).map(|entry| Ours::of_tool(program, &entry.version)).into_iter().collect() };
        for (_, job) in entries[from..].iter().zip(&workflow.jobs).filter(|(entry, _)| entry.fate == Fate::Run) {
            // a plan that cannot be made has blocked the job already
            if let Ok(plan) = job_run::plan_with(&workflow, job, Unknown::Skip, &listing) {
                versions.add(&job.id, &tool_version::of_plan(&plan, &ours));
            }
        }
        if let Some((cache, run_info)) = step_cache.as_mut() {
            step_lines.extend(crate::step_plan::lines_for(&workflow, root, &mut **cache, run_info));
        }
    }
    versions.lines().for_each(|line| eprintln!("AzCI: {}", plain(&line)));
    tell_apart(&mut entries);
    if entries.len() > MOST_JOBS {
        return Err(format!("{} jobs: at most {MOST_JOBS} are run at once", entries.len()));
    }
    let pages = pages_to.map(|text| ci_pages::Target::parse(text, options.pages_percent)).transpose()?;
    if pages.is_some() {
        ci_pages::check(&entries)?;
    }
    // the jobs of the own lane take turns by their places
    let slots = options.parallel.unwrap_or_else(|| if native.is_some() { entries.len() } else { plan::slots_here() as usize }).clamp(1, MOST_SLOTS);
    // the print of each job: what makes a job the same as one that passed before
    let mut at_start = None;
    let mut about = about_event(event.as_ref(), at);
    if native.is_some() {
        // what passed on one processor says nothing about another
        about.push_str(&format!(" native {}", plan::arch_name(plan::this_arch())));
    }
    // a pass of a pull request counts for that pull request only: one whose branch is called `main` still leaves the main branch to be tested
    about.push_str(&format!(" kept for {}", opened.kept_for.folder().display()));
    let tree = match &native {
        Some(sha) => ci_cache::Tree::of_commit(root, sha),
        None => ci_cache::Tree::read(root),
    };
    match tree {
        Ok(tree) => {
            // a job that lost a host, or got one, is another job; the other jobs of the run stay the same
            let about = |entry: &Entry| format!("{about} reaches {}", opened.rules.of_job(&Who::job(root, &entry.file, &entry.key)).reaches());
            let prints = ci_cache::prints(&entries, &tree, root, &ci_cache::engine_mark(), &about);
            for (entry, print) in entries.iter_mut().zip(prints) {
                entry.print = print;
            }
            at_start = options.reference.is_none().then(|| (root.to_path_buf(), tree));
        }
        Err(why) => eprintln!("AzCI: no job is left out as unchanged: {why}"),
    }
    let memory = ci_cache::Files {
        dir: store.root.join("ci").join("memory"),
        run,
        run_dir: dir.to_path_buf(),
        dircache: Shelf::of(&crate::nodehome::node_dir()?, None, &opened.repository, &opened.kept_for),
        here: "here".to_string(),
        at_start,
    };
    let mut withheld: BTreeMap<String, Vec<Withheld>> = BTreeMap::new();
    for entry in &mut entries {
        let lost: Vec<Withheld> = opened.withheld.iter().filter(|one| native.is_none() && entry.secrets.contains(&one.secret)).cloned().collect();
        lost.iter().for_each(|one| eprintln!("AzCI: {}: {}", entry.id, plain(&one.to_string())));
        if !lost.is_empty() {
            withheld.insert(entry.id.clone(), lost);
        }
        // azci signs the pages itself: no job gets the key
        entry.secrets.retain(|name| native.is_none() && !opened.rules.keys.contains(name) && given.contains(name));
    }
    let sent = Sent {
        repository: opened.repository.clone(),
        commit: head.clone().unwrap_or_default(),
        file: crate::azci_json::text_of(root)?.as_deref().map(crate::azci_json::digest_of),
        known: opened.known,
        asks: BTreeSet::new(),
        by_person: if by_person { wanted.names.iter().cloned().collect() } else { Default::default() },
    };
    // another machine gets a job with the lines of that job
    let mut sent_of: BTreeMap<String, Sent> = BTreeMap::new();
    for entry in &mut entries {
        let sent = sent.of_job(&opened.rules, &Who::job(root, &entry.file, &entry.key));
        let needs_a_look = !sent.asks.is_empty() || !given.is_empty();
        // what another machine does not know
        let here = if !options.inputs.is_empty() {
            Some("the run has inputs, and they are on the machine that starts it")
        } else if needs_a_look && Path::new(&sent.repository).is_absolute() {
            Some("another machine cannot fetch the repository: it has no address")
        } else if json!(sent).to_string().len() > MOST_SENT {
            Some("what azci.json says for it is too long for another machine")
        } else if pull {
            Some("the branch that the change goes to says its hosts, and it is on the machine that starts the run")
        } else {
            None
        };
        if entry.stays.is_none() {
            entry.stays = here.map(str::to_string);
        }
        sent_of.insert(entry.id.clone(), sent);
    }
    let use_memory = options.leaves_out_unchanged_jobs();
    let mesh = Mesh::ask(store, if native.is_some() { Some("here") } else { options.node.as_deref() })?;
    let alone = options.node.as_deref().is_some_and(|n| n != "here");
    let knows = |entry: &Entry, node: &str| ci_cache::knows(&memory, entry, node);
    let names: Vec<&str> = (!alone).then_some("here").into_iter().chain(mesh.members().iter().map(|m| m.name.as_str())).collect();
    let places = (if alone { 0 } else { slots } + mesh.members().iter().map(|m| places_of(m)).sum::<usize>()).min(options.parallel.unwrap_or(usize::MAX));
    if options.dry {
        let expected = expected_compile(root, &entries);
        if options.json {
            let mut document = dry_json(&label, &entries, places, &names, &memory, use_memory);
            if let Some(object) = document.as_object_mut() {
                if !step_lines.is_empty() {
                    object.insert("step_cache".to_string(), json!(step_lines));
                }
                if let Some((found, cpu)) = &expected {
                    object.insert("expected_compile".to_string(), found.to_json(cpu));
                }
            }
            crate::say(&serde_json::to_string_pretty(&document).map_err(|e| e.to_string())?);
        } else {
            crate::say(&dry_text(&label, &entries, places, &names, &memory, use_memory));
            for line in &step_lines {
                crate::say(&format!("  {line}"));
            }
            if let Some((found, cpu)) = &expected {
                crate::say(&crate::cache_meta::expected_text(found, cpu));
            }
        }
        return Ok(0);
    }
    let Some(run) = run else { return Err("a run has no code".to_string()) };
    let began = Instant::now();
    let began_s = crate::clock::now_s();
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut spawner = Spawner {
        exe,
        root: root.to_path_buf(),
        dir: dir.to_path_buf(),
        no_cache: options.no_cache,
        event: event.as_ref().map(|e| e.name.clone()),
        reference: at.cloned(),
        bust: options.bust.clone(),
        jobserver: None,
        store: Some(store.clone()),
        secrets: ci_secrets::Held::default(),
        loaded: Rc::new(Loaded { withheld: Vec::new(), ..opened.clone() }),
        withheld: withheld.clone(),
        inputs: None,
        native_at: native,
        judge: Rc::default(),
    };
    if !options.inputs.is_empty() {
        let file = dir.join(INPUTS_FILE);
        crate::private::write(&file, json!(options.inputs).to_string()).map_err(|e| format!("{}: {e}", file.display()))?;
        spawner.inputs = Some(file);
    }
    // the research scheduler: off unless the machine's ci.toml says `[sched] on = true`; then one pool of tokens for all jobs
    let sched = crate::sched::Config::load(&store.root);
    let mut host = if sched.on { start_sched(&store.root, &sched) } else { None };
    spawner.jobserver = host.as_ref().map(|h| h.auth());
    // the checkout of `--ref` is a folder of the run: the repository is the one the command was typed in
    let repository = check::repo_root().unwrap_or_else(|| root.to_path_buf());
    let on = at.and_then(|r| match r.what() {
        ci_ref::Kind::Branch(name) => Some(name.to_string()),
        _ => None,
    });
    let ids: Vec<&str> = entries.iter().map(|e| e.id.as_str()).collect();
    let named = |file: &PathBuf| if file.is_absolute() { file.strip_prefix(root).unwrap_or(file).display().to_string() } else { file.display().to_string() };
    let origin = crate::github::origin(&repository);
    let subject = own_lane::subject_of(root);
    let more = json!({
        "subject": subject, "kept_for": opened.kept_for,
        "number": next_number(store, run, origin.as_deref()), "origin": origin, "sha": crate::github::Facts::of(root).field("sha"), "event_name": event.as_ref().map_or("push", |event| event.name.as_str()),
        "files": files.iter().map(named).collect::<Vec<_>>(), "name": files.first().filter(|_| files.len() == 1).map(|file| job_run::workflow_name(&root.join(file).display().to_string())),
    });
    crate::runs_view::note_run(dir, &label, &repository, on.as_deref(), &ids, more);
    // the values of the secrets, once for this machine and for each member: a member gets only what it may see
    let makes_pages = uploads.is_some();
    if let Some(file) = uploads.filter(|_| site.is_some() && !entries.iter().any(|entry| entry.pages.is_some())) {
        let pages = Left { number: None, step: file, cause: Cause::NoDeployStep, what: "the pages stay here: no job of this run has actions/deploy-pages".to_string(), agreed: end::Agreed::No };
        eprintln!("AzCI: {}", pages.told());
        left.push(pages);
    }
    if let Some(one) = opened.withheld.iter().find(|one| makes_pages && Some(&one.secret) == site_key.as_ref()) {
        eprintln!("AzCI: the pages stay here: {}", plain(&one.to_string()));
        left.push(Left { number: None, step: "pages.deploy".to_string(), cause: Cause::NoDeployStep, what: format!("the pages stay here: {one}"), agreed: end::Agreed::No });
    }
    let site = site.filter(|_| entries.iter().any(|entry| entry.pages.is_some()));
    // how the pages are served stands in the commit, not in what a job made: read before the jobs start
    let site_files = if pages.is_some() || site.is_some() {
        let built = match (&head, &changed) {
            (Ok(sha), Ok(0)) => ci_handover::Built::Commit { root, sha },
            // with changes that no commit has, or without a repository: the files as they lie there
            (Ok(_) | Err(_), _) => ci_handover::Built::Folder(root),
        };
        ci_handover::find_all(built, &entries)
    } else {
        ci_handover::Files::new()
    };
    for file in site_files.values() {
        match file {
            Ok(file) => file.note().into_iter().for_each(|note| eprintln!("AzCI: {}", plain(&note))),
            Err(why) => eprintln!("AzCI: {}", plain(&format!("the pages will not be deployed: {}", why.text()))),
        }
    }
    // read apart from the secrets of the jobs: they run without it
    let key = site.as_ref().map(|site| {
        let from: Vec<_> = from_stores.iter().filter(|(name, ..)| *name == site.secret && !wanted.names.contains(name)).cloned().collect();
        let names: Vec<String> = wanted.names.iter().filter(|name| **name == site.secret).cloned().collect();
        let store = wanted.store.clone().filter(|_| !names.is_empty());
        let wanted = crate::secrets::Wanted { names, store, read_by_tools: Vec::new(), ..wanted.clone() };
        let got = crate::secrets::for_run_from(&wanted, &from, &[]).and_then(|all| all.into_iter().next().unwrap_or_else(|| Ok(Default::default())));
        ci_secrets::Held::of(got).value(&site.secret)
    });
    let from_read: Vec<_> = from_stores.into_iter().filter(|(name, ..)| entries.iter().any(|entry| entry.secrets.contains(name))).collect();
    let machines: Vec<String> = mesh.members().iter().map(|m| m.name.clone()).collect();
    let held: Vec<ci_secrets::Held> = crate::secrets::for_run_from(&wanted, &from_read, &machines)?
        .into_iter()
        .zip(std::iter::once("here").chain(machines.iter().map(String::as_str)))
        .map(|(got, name)| {
            let reads_one = entries.iter().any(|entry| !entry.secrets.is_empty());
            if let Some(why) = got.as_ref().err().filter(|_| reads_one) {
                eprintln!("AzCI: {}", plain(&format!("{name} gets no job that reads a secret: {why}")));
            }
            let held = ci_secrets::Held::of(got);
            for (secret, why) in held.denied() {
                eprintln!("AzCI: {}", plain(&format!("{name} gets no job that reads {secret}: {why}")));
            }
            held
        })
        .collect();
    let mut hidden: Vec<String> = held.iter().flat_map(ci_secrets::Held::hidden).collect();
    let mut held = held.into_iter();
    spawner.secrets = held.next().unwrap_or_default();
    let snapshot = if mesh.members().is_empty() { None } else { Some(Rc::new(Snapshot::new(crate::file_worker::Worker::of(store)?, root, dir, options.reference.is_some())?)) };
    let (attempts, tools) = (Rc::default(), Rc::default());
    let sent = Rc::new(sent_of);
    let mut away: Vec<Away> = snapshot
        .iter()
        .flat_map(|snapshot| mesh.members().iter().map(move |member| (snapshot, member)))
        .map(|(snapshot, member)| Away {
            store: store.clone(),
            member: member.clone(),
            run: run.to_string(),
            dir: dir.to_path_buf(),
            snapshot: snapshot.clone(),
            no_cache: options.no_cache,
            bust: options.bust.clone(),
            variables: ci_remote::variables_of(root, spawner.event.as_deref(), at),
            attempts: Rc::clone(&attempts),
            tools: Rc::clone(&tools),
            secrets: held.next().unwrap_or_default(),
            judge: Rc::clone(&spawner.judge),
            sent: Rc::clone(&sent),
        })
        .collect();
    let mut nodes: Vec<Node> = Vec::new();
    if !alone {
        nodes.push(Node { name: "here".to_string(), slots, launcher: &mut spawner });
    }
    nodes.extend(away.iter_mut().map(|one| Node { name: one.member.name.clone(), slots: places_of(&one.member), launcher: one }));
    let limits = Limits { at_once: options.parallel.unwrap_or(usize::MAX), ..Limits::default() };
    let mut done = drive_patient(&entries, &mut nodes, &knows, &memory, use_memory, limits, &mut |running| {
        if let Some(host) = host.as_mut() {
            host.tick(running, crate::clock::now_ms(), &sched);
        }
        std::thread::sleep(PAUSE)
    });
    drop(nodes);
    if let Some(snapshot) = &snapshot {
        snapshot.forget();
    }
    // the machine that ran a job does not know what was approved here
    for (entry, one) in entries.iter().zip(&mut done) {
        let named = opened.rules.passes_without(&entry.file.display().to_string(), &entry.key);
        one.judge_again(|left| left.iter_mut().for_each(|one| one.agree(&named)));
    }
    if not_cancelled(dir).is_ok() {
        if let Some(target) = pages {
            ci_pages::publish(&crate::file_worker::Worker::of(store), dir, &entries, &site_files, &mut done, &|folder| ci_pages::azproxy(&target.arguments(folder)));
        }
        if let Some(site) = site {
            let to = ci_pages::Site { host: site.site.clone(), how: site.how, commit: started_at };
            // a preview shows any state; a version for everybody is a commit, in a run that its branch starts
            let shut = if site.how == crate::azci_json::How::Preview {
                None
            } else if word.is_none() {
                Some(format!("{} is for azci run ci:EVENT, which runs the workflows that the branch starts", site.how.word()))
            } else if options.native || options.reference.is_some() {
                None
            } else {
                match &changed {
                    Ok(0) => None,
                    Ok(changed) => Some(format!("{} is for a commit, and {changed} files had changes that no commit has", site.how.word())),
                    Err(why) => Some(format!("{} is for a commit, and azci cannot say whether the files are those of one: {why}", site.how.word())),
                }
            };
            ci_pages::publish(&crate::file_worker::Worker::of(store), dir, &entries, &site_files, &mut done, &|folder| match (&shut, &key) {
                (Some(why), _) => Err(why.clone()),
                (None, Some(Ok(key))) => to.deploy(folder, key, &dir.join("azproxy")),
                (None, Some(Err(why))) => Err(why.clone()),
                (None, None) => Err(format!("the run has no {}", site.secret)),
            });
        }
    }
    let wall = began.elapsed().as_secs();
    // the longest first: a secret that holds another one is blanked whole
    hidden.sort_by_key(|text| std::cmp::Reverse(text.len()));
    hidden.dedup();
    let missing = match crate::ci_outputs::write_list(dir, run, &label, &entries, &done, &hidden) {
        Ok(mut list) if logs_to.is_some() || artifacts_to.is_some() => crate::ci_outputs::send(store, dir, &mut list, logs_to, artifacts_to, &crate::ci_vouch::Voucher::Here),
        Ok(_) => Vec::new(),
        Err(why) => vec![format!("the list of the files of the run: {why}")],
    };
    let cancelled = dir.join("cancelled").exists();
    // what was asked for did not arrive: the jobs may be green, the run is not
    let own = left.iter().cloned().map(Part::LeftOut).chain(missing.iter().map(|_| Part::Failed)).chain(cancelled.then_some(Part::Cancelled));
    let verdict = verdict_of(&entries, &done, own);
    let mut document = summary_json(run, &label, &entries, &done, &verdict, &left, &missing, wall);
    // the hosts that the doors of the jobs have refused, each with the line that opens it
    let refused = crate::door_log::refused(&store.root, &run.to_string(), began_s.saturating_mul(1000));
    let closed: Vec<_> = refused.into_iter().filter(|one| crate::azci_json::is_host(&one.host)).collect();
    document["withheld"] = withheld.iter().flat_map(|(job, list)| list.iter().map(move |one| json!({"job": job, "secret": one.secret, "stands": one.stands}))).collect();
    document["shut"] = json!(opened.shut);
    document["closed"] = closed.iter().map(|one| json!({"host": one.host, "job": one.job, "step": one.step, "label": one.label})).collect();
    let text = serde_json::to_string_pretty(&document).map_err(|e| e.to_string())?;
    // `azci watch`, `azci status` and the watcher read the summary: a run without one is no green run
    let kept = crate::fsio::write_whole(&dir.join("run.json"), format!("{text}\n"));
    if options.json {
        crate::say(&text);
    } else {
        crate::say(&summary(run, &label, &entries, &done, places, wall));
        if let Some(line) = compile_cache_line(began_s) {
            crate::say(&line);
        }
        left.iter().for_each(|one| crate::say(&format!("left out: {}", one.told())));
        missing.iter().for_each(|line| crate::say(&format!("missing: {line}")));
        closed.iter().for_each(|one| crate::say(&plain(&one.told())));
    }
    kept.map_err(|why| format!("the summary of the run was not kept: {why}"))?;
    // the one who cancels it can be as late as this
    Ok(if dir.join("cancelled").exists() { Verdict::Cancelled.exit_code() } else { verdict.exit_code() })
}

/// The workflow file as it is read: with `--ref` the file of that commit, and not of the folder that the command was typed in.
fn read_from(root: &Path, file: &Path, options: &Arguments, word: Option<&str>) -> PathBuf {
    if options.reference.is_some() && word.is_none() && file.is_relative() { root.join(file) } else { file.to_path_buf() }
}

/// The number of a run among those of its repository on this machine, as `run_number` counts them.
fn next_number(store: &Store, own: Code, origin: Option<&str>) -> u64 {
    let folders = fs::read_dir(store.root.join("ci")).into_iter().flatten().flatten().filter(|entry| entry.file_name().to_str() != Some(&own.to_string()));
    let abouts = folders.map(|entry| crate::runs_view::about(&entry.path())).filter(|about| about["origin"].as_str() == origin);
    abouts.filter_map(|about| about["number"].as_u64()).max().unwrap_or(0).saturating_add(1)
}

/// What the print of a job knows of the event: the inputs of a dispatch too.
fn about_event(event: Option<&Event>, at: Option<&RunRef>) -> String {
    let about = ci_cache::about(event.map(|event| event.name.as_str()), at);
    match event.filter(|event| !event.inputs.is_empty()) {
        Some(event) => format!("{about} {}", json!(event.inputs)),
        None => about,
    }
}

/// The file that the process of a run holds locked.
const LOCK: &str = "run.lock";
/// The mark in the folder of a run whose process ended before it wrote a summary. The watcher that started the run puts it there, together with
/// `cancelled`: no job of the run starts any more.
pub const DIED: &str = "died";

/// How many jobs a machine of the network takes at once. One that has not answered yet gets one place until it does.
fn places_of(member: &ci_remote::Member) -> usize {
    member.now().slots.max(1)
}

/// The other machines of the run: every member of the network, the one that `--node` names, or none.
struct Mesh {
    #[cfg(feature = "mesh")]
    fleet: Option<crate::mesh::net::ci_net::Fleet>,
}

impl Mesh {
    #[cfg(feature = "mesh")]
    fn ask(store: &Store, node: Option<&str>) -> Result<Mesh, String> {
        if node == Some("here") {
            return Ok(Mesh { fleet: None });
        }
        let mut fleet = crate::mesh::net::ci_net::Fleet::start(store)?;
        if let Some(name) = node {
            fleet.members.retain(|m| m.name == name);
            if fleet.members.is_empty() {
                return Err(format!("no member called {name:?}: `azci list` lists them"));
            }
        }
        for member in &fleet.members {
            if let Err(why) = member.fits().map_err(|why| why.to_string()).and_then(|()| member.open()) {
                eprintln!("AzCI: {}", plain(&format!("{}: {why}", member.name)));
            }
        }
        Ok(Mesh { fleet: Some(fleet) })
    }

    #[cfg(not(feature = "mesh"))]
    fn ask(_: &Store, node: Option<&str>) -> Result<Mesh, String> {
        match node {
            Some(name) if name != "here" => Err(format!("--node {name}: this build of azci has no mesh")),
            _ => Ok(Mesh {}),
        }
    }

    fn members(&self) -> &[ci_remote::Member] {
        #[cfg(feature = "mesh")]
        return self.fleet.as_ref().map_or(&[], |fleet| &fleet.members);
        #[cfg(not(feature = "mesh"))]
        &[]
    }
}

/// How a run is.
#[derive(Clone, Debug, PartialEq)]
pub enum RunState {
    Running,
    /// It has a summary.
    Done(Value),
    /// With the summary of what ended before, when there is one.
    Cancelled(Value),
    /// The process that drove it is gone and left no summary, or one that cannot be read: nothing is known, so it did not pass.
    Lost,
}

/// How the run in the folder `dir` is.
pub fn run_state(dir: &Path) -> RunState {
    let summary = || match fs::read_to_string(dir.join("run.json")) {
        Err(_) => None,
        Ok(text) => Some(serde_json::from_str::<Value>(&text).ok().filter(|doc| doc["jobs"].is_array())),
    };
    let of = |found: Option<Value>| found.map_or(RunState::Lost, RunState::Done);
    if dir.join(DIED).exists() {
        return summary().map_or(RunState::Lost, of);
    }
    if dir.join("cancelled").exists() {
        return RunState::Cancelled(summary().flatten().unwrap_or(Value::Null));
    }
    if let Some(found) = summary() {
        return of(found);
    }
    let lock = dir.join(LOCK);
    if !lock.exists() || !matches!(crate::fsio::lock_file(&lock), Ok(Some(_))) {
        return RunState::Running;
    }
    // the lock is free: the process ended, perhaps a moment ago and with a summary
    summary().map_or(RunState::Lost, of)
}

/// Whether the run is still going: its folder is there, and it has neither a summary nor a cancel, and its process is alive.
pub fn is_going(store: &Store, run: Code) -> bool {
    let dir = store.root.join("ci").join(run.to_string());
    dir.is_dir() && run_state(&dir) == RunState::Running
}

/// The exit code that the summary of a run stands for. One that cannot be read says nothing, so the run did not pass.
fn exit_of(doc: &Value) -> u8 {
    end::of_run(doc).unwrap_or_else(|why| {
        eprintln!("AzCI: {}", plain(&why));
        Verdict::Lost
    })
    .exit_code()
}

/// A guest job that a CI job has going, and the CI job itself, are stopped. A job on another machine is stopped there.
pub(crate) fn stop_workspace(store: &Store, code: Code) -> bool {
    let Ok(job) = store.job(code) else { return false };
    if crate::remote::node_of(&job).is_some() {
        let _ = runner::cancel(&job);
        return true;
    }
    if !job.state().status.is_final() {
        let _ = job.request_cancel();
    }
    own_lane::stop(&job);
    if let Some(step) = fs::read_to_string(job.dir.join("current")).ok().and_then(|t| Code::parse(t.trim())).and_then(|c| store.job(c).ok()) {
        let _ = runner::cancel(&step);
    }
    if !job.state().status.is_final() {
        let _ = job.write_state(&crate::job::State::new(Status::Cancelled));
    }
    true
}

/// Stops a run: the `azci job` of each of its jobs, the guest job each has going, and the `azci run` that drives them. The number
/// of jobs that were stopped.
pub fn cancel_run(store: &Store, run: Code) -> Result<usize, String> {
    let dir = store.root.join("ci").join(run.to_string());
    if !dir.is_dir() {
        return Err(format!("there is no run {run}"));
    }
    // first, so that the run starts no other job meanwhile
    crate::private::write(&dir.join("cancelled"), "").map_err(|e| format!("{}: {e}", dir.display()))?;
    let files: Vec<(String, String)> = fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            (name.ends_with(".pid") || name.ends_with(".code")).then(|| (name, read_capped(&e.path(), MOST_CONTROL_BYTES)))
        })
        .collect();
    // the jobs first, so that no job starts again, then the driver
    for (name, _) in files.iter().filter(|(n, _)| n.ends_with(".pid") && n != "run.pid") {
        end_noted(&dir.join(name));
    }
    let mut stopped = 0;
    for (_, text) in files.iter().filter(|(n, _)| n.ends_with(".code")) {
        if Code::parse(text.trim()).is_some_and(|c| stop_workspace(store, c)) {
            stopped += 1;
        }
    }
    end_noted(&dir.join("run.pid"));
    Ok(stopped)
}

/// Ends the process that a pid file of a run names, with what it started. A number that another program has by now is left alone.
fn end_noted(file: &Path) {
    let not_known = |why: &str| eprintln!("AzCI: {}", plain(&format!("a process of the run may go on: {why}")));
    match process_id::note_in(file) {
        Note::Named(process) => match process.runs() {
            Runs::Yes => {
                system::kill_group(process.number());
            }
            Runs::No => {}
            Runs::NotKnown(why) => not_known(&why.to_string()),
        },
        Note::NotThere => {}
        Note::NotKnown(why) => not_known(&why),
    }
}

/// The runs, newest first, or one run with its jobs.
pub fn status_text(store: &Store, run: Option<Code>) -> Result<String, String> {
    let root = store.root.join("ci");
    let state_of = |dir: &Path| -> (String, Value) {
        match run_state(dir) {
            RunState::Done(doc) => (end::of_run(&doc).map_or_else(|why| format!("{} ({why})", Standing::Lost.word()), |verdict| verdict.word().to_string()), doc),
            RunState::Cancelled(doc) => (Standing::Cancelled.word().to_string(), doc),
            RunState::Lost => (format!("{} (the azci that drove it ended without a summary{})", Standing::Lost.word(), went_away(dir).text()), Value::Null),
            RunState::Running => (Standing::Running.word().to_string(), Value::Null),
        }
    };
    if let Some(run) = run {
        let dir = root.join(run.to_string());
        if !dir.is_dir() {
            return Err(format!("there is no run {run}"));
        }
        let (state, doc) = state_of(&dir);
        let mut lines = vec![format!("run {run}: {state}{}", doc["event"].as_str().map_or(String::new(), |e| format!(" ({e})")))];
        for job in doc["jobs"].as_array().into_iter().flatten() {
            let number = job["job"].as_str().map_or(String::new(), |n| format!("  job {n}"));
            let (word, reason) = match Final::of_row(job) {
                Ok((end, without)) if without.is_empty() => (end.word(), end.reason()),
                Ok((end, without)) => (end.word(), format!("passed without: {}", end::told(&without))),
                Err(why) => (Standing::Lost.word(), why),
            };
            let reason = if reason.is_empty() { String::new() } else { format!("  {reason}") };
            lines.push(format!("  {}  {word}{number}{reason}", job["id"].as_str().unwrap_or("")));
        }
        // what is no job of the run
        lines.extend(end::left_of_json(&doc["left_out"]).unwrap_or_default().iter().map(|one| format!("  left out: {}", one.told())));
        lines.extend(doc["missing"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|line| format!("  missing: {line}")));
        if doc.is_null() {
            lines.extend(places(store, &dir));
        }
        return Ok(plain(&lines.join("\n")));
    }
    // newest first: by the time the folder was made
    let mut runs: Vec<(std::time::SystemTime, Code)> = fs::read_dir(&root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some((e.metadata().and_then(|m| m.modified()).ok()?, Code::parse(e.file_name().to_str()?)?)))
        .collect();
    runs.sort_unstable_by(|a, b| b.cmp(a));
    if runs.is_empty() {
        return Ok("no runs yet".to_string());
    }
    let lines: Vec<String> = runs
        .iter()
        .take(10)
        .map(|(_, run)| {
            let (state, doc) = state_of(&root.join(run.to_string()));
            let ends: Vec<Standing> = doc["jobs"].as_array().into_iter().flatten().map(|job| Standing::named(job["state"].as_str().unwrap_or(""))).collect();
            let sums = if doc.is_null() { String::new() } else { format!("  {}", counts(&ends)) };
            format!("run {run}  {state}{sums}")
        })
        .collect();
    Ok(lines.join("\n"))
}

/// The jobs of a run without a summary: where each one runs, its code and how it is.
fn places(store: &Store, dir: &Path) -> Vec<String> {
    let mut lines: Vec<String> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let at: Value = serde_json::from_str(&read_capped(&e.path(), 4096)).ok().filter(|_| name.ends_with(".on"))?;
            let code = Code::parse(read_capped(&dir.join(format!("{}.code", name.strip_suffix(".on")?)), MOST_CONTROL_BYTES).trim());
            let state = code.and_then(|code| store.job(code).ok()).map_or("starting", |job| job.state().status.name());
            let job = code.map_or(String::new(), |code| format!("  job {code}"));
            Some(format!("  {}  {state} on {}{job}", at["id"].as_str()?, at["node"].as_str()?))
        })
        .collect();
    lines.sort();
    lines
}

/// The code of a CI run (the one `azci run ci:push` prints) that the first word of `rest` is; `None` for a job code and for words that
/// are no code. `status`, `watch` and `cancel` answer for a run when it is one.
pub fn run_of(store: &Store, rest: &[String]) -> Option<Code> {
    let code = Code::parse(rest.first()?)?;
    store.root.join("ci").join(code.to_string()).is_dir().then_some(code)
}

/// The lines of `azci status` for the runs that are going: one line each, at most five.
pub fn going_lines(store: &Store) -> Vec<String> {
    let root = store.root.join("ci");
    let mut going: Vec<(std::time::SystemTime, Code)> = fs::read_dir(&root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some((e.metadata().and_then(|m| m.modified()).ok()?, Code::parse(e.file_name().to_str()?)?)))
        .filter(|(_, run)| is_going(store, *run))
        .collect();
    going.sort_unstable_by(|a, b| b.cmp(a));
    going.iter().take(5).map(|(_, run)| format!("run {run}  running  (azci watch {run} follows it, azci cancel {run} stops it)")).collect()
}

/// `azci watch RUN [--timeout T] [--json]`: a line each time the run changes, until it has ended or the time is out. The exit code is the
/// one of the run ([`Verdict::exit_code`]), 10 when the time ran out.
pub fn watch_run(store: &Store, rest: &[String]) -> Result<u8, String> {
    let args = crate::follow::parse_watch(rest)?;
    let [run] = args.ids.as_slice() else { return Err("azci watch follows the jobs of one run (azci watch RUN) or any number of jobs (azci watch JOB JOB)".to_string()) };
    if args.hook.is_some() {
        return Err("--hook goes with the code of a job: azci watch JOB --hook COMMAND".to_string());
    }
    for note in &args.notes {
        eprintln!("AzCI: {note}");
    }
    let dir = store.root.join("ci").join(run.to_string());
    let began = Instant::now();
    let mut last = String::new();
    loop {
        // read once, before the text: a run that ends between the two is seen at the next look
        let state = run_state(&dir);
        let text = status_text(store, Some(*run))?;
        if text != last {
            if args.json {
                let state = match &state {
                    RunState::Running => Standing::Running,
                    RunState::Done(doc) => end::of_run(doc).map_or(Standing::Lost, |verdict| verdict.standing()),
                    RunState::Cancelled(_) => Standing::Cancelled,
                    RunState::Lost => Standing::Lost,
                }
                .word();
                crate::say(&json!({"v": SUMMARY, "run": run.to_string(), "state": state, "text": text}).to_string());
            } else {
                crate::say(&text);
            }
            last = text;
        }
        match state {
            RunState::Running => {}
            RunState::Done(doc) => return Ok(exit_of(&doc)),
            RunState::Cancelled(_) => return Ok(Verdict::Cancelled.exit_code()),
            RunState::Lost => return Ok(Verdict::Lost.exit_code()),
        }
        if args.timeout.is_some_and(|limit| began.elapsed() >= limit) {
            return Ok(crate::follow::STILL_RUNNING);
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// The host's pool for a run with `[sched] on`, in the `sched` folder of the AzCI folder. A host that cannot give it (no PSI, no
/// FIFO) is said once and the run keeps its fixed slots.
fn start_sched(root: &Path, config: &crate::sched::Config) -> Option<crate::sched::HostSched<crate::sched_psi::Proc>> {
    let cores = std::thread::available_parallelism().map_or(1, |n| u32::try_from(n.get()).unwrap_or(u32::MAX));
    match crate::sched::HostSched::start(&root.join("sched"), cores, crate::sched_psi::Proc, config) {
        Ok(host) => {
            eprintln!("AzCI: [sched] on: one pool of {} tokens for {cores} cores ({})", host.in_pool(), host.auth());
            Some(host)
        }
        Err(why) => {
            eprintln!("AzCI: [sched] on, but {why}: the fixed slots stay");
            None
        }
    }
}

#[cfg(test)]
#[path = "ci_run_test.rs"]
mod tests;
