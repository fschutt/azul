//! The runs of this machine for a window on another one: `azci __runs look N | steps CODE | log CODE BYTES | stop CODE`.
//!
//! The answer is one JSON object on stdout with `"v": 2`. Exit 0: the answer. Exit 4: this machine has no such run or job, and `error` says so. Any
//! other exit, or an answer without `v`: the program is too old for the question, or it could not read its folder. How much one answer holds
//! is limited here, whatever is asked for.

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

const USAGE: &str = "usage: azci __runs look N | steps CODE | log CODE BYTES | stop CODE";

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

/// The answer to the words after `__runs`, and the exit code.
///
/// # Errors
///
/// The words are none of this command, or the run could not be stopped.
pub fn answer(store: &Store, words: &[&str]) -> Result<(Value, u8), String> {
    // what is not here is told apart from what went wrong
    let there = |code: &str| Code::parse(code).is_some_and(|found| store.look(found).is_some() || store.root.join("ci").join(found.to_string()).is_dir());
    let gone = |code: &str| (json!({"v": VERSION, "error": format!("there is no run or job {}", crate::short(code))}), NOT_THERE);
    Ok(match words {
        ["look", most] => {
            let most: usize = most.parse().map_err(|_| USAGE)?;
            let runs: Vec<Value> = runs_view::runs(store, most.min(MOST_RUNS)).iter().map(run_json).collect();
            (json!({"v": VERSION, "now_ms": crate::clock::now_ms(), "runs": runs}), 0)
        }
        ["steps", code] if there(code) => {
            let found = job_steps(store, code);
            let steps: Vec<Value> = found.steps.iter().map(|s| json!({"number": s.number, "label": s.label, "state": s.standing.word(), "ms": s.ms, "code": s.code, "reason": s.reason})).collect();
            (json!({"v": VERSION, "steps": steps, "failed": found.failed, "failed_more": found.failed_more, "locks": found.locks}), 0)
        }
        ["log", code, most] if there(code) => {
            let most: u64 = most.parse().map_err(|_| USAGE)?;
            match runs_view::log(store, code, most) {
                Ok(text) => (json!({"v": VERSION, "log": text}), 0),
                Err(why) => (json!({"v": VERSION, "error": why}), NOT_THERE),
            }
        }
        ["stop", code] if there(code) => {
            runs_view::stop(store, code)?;
            (json!({"v": VERSION}), 0)
        }
        ["steps" | "stop", code] | ["log", code, _] => gone(code),
        _ => return Err(USAGE.to_string()),
    })
}

/// `azci __runs ...`
pub fn command(store: &Store, args: &[String]) -> Result<u8, String> {
    let (value, exit) = answer(store, &args.iter().map(String::as_str).collect::<Vec<_>>())?;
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

/// The runs in the answer to `__runs look N`.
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

/// The steps and the failed tests in the answer to `__runs steps CODE`.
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

/// The text in the answer to `__runs log CODE BYTES`, as plain text.
///
/// # Errors
///
/// It is no such answer, or it says why there is none.
pub fn parse_log(answer: &str) -> Result<String, String> {
    let value = read(answer)?;
    value["log"].as_str().map(crate::terminal::plain).ok_or_else(|| "the answer has no log".to_string())
}

/// Whether the answer to `__runs stop CODE` says that it stopped.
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
