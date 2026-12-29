//! What an agent reads while a job runs. It starts a command in the background and reads one answer at the end, or one short
//! line when something changes. It never loops on `status`.
//!
//! - `wait <job>... [--any|--all] [--timeout T] [--json]` prints nothing until the answer. The answer is one line, and for a
//!   failed job the failed step, its exit code, the last 20 lines of its log and the command for the whole log (with `--json` also the
//!   names of the tests that failed, at most 40, from the output of libtest). Exit 10: still running, call it again.
//! - `watch [<job>...] [--json]` prints one short line for each change of a job, the id first, for a monitor.
//! - `run --json` prints the estimate at once, `run --and-wait` the answer of a short job.
//! - `skill claude` (`install claude` is the old word) prints the text of the skill an agent reads.

use std::{
    collections::HashSet,
    fs,
    io::Write,
    thread,
    time::{Duration, Instant},
};

use serde_json::{json, Value};

use crate::{
    agent, exit_code,
    hook::{self, Hook},
    say,
    clock::{now_ms, seconds},
    end::{self, Standing, StepEnd},
    job::{Code, Job, State, Status, Store},
};

/// The exit code of `wait` and `run --and-wait` while a job still runs: call it again.
pub const STILL_RUNNING: u8 = 10;
/// How often the folder of a job is looked at while waiting.
const LOOK: Duration = Duration::from_millis(100);
/// How often `watch` looks. A look reads the folder of each job it watches.
const WATCH_LOOK: Duration = Duration::from_millis(250);
/// More jobs than this in one `wait` or `watch` are refused.
pub const MOST_JOBS: usize = 64;
/// A timeout of more than a day is a day, one of less than a second is a second.
const LONGEST_S: u64 = 24 * 3600;
/// How many lines of the log of a failed step the answer shows.
pub const DIGEST_LINES: usize = 20;
/// Digests after this many failed jobs are left out of an answer. The ids are still listed.
const MOST_DIGESTS: usize = 3;
/// The names of failed tests that the answer of a failed job lists; the rest is counted.
pub const MOST_FAILED_TESTS: usize = 40;
/// A name of a test is cut after this many bytes.
const MOST_TEST_NAME_BYTES: usize = 200;
/// The names are looked for in this many bytes at the end of the log: the list `failures:` of libtest comes last.
const TEST_LOG_BYTES: u64 = 1 << 20;
/// A job that is short is waited for this long by `run --and-wait`, unless `--timeout` says more.
pub const AND_WAIT_S: u64 = 120;
/// How many of the newest jobs are read for the estimate of a command.
const HISTORY_JOBS: usize = 200;
/// The longest label of a step in a line of `watch`.
const LABEL_CHARS: usize = 60;

pub const WAIT_USAGE: &str = "usage: azci wait <job>... [--any | --all] [--timeout 90s|30m|2h] [--json]";
pub const WATCH_USAGE: &str = "usage: azci watch [<job>...] [--json] [--timeout 90s|30m|2h] [--hook COMMAND [--allow cancel]]";

// ---------------------------------------------------------------------------------------------------------------
// the steps of a job

/// One step of a workflow job, written to its `steps` file when the step ends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepLine {
    pub number: usize,
    /// `None`: a word that this azci does not know. It is no pass.
    pub end: Option<StepEnd>,
    pub ms: u64,
    pub exit: Option<i32>,
    /// The guest job that ran the step: its log is the log of the step.
    pub job: Option<Code>,
    /// Why it ended so; empty when there is nothing to say.
    pub reason: String,
    pub label: String,
}

/// The most characters of a label and of a reason in the `steps` file.
const MOST_LABEL: usize = 200;
const MOST_REASON: usize = 400;

fn dash<T: ToString>(value: Option<T>) -> String {
    value.map_or_else(|| "-".to_string(), |v| v.to_string())
}

impl StepLine {
    /// The line of a step that has just ended. `exit` and `job`: of the guest that ran it.
    pub fn of(report: &crate::job_run::StepReport, exit: Option<i32>, job: Option<Code>) -> StepLine {
        StepLine { number: report.number, end: Some(report.end), ms: report.ms, exit, job, reason: report.reason.clone(), label: report.label.clone() }
    }

    pub fn to_text(&self) -> String {
        let line = |text: &str, most: usize| -> String { text.chars().map(|c| if c.is_control() { ' ' } else { c }).take(most).collect() };
        format!("{}\t{}\t{}\t{}\t{}\t{}\t{}\n", self.number, dash(self.end.map(StepEnd::tag)), self.ms, dash(self.exit), dash(self.job), line(&self.reason, MOST_REASON), line(&self.label, MOST_LABEL))
    }

    pub fn parse(line: &str) -> Option<StepLine> {
        let mut fields = line.splitn(7, '\t');
        Some(StepLine {
            number: fields.next()?.parse().ok()?,
            end: StepEnd::of_tag(fields.next()?),
            ms: fields.next()?.parse().ok()?,
            exit: fields.next()?.parse().ok(),
            job: fields.next()?.parse().ok(),
            reason: fields.next()?.to_string(),
            label: fields.next()?.to_string(),
        })
    }

