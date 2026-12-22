//! What a window shows of the runs of this computer: the newest runs with their jobs, the steps of a job, a log, and the stop of
//! a run. AzWorkspace reads the store with it (`Runners`, `Runs`), in its own process.
//!
//! A run is what one `azci run` started: a CI run (`azci run ci:push`) with a job for each job of its workflow files, or one
//! command (`azci run -- 'cargo test'`), which is a run of one job. A job that runs on another machine is a job of this store too
//! ([`crate::remote`]), so the list holds what this computer started, wherever it runs.
//!
//! Everything here is read from files that a job may have shaped, so every read has a cap and every text is plain. The values of
//! secrets are not in a log: they are replaced while it is written ([`crate::secrets::mask`]).
//!
//! Nothing here starts a program. A command of azci that names a job starts the follower of a job on another machine again when it
//! ended ([`crate::remote::revive`]), and it starts itself for that. Here "itself" would be the program with the window, so a job is
//! only looked at ([`Store::look`]).

use std::{
    collections::HashSet,
    fs,
    io::Read,
    path::Path,
    time::{Duration, SystemTime},
};

use serde_json::{json, Value};

use crate::{
    ci_run,
    job::{Code, Job, Status, Store},
    follow, remote, runner,
    terminal::plain,
};

/// The most runs one look reads, whatever is asked for.
pub const MOST_RUNS: usize = 200;
/// The most jobs of one run that a look reads.
pub const MOST_JOBS: usize = 500;
/// The most of a log that one look reads.
pub const MOST_LOG_BYTES: u64 = 1 << 20;
/// The most characters of a title, a name and a reason.
const MOST_TEXT: usize = 300;
/// The most of the record of a run that is read.
const MOST_RECORD_BYTES: u64 = 16 << 20;
/// The most of a file that holds a code or a word.
const MOST_CONTROL_BYTES: u64 = 64;
/// A run that has no summary, no job that is going and no file that changed for this long was ended from outside.
const QUIET: Duration = Duration::from_secs(600);
/// What a run says of itself when it starts, in its folder: the event, the repository, the branch and the names of its jobs.
const ABOUT_FILE: &str = "about.json";

/// Where a run or a job stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    /// It waits for another job or for a free slot.
    Waiting,
    Running,
    Passed,
    /// The same job passed before with the same files: it was not run again.
    Unchanged,
    Failed,
    Cancelled,
    /// Left out: a condition of the workflow, or only GitHub runs it.
    Skipped,
    /// It needs something that is not here.
    Blocked,
    /// Its process ended without an answer.
    Lost,
}

impl Standing {
    /// The standing a word of a record names (`Final::word`, `StepState::word`).
    fn of_word(word: &str) -> Standing {
        match word {
            "passed" => Standing::Passed,
            "unchanged" => Standing::Unchanged,
            "failed" => Standing::Failed,
            "blocked" | "not run" => Standing::Blocked,
            _ => Standing::Skipped,
        }
    }

    fn of_status(status: Status) -> Standing {
        match status {
            Status::Preparing | Status::Running => Standing::Running,
            Status::Passed => Standing::Passed,
            Status::Failed => Standing::Failed,
            Status::Cancelled => Standing::Cancelled,
            Status::Lost => Standing::Lost,
        }
    }

    /// The word of the standing in an answer to another machine (`runs_answer.rs`).
    pub fn word(self) -> &'static str {
        match self {
            Standing::Waiting => "waiting",
            Standing::Running => "running",
            Standing::Passed => "passed",
            Standing::Unchanged => "unchanged",
            Standing::Failed => "failed",
            Standing::Cancelled => "cancelled",
            Standing::Skipped => "skipped",
            Standing::Blocked => "blocked",
            Standing::Lost => "lost",
        }
    }

    /// The standing of a [`Standing::word`]. One that is not known here says nothing about the run: it reads as lost.
    pub fn named(word: &str) -> Standing {
        const ALL: [Standing; 9] =
            [Standing::Waiting, Standing::Running, Standing::Passed, Standing::Unchanged, Standing::Failed, Standing::Cancelled, Standing::Skipped, Standing::Blocked, Standing::Lost];
        ALL.into_iter().find(|one| one.word() == word).unwrap_or(Standing::Lost)
    }

    /// Whether nothing changes any more.
    pub fn is_final(self) -> bool {
        !matches!(self, Standing::Waiting | Standing::Running)
    }
}

