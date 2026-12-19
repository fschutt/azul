//! The caller of azci, and what azci does for an agent. Who calls, the hint once per session and the folders of the sessions are in
//! `azlin-agent-kit`, the same for every program an agent may call; what is azci's own is here: the guard against polling, the short table
//! of `status` and the short log. A shell of Claude Code has `CLAUDECODE`, `CLAUDE_CODE_ENTRYPOINT` and `CLAUDE_CODE_SESSION_ID` set (read by
//! name on 2026-12-14). When one of them is, the caller is an agent, and an agent pays in tokens for every call and every line.
//! So azci says once per session how to use it without polling, keeps a long table short, and answers a poll that has no new
//! fact with the same few lines every time. Nothing here refuses a command, hides a state or makes up an answer: the guard
//! says what the job does now and what to run instead.
//!
//! Only the names of the markers are looked for. The one value that is read is the session id, and it is used for two small
//! files of the store (`agent/<digest>/hinted` and `asks`), never printed and never sent anywhere.

use std::{fs, time::Duration};

use azlin_agent_kit::Sessions;
pub use azlin_agent_kit::Caller;

use crate::{
    follow,
    job::{Job, Status, Store},
    replicate,
};

/// `AZCI_AGENT=off` makes the caller a person, `AZCI_AGENT=on` an agent without a session.
const OVERRIDE_VAR: &str = "AZCI_AGENT";
/// The asks kept of a session: the oldest are dropped when the file is longer than twice this.
const MOST_ASKS: usize = 200;
/// A poll is counted against the estimate of the job, but never in less than this.
const SHORTEST_WINDOW_MS: u64 = 60_000;
/// A job with no earlier run to estimate from is given this long.
const UNKNOWN_WINDOW_MS: u64 = 600_000;
/// Asks of the same job before the guard answers: the third one is the first that gets it.
const FREE_ASKS: usize = 2;
/// How many jobs `azci status` lists for an agent.
pub const MOST_JOBS_LISTED: usize = 10;
/// A `wait` with a timeout under this is a look, not a wait.
pub const LOOK_UNDER: Duration = Duration::from_secs(60);

/// The caller of this process.
pub fn caller() -> Caller {
    azlin_agent_kit::from_env(OVERRIDE_VAR)
}

/// The caller as a check of trust sees it: a marker of an agent counts even when `AZCI_AGENT=off`
/// is set, so that an agent cannot make itself a person.
pub fn strict_caller() -> Caller {
    strict_from(&|name| std::env::var_os(name).map(|v| v.to_string_lossy().into_owned()))
}

/// [`strict_caller`] on the variables `var` gives.
pub fn strict_from(var: &dyn Fn(&str) -> Option<String>) -> Caller {
    let marked = azlin_agent_kit::detect("", var);
    if marked.is_agent() {
        marked
    } else {
        azlin_agent_kit::detect(OVERRIDE_VAR, var)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the files of a session

/// The name of the folder of a session: the first 24 characters of the sha384 of its id, so that no id can name another folder.
fn digest_name(id: &str) -> Option<String> {
    let digest = replicate::sha384(|out| out.write_all(id.as_bytes()).map_err(|e| e.to_string())).ok()?;
    digest.strip_prefix("sha384:").map(|d| d.chars().take(24).collect())
}

fn sessions(store: &Store) -> Sessions {
    Sessions { dir: store.root.join("agent"), name_of: digest_name }
}

// ---------------------------------------------------------------------------------------------------------------
// the hint

/// What an agent is told the first time in a session. It goes to stderr: stdout stays what the command prints.
pub const HINT: &str = "AzCI, for an agent (shown once per session): start a job with `azci run --json -- '<command>'`, then wait with `azci wait <id> --timeout 30m` as a BACKGROUND command. It prints once, when the job ends, so one call answers for the whole job. After `azci run ... --on-finish resume` (or `--then-resume`) END YOUR TURN: azci restarts this session when the job ends. `azci skill claude` prints the skill.";

/// The hint, when this session has not had it. Asking marks the session as hinted.
pub fn hint_once(store: &Store, caller: &Caller, now: u64) -> Option<&'static str> {
    sessions(store).hint_once(caller, HINT, now)
}

// ---------------------------------------------------------------------------------------------------------------
// the guard against polling

/// `14:32` in UTC. A machine does not tell its time zone without a library, so the answer says UTC.
pub fn clock(ms: u64) -> String {
    let minutes = ms / 60_000 % 1440;
    format!("{:02}:{:02} UTC", minutes / 60, minutes % 60)
}

/// Where a running job is and when it should end, as one line: `job abc-defg-hij: running, step 3 of 9, estimated end 14:32 UTC.` The same
/// line for the same state, so that the cache of the session is not broken by a line that changed for nothing.
pub fn running_line(store: &Store, job: &Job, now: u64) -> String {
    // a watch of a GitHub run has no steps and no earlier run to estimate from: it says what it watches and when it looks next
    if let Some(line) = crate::ghwatch::running_line(job, now) {
        return line;
    }
    let steps = follow::read_steps(job).len();
    let place = match follow::read_total(job) {
        Some(total) => format!(", step {} of {total}", (steps + 1).min(total)),
        None if steps > 0 => format!(", after step {steps}"),
        None => String::new(),
    };
    let eta = follow::estimate(store, job, "here", 1).eta_min;
    let state = job.state();
    let began = if state.started_ms > 0 { state.started_ms } else { job.queued_ms().unwrap_or(now) };
    let end = match eta {
        Some(minutes) => {
            let end = began + (minutes * 60_000.0) as u64;
            format!("estimated end {}{}", clock(end), if end < now { " (passed: it runs longer than its earlier runs)" } else { "" })
        }
        None => "no estimate (no earlier passed run of this command)".to_string(),
    };
    format!("job {}: running{place}, {end}.", job.code)
}

/// What the guard tells an agent to do instead, by the way it asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Advice {
    /// With the command line: a background `azci wait`.
    Cli,
    /// With the MCP tools: `azci_wait` with a timeout of a minute or more.
    Mcp,
}