    /// The word of a line of `watch`, for a step that ran or should have: the others end in no time and say nothing.
    fn event_word(&self) -> Option<&'static str> {
        match self.end {
            Some(StepEnd::Passed) => Some("done"),
            Some(
                end @ (StepEnd::Failed
                | StepEnd::LetPass
                | StepEnd::NoResult
                | StepEnd::TimedOut
                | StepEnd::OutOfMemory
                | StepEnd::OutOfMemoryTogether
                | StepEnd::OutOfMemoryOfMachine
                | StepEnd::DiskFull
                | StepEnd::OverLimit
                | StepEnd::JobTimedOut
                | StepEnd::Cancelled
                | StepEnd::Held
                | StepEnd::NotReached
                | StepEnd::LeftOut(_)
                | StepEnd::CouldNotRun),
            ) => Some(end.word()),
            Some(StepEnd::Assumed | StepEnd::Provided | StepEnd::Collected | StepEnd::Skipped) => None,
            None => Some("ended in a way that this azci does not know"),
        }
    }
}

/// The steps a job has ended so far. A half-written last line is not read yet.
pub fn read_steps(job: &Job) -> Vec<StepLine> {
    fs::read_to_string(job.steps_path()).unwrap_or_default().lines().filter_map(StepLine::parse).collect()
}

/// The step that a failed job ended with: the first that failed, else the first that could not run.
fn step_at_fault(steps: &[StepLine]) -> Option<&StepLine> {
    steps.iter().find(|step| step.end.is_some_and(StepEnd::is_failure)).or_else(|| steps.iter().find(|step| step.end == Some(StepEnd::CouldNotRun)))
}

/// How many steps the job has in all, when the job said so before its first step.
pub fn read_total(job: &Job) -> Option<usize> {
    fs::read_to_string(job.dir.join("steps.total")).ok()?.trim().parse().ok()
}

/// Says how many steps the job has: `status` and the guard against polling show it as `step 3 of 9`.
pub fn write_total(job: &Job, total: usize) -> std::io::Result<()> {
    fs::write(job.dir.join("steps.total"), total.to_string())
}

/// Adds the step that has just ended.
pub fn append_step(job: &Job, line: &StepLine) -> std::io::Result<()> {
    let mut file = fs::OpenOptions::new().append(true).create(true).open(job.steps_path())?;
    file.write_all(line.to_text().as_bytes())
}

/// The same for a job that goes on: a line that could not be written is missing in the list of the steps, and the log says so.
pub fn note_step(job: &Job, line: &StepLine) {
    if let Err(why) = append_step(job, line) {
        eprintln!("AzCI: step {} is missing in the list of the steps: {}", line.number, crate::fsio::io_error(&job.steps_path(), &why));
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the arguments

/// `30m`, `90s`, `2h` or a number of seconds. The second value says what was changed: a day at most, a second at least.
pub fn parse_timeout(text: &str) -> Result<(Duration, Option<String>), String> {
    let bad = || format!("{text:?} is not a time: write 90s, 30m or 2h");
    let wanted = crate::clock::parse_span(text, false).ok_or_else(bad)?;
    let used = wanted.clamp(1, LONGEST_S);
    let note = (used != wanted).then(|| format!("--timeout {text} is taken as {used} s: a wait is a second at least and 24 hours at most"));
    Ok((Duration::from_secs(used), note))
}

/// What `wait` and `watch` were asked for.
#[derive(Debug, PartialEq)]
pub struct Args {
    pub ids: Vec<Code>,
    pub any: bool,
    pub timeout: Option<Duration>,
    pub json: bool,
    /// `watch --hook`: the command that hears of the points of decision.
    pub hook: Option<String>,
    /// `watch --allow cancel`: what the hook may do.
    pub allow: Vec<String>,
    /// What was changed in the arguments, for stderr.
    pub notes: Vec<String>,
}

fn parse_common(args: &[String], usage: &str) -> Result<Args, String> {
    let mut out = Args { ids: Vec::new(), any: false, timeout: None, json: false, hook: None, allow: Vec::new(), notes: Vec::new() };
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--any" => out.any = true,
            "--all" => out.any = false,
            "--json" => out.json = true,
            "--hook" => out.hook = Some(it.next().ok_or(usage)?.clone()),
            "--allow" => {
                let what = it.next().ok_or(usage)?;
                if what != "cancel" {
                    return Err(format!("--allow {what}: a hook may be allowed to `cancel` and to nothing else\n{usage}"));
                }
                out.allow.push(what.clone());
            }
            "--timeout" => {
                let (time, note) = parse_timeout(it.next().ok_or(usage)?)?;
                out.timeout = Some(time);
                out.notes.extend(note);
            }
            flag if flag.starts_with("--") => return Err(format!("unknown option {flag}\n{usage}")),
            code => {
                let id = Code::read(code)?;
                if !out.ids.contains(&id) {
                    out.ids.push(id);
                }
            }
        }
    }
    if out.ids.len() > MOST_JOBS {
        return Err(format!("{} jobs: at most {MOST_JOBS} in one call", out.ids.len()));
    }
    Ok(out)
}