/// One job of a run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobRow {
    pub name: String,
    pub standing: Standing,
    /// The code its log and its files are found with. `None`: it never started.
    pub code: Option<String>,
    /// The machine it runs on; empty for this computer.
    pub node: String,
    pub seconds: u64,
    /// Why it failed, was left out or could not run.
    pub reason: String,
}

/// One run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunRow {
    pub code: String,
    /// The event of a CI run (`ci:push`) or the command.
    pub title: String,
    /// The repository and the branch of a CI run; empty when they are not known.
    pub repository: String,
    pub branch: String,
    /// The commit of a CI run and the first line of its message; empty when they are not known.
    pub commit: String,
    pub subject: String,
    pub standing: Standing,
    /// Milliseconds since 1970.
    pub started_ms: u64,
    pub seconds: u64,
    pub jobs: Vec<JobRow>,
}

/// One step of a workflow job.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepRow {
    pub number: usize,
    pub label: String,
    pub standing: Standing,
    pub ms: u64,
    /// The code its log is found with.
    pub code: Option<String>,
}

pub(crate) fn short(text: &str) -> String {
    let text = plain(text).replace(['\n', '\t'], " ");
    let text = text.trim();
    if text.chars().count() <= MOST_TEXT {
        return text.to_string();
    }
    text.chars().take(MOST_TEXT).chain("...".chars()).collect()
}

/// A regular file of at most `most` bytes as text; empty when it is missing, too large or no file.
fn read(path: &Path, most: u64) -> String {
    let small = fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && m.len() <= most);
    let mut text = Vec::new();
    if small {
        if let Ok(file) = fs::File::open(path) {
            let _ = file.take(most).read_to_end(&mut text);
        }
    }
    String::from_utf8_lossy(&text).into_owned()
}

fn record(path: &Path) -> Value {
    serde_json::from_str(&read(path, MOST_RECORD_BYTES)).unwrap_or(Value::Null)
}

fn text_of(value: &Value) -> String {
    short(value.as_str().unwrap_or(""))
}