fn running_text(store: &Store, job: &Job, now: u64, advice: Advice) -> String {
    let n = job.code;
    let line = running_line(store, job, now);
    match advice {
        Advice::Cli => format!("{line}\nCalling again costs you tokens: run `azci wait {n}` as a background command, it prints once, when the job ends."),
        Advice::Mcp => format!("{line}\nCalling again costs you tokens: call azci_wait with timeout_s 60 or more, it answers once, when the job ends."),
    }
}

/// How long the asks of a job count: its estimate, never under a minute.
fn window_ms(store: &Store, job: &Job) -> u64 {
    match follow::estimate(store, job, "here", 1).eta_min {
        Some(minutes) => ((minutes * 60_000.0) as u64).max(SHORTEST_WINDOW_MS),
        None => UNKNOWN_WINDOW_MS,
    }
}

/// An agent asks about `job` with `status`, or with a `wait` that is under a minute. The third such ask within the estimate of
/// the job gets the text of the guard, and `Some` says the exit code is 10. A job that has ended is always answered as it is, and
/// a caller with no session id is not guarded: its asks cannot be told from the ones of another session.
pub fn poll_guard(store: &Store, caller: &Caller, job: &Job, now: u64, advice: Advice) -> Option<String> {
    let session = caller.session()?;
    let dir = sessions(store).dir_of(Some(session))?;
    let file = dir.join("asks");
    let text = fs::read_to_string(&file).unwrap_or_default();
    let key = job.code.to_string();
    let line = format!("{now}\t{key}");
    let mut lines: Vec<&str> = text.lines().collect();
    let window = window_ms(store, job);
    let before = lines
        .iter()
        .filter_map(|l| l.split_once('\t'))
        .filter(|(at, number)| *number == key && at.parse::<u64>().is_ok_and(|t| now.saturating_sub(t) <= window))
        .count();
    lines.push(&line);
    if lines.len() > 2 * MOST_ASKS {
        lines.drain(..lines.len() - MOST_ASKS);
    }
    let kept = lines.join("\n") + "\n";
    let _ = crate::fsio::write_whole(&file, kept);
    let running = !job.state().status.is_final();
    (running && before >= FREE_ASKS).then(|| running_text(store, job, now, advice))
}

// ---------------------------------------------------------------------------------------------------------------
// the table of `status`

/// The jobs an agent is shown: the running ones first, then the newest, [`MOST_JOBS_LISTED`] in all.
pub fn pick_jobs(jobs: Vec<Job>) -> (Vec<Job>, usize) {
    let total = jobs.len();
    let (mut running, rest): (Vec<Job>, Vec<Job>) = jobs.into_iter().partition(|j| matches!(j.state().status, Status::Preparing | Status::Running));
    running.extend(rest);
    running.truncate(MOST_JOBS_LISTED);
    let left = total - running.len();
    (running, left)
}

// ---------------------------------------------------------------------------------------------------------------
// the log of `log`

/// How many lines of a log an agent is shown at once.
pub const MOST_LOG_LINES: usize = 200;

/// A short log as it is. A long one is its last [`MOST_LOG_LINES`] lines, under a line that says how long it is and where the
/// whole file is, so that the agent reads the part it needs (`grep`, `sed -n`) instead of all of it.
pub fn log_for_agent(text: &str, path: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() <= MOST_LOG_LINES {
        return text.to_string();
    }
    let tail = lines[lines.len() - MOST_LOG_LINES..].join("\n");
    format!("the log has {} lines, the last {MOST_LOG_LINES} follow. The whole file: {path}\n{tail}\n", lines.len())
}

#[cfg(test)]
#[path = "agent_test.rs"]
mod tests;
