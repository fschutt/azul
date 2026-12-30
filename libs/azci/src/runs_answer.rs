//! The runs of this machine for a window on another one: `azci __runs`, with a [`Question`] as JSON on the standard input.
//!
//! The question is no word of the command, because ssh hands a command to a shell. The answer is one JSON object on stdout with `"v": 2`, or with
//! `"v": 2` and an `error` that says why there is none. Anything else comes from a program that does not know the question. How much one answer holds is
//! limited here, whatever is asked for.

use std::io::Read;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{
    follow,
    job::{Code, Store},
    lock_told::Locks,
    runs_view::{self, JobRow, RunRow, Standing, StepRow},
};

/// The version of the answer.
const VERSION: u64 = 2;
/// The most runs of one answer.
pub const MOST_RUNS: usize = 60;
/// The most names of failed tests of one job.
pub const MOST_FAILED: usize = 20;
/// The most of a log that is searched for failed tests.
const MOST_SEARCHED_BYTES: u64 = 4 << 20;
/// The exit code when there is no such run or job.
pub const NOT_THERE: u8 = 4;

/// The most bytes of a question.
const LONGEST_QUESTION: u64 = 4096;

/// What a window on another machine can ask.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Question {
    /// The newest runs, this many at the most.
    Look { most: usize },
    /// The steps of a job and the tests that failed in it.
    Steps { code: Code },
    /// The end of the log of a job, this many bytes at the most.
    Log { code: Code, most: u64 },
    /// Stops a run or a job.
    Stop { code: Code },
}

impl Question {
    /// What goes to the standard input of `azci __runs`.
    pub fn text(&self) -> String {
        json!(self).to_string()
    }
}

/// The steps of a job, and the tests that failed in it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JobSteps {
    pub steps: Vec<StepRow>,
    pub failed: Vec<String>,
    /// How many failed tests are not in the list.
    pub failed_more: usize,
    /// The locks that the job had. `None` for a job whose folder has no list of them.
    pub locks: Option<Locks>,
}

fn run_json(run: &RunRow) -> Value {
    let jobs: Vec<Value> = run
        .jobs
        .iter()
        .map(|job| json!({"name": job.name, "state": job.standing.word(), "code": job.code, "node": job.node, "seconds": job.seconds, "reason": job.reason}))
        .collect();
    json!({
        "code": run.code, "title": run.title, "repository": run.repository, "branch": run.branch, "commit": run.commit, "subject": run.subject,
        "state": run.standing.word(), "started_ms": run.started_ms, "seconds": run.seconds, "jobs": jobs, "notes": run.notes,
    })
}

/// The steps of the job `code` with its failed tests.
pub fn job_steps(store: &Store, code: &str) -> JobSteps {
    let steps = runs_view::steps(store, code);
    let job = Code::parse(code).and_then(|code| store.look(code));
    let locks = job.as_ref().and_then(|job| Locks::of_job(&job.dir));
    let failed = job
        .and_then(|job| {
            let state = job.state();
            let log = follow::digest(store, &job, &state)?.log_job;
            Some(follow::failed_tests(&store.look(log)?.log_end(MOST_SEARCHED_BYTES)))
        })
        .unwrap_or_default();
    let (mut names, mut more) = failed;
    more += names.len().saturating_sub(MOST_FAILED);
    names.truncate(MOST_FAILED);
    JobSteps { steps, failed: names, failed_more: more, locks }
}

/// The answer to a question, and the exit code.
///
/// # Errors
///
/// The run could not be stopped.
pub fn answer(store: &Store, question: Question) -> Result<(Value, u8), String> {
    // what is not here is told apart from what went wrong
    let there = |code: Code| store.look(code).is_some() || store.root.join("ci").join(code.to_string()).is_dir();
    Ok(match question {
        Question::Look { most } => {
            let runs: Vec<Value> = runs_view::runs(store, most.min(MOST_RUNS)).iter().map(run_json).collect();
            (json!({"v": VERSION, "now_ms": crate::clock::now_ms(), "runs": runs}), 0)
        }
        Question::Steps { code } | Question::Log { code, .. } | Question::Stop { code } if !there(code) => {
            (json!({"v": VERSION, "error": format!("there is no run or job {code}")}), NOT_THERE)
        }
        Question::Steps { code } => {
            let found = job_steps(store, &code.to_string());
            let steps: Vec<Value> = found.steps.iter().map(|s| json!({"number": s.number, "label": s.label, "state": s.standing.word(), "ms": s.ms, "code": s.code, "reason": s.reason})).collect();
            (json!({"v": VERSION, "steps": steps, "failed": found.failed, "failed_more": found.failed_more, "locks": found.locks}), 0)
        }
        Question::Log { code, most } => match runs_view::log(store, &code.to_string(), most) {
            Ok(text) => (json!({"v": VERSION, "log": text}), 0),
            Err(why) => (json!({"v": VERSION, "error": why}), NOT_THERE),
        },
        Question::Stop { code } => {
            runs_view::stop(store, &code.to_string())?;
            (json!({"v": VERSION}), 0)
        }
    })
}