pub fn parse_wait(args: &[String]) -> Result<Args, String> {
    let out = parse_common(args, WAIT_USAGE)?;
    if out.hook.is_some() || !out.allow.is_empty() {
        return Err(format!("wait has no --hook and no --allow: `azci watch --hook` has them\n{WAIT_USAGE}"));
    }
    if out.ids.is_empty() {
        return Err("which job? (its code, see `azci status`)".to_string());
    }
    Ok(out)
}

pub fn parse_watch(args: &[String]) -> Result<Args, String> {
    let out = parse_common(args, WATCH_USAGE)?;
    if out.any {
        return Err("watch has no --any: it follows every job it is given".to_string());
    }
    if out.hook.is_none() && !out.allow.is_empty() {
        return Err(format!("--allow is for what a hook may do: give --hook too\n{WATCH_USAGE}"));
    }
    Ok(out)
}

fn ids_of(jobs: &[Job]) -> String {
    jobs.iter().map(|j| j.code.to_string()).collect::<Vec<_>>().join(" ")
}

// ---------------------------------------------------------------------------------------------------------------
// wait

/// How a wait came out.
pub struct Outcome {
    /// The jobs that have ended, in the order of the ids, with how they ended.
    pub ended: Vec<(Job, State)>,
    pub running: Vec<Job>,
    /// The time ran out before the jobs were done.
    pub timed_out: bool,
}

/// Looks at the jobs until all of them (or, with `any`, one of them) have ended, or until `timeout`. It prints nothing.
pub fn wait_for(jobs: Vec<Job>, any: bool, timeout: Option<Duration>) -> Outcome {
    let began = Instant::now();
    loop {
        let states: Vec<State> = jobs.iter().map(Job::state).collect();
        let done = states.iter().filter(|s| s.status.is_final()).count();
        let finished = if any { done > 0 } else { done == jobs.len() };
        if finished || timeout.is_some_and(|t| began.elapsed() >= t) {
            let (mut ended, mut running) = (Vec::new(), Vec::new());
            for (job, state) in jobs.into_iter().zip(states) {
                if state.status.is_final() {
                    ended.push((job, state));
                } else {
                    running.push(job);
                }
            }
            return Outcome { ended, running, timed_out: !finished };
        }
        thread::sleep(LOOK);
    }
}

/// What a failed job says about itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Digest {
    pub id: Code,
    pub status: Status,
    /// The failed step of a workflow job, else the command of the job.
    pub step: String,
    pub number: Option<usize>,
    pub exit: Option<i32>,
    /// The job whose log is the log of the step: the guest of the step, or the job itself.
    pub log_job: Code,
    pub tail: Vec<String>,
    /// The tests that failed in the output of libtest in that log, in the order they first show, at most [`MOST_FAILED_TESTS`].
    pub failed_tests: Vec<String>,
    /// How many failed tests are not in the list.
    pub failed_tests_more: usize,
}

impl Digest {
    pub fn log_command(&self) -> String {
        format!("azci logs {}", self.log_job)
    }

    fn text(&self) -> String {
        let mut out = match self.number {
            Some(n) => format!("step {n}: {}\n", self.step),
            None => format!("step: {}\n", self.step),
        };
        match (self.status, self.exit) {
            (Status::Lost, _) => out.push_str("exit: none, the job was lost: nothing is left that runs it\n"),
            (_, Some(code)) => out.push_str(&format!("exit: {code}\n")),
            (_, None) => out.push_str("exit: none\n"),
        }
        if self.tail.is_empty() {
            out.push_str("its log is empty\n");
        } else {
            match self.tail.len() {
                1 => out.push_str("the last line of its log:\n"),
                n => out.push_str(&format!("the last {n} lines of its log:\n")),
            }
            for line in &self.tail {
                out.push_str(&format!("  {line}\n"));
            }
        }
        out.push_str(&format!("the whole log: {}", self.log_command()));
        out
    }
}

fn lines_of(text: String) -> Vec<String> {
    text.lines().map(str::to_string).collect()
}

/// The digest of a job that failed or was lost, else nothing.
pub fn digest(store: &Store, job: &Job, state: &State) -> Option<Digest> {
    match state.status {
        Status::Failed | Status::Lost => {}
        Status::Preparing | Status::Running | Status::Passed | Status::Partly | Status::Cancelled => return None,
    }
    let steps = read_steps(job);
    let failed = step_at_fault(&steps);
    let log = failed.and_then(|s| s.job).and_then(|n| store.job(n).ok()).unwrap_or_else(|| job.clone());
    let (failed_tests, failed_tests_more) = failed_tests(&log.log_end(TEST_LOG_BYTES));
    Some(Digest {
        id: job.code,
        status: state.status,
        step: failed.map_or_else(|| crate::short(&job.spec().command), |s| s.label.clone()),
        number: failed.map(|s| s.number),
        exit: failed.and_then(|s| s.exit).or(state.exit),
        log_job: log.code,
        tail: lines_of(log.log_tail(DIGEST_LINES)),
        failed_tests,
        failed_tests_more,
    })
}

