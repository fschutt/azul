//! `azci run [ci:push | ci:pr | FILE...] [--ref REF] [--parallel N] [--dry] [--json]`: the CI files that an event starts,
//! run as jobs.
//!
//! The plan comes from the files of the checkout (or of `--ref`) and from what `azci check` says of each job. A job that can run
//! in the WASM lane is started as `azci job FILE JOB`, a job of its own with its own code. Every job whose `needs` are done
//! starts at the same time, as many as there are free slots on the node. The jobs it waits for are real jobs of this run, so
//! what they upload is given to it. A job that publishes, reads what only GitHub has, needs a store tool that is not there or a
//! machine of another system is not run, and the summary says which and why.
//!
//! A job that is the same as one that passed on this node before (the same print: its workflow file, the files it reads, its tools
//! and the engine) is not started again: the summary says "unchanged since run CODE". `--no-cache` starts every job. A job that
//! publishes or deploys is never run and never left out for this reason. Each job line says what the caches gave it.
//!
//! The summary at the end has one line for each job: what became of it, the seconds, the job code and the reason. The exit
//! code is 0 when every job passed, was unchanged or was left out on purpose, 1 when a job failed and 3 when a job could not run here.

use std::{
    collections::{BTreeSet, VecDeque},
    fs::{self, File},
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use serde_json::{json, Value};

use crate::{
    apt, check, ci_files,
    ci_ref::{self, RunRef},
    event::Event,
    export::Unknown,
    expr::Tri,
    ci_cache::{self, Memory},
    dircache::Listing,
    job::{Code, Status, Store},
    job_run::{self, Act},
    runner, system,
    plan,
    terminal::plain,
    verdict::{self, JobVerdict, Lane},
    workflow::{Job, Os, Workflow},
};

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
/// How long the driver sleeps when no job has changed its state.
const PAUSE: Duration = Duration::from_millis(500);

// ---------------------------------------------------------------------------------------------------------------
// what is decided before anything runs

/// What becomes of a job, from the files alone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fate {
    Run,
    /// Left out on purpose, and why: its `if:` is false, or it publishes.
    Skip(String),
    /// Left out because only GitHub runs it (a marketplace action, a secret that is held there): the run ends with exit 3.
    Lane(String),
    /// It cannot run on this machine, and what it needs.
    Block(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub file: PathBuf,
    /// The name in the file, and the id after the matrix.
    pub key: String,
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
            Act::Opens(_) => return ci_cache::Reads::Whole,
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
/// What the note of a passed job begins with, behind its result, when a step of it did not run and nobody knows whether it had to.
pub static STEP_LEFT_OUT: &str = "a step was left out, because its `if` is not known: ";

/// Why a job did not run, in one word for a program: `if` its own condition, `need` a job before it, `github` only GitHub runs it, `publishes`
/// it sends something out, so all of it stayed out, its other steps too.
fn left_out(entries: &[Entry], entry: &Entry, end: &Final) -> Option<&'static str> {
    match (end, &entry.fate) {
        (Final::Lane(_), _) => Some("github"),
        (Final::Skipped(_), Fate::Skip(why)) if why == NOT_FOR_THE_EVENT => Some("if"),
        (Final::Skipped(_), Fate::Skip(_)) => Some("publishes"),
        (Final::Skipped(_), _) if entry.needs.iter().all(|need| entries.iter().any(|there| there.id == *need)) => Some("need"),
        (Final::Skipped(_), _) => Some("missing"),
        _ => None,
    }
}

/// What becomes of one job: left out, blocked, or run.
pub fn fate_of(workflow: &Workflow, job: &Job, verdict: Option<&JobVerdict>, listing: &Listing) -> Fate {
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
    match job_run::plan_with(workflow, job, Unknown::Skip, listing) {
        Ok(plan) => {
            let publishes = plan.steps.iter().find_map(|s| match &s.act {
                Act::Never(why) => {
                    // a step with no name is called `step N`: the number says it
                    let label = if s.label.starts_with("step ") { String::new() } else { format!(" {}", s.label) };
                    Some(format!("step {}{label} publishes, and a run here never publishes: {why}", s.number))
                }
                _ => None,
            });
            if let Some(why) = publishes {
                return Fate::Skip(why);
            }
        }
        Err(why) => return Fate::Block(why),
    }
    if job.platform.os != Os::Linux {
        return Fate::Block(format!("it runs on {}: that needs a node of that system", os_word(job)));
    }
    match verdict {
        Some(v) if v.lane == Lane::Wasm => Fate::Run,
        Some(v) if v.lane == Lane::GitHubOnly => Fate::Lane(format!("{}: {}", v.lane.phrase(), first_blocker(v))),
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
        _ => false,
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
                && planned.as_ref().is_some_and(|p| !p.steps.iter().any(|s| matches!(s.act, Act::Never(_)) || moves(&s.act)));
            Entry {
                file: file.to_path_buf(),
                key: job.key.clone(),
                id: job.id.clone(),
                needs: job.needs.clone(),
                always: job.status_check,
                fate: fate_of(workflow, job, verdict, listing),
                tools: tools.into_iter().collect(),
                tool_marks: tool_marks.into_iter().collect(),
                caches,
                cacheable,
                reads: reads_of(planned.as_ref()),
                print: None,
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------------------------
// the driver: every job whose needs are done starts at once, up to the free slots

/// How a job ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Final {
    Passed,
    Failed(String),
    Skipped(String),
    /// Left out because only GitHub runs it, or because a job it needs was left out for that reason.
    Lane(String),
    Blocked(String),
    /// The same job passed on this node in the run with this code: it was not started again.
    Unchanged(Code),
}

impl Final {
    pub fn word(&self) -> &'static str {
        match self {
            Final::Passed => "passed",
            Final::Unchanged(_) => "unchanged",
            Final::Failed(_) => "failed",
            Final::Skipped(_) | Final::Lane(_) => "skipped",
            Final::Blocked(_) => "blocked",
        }
    }

    /// What happened, for a sentence about a job that another one needs.
    pub fn past(&self) -> &'static str {
        match self {
            Final::Passed => "passed",
            Final::Unchanged(_) => "was unchanged",
            Final::Failed(_) => "failed",
            Final::Skipped(_) | Final::Lane(_) => "was left out",
            Final::Blocked(_) => "could not run",
        }
    }

    pub fn reason(&self) -> &str {
        match self {
            Final::Passed | Final::Unchanged(_) => "",
            Final::Failed(why) | Final::Skipped(why) | Final::Lane(why) | Final::Blocked(why) => why,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Done {
    pub end: Final,
    pub seconds: u64,
    /// The code of the job that ran it.
    pub job: Option<Code>,
    pub node: String,
    /// What else is worth a word on a passed job (the steps were approximated, ...).
    pub note: String,
    /// What the caches gave the job: tools, compiled modules, directory caches.
    pub cache: String,
    /// The folder of what the job uploaded.
    pub art: Option<PathBuf>,
}

impl Done {
    pub fn without_running(end: Final) -> Done {
        Done { end, seconds: 0, job: None, node: String::new(), note: String::new(), cache: String::new(), art: None }
    }
}

/// A job that has been started.
pub trait Running {
    /// `Some` once it has ended.
    fn poll(&mut self) -> Option<Done>;
}

/// Something that starts jobs: the way to one node.
pub trait Launcher {
    /// `needed`: the ids of the jobs it waited for, all passed.
    fn start(&mut self, entry: &Entry, needed: &[String]) -> Result<Box<dyn Running>, String>;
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
    /// The reason, and whether the job needs one that only GitHub runs.
    Broken(String, bool),
}

fn wait_of(entries: &[Entry], state: &[State], at: usize) -> Wait {
    let entry = &entries[at];
    let mut pending = false;
    for need in &entry.needs {
        let Some(index) = entries.iter().position(|e| e.id == *need) else {
            return Wait::Broken(format!("it needs {need}, which is not in this run"), false);
        };
        match &state[index] {
            State::Done(done) if matches!(done.end, Final::Passed | Final::Unchanged(_)) => {}
            State::Done(done) if !entry.always => {
                return Wait::Broken(format!("it needs {need}, which {}", done.end.past()), matches!(done.end, Final::Lane(_)));
            }
            State::Done(_) => {}
            _ => pending = true,
        }
    }
    if pending {
        Wait::Pending
    } else {
        Wait::Ready
    }
}

/// Runs the plan. `choose` picks the node for a job among the names of the nodes that have a free slot (an index into `free`).
/// `memory` is asked first for a job with a print (when `use_memory`): one that passed unchanged is not started, and one that
/// that passes is remembered. `pause` is called when no job has changed its state. The answers are in the order of `entries`.
pub fn drive(entries: &[Entry], nodes: &mut [Node], choose: &dyn Fn(&Entry, &[&str]) -> usize, memory: &dyn Memory, use_memory: bool, pause: &mut dyn FnMut()) -> Vec<Done> {
    drive_with(entries, nodes, choose, memory, use_memory, &mut |_| pause())
}

/// [`drive`] whose `pause` is told how many jobs run: the research scheduler sizes the host's pool by it (`[sched] on`).
pub fn drive_with(entries: &[Entry], nodes: &mut [Node], choose: &dyn Fn(&Entry, &[&str]) -> usize, memory: &dyn Memory, use_memory: bool, pause: &mut dyn FnMut(usize)) -> Vec<Done> {
    let mut state: Vec<State> = entries
        .iter()
        .map(|entry| match &entry.fate {
            Fate::Run => State::Waiting,
            Fate::Skip(why) => State::Done(Done::without_running(Final::Skipped(why.clone()))),
            Fate::Lane(why) => State::Done(Done::without_running(Final::Lane(why.clone()))),
            Fate::Block(why) => State::Done(Done::without_running(Final::Blocked(why.clone()))),
        })
        .collect();
    let mut used = vec![0usize; nodes.len()];
    loop {
        let mut moved = false;
        for at in 0..state.len() {
            let ended = match &mut state[at] {
                State::Running(node, run) => run.poll().map(|done| (*node, done)),
                _ => None,
            };
            if let Some((node, mut done)) = ended {
                done.node = nodes[node].name.clone();
                used[node] = used[node].saturating_sub(1);
                // a job with a step that nobody can say of whether it had to run is not remembered: `unchanged` would lose that word
                if use_memory && done.end == Final::Passed && !done.note.contains(STEP_LEFT_OUT) {
                    memory.remember(&nodes[node].name, &entries[at], &done);
                }
                state[at] = State::Done(done);
                moved = true;
            }
        }
        for at in 0..entries.len() {
            if !matches!(state[at], State::Waiting) {
                continue;
            }
            match wait_of(entries, &state, at) {
                Wait::Pending => continue,
                Wait::Broken(why, lane) => {
                    let end = if lane { Final::Lane(why) } else { Final::Skipped(why) };
                    state[at] = State::Done(Done::without_running(end));
                    moved = true;
                    continue;
                }
                Wait::Ready => {}
            }
            // a job that is the same as one that passed needs no slot and is not started
            if use_memory && entries[at].print.is_some() {
                let taken = nodes.iter().find_map(|n| memory.recall(&n.name, &entries[at]).map(|r| (n.name.clone(), r)));
                if let Some((name, recalled)) = taken {
                    if memory.adopt(&entries[at], &recalled).is_ok() {
                        let mut done = Done::without_running(Final::Unchanged(recalled.run));
                        done.node = name;
                        done.job = recalled.job;
                        done.art = recalled.art;
                        done.seconds = recalled.seconds;
                        state[at] = State::Done(done);
                        moved = true;
                        continue;
                    }
                }
            }
            let free: Vec<usize> = (0..nodes.len()).filter(|k| used[*k] < nodes[*k].slots).collect();
            if free.is_empty() {
                break;
            }
            let names: Vec<&str> = free.iter().map(|k| nodes[*k].name.as_str()).collect();
            let node = free[choose(&entries[at], &names).min(free.len() - 1)];
            let needed: Vec<String> = entries[at].needs.clone();
            match nodes[node].launcher.start(&entries[at], &needed) {
                Ok(run) => {
                    used[node] += 1;
                    state[at] = State::Running(node, run);
                }
                Err(why) => {
                    let mut done = Done::without_running(Final::Failed(format!("it did not start: {why}")));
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
            if !state.iter().any(|s| matches!(s, State::Running(..))) {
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
            _ => Done::without_running(Final::Blocked("it did not end".to_string())),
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

/// The text of the summary: one line for each job, then the counts.
pub fn summary(run: Code, event: &str, entries: &[Entry], done: &[Done], slots: usize, wall_s: u64) -> String {
    let width = entries.iter().map(|e| e.id.chars().count()).max().unwrap_or(4).min(48);
    let mut lines = vec![format!("run {run}: {} jobs for {event}, {slots} at a time", entries.len())];
    for (entry, done) in entries.iter().zip(done) {
        let detail = match &done.end {
            Final::Passed => {
                let job = done.job.map_or(String::new(), |n| format!("job {n}"));
                let node = if done.node.is_empty() { String::new() } else { format!(" on {}", done.node) };
                let note = if done.note.is_empty() { String::new() } else { format!("  {}", done.note) };
                let cache = if done.cache.is_empty() { String::new() } else { format!("  [{}]", done.cache) };
                format!("{job}{node}{note}{cache}")
            }
            Final::Unchanged(since) => {
                let node = if done.node.is_empty() { String::new() } else { format!(" on {}", done.node) };
                format!("unchanged since run {since}{node}")
            }
            Final::Failed(why) => {
                let log = done.job.map_or(String::new(), |n| format!("  (azci logs {n})"));
                let cache = if done.cache.is_empty() { String::new() } else { format!("  [{}]", done.cache) };
                format!("{why}{log}{cache}")
            }
            Final::Skipped(why) | Final::Lane(why) | Final::Blocked(why) => why.clone(),
        };
        let time = if matches!(done.end, Final::Unchanged(_)) || (done.job.is_none() && done.seconds == 0) { "-".to_string() } else { clock(done.seconds) };
        lines.push(format!("  {:<width$}  {:<7}  {:>8}  {}", entry.id, done.end.word(), time, detail));
    }
    let count = |word: &str| done.iter().filter(|d| d.end.word() == word).count();
    lines.push(format!(
        "{} passed, {} unchanged, {} failed, {} skipped, {} blocked in {}",
        count("passed"),
        count("unchanged"),
        count("failed"),
        count("skipped"),
        count("blocked"),
        clock(wall_s)
    ));
    plain(&lines.join("\n"))
}

pub fn summary_json(run: Code, event: &str, entries: &[Entry], done: &[Done], wall_s: u64) -> Value {
    json!({
        "v": 1,
        "run": run.to_string(),
        "event": event,
        "seconds": wall_s,
        "jobs": entries.iter().zip(done).map(|(e, d)| json!({
            "id": e.id, "key": e.key, "file": e.file.display().to_string(), "state": d.end.word(), "reason": d.end.reason(),
            "left_out": left_out(entries, e, &d.end),
            "seconds": d.seconds, "job": d.job.map(|c| c.to_string()), "node": d.node, "note": d.note, "cache": d.cache,
            "unchanged_since": match &d.end { Final::Unchanged(since) => Some(since.to_string()), _ => None },
        })).collect::<Vec<_>>(),
    })
}

/// 0 when every job passed, was unchanged or was left out on purpose, 1 when one failed, 3 when one is left unrun here (blocked,
/// or only GitHub runs it).
pub fn exit_code(done: &[Done]) -> u8 {
    if done.iter().any(|d| matches!(d.end, Final::Failed(_))) {
        1
    } else if done.iter().any(|d| matches!(d.end, Final::Blocked(_) | Final::Lane(_))) {
        3
    } else {
        0
    }
}

/// What becomes of each job once the jobs it needs are counted: a job that needs one that is left out or blocked is left out.
pub fn effective(entries: &[Entry]) -> Vec<Fate> {
    let mut fates: Vec<Fate> = entries.iter().map(|e| e.fate.clone()).collect();
    loop {
        let mut changed = false;
        for at in 0..entries.len() {
            if fates[at] != Fate::Run {
                continue;
            }
            for need in &entries[at].needs {
                let broken = match entries.iter().position(|e| e.id == *need) {
                    None => Some((format!("it needs {need}, which is not in this run"), false)),
                    Some(i) => match &fates[i] {
                        Fate::Run => None,
                        Fate::Skip(_) | Fate::Lane(_) | Fate::Block(_) if entries[at].always => None,
                        Fate::Skip(_) => Some((format!("it needs {need}, which was left out"), false)),
                        Fate::Lane(_) => Some((format!("it needs {need}, which was left out"), true)),
                        Fate::Block(_) => Some((format!("it needs {need}, which could not run"), false)),
                    },
                };
                if let Some((why, lane)) = broken {
                    fates[at] = if lane { Fate::Lane(why) } else { Fate::Skip(why) };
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
                    let at = ci_cache::affinity(memory, e, nodes);
                    let node = nodes.get(at).copied().unwrap_or("here");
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
            Fate::Skip(why) | Fate::Lane(why) => steps.push(DryStep::Skipped { id, why: why.clone() }),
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
            DryStep::Unchanged { id, since } => json!({"kind": "unchanged", "id": id, "since": since}),
            DryStep::Start { number, jobs } => json!({
                "kind": "start",
                "number": number,
                "jobs": jobs.iter().map(|j| json!({"id": j.id, "node": j.node, "slot": j.slot, "cache": j.cache, "always_runs": j.always_runs})).collect::<Vec<_>>(),
            }),
            DryStep::Ring => json!({"kind": "ring"}),
            DryStep::Skipped { id, why } => json!({"kind": "skipped", "id": id, "reason": why}),
            DryStep::Blocked { id, why } => json!({"kind": "blocked", "id": id, "reason": why}),
        })
        .collect();
    json!({"v": 1, "dry": true, "event": event, "jobs": entries.len(), "slots": slots, "nodes": nodes, "plan": plan})
}

// ---------------------------------------------------------------------------------------------------------------
// the real launcher: one `azci job` for each job

/// A name that is safe as a file name, and one name for one id: an id that is such a name keeps it, any other id (a character that
/// a file name refuses, more than 80 characters, a dot at the start, or `run`, the name of a file of the run) becomes its
/// first 64 safe characters, a dash and 8 hex digits of the digest of the whole id.
pub fn slug(id: &str) -> String {
    let text: String = id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' { c } else { '_' }).collect();
    let own = text == id && !text.is_empty() && text.chars().count() <= 80 && !text.starts_with('.') && text != "run";
    if own {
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

/// How a job ended, from the exit code of `azci job` and its JSON report.
pub fn outcome_of(exit: Option<i32>, report: &str) -> (Final, String) {
    let doc: Value = serde_json::from_str(report).unwrap_or(Value::Null);
    let steps = doc["steps"].as_array().cloned().unwrap_or_default();
    let step_with = |state: &str| steps.iter().find(|s| s["state"] == state).map(|s| {
        let reason = s["reason"].as_str().filter(|r| !r.is_empty()).map_or(String::new(), |r| format!(": {r}"));
        plain(&format!("step {} {}{reason}", s["n"], s["label"].as_str().unwrap_or("")))
    });
    match exit {
        Some(0) => {
            let mut note = doc["result"].as_str().filter(|r| *r != "passed").map_or(String::new(), |r| format!("({r})"));
            let open = steps.iter().find(|s| s["state"] == "skipped" && s["approximated"] == true && s["reason"].as_str().is_some_and(|why| why.starts_with("its `if` is not known")));
            if let Some(step) = open {
                note = format!("{note} {STEP_LEFT_OUT}{}", plain(&format!("step {} {}", step["n"], step["label"].as_str().unwrap_or(""))));
            }
            (Final::Passed, note)
        }
        Some(1) => (Final::Failed(step_with("failed").unwrap_or_else(|| "a step failed".to_string())), String::new()),
        Some(2) => {
            let why = step_with("not run").unwrap_or_else(|| "a step could not run here".to_string());
            (Final::Failed(format!("did not run completely: {why}")), String::new())
        }
        other => (Final::Failed(format!("azci job ended with {}: see the log", other.map_or("a signal".to_string(), |c| format!("exit {c}")))), String::new()),
    }
}

/// Like [`outcome_of`], and a job that ended without a report names the last line of its log: that line says why.
pub fn outcome_with_log(exit: Option<i32>, report: &str, log: &str) -> (Final, String) {
    let (end, note) = outcome_of(exit, report);
    if report.trim().is_empty() && matches!(end, Final::Failed(_)) {
        if let Some(line) = log.lines().rev().map(str::trim).find(|l| !l.is_empty()) {
            let line: String = plain(line.trim_start_matches("AzCI: ")).chars().take(300).collect();
            let how = exit.map_or("a signal".to_string(), |c| format!("exit {c}"));
            return (Final::Failed(format!("azci job ended with {how}: {line}")), note);
        }
    }
    (end, note)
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
}

struct Child1 {
    child: Child,
    began: Instant,
    report: PathBuf,
    log: PathBuf,
    code: PathBuf,
    art: PathBuf,
}

impl Running for Child1 {
    fn poll(&mut self) -> Option<Done> {
        let status = self.child.try_wait().ok().flatten()?;
        let report = read_capped(&self.report, MOST_REPORT_BYTES);
        let log = read_log(&self.log);
        let (end, note) = outcome_with_log(status.code(), &report, &log.last);
        let job = Code::parse(read_capped(&self.code, MOST_CONTROL_BYTES).trim());
        let doc: Value = serde_json::from_str(&report).unwrap_or(Value::Null);
        let cache = ci_cache::cache_note(&log.about_caches, &doc);
        let art = fs::read_dir(&self.art).is_ok_and(|mut d| d.next().is_some()).then(|| self.art.clone());
        Some(Done { end, seconds: self.began.elapsed().as_secs(), job, node: String::new(), note, cache, art })
    }
}

impl Spawner {
    fn art(&self, id: &str) -> PathBuf {
        self.dir.join("art").join(slug(id))
    }
}

impl Launcher for Spawner {
    fn start(&mut self, entry: &Entry, needed: &[String]) -> Result<Box<dyn Running>, String> {
        let name = slug(&entry.id);
        let art = self.art(&entry.id);
        fs::create_dir_all(&art).map_err(|e| format!("{}: {e}", art.display()))?;
        let create = |suffix: &str| crate::private::create(&self.dir.join(format!("{name}.{suffix}"))).map_err(|e| format!("{name}.{suffix}: {e}"));
        let (log, report) = (create("log")?, create("json")?);
        let code = self.dir.join(format!("{name}.code"));
        let mut command = Command::new(&self.exe);
        command.arg("job").arg(&entry.file).arg(&entry.key).arg("--cell").arg(&entry.id).arg("--json").arg("--collect").arg(&art);
        if self.no_cache {
            command.arg("--no-cache");
        }
        for tool in &entry.tools {
            command.arg("--tool").arg(tool);
        }
        for need in needed {
            let dir = self.art(need);
            if dir.is_dir() {
                command.arg("--assume").arg(format!("{need}={}", dir.display()));
            }
        }
        if !self.bust.is_empty() {
            command.arg(format!("--bust-cache={}", self.bust.join(",")));
        }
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
        if let Some(at) = &self.reference {
            command.envs(at.variables());
        }
        command
            .env("AZCI_CI_CODE_FILE", &code)
            .current_dir(&self.root)
            .stdin(Stdio::null())
            .stdout(Stdio::from(report))
            .stderr(Stdio::from(log));
        // a group of its own: Ctrl-C in this terminal does not stop the jobs that run
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        let child = command.spawn().map_err(|e| format!("{}: {e}", self.exe.display()))?;
        let _ = crate::private::write(&self.dir.join(format!("{name}.pid")), child.id().to_string());
        Ok(Box::new(Child1 { child, began: Instant::now(), report: self.dir.join(format!("{name}.json")), log: self.dir.join(format!("{name}.log")), code, art }))
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the command

const USAGE: &str = "usage: azci run [ci:push | ci:pr | ci:EVENT | FILE.yml...] [--ref REF] [--as FULLREF [--base BRANCH] [--head BRANCH] [--action WORD]] [--node here] [--parallel N] [--no-cache] [--bust-cache NAME,NAME|all] [--dry] [--json] [--manifest FILE]";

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
fn checkout_of(repo: &Path, reference: &str, dir: &Path) -> Result<PathBuf, String> {
    let git = |args: &[&str]| -> Result<String, String> {
        let out = Command::new("git").arg("-C").arg(repo).args(args).output().map_err(|e| format!("git: {e}"))?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
        } else {
            Err(format!("git {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim()))
        }
    };
    let sha = git(&["rev-parse", "--verify", &format!("{reference}^{{commit}}")]).map_err(|why| format!("--ref {reference}: {why}\nNext: azci run ci:push --ref a branch, a tag or a commit that this repository has"))?;
    let tree = dir.join("tree");
    git(&["worktree", "add", "--detach", &tree.display().to_string(), &sha])?;
    Ok(tree)
}

/// The checkout that `checkout_of` made goes again.
fn forget_checkout(repo: &Path, tree: &Path) {
    let _ = Command::new("git").arg("-C").arg(repo).args(["worktree", "remove", "--force"]).arg(tree).output();
}

/// `azci run ci:EVENT ...` and `azci run FILE.yml ...`
pub fn run_command(store: &Store, args: &[String]) -> Result<u8, String> {
    let options = parse(args)?;
    if options.node.as_deref().is_some_and(|n| n != "here") {
        return Err(format!(
            "--node {}: `azci run ci:push` starts its jobs on this machine\nNext: run `azci run ci:push` on that machine",
            options.node.unwrap_or_default()
        ));
    }
    let repo = check::repo_root().ok_or("no .github/workflows here; name a workflow file")?;
    let word = options.word.clone().or_else(|| options.files.is_empty().then(|| ci_files::DEFAULT_WORD.to_string()));
    // found in the repository that the run is started in: the checkout of a commit is on no branch
    let event = word.as_deref().map(ci_files::event_of).transpose()?;
    let (at, line) = ref_of(&options, &repo, event.as_deref(), &variable)?;
    if let Some(line) = line {
        eprintln!("AzCI: {line}");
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
    if !options.dry {
        let _ = crate::private::write(&dir.join("run.pid"), std::process::id().to_string());
    }
    let (root, tree) = match &options.reference {
        Some(reference) => {
            let tree = checkout_of(&repo, reference, &dir)?;
            (tree.clone(), Some(tree))
        }
        None => (repo.clone(), None),
    };
    let result = run_in(store, &options, word.as_deref(), &root, at.as_ref(), run, &dir);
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

fn run_in(store: &Store, options: &Arguments, word: Option<&str>, root: &Path, at: Option<&RunRef>, run: Option<Code>, dir: &Path) -> Result<u8, String> {
    let (files, event, label): (Vec<PathBuf>, Option<Event>, String) = match word {
        Some(word) => {
            let name = ci_files::event_of(word)?;
            let selection = ci_files::select(root, &name, at)?;
            if selection.files.is_empty() {
                return Err(format!("{word} starts no workflow file here:\n  {}", selection.notes.join("\n  ")));
            }
            for (_, line) in &selection.kept_out {
                eprintln!("AzCI: {line}");
            }
            let event = Event::from_args(Some(&name), &[])?;
            (selection.files, event, word.to_string())
        }
        None => (options.files.iter().map(PathBuf::from).collect(), None, options.files.join(", ")),
    };
    let catalogue = check::catalogue_of(&options.manifests)?;
    check::require_tool_list(&catalogue)?;
    let table = apt::Table::builtin();
    let listing = Listing::new(root);
    let mut entries: Vec<Entry> = Vec::new();
    // what the restore steps of the step cache would say: only a plan that is shown asks the index of the entries
    let mut step_lines: Vec<String> = Vec::new();
    let mut step_cache = options.dry.then(|| {
        let run_info = crate::step_plan::Run::for_event(root, event.as_ref().map(|e| e.name.as_str()), at.map(RunRef::full), options.bust.clone());
        (crate::step_plan::open_cache(), run_info)
    });
    for file in &files {
        let (workflow, _) = check::read_for(file, event.as_ref(), at, true)?;
        let report = check::check(&workflow, &catalogue, Some(root));
        let verdicts = verdict::judge(&workflow, &report, &table, &catalogue, None);
        entries.extend(entries_of(file, &workflow, &report, &verdicts, &catalogue, &listing));
        if let Some((cache, run_info)) = step_cache.as_mut() {
            step_lines.extend(crate::step_plan::lines_for(&workflow, root, &mut **cache, run_info));
        }
    }
    if entries.len() > MOST_JOBS {
        return Err(format!("{} jobs: at most {MOST_JOBS} are run at once", entries.len()));
    }
    let slots = options.parallel.unwrap_or_else(|| plan::slots_here() as usize).clamp(1, MOST_SLOTS);
    // the print of each job: what makes a job the same as one that passed before
    match ci_cache::Tree::read(root) {
        Ok(tree) => {
            let prints = ci_cache::prints(&entries, &tree, root, &ci_cache::engine_mark(), &ci_cache::about(event.as_ref().map(|e| e.name.as_str()), at));
            for (entry, print) in entries.iter_mut().zip(prints) {
                entry.print = print;
            }
        }
        Err(why) => eprintln!("AzCI: no job is left out as unchanged: {why}"),
    }
    let memory = ci_cache::Files {
        dir: store.root.join("ci").join("memory"),
        run,
        run_dir: dir.to_path_buf(),
        dircache: crate::nodehome::node_dir()?.join("dircache"),
        here: "here".to_string(),
    };
    let use_memory = options.leaves_out_unchanged_jobs();
    let choose = |entry: &Entry, free: &[&str]| ci_cache::affinity(&memory, entry, free);
    if options.dry {
        let expected = expected_compile(root, &entries);
        if options.json {
            let mut document = dry_json(&label, &entries, slots, &["here"], &memory, use_memory);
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
            crate::say(&dry_text(&label, &entries, slots, &["here"], &memory, use_memory));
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
    };
    // the research scheduler: off unless the machine's ci.toml says `[sched] on = true`; then one pool of tokens for all jobs
    let sched = crate::sched::Config::load(&store.root);
    let mut host = if sched.on { start_sched(&store.root, &sched) } else { None };
    spawner.jobserver = host.as_ref().map(|h| h.auth());
    let names: Vec<&str> = entries.iter().map(|e| e.id.as_str()).collect();
    let on = at.and_then(|r| match r.what() {
        ci_ref::Kind::Branch(name) => Some(name.to_string()),
        _ => None,
    });
    // the checkout of `--ref` is a folder of the run: the repository is the one the command was typed in
    let repository = check::repo_root().unwrap_or_else(|| root.to_path_buf());
    crate::runs_view::note_run(dir, &label, &repository, on.as_deref(), &names);
    let mut nodes = [Node { name: "here".to_string(), slots, launcher: &mut spawner }];
    let done = drive_with(&entries, &mut nodes, &choose, &memory, use_memory, &mut |running| {
        if let Some(host) = host.as_mut() {
            host.tick(running, crate::clock::now_ms(), &sched);
        }
        std::thread::sleep(PAUSE)
    });
    let wall = began.elapsed().as_secs();
    let document = summary_json(run, &label, &entries, &done, wall);
    let text = serde_json::to_string_pretty(&document).map_err(|e| e.to_string())?;
    let _ = crate::private::write(&dir.join("run.json"), format!("{text}\n"));
    if options.json {
        crate::say(&text);
    } else {
        crate::say(&summary(run, &label, &entries, &done, slots, wall));
        if let Some(line) = compile_cache_line(began_s) {
            crate::say(&line);
        }
    }
    Ok(exit_code(&done))
}

/// Whether the run is still going: its folder is there, and it has neither a summary nor a cancel.
pub fn is_going(store: &Store, run: Code) -> bool {
    let dir = store.root.join("ci").join(run.to_string());
    dir.is_dir() && !dir.join("run.json").exists() && !dir.join("cancelled").exists()
}

/// A guest job that a CI job has going, and the CI job itself, are stopped.
fn stop_workspace(store: &Store, code: Code) -> bool {
    let Ok(job) = store.job(code) else { return false };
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
    for (_, text) in files.iter().filter(|(n, _)| n.ends_with(".pid") && n != "run.pid") {
        if let Ok(pid) = text.trim().parse::<u32>() {
            system::kill_group(pid);
        }
    }
    let mut stopped = 0;
    for (_, text) in files.iter().filter(|(n, _)| n.ends_with(".code")) {
        if Code::parse(text.trim()).is_some_and(|c| stop_workspace(store, c)) {
            stopped += 1;
        }
    }
    if let Some((_, text)) = files.iter().find(|(n, _)| n == "run.pid") {
        if let Ok(pid) = text.trim().parse::<u32>() {
            system::kill_group(pid);
        }
    }
    crate::private::write(&dir.join("cancelled"), "").map_err(|e| format!("{}: {e}", dir.display()))?;
    Ok(stopped)
}

/// The runs, newest first, or one run with its jobs.
pub fn status_text(store: &Store, run: Option<Code>) -> Result<String, String> {
    let root = store.root.join("ci");
    let state_of = |dir: &Path| -> (String, Value) {
        let cancelled = dir.join("cancelled").exists();
        match fs::read_to_string(dir.join("run.json")).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) {
            Some(doc) if cancelled => ("cancelled".to_string(), doc),
            Some(doc) => ("done".to_string(), doc),
            None if cancelled => ("cancelled".to_string(), Value::Null),
            None => ("running".to_string(), Value::Null),
        }
    };
    let count = |doc: &Value, word: &str| doc["jobs"].as_array().map_or(0, |jobs| jobs.iter().filter(|j| j["state"] == word).count());
    if let Some(run) = run {
        let dir = root.join(run.to_string());
        if !dir.is_dir() {
            return Err(format!("there is no run {run}"));
        }
        let (state, doc) = state_of(&dir);
        let mut lines = vec![format!("run {run}: {state}{}", doc["event"].as_str().map_or(String::new(), |e| format!(" ({e})")))];
        for job in doc["jobs"].as_array().into_iter().flatten() {
            let number = job["job"].as_str().map_or(String::new(), |n| format!("  job {n}"));
            let reason = job["reason"].as_str().filter(|r| !r.is_empty()).map_or(String::new(), |r| format!("  {r}"));
            lines.push(format!("  {}  {}{number}{reason}", job["id"].as_str().unwrap_or(""), job["state"].as_str().unwrap_or("")));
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
            let sums = if state == "done" {
                format!("  {} passed, {} unchanged, {} failed, {} skipped, {} blocked", count(&doc, "passed"), count(&doc, "unchanged"), count(&doc, "failed"), count(&doc, "skipped"), count(&doc, "blocked"))
            } else {
                String::new()
            };
            format!("run {run}  {state}{sums}")
        })
        .collect();
    Ok(lines.join("\n"))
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

/// `azci watch RUN [--timeout T] [--json]`: a line each time the run changes, until it has ended or the time is out. Exit 0 when no job
/// failed, 1 when one did, 130 for a run that was cancelled, 10 when the time ran out.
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
        let text = status_text(store, Some(*run))?;
        if text != last {
            if args.json {
                let state = if is_going(store, *run) { "running" } else if dir.join("cancelled").exists() { "cancelled" } else { "done" };
                crate::say(&json!({"v": 1, "run": run.to_string(), "state": state, "text": text}).to_string());
            } else {
                crate::say(&text);
            }
            last = text;
        }
        if !is_going(store, *run) {
            if dir.join("cancelled").exists() {
                return Ok(130);
            }
            let doc = fs::read_to_string(dir.join("run.json")).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).unwrap_or(Value::Null);
            let failed = doc["jobs"].as_array().is_some_and(|jobs| jobs.iter().any(|j| j["state"] == "failed"));
            return Ok(u8::from(failed));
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