/// The question in `from`.
fn question(from: impl Read) -> Result<Question, String> {
    let mut text = String::new();
    from.take(LONGEST_QUESTION).read_to_string(&mut text).map_err(|why| format!("standard input: {why}"))?;
    serde_json::from_str(&text).map_err(|why| format!("the question cannot be read: {why}"))
}

/// `azci __runs`: a window that asks gets every refusal as an answer too, because it does not see what this machine prints beside it.
pub fn command(store: &Store) -> Result<u8, String> {
    let (value, exit) = question(std::io::stdin()).and_then(|question| answer(store, question)).unwrap_or_else(|why| (json!({"v": VERSION, "error": why}), NOT_THERE));
    crate::say(&value.to_string());
    Ok(exit)
}

fn text(value: &Value) -> String {
    runs_view::short(value.as_str().unwrap_or(""))
}

fn code(value: &Value) -> Option<String> {
    value.as_str().and_then(Code::parse).map(|code| code.to_string())
}

/// The answer of another machine as JSON. It comes from outside: every text is cut and cleaned, every list has a cap.
fn read(answer: &str) -> Result<Value, String> {
    let value: Value = serde_json::from_str(answer.trim()).map_err(|_| "the answer is none of azci".to_string())?;
    match value["v"].as_u64() {
        Some(VERSION) => {}
        Some(other) => return Err(format!("the answer has version {other}, and this azci reads version {VERSION}")),
        None => return Err("the answer is none of azci".to_string()),
    }
    match value["error"].as_str() {
        Some(why) => Err(runs_view::short(why)),
        None => Ok(value),
    }
}

/// The runs in the answer to [`Question::Look`].
///
/// # Errors
///
/// It is no such answer, or it says why there is none.
pub fn parse_runs(answer: &str) -> Result<Vec<RunRow>, String> {
    let value = read(answer)?;
    let runs = value["runs"].as_array().ok_or("the answer names no runs")?;
    Ok(runs
        .iter()
        .take(MOST_RUNS)
        .filter_map(|run| {
            let jobs = run["jobs"].as_array().into_iter().flatten().take(runs_view::MOST_JOBS);
            Some(RunRow {
                code: code(&run["code"])?,
                title: text(&run["title"]),
                repository: text(&run["repository"]),
                branch: text(&run["branch"]),
                commit: text(&run["commit"]),
                subject: text(&run["subject"]),
                standing: Standing::named(run["state"].as_str().unwrap_or("")),
                started_ms: run["started_ms"].as_u64().unwrap_or(0),
                seconds: run["seconds"].as_u64().unwrap_or(0),
                jobs: jobs
                    .map(|job| JobRow {
                        name: text(&job["name"]),
                        standing: Standing::named(job["state"].as_str().unwrap_or("")),
                        code: code(&job["code"]),
                        node: text(&job["node"]),
                        seconds: job["seconds"].as_u64().unwrap_or(0),
                        reason: text(&job["reason"]),
                    })
                    .collect(),
                notes: run["notes"].as_array().into_iter().flatten().take(runs_view::MOST_NOTES).map(text).collect(),
            })
        })
        .collect())
}

/// The steps and the failed tests in the answer to [`Question::Steps`].
///
/// # Errors
///
/// It is no such answer, or it says why there is none.
pub fn parse_steps(answer: &str) -> Result<JobSteps, String> {
    let value = read(answer)?;
    let steps = value["steps"].as_array().ok_or("the answer names no steps")?;
    Ok(JobSteps {
        steps: steps
            .iter()
            .take(runs_view::MOST_JOBS)
            .map(|step| StepRow {
                number: step["number"].as_u64().and_then(|n| usize::try_from(n).ok()).unwrap_or(0),
                label: text(&step["label"]),
                standing: Standing::named(step["state"].as_str().unwrap_or("")),
                ms: step["ms"].as_u64().unwrap_or(0),
                code: code(&step["code"]),
                reason: text(&step["reason"]),
            })
            .collect(),
        failed: value["failed"].as_array().into_iter().flatten().take(MOST_FAILED).map(text).filter(|name| !name.is_empty()).collect(),
        failed_more: value["failed_more"].as_u64().and_then(|n| usize::try_from(n).ok()).unwrap_or(0),
        locks: serde_json::from_value(value["locks"].clone()).ok(),
    })
}

/// The text in the answer to [`Question::Log`], as plain text.
///
/// # Errors
///
/// It is no such answer, or it says why there is none.
pub fn parse_log(answer: &str) -> Result<String, String> {
    let value = read(answer)?;
    value["log"].as_str().map(crate::terminal::plain).ok_or_else(|| "the answer has no log".to_string())
}

/// Whether the answer to [`Question::Stop`] says that it stopped.
///
/// # Errors
///
/// It is no such answer, or it says why the run goes on.
pub fn parse_done(answer: &str) -> Result<(), String> {
    read(answer).map(|_| ())
}

#[cfg(test)]
#[path = "runs_answer_test.rs"]
mod tests;