/// The names of the tests that failed in the output of libtest (`cargo test`), in the order they first show, and how many more than
/// [`MOST_FAILED_TESTS`] there are. A name comes from a line `test NAME ... FAILED` or from the list under `failures:`, once. What a test
/// printed itself (from `---- NAME stdout ----` to the next `failures:` or `test result:`) is not read: a test cannot make up a name. A name
/// has no control character and at most 200 bytes. A log with no output of libtest gives none.
pub fn failed_tests(log: &str) -> (Vec<String>, usize) {
    let mut names: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut add = |raw: &str| {
        let mut name: String = raw.trim().chars().filter(|c| !c.is_control()).collect();
        let mut end = name.len().min(MOST_TEST_NAME_BYTES);
        while !name.is_char_boundary(end) {
            end -= 1;
        }
        name.truncate(end);
        if !name.is_empty() && seen.insert(name.clone()) && names.len() < MOST_FAILED_TESTS {
            names.push(name);
        }
    };
    let (mut printed_by_a_test, mut in_list) = (false, false);
    for line in log.lines() {
        let line = line.trim_end_matches('\r');
        if line.starts_with("---- ") && line.ends_with(" ----") {
            (printed_by_a_test, in_list) = (true, false);
            continue;
        }
        if line == "failures:" {
            (printed_by_a_test, in_list) = (false, true);
            continue;
        }
        if line.starts_with("test result:") {
            (printed_by_a_test, in_list) = (false, false);
            continue;
        }
        if printed_by_a_test {
            continue;
        }
        if in_list {
            match line.strip_prefix("    ") {
                Some(name) if !name.starts_with(' ') => add(name),
                _ => in_list = false,
            }
            continue;
        }
        if let Some(name) = line.strip_prefix("test ").and_then(|rest| rest.strip_suffix(" ... FAILED")) {
            add(name.strip_suffix(" - should panic").unwrap_or(name));
        }
    }
    let more = seen.len() - names.len();
    (names, more)
}

fn count_words(ended: &[(Job, State)]) -> String {
    let mut parts = Vec::new();
    for status in [Status::Passed, Status::Partly, Status::Failed, Status::Cancelled, Status::Lost] {
        let n = ended.iter().filter(|(_, s)| s.status == status).count();
        if n > 0 {
            parts.push(format!("{n} {}", status.name()));
        }
    }
    parts.join(", ")
}

/// What a job says it left out; a list that cannot be read is said too.
fn left_out_lines(job: &Job) -> Vec<String> {
    match job.left_out() {
        Ok(left) => left.iter().map(|one| format!("left out: {}", one.told())).collect(),
        Err(why) => vec![format!("what it left out cannot be read: {why}")],
    }
}

/// Who reads the text of an answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reader {
    Person,
    /// What a job printed and what a repository named is marked as data for it.
    Agent,
}

impl Reader {
    fn of(caller: &agent::Caller) -> Reader {
        if caller.is_agent() { Reader::Agent } else { Reader::Person }
    }
}

/// The answer of a wait, as text or as one JSON object, and the exit code.
pub fn answer(store: &Store, outcome: &Outcome, timeout: Option<Duration>, json: bool, reader: Reader) -> (String, u8) {
    let digests: Vec<Digest> = outcome.ended.iter().filter_map(|(job, state)| digest(store, job, state)).collect();
    let bad = |status: Status| !matches!(status, Status::Passed | Status::Partly);
    let first_bad = outcome.ended.iter().find(|(_, s)| bad(s.status)).or_else(|| outcome.ended.iter().find(|(_, s)| s.status == Status::Partly));
    let code = if outcome.timed_out { STILL_RUNNING } else { first_bad.map_or(0, |(_, s)| exit_code(s)) };
    let running = ids_of(&outcome.running);
    if json {
        let state = match first_bad {
            _ if outcome.timed_out => Standing::Running,
            Some((_, state)) if state.status == Status::Partly => Standing::Partly,
            Some(_) => Standing::Failed,
            None => Standing::Passed,
        }
        .word();
        let jobs: Vec<String> = outcome
            .ended
            .iter()
            .map(|(job, s)| match digests.iter().find(|d| d.id == job.code) {
                Some(d) => ordered(&[
                    ("id", json!(job.code)),
                    ("state", json!(s.status.name())),
                    ("exit", json!(d.exit)),
                    ("ms", json!(s.duration_ms())),
                    ("step", json!(d.step)),
                    ("step_number", json!(d.number)),
                    ("tail", json!(d.tail)),
                    ("log", json!(d.log_command())),
                    ("failed_tests", json!(d.failed_tests)),
                    ("failed_tests_more", json!(d.failed_tests_more)),
                ]),
                None => {
                    let mut pairs = vec![("id", json!(job.code)), ("state", json!(s.status.name())), ("exit", json!(s.exit)), ("ms", json!(s.duration_ms()))];
                    match job.left_out() {
                        Ok(left) if left.is_empty() && s.status != Status::Partly => {}
                        Ok(left) => pairs.push(("left_out", end::left_to_json(&left))),
                        Err(why) => pairs.push(("left_out_error", json!(why))),
                    }
                    ordered(&pairs)
                }
            })
            .collect();
        let still: Vec<Code> = outcome.running.iter().map(|j| j.code).collect();
        let line = format!("{{\"state\":{},\"jobs\":[{}],\"running\":{},\"exit\":{code}}}", json!(state), jobs.join(","), json!(still));
        return (line, code);
    }
    let mut out = String::new();
    if outcome.timed_out {
        let after = timeout.map_or_else(String::new, |t| format!(" after {}", crate::clock::span(t.as_secs())));
        out.push_str(&format!("still running{after}: {running}. Call azci wait {running} again."));
        if !outcome.ended.is_empty() {
            out.push_str(&format!("\nended: {}", count_words(&outcome.ended)));
        }
    } else if let ([(job, state)], true) = (outcome.ended.as_slice(), outcome.running.is_empty()) {
        out.push_str(&format!("job {}: {}", job.code, state.describe()));
        if let Some(cost) = crate::credits::cost_text(&job.dir) {
            out.push_str(&format!(", {cost}"));
        }
    } else {
        let ids = outcome.ended.iter().map(|(j, _)| j.code.to_string()).collect::<Vec<_>>().join(" ");
        out.push_str(&format!("jobs {ids}: {}", count_words(&outcome.ended)));
        if !outcome.running.is_empty() {
            out.push_str(&format!("; still running: {running}"));
        }
    }
    let mut told = String::new();
    for (job, _) in &outcome.ended {
        let front = if outcome.ended.len() == 1 { String::new() } else { format!("{} ", job.code) };
        left_out_lines(job).iter().for_each(|line| told.push_str(&format!("\n{front}{line}")));
    }
    for d in digests.iter().take(MOST_DIGESTS) {
        // a wait for one job has said which one in its first line
        let heading = if outcome.ended.len() == 1 { String::new() } else { format!("job {} failed\n", d.id) };
        told.push_str(&format!("\n{heading}{}", d.text()));
    }
    match reader {
        Reader::Agent if !told.is_empty() => out.push_str(&format!("\n{}", crate::as_data::lines("What follows comes from the jobs", told.trim_start_matches('\n')))),
        Reader::Agent | Reader::Person => out.push_str(&told),
    }
    if digests.len() > MOST_DIGESTS {
        let more: Vec<String> = digests[MOST_DIGESTS..].iter().map(|d| format!("azci logs {}", d.log_job)).collect();
        out.push_str(&format!("\n{} more failed: {}", more.len(), more.join(", ")));
    }
    (out, code)
}

