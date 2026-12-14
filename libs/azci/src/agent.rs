//! The caller of azci. A shell of Claude Code has `CLAUDECODE`, `CLAUDE_CODE_ENTRYPOINT` and `CLAUDE_CODE_SESSION_ID` set (read by
//! name on 2026-12-14). When one of them is, the caller is an agent, and an agent pays in tokens for every call and every line.
//! So azci says once per session how to use it without polling, keeps a long table short, and answers a poll that has no new
//! fact with the same few lines every time. Nothing here refuses a command, hides a state or makes up an answer: the guard
//! says what the job does now and what to run instead.
//!
//! Only the names of the markers are looked for. The one value that is read is the session id, and it is used for two small
//! files of the store (`agent/<digest>/hinted` and `asks`), never printed and never sent anywhere.

use std::{
    fs,
    io::Write,
    path::PathBuf,
    time::Duration,
};

use crate::{
    follow,
    job::{now_ms, Job, Status, Store},
    replicate,
};

/// Variables that only the shell of an agent has. Other agents are added when their documentation names a variable: a guess
/// would call a person an agent.
static MARKERS: [&str; 3] = ["CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_SESSION_ID"];
/// The variable that holds the id of the session.
const SESSION_VAR: &str = "CLAUDE_CODE_SESSION_ID";
/// `AZCI_AGENT=off` makes the caller a person, `AZCI_AGENT=on` an agent without a session.
const OVERRIDE_VAR: &str = "AZCI_AGENT";
/// A session id longer than this is cut: it is only the name of a folder after its digest.
const LONGEST_SESSION: usize = 128;
/// The session folders kept: the oldest are removed when a new one is made.
const MOST_SESSIONS: usize = 200;
/// A session folder that was not touched for this long is removed.
const SESSION_DAYS: u64 = 14;
/// The asks kept of a session: the oldest are dropped when the file is longer than twice this.
const MOST_ASKS: usize = 200;
/// A caller that tells no session id is hinted again after this long, as it cannot be told from the next one.
const HINT_AGAIN_MS: u64 = 3_600_000;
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Caller {
    Person,
    /// `session`: the id the agent runs under, when it tells one.
    Agent { session: Option<String> },
}

impl Caller {
    pub fn is_agent(&self) -> bool {
        matches!(self, Caller::Agent { .. })
    }

    pub fn session(&self) -> Option<&str> {
        match self {
            Caller::Agent { session } => session.as_deref(),
            Caller::Person => None,
        }
    }
}

/// Who calls, from the variables `var` gives. A marker only has to be set.
pub fn detect(var: &dyn Fn(&str) -> Option<String>) -> Caller {
    match var(OVERRIDE_VAR).as_deref() {
        Some("off" | "0" | "no") => return Caller::Person,
        Some("on" | "1" | "yes") => return Caller::Agent { session: session_of(var) },
        _ => {}
    }
    if MARKERS.iter().any(|name| var(name).is_some()) {
        Caller::Agent { session: session_of(var) }
    } else {
        Caller::Person
    }
}

fn session_of(var: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let id: String = var(SESSION_VAR)?.trim().chars().take(LONGEST_SESSION).collect();
    (!id.is_empty()).then_some(id)
}

/// The caller of this process.
pub fn caller() -> Caller {
    detect(&|name| std::env::var_os(name).map(|v| v.to_string_lossy().into_owned()))
}

// ---------------------------------------------------------------------------------------------------------------
// the files of a session

fn agent_dir(store: &Store) -> PathBuf {
    store.root.join("agent")
}

/// The folder of a session, made when it is not there. It is named by a digest, so that no id can name another folder.
fn session_dir(store: &Store, session: Option<&str>) -> Option<PathBuf> {
    let name = match session {
        Some(id) => {
            let digest = replicate::sha384(|out| out.write_all(id.as_bytes()).map_err(|e| e.to_string())).ok()?;
            digest.strip_prefix("sha384:")?.chars().take(24).collect::<String>()
        }
        None => "unknown".to_string(),
    };
    let dir = agent_dir(store).join(name);
    if !dir.is_dir() {
        prune(store, now_ms());
        fs::create_dir_all(&dir).ok()?;
    }
    Some(dir)
}

/// Removes the session folders that are old, and the oldest ones when there are more than [`MOST_SESSIONS`].
fn prune(store: &Store, now: u64) {
    let mut found: Vec<(u64, PathBuf)> = fs::read_dir(agent_dir(store))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| {
            let touched = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as u64);
            (touched, e.path())
        })
        .collect();
    found.sort_unstable();
    let too_many = found.len().saturating_sub(MOST_SESSIONS - 1);
    for (at, (touched, path)) in found.into_iter().enumerate() {
        let old = now.saturating_sub(touched) > SESSION_DAYS * 86_400_000;
        if old || at < too_many {
            let _ = fs::remove_dir_all(path);
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the hint

/// What an agent is told the first time in a session. It goes to stderr: stdout stays what the command prints.
pub const HINT: &str = "AzCI, for an agent (shown once per session): start a job with `azci run --json -- '<command>'`, then wait with `azci wait <id> --timeout 30m` as a BACKGROUND command. It prints once, when the job ends. Never poll `azci status` in a loop: every look costs tokens, and a repeated one gets the same answer. After `azci run ... --on-finish resume` (or `--then-resume`) END YOUR TURN and do not poll: azci restarts this session when the job ends. `azci install claude` prints the skill.";

/// The hint, when this session has not had it. Asking marks the session as hinted.
pub fn hint_once(store: &Store, caller: &Caller, now: u64) -> Option<&'static str> {
    if !caller.is_agent() {
        return None;
    }
    let marker = session_dir(store, caller.session())?.join("hinted");
    let before: Option<u64> = fs::read_to_string(&marker).ok().and_then(|t| t.trim().parse().ok());
    let again = caller.session().is_none() && before.is_some_and(|t| now.saturating_sub(t) >= HINT_AGAIN_MS);
    if before.is_some() && !again {
        return None;
    }
    fs::write(&marker, now.to_string()).ok()?;
    Some(HINT)
}

// ---------------------------------------------------------------------------------------------------------------
// the guard against polling

/// `14:32` in UTC. A machine does not tell its time zone without a library, so the answer says UTC.
fn clock(ms: u64) -> String {
    let minutes = ms / 60_000 % 1440;
    format!("{:02}:{:02} UTC", minutes / 60, minutes % 60)
}

/// Where a running job is and when it should end, as one line: `job 7: running, step 3 of 9, estimated end 14:32 UTC.` The same
/// line for the same state, so that the cache of the session is not broken by a line that changed for nothing.
pub fn running_line(store: &Store, job: &Job, now: u64) -> String {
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
    format!("job {}: running{place}, {end}.", job.number)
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
    let n = job.number;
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
    let dir = session_dir(store, Some(session))?;
    let file = dir.join("asks");
    let text = fs::read_to_string(&file).unwrap_or_default();
    let key = job.number.to_string();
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
    let new = dir.join(format!("asks.{}", std::process::id()));
    if fs::write(&new, kept).is_ok() {
        let _ = fs::rename(&new, &file);
    }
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