fn millis(at: SystemTime) -> u64 {
    at.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Writes what a run is, before its first job starts: a look at it while it runs shows its event and the jobs that wait. `more` has what the
/// calls of a workflow ask about a run (`github_runs.rs`).
pub fn note_run(dir: &Path, event: &str, root: &Path, branch: Option<&str>, jobs: &[&str], more: Value) {
    let repository = root.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let jobs: Vec<&&str> = jobs.iter().take(MOST_JOBS).collect();
    let mut about = json!({ "v": 1, "event": event, "repository": repository, "branch": branch, "jobs": jobs });
    for (key, value) in more.as_object().into_iter().flatten() {
        about[key] = value.clone();
    }
    let _ = crate::private::write(&dir.join(ABOUT_FILE), about.to_string());
}

/// A job of the store as a row.
fn job_row(job: &Job, name: String) -> JobRow {
    let state = job.state();
    let reason = match (state.status, state.exit) {
        (Status::Failed, _) => state.describe().split_once('(').and_then(|(_, rest)| rest.split_once(')')).map_or(String::new(), |(why, _)| why.to_string()),
        _ => String::new(),
    };
    JobRow {
        name,
        standing: Standing::of_status(state.status),
        code: Some(job.code.to_string()),
        node: short(&remote::node_of(job).unwrap_or_default()),
        seconds: state.duration_ms() / 1000,
        reason,
    }
}

/// The jobs of a run that has no summary yet: what its folder says of each name.
fn going_jobs(store: &Store, dir: &Path, about: &Value) -> Vec<JobRow> {
    let names = about["jobs"].as_array().into_iter().flatten().filter_map(Value::as_str).take(MOST_JOBS);
    names
        .map(|id| {
            let file = ci_run::slug(id);
            let code = Code::parse(read(&dir.join(format!("{file}.code")), MOST_CONTROL_BYTES).trim());
            let report = record(&dir.join(format!("{file}.json")));
            let started = dir.join(format!("{file}.pid")).exists();
            let mut row = code.and_then(|c| store.look(c)).map_or_else(
                || JobRow { name: short(id), standing: if started { Standing::Running } else { Standing::Waiting }, code: None, node: String::new(), seconds: 0, reason: String::new() },
                |job| job_row(&job, short(id)),
            );
            // a job that wrote its report has ended, also when its own folder does not say so yet
            if let Some(result) = report["result"].as_str() {
                if !row.standing.is_final() {
                    row.standing = if result.starts_with("passed") { Standing::Passed } else { Standing::Failed };
                }
            }
            row
        })
        .collect()
}

fn ended_jobs(summary: &Value) -> Vec<JobRow> {
    summary["jobs"]
        .as_array()
        .into_iter()
        .flatten()
        .take(MOST_JOBS)
        .map(|job| JobRow {
            name: text_of(&job["id"]),
            standing: Standing::of_word(job["state"].as_str().unwrap_or("")),
            code: job["job"].as_str().and_then(Code::parse).map(|c| c.to_string()),
            node: Some(text_of(&job["node"])).filter(|n| n != "here").unwrap_or_default(),
            seconds: job["seconds"].as_u64().unwrap_or(0),
            reason: text_of(&job["reason"]),
        })
        .collect()
}

/// The newest change of a file in the folder of a run.
fn last_change(dir: &Path) -> SystemTime {
    let times = fs::read_dir(dir).into_iter().flatten().flatten().take(MOST_JOBS * 5).filter_map(|e| e.metadata().and_then(|m| m.modified()).ok());
    times.max().unwrap_or(SystemTime::UNIX_EPOCH)
}

/// The run in the folder `dir`.
fn ci_run_row(store: &Store, code: Code, dir: &Path, made: SystemTime, now: SystemTime) -> RunRow {
    let about = record(&dir.join(ABOUT_FILE));
    let summary = record(&dir.join("run.json"));
    let ended = summary.is_object();
    let jobs = if ended { ended_jobs(&summary) } else { going_jobs(store, dir, &about) };
    let any = |standing: Standing| jobs.iter().any(|j| j.standing == standing);
    let standing = if dir.join("cancelled").exists() {
        Standing::Cancelled
    } else if !ended {
        let quiet = now.duration_since(last_change(dir)).is_ok_and(|age| age > QUIET);
        if quiet && !any(Standing::Running) { Standing::Lost } else { Standing::Running }
    } else if any(Standing::Failed) {
        Standing::Failed
    } else if any(Standing::Blocked) || summary["exit"].as_u64().is_some_and(|exit| exit != 0) {
        // also a job that only GitHub runs: the run said nothing about it, and it did not pass
        Standing::Blocked
    } else {
        Standing::Passed
    };
    // the folder of a run changes while it runs: the file of its process is written once, at its start
    let started = fs::metadata(dir.join("run.pid")).and_then(|m| m.modified()).unwrap_or(made);
    let seconds = if ended { summary["seconds"].as_u64().unwrap_or(0) } else if standing == Standing::Running { now.duration_since(started).map_or(0, |d| d.as_secs()) } else { 0 };
    let event = Some(text_of(&summary["event"])).filter(|e| !e.is_empty()).unwrap_or_else(|| text_of(&about["event"]));
    RunRow {
        code: code.to_string(),
        title: event,
        repository: text_of(&about["repository"]),
        branch: text_of(&about["branch"]),
        commit: text_of(&about["sha"]),
        subject: text_of(&about["subject"]),
        standing,
        started_ms: millis(started),
        seconds,
        jobs,
    }
}

/// What a run says of itself (`note_run`).
pub fn about(dir: &Path) -> Value {
    record(&dir.join(ABOUT_FILE))
}

/// Takes back what [`note_run`] wrote, for a run that did not begin.
pub fn forget(dir: &Path) {
    let _ = fs::remove_file(dir.join(ABOUT_FILE));
}

/// The exit code in the summary of a run; `None` when it has none.
pub fn exit_of_run(dir: &Path) -> Option<u64> {
    record(&dir.join("run.json"))["exit"].as_u64()
}

/// One run, by its code.
pub fn run(store: &Store, code: Code) -> Option<RunRow> {
    let dir = store.root.join("ci").join(code.to_string());
    let made = fs::metadata(&dir).ok().filter(fs::Metadata::is_dir)?.modified().ok()?;
    Some(ci_run_row(store, code, &dir, made, SystemTime::now()))
}

/// The newest runs, at most `most` of them.
pub fn runs(store: &Store, most: usize) -> Vec<RunRow> {
    let most = most.min(MOST_RUNS);
    let now = SystemTime::now();
    let mut folders: Vec<(SystemTime, Code, std::path::PathBuf)> = fs::read_dir(store.root.join("ci"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some((e.metadata().ok().filter(fs::Metadata::is_dir)?.modified().ok()?, Code::parse(e.file_name().to_str()?)?, e.path())))
        .collect();
    folders.sort_unstable_by(|a, b| b.cmp(a));
    let mut rows: Vec<RunRow> = folders.iter().take(most).map(|(made, code, dir)| ci_run_row(store, *code, dir, *made, now)).collect();
    // the jobs of a CI run and the guests of its steps are jobs of the store: they are shown in their run, not beside it
    let mut inside: HashSet<String> = rows.iter().flat_map(|r| r.jobs.iter()).filter_map(|j| j.code.clone()).collect();
    let jobs = store.jobs();
    let looked = most.saturating_mul(8);
    for job in jobs.iter().take(looked) {
        inside.extend(follow::read_steps(job).into_iter().filter_map(|s| s.job).map(|c| c.to_string()));
        inside.extend(Code::parse(read(&job.dir.join("current"), MOST_CONTROL_BYTES).trim()).map(|c| c.to_string()));
    }
    for job in jobs.iter().take(looked).filter(|j| !inside.contains(&j.code.to_string())).take(most) {
        let title = short(&job.spec().command);
        let row = job_row(job, title.clone());
        rows.push(RunRow {
            code: job.code.to_string(),
            title,
            repository: String::new(),
            branch: String::new(),
            commit: String::new(),
            subject: String::new(),
            standing: row.standing,
            started_ms: Some(job.state().started_ms).filter(|ms| *ms > 0).or_else(|| job.queued_ms()).unwrap_or(0),
            seconds: row.seconds,
            jobs: vec![row],
        });
    }
    rows.sort_by(|a, b| b.started_ms.cmp(&a.started_ms).then_with(|| a.code.cmp(&b.code)));
    rows.truncate(most);
    rows
}

/// The steps the workflow job `code` has ended so far; none for a job that is one command.
pub fn steps(store: &Store, code: &str) -> Vec<StepRow> {
    let Some(job) = Code::parse(code).and_then(|c| store.look(c)) else { return Vec::new() };
    follow::read_steps(&job)
        .into_iter()
        .take(MOST_JOBS)
        .map(|s| StepRow { number: s.number, label: short(&s.label), standing: Standing::of_word(&s.state), ms: s.ms, code: s.job.map(|c| c.to_string()) })
        .collect()
}

fn job_of(store: &Store, code: Code) -> Result<Job, String> {
    store.look(code).ok_or_else(|| format!("there is no job {code}"))
}

/// The end of the log of `code`, at most `most` bytes, as plain text. A log that left this computer for the storage location is
/// not fetched by a look (that starts the program of the drive): `azci logs` brings it back.
///
/// # Errors
///
/// There is no such job, or its log is gone, and why.
pub fn log(store: &Store, code: &str, most: u64) -> Result<String, String> {
    let job = job_of(store, Code::read(code)?)?;
    if let Some(why) = job.log_removed() {
        return Err(format!("job {code} has no log here: {why}. In a terminal, azci logs {code} looks for a copy"));
    }
    Ok(plain(&job.log_end(most.min(MOST_LOG_BYTES))))
}

/// Stops the run or the job `code`. One that has ended stays as it is. Blocking.
///
/// # Errors
///
/// There is no such run or job, or it could not be told.
pub fn stop(store: &Store, code: &str) -> Result<(), String> {
    let code = Code::read(code)?;
    if store.root.join("ci").join(code.to_string()).is_dir() {
        if ci_run::is_going(store, code) {
            ci_run::cancel_run(store, code)?;
        }
        return Ok(());
    }
    let job = job_of(store, code)?;
    if job.state().status == Status::Lost && remote::node_of(&job).is_some() {
        // the machine may still work on it, and nobody is left here to tell it: an end written here would be a lie
        return Err(format!("nothing follows this job any more. In a terminal, azci cancel {code} reaches the machine again"));
    }
    runner::cancel(&job).map(drop)
}

#[cfg(test)]
#[path = "runs_view_test.rs"]
mod tests;