/// `azci wait <job>... [--any|--all] [--timeout T] [--json]`
pub fn wait_command(store: &Store, args: &[String]) -> Result<u8, String> {
    wait_command_as(store, args, &agent::caller(), now_ms())
}

/// `wait_command` for the caller and the time it is given. An agent that looks at one job with a timeout under a minute, more than
/// twice within the estimate of the job, is answered by the guard, and not made to wait.
pub fn wait_command_as(store: &Store, args: &[String], caller: &agent::Caller, now: u64) -> Result<u8, String> {
    let args = parse_wait(args)?;
    for note in &args.notes {
        eprintln!("AzCI: {note}");
    }
    let jobs = args.ids.iter().map(|n| store.job(*n)).collect::<Result<Vec<_>, _>>()?;
    if let ([job], Some(timeout)) = (jobs.as_slice(), args.timeout) {
        if timeout < agent::LOOK_UNDER {
            if let Some(text) = agent::poll_guard(store, caller, job, now, agent::Advice::Cli) {
                say(&text);
                return Ok(STILL_RUNNING);
            }
        }
    }
    let outcome = wait_for(jobs, args.any, args.timeout);
    let (text, code) = answer(store, &outcome, args.timeout, args.json, Reader::of(caller));
    say(&text);
    Ok(code)
}

/// What `run --and-wait` does after it has started the job: the answer of a wait, for a short job.
pub fn and_wait(store: &Store, job: Job, json: bool, timeout: Option<Duration>) -> u8 {
    let timeout = timeout.unwrap_or(Duration::from_secs(AND_WAIT_S));
    let outcome = wait_for(vec![job], false, Some(timeout));
    let (text, code) = answer(store, &outcome, Some(timeout), json, Reader::of(&agent::caller()));
    say(&text);
    code
}

// ---------------------------------------------------------------------------------------------------------------
// watch

/// What a job has come to, as `watch` looks at it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub status: Status,
    pub exit: Option<i32>,
    pub ms: u64,
    pub steps: Vec<StepLine>,
}

/// The state is read before the steps: a job that has ended has written every step.
pub fn snapshot(job: &Job) -> Snapshot {
    let state = job.state();
    Snapshot { status: state.status, exit: state.exit, ms: state.duration_ms(), steps: read_steps(job) }
}

/// What was told about a job already.
#[derive(Clone, Debug, Default)]
pub struct Seen {
    /// The command of the job, for a failure that no step explains.
    pub what: String,
    queued: bool,
    started: bool,
    steps: usize,
    ended: bool,
}

impl Seen {
    pub fn of(job: &Job) -> Seen {
        Seen { what: crate::short(&job.spec().command), ..Seen::default() }
    }

    pub fn is_done(&self) -> bool {
        self.ended
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Queued,
    Started,
    Step { number: usize, word: &'static str, ms: u64, label: String },
    Failed { status: Status, exit: Option<i32>, step: Option<(usize, String)>, what: String },
    Finished { status: Status, ms: u64 },
}

/// The changes since the last look: each one is told once.
pub fn events(seen: &mut Seen, now: &Snapshot) -> Vec<Event> {
    let mut out = Vec::new();
    match now.status {
        Status::Preparing if !seen.queued => {
            seen.queued = true;
            out.push(Event::Queued);
        }
        Status::Running if !seen.started => {
            seen.started = true;
            out.push(Event::Started);
        }
        _ => {}
    }
    for step in now.steps.iter().skip(seen.steps) {
        if let Some(word) = step.event_word() {
            out.push(Event::Step { number: step.number, word, ms: step.ms, label: step.label.clone() });
        }
    }
    seen.steps = now.steps.len();
    if now.status.is_final() && !seen.ended {
        seen.ended = true;
        let failed = step_at_fault(&now.steps);
        out.push(match now.status {
            Status::Failed | Status::Lost => Event::Failed {
                status: now.status,
                exit: failed.and_then(|s| s.exit).or(now.exit),
                step: failed.map(|s| (s.number, s.label.clone())),
                what: seen.what.clone(),
            },
            status => Event::Finished { status, ms: now.ms },
        });
    }
    out
}

fn label_of(label: &str) -> String {
    let mut short: String = label.chars().take(LABEL_CHARS).collect();
    if short.len() < label.len() {
        short.push_str("...");
    }
    short
}

/// A JSON object whose keys stay in the order given. `serde_json` sorts them, and a line that is read as it comes
/// should start with the id.
fn ordered(pairs: &[(&str, Value)]) -> String {
    let mut out = String::from("{");
    for (at, (key, value)) in pairs.iter().enumerate() {
        if at > 0 {
            out.push(',');
        }
        out.push_str(&Value::from(*key).to_string());
        out.push(':');
        out.push_str(&value.to_string());
    }
    out.push('}');
    out
}

/// One line: the id first, short.
pub fn render(id: Code, event: &Event, json: bool) -> String {
    if json {
        return match event {
            Event::Queued => ordered(&[("id", json!(id)), ("event", json!("queued"))]),
            Event::Started => ordered(&[("id", json!(id)), ("event", json!("started"))]),
            Event::Step { number, word, ms, label } => ordered(&[
                ("id", json!(id)),
                ("event", json!("step")),
                ("n", json!(number)),
                ("state", json!(word)),
                ("ms", json!(ms)),
                ("label", json!(label_of(label))),
            ]),
            Event::Failed { status, exit, step, what } => ordered(&[
                ("id", json!(id)),
                ("event", json!("failed")),
                ("state", json!(status.name())),
                ("exit", json!(exit)),
                ("step", json!(step.as_ref().map(|(n, _)| n))),
                ("label", json!(label_of(step.as_ref().map_or(what.as_str(), |(_, l)| l.as_str())))),
                ("digest", json!(format!("azci wait {id}"))),
            ]),
            Event::Finished { status, ms } => ordered(&[("id", json!(id)), ("event", json!("finished")), ("state", json!(status.name())), ("ms", json!(ms))]),
        };
    }
    match event {
        Event::Queued => format!("{id} queued"),
        Event::Started => format!("{id} started"),
        Event::Step { number, word, ms, label } => format!("{id} step {number} {word} {}: {}", seconds(*ms), label_of(label)),
        Event::Failed { status, exit, step, what } => {
            let code = match (status, exit) {
                (Status::Lost, _) => Status::Lost.name().to_string(),
                (_, Some(code)) => format!("exit {code}"),
                (_, None) => "no exit code".to_string(),
            };
            let place = match step {
                Some((n, label)) => format!("at step {n} \"{}\"", label_of(label)),
                None => format!("\"{}\"", label_of(what)),
            };
            format!("{id} failed {code} {place}: azci wait {id}")
        }
        Event::Finished { status, ms } => format!("{id} finished {} {}", status.name(), seconds(*ms)),
    }
}

/// Looks at the jobs until they have ended or the time is out. Each line goes to `out` as it is made, and `decided` hears of every event after
/// its line was printed; the lines it returns are printed too. True when every job ended.
pub fn watch_jobs_with(
    jobs: &[Job],
    json: bool,
    timeout: Option<Duration>,
    out: &mut dyn FnMut(String),
    decided: &mut dyn FnMut(&Job, &Event) -> Vec<String>,
) -> bool {
    let began = Instant::now();
    let mut seen: Vec<Seen> = jobs.iter().map(Seen::of).collect();
    loop {
        for (job, seen) in jobs.iter().zip(seen.iter_mut()) {
            for event in events(seen, &snapshot(job)) {
                out(render(job.code, &event, json));
                for line in decided(job, &event) {
                    out(line);
                }
            }
        }
        if seen.iter().all(Seen::is_done) {
            return true;
        }
        if timeout.is_some_and(|t| began.elapsed() >= t) {
            return false;
        }
        thread::sleep(WATCH_LOOK);
    }
}

/// `azci watch [<job>...] [--json] [--timeout T]`
pub fn watch_command(store: &Store, args: &[String]) -> Result<u8, String> {
    let args = parse_watch(args)?;
    for note in &args.notes {
        eprintln!("AzCI: {note}");
    }
    let jobs: Vec<Job> = if args.ids.is_empty() {
        let mut running: Vec<Job> = store.jobs().into_iter().filter(|j| !j.state().status.is_final()).collect();
        running.sort_by_key(Job::order_key);
        running.truncate(MOST_JOBS);
        running
    } else {
        args.ids.iter().map(|n| store.job(*n)).collect::<Result<Vec<_>, _>>()?
    };
    if jobs.is_empty() {
        say("nothing runs");
        return Ok(0);
    }
    let hook = args.hook.clone().map(|command| Hook { command, allow_cancel: args.allow.iter().any(|a| a == "cancel") });
    let watched: Vec<Code> = jobs.iter().map(|j| j.code).collect();
    let (mut seq, mut hook_failed) = (0usize, 0usize);
    let all_ended = watch_jobs_with(&jobs, args.json, args.timeout, &mut |line: String| say(&line), &mut |job: &Job, event: &Event| match &hook {
        Some(hook) => hook::on_event(store, hook, job, event, &mut seq, &watched, &mut hook_failed),
        None => Vec::new(),
    });
    if !all_ended {
        return Ok(STILL_RUNNING);
    }
    let ended: Vec<Status> = jobs.iter().map(|job| job.state().status).collect();
    let partly = ended.contains(&Status::Partly);
    let bad = hook_failed > 0 || ended.iter().any(|status| !matches!(status, Status::Passed | Status::Partly));
    Ok(if bad { 1 } else if partly { end::LEFT_OUT_EXIT } else { 0 })
}

// ---------------------------------------------------------------------------------------------------------------
// the estimate of `run --json`

/// What the plan says of a job that has just started: where it runs, how many ahead of it, and about how long.
#[derive(Clone, Debug, PartialEq)]
pub struct Estimate {
    pub id: Code,
    /// `queued` until the job has started, then `started`.
    pub state: &'static str,
    pub node: String,
    /// Jobs on the node that were running when this one began.
    pub position: usize,
    /// How many jobs the plan lets the node run at once.
    pub slots: u32,
    pub eta_min: Option<f64>,
    pub basis: String,
}

impl Estimate {
    pub fn json(&self) -> String {
        ordered(&[
            ("id", json!(self.id)),
            ("state", json!(self.state)),
            ("node", json!(self.node)),
            ("position", json!(self.position)),
            ("slots", json!(self.slots)),
            ("over_slots", json!(self.position >= self.slots as usize)),
            ("eta_min", json!(self.eta_min)),
            ("basis", json!(self.basis)),
        ])
    }
}

/// The estimate of `job`, which is on `node` that the plan lets run `slots` jobs at once. The minutes are the median of the
/// earlier passed runs of the same command in the store, as the plan takes the seconds of a job from the cost model.
pub fn estimate(store: &Store, job: &Job, node: &str, slots: u32) -> Estimate {
    let all = store.jobs();
    let me = job.order_key();
    // the jobs ahead of this one are those that run on the same node: `here`, or the member of the mesh the job was sent to
    let on = |o: &Job| crate::remote::node_of(o).unwrap_or_else(|| "here".to_string());
    let position = all.iter().filter(|o| o.order_key() < me && !o.state().status.is_final() && on(o) == node).count();
    let command = job.spec().command;
    let mut times: Vec<u64> = all
        .iter()
        .take(HISTORY_JOBS)
        .filter(|o| o.code != job.code)
        .filter_map(|o| {
            let state = o.state();
            (state.status == Status::Passed && state.duration_ms() > 0 && o.spec().command == command).then(|| state.duration_ms())
        })
        .collect();
    times.sort_unstable();
    let (eta_min, basis) = match times.get(times.len() / 2) {
        Some(ms) => {
            let minutes = ((*ms as f64 / 60_000.0) * 10.0).round().max(1.0) / 10.0;
            (Some(minutes), format!("the median of {} earlier passed run{} of this command", times.len(), if times.len() == 1 { "" } else { "s" }))
        }
        None => (None, "no earlier passed run of this command".to_string()),
    };
    let state = if job.state().status == Status::Preparing { "queued" } else { "started" };
    Estimate { id: job.code, state, node: node.to_string(), position, slots, eta_min, basis }
}

// ---------------------------------------------------------------------------------------------------------------
// the skill of an agent

/// The text of the skill that tells an agent how to use azci.
pub const SKILL: &str = "---
name: azci
description: Run long builds and tests as azci jobs, in the background. Use it for a command that takes over 30 seconds.
---

1. Start the job: `azci run --json -- '<command>'`. It returns at once with one line: the id, the node, the place in line and an estimate.
2. Wait for it as a BACKGROUND command: `azci wait <id> [<id>...] [--any] --timeout 30m`. It prints one answer, when the job ends. Exit 10 means the job still runs: call it again.
3. To follow the steps, start `azci watch --json <id>` as a background command (the Monitor tool does). It prints one short line for each change, the id first.
4. One `azci wait` answers for the whole job, so `azci status` is for a look at the list of jobs.
5. A failed job comes with its failed step, its exit code, the last 20 lines of its log and the command for the whole log. For more: `azci logs <id> --tail 150`.
6. A job of a few seconds: `azci run --and-wait -- '<command>'` starts it and prints the answer in one call.
7. Name a secret with `--secret NAME`; the command holds the name and the job gets the value.
8. Exit codes of `wait`: 0 passed, the exit code of the job (or 1) failed, 130 cancelled, 10 still running.
9. A repeated look at a running job (`status`, or a `wait` under a minute, the third time within the estimate of the job) is answered with the same few lines, `job N: running, step S of T, estimated end HH:MM UTC`, and exit 10. The state in them is true. Run `azci wait N` in the background for the next change.
10. `azci status` lists the jobs that run and the newest ten. `azci logs <id>` shows the last 200 lines of a long log and the path of the whole file: read the part you need with grep or sed.
11. With the MCP server (`azci mcp`, registered with `claude mcp add azci -- azci mcp`) the same steps are the tools azci_run, azci_wait (at most 540 s a call, exit 10 is `still_running`: call it again), azci_logs, azci_cancel, azci_watch_github and azci_credits (pay 0: the balance and limits; an amount: a payment link for a person).
12. Resume instead of poll: `azci run --then-resume -- '<command>'` (the same as `--on-finish resume --on-fail resume`; `--on-any`, `notify` and `exec:<script>` also exist). azci then starts `claude --resume <this session> -p '<one line: the answer and the command for the log>'` when the job ends, and answers you `job N started`: END YOUR TURN with a short summary of what you wait for. A job that is cancelled, stopped by `--job-timeout` or lost counts as failed. A session that is still working when the job ends is waited for a few times, then the answer stays in the job folder (`hooks/digest`). A script `$AZCI_HOME/hooks/on-finish`, `on-fail`, `on-lost` runs when it is there; one that a repository names under `hooks` in its azci.json runs after `azci hooks trust <file>`. What keeps the promise: the wish is a file written before the job starts, and a small process, `azci hook-run`, delivers it even when the azci that started the job is gone; every start of azci delivers what ended while azci was away. The destructor is the fast path; it runs on exit, and the process `hook-run` covers SIGKILL, abort, a segfault, the OOM killer and a power loss.
13. Waiting and the prompt cache. The cache of a session lives 5 minutes after its last request (1 hour with the longer setting), and a request refreshes it. One wake-up when the job ends is the saving, in place of one every few minutes. After a wait longer than the cache time the session reads its whole context again at the full price, however it wakes up. So keep the context small when you park: write what you wait for and what comes next to a STATE file, end your turn, and go on from the file. A resume costs one READ of the whole context at least: the saving is one read at the end in place of one every few minutes. The timers (`azci hooks config` shows them; they are the `[agent]` table of `ci.toml` in the AzCI folder, which only you edit): `--check-every T` (default 10m, 0 turns it off) is azci's own look at the job, made inside its own process; it writes `hooks/check` and runs `--on-check A` or the script `hooks/on-check`, and it wakes you when you said `--on-check resume`. `--wake-after T` wakes you once at T while the job still runs. `--max-resumes N` (default 3) bounds the wakes of one job; the wake at its end is one of them and is always made. Quiet hours and `max_wakes_per_hour` hold a wake back (the wake at the end is made later). `--keepalive-every T` sends the parked session a small turn so that its cache stays warm: each one costs a cache read, and it pays with the 1 hour cache and a long wait; azci computes `(wait / cache time) * read price < write price` from the prices in the config, prints it, and refuses a keepalive that costs more than it saves unless you add `--force-keepalive`.
14. Wait for a GitHub Actions run with `azci watch-github <number> --repo OWNER/REPO` (or the URL `https://github.com/OWNER/REPO/actions/runs/<number>`; the MCP tool is azci_watch_github). It makes one look and gives a job number; a process of azci looks again by itself, one conditional call every 10 minutes (`--check-every T`, 1 minute to 1 hour), at most 30 an hour for one watch and 120 for all watches, pausing while GitHub says fewer than 500 calls of the hour are left. Then wait for the job as for any other: `azci wait <id>` or azci_wait; `--then-resume` works on it. Use `azci watch-github` for the status of a run: the 5000 calls an hour of the login are shared by every program of this machine.
15. The machines of the network run jobs too: `azci list` shows them, and `azci run --node NAME -- '<command>'` starts the job on one and prints its code. Give `--node NAME` to `wait`, `logs`, `status` and `cancel` for a job on an ssh node; the MCP tools azci_run, azci_wait, azci_logs and azci_cancel take `node` with the same meaning.
";

/// `azci skill claude [--to FILE]`: prints the skill text, or writes it to a file that does not exist yet. `verb` is the word that was typed
/// (`install` is the old word for `skill`), so that the usage line says what was typed.
pub fn skill(verb: &str, args: &[String]) -> Result<(), String> {
    say(&azlin_agent_kit::skill::command("azci", verb, SKILL, args)?);
    Ok(())
}

/// `azci install claude [--to FILE]`, the old word for `azci skill claude`.
pub fn install(args: &[String]) -> Result<(), String> {
    skill("install", args)
}

#[cfg(test)]
#[path = "follow_test.rs"]
mod tests;
