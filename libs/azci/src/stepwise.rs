//! Steps one after another, each in a guest of its own on a copy of the workspace. What a step wrote goes into the workspace
//! before the next one starts, so the steps see what a run on GitHub sees. With a trace the guest says what the step looked at
//! (the same trace `split --speculate` reads), and the difference of the folder before and after says what it wrote.
//!
//! Nothing here decides what a step is: `trace record` takes lines of a file, `job` takes the steps of a workflow job.

use std::{collections::BTreeMap, fs, path::Path};

use crate::{
    clock::now_ms,
    job::{Code, Job, Printed, Spec, State, Status, Store},
    runner,
    speculate::{apply, changes, copy_tree, read_trace, scan, Change, Reads},
};

/// The folder the steps carry on: a job that is made and never started.
pub struct Workspace {
    pub job: Job,
    /// The packed secrets of the job: each step gets them over the standard input of its shell. They are in no file.
    pub secrets: azlin_secrets::Zeroizing<Vec<u8>>,
    /// The hosts that the next step may reach; none for a guest without a network.
    pub hosts: Vec<String>,
    /// The door that the next step gets (`door_guest.rs`), in the place of the hosts.
    pub via: Option<crate::door_guest::Via>,
    /// `/tmp` and the home folder of the steps ([`Spec::shared`]).
    shared: std::path::PathBuf,
}

/// What one step did.
pub struct StepRun {
    /// The guest job that ran the step.
    pub code: Code,
    pub state: State,
    pub wall_ms: u64,
    /// What the step looked at. Empty (no lines) when the step was not traced.
    pub reads: Reads,
    /// The size of the trace the guest wrote: what tracing costs in bytes.
    pub trace_bytes: u64,
    /// Milliseconds spent reading the trace.
    pub parse_ms: u64,
    pub writes: BTreeMap<String, Change>,
    pub passed: bool,
    /// The last lines of what the step itself printed (secrets blanked by the runner), without the remarks of azci in the same log.
    pub tail: Vec<String>,
    /// The file with all of it: it stays when the files of the step go.
    pub log: std::path::PathBuf,
    /// The exit code, when the guest gave one.
    pub exit: Option<i32>,
    /// The limit of the step ended the guest job: AzCI asked it to stop.
    pub limited: bool,
}

/// A step or a run that passed has handed over its files, so the work folder of its job goes; the folder of a job that failed stays, and
/// `retention::sweep` keeps the newest few of them.
fn drop_work_of_passed(job: &Job, passed: bool, why: &str) {
    if passed {
        let _ = job.remove_work(why);
    }
}

/// How many lines of the end of a log are kept, and how many bytes are read for them.
const TAIL_LINES: usize = 40;
const TAIL_BYTES: u64 = 16 * 1024;

/// The last lines of a file, never more than `TAIL_BYTES` of it read.
pub fn tail_of(path: &Path) -> Vec<String> {
    tail_in(path, &Printed::NotKnown)
}

/// The last lines of the part of a log that the program of the job wrote.
pub fn tail_in(path: &Path, printed: &Printed) -> Vec<String> {
    use std::io::{Read, Seek, SeekFrom};
    let read = || -> std::io::Result<Vec<u8>> {
        let mut file = fs::File::open(path)?;
        let within = printed.within(file.metadata()?.len());
        let from = within.end.saturating_sub(TAIL_BYTES).max(within.start);
        file.seek(SeekFrom::Start(from))?;
        let mut bytes = Vec::new();
        file.take(within.end - from).read_to_end(&mut bytes)?;
        Ok(bytes)
    };
    // whether the log could be read is what `said::read_in` answers
    let Ok(bytes) = read() else { return Vec::new() };
    let text = String::from_utf8_lossy(&bytes);
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(TAIL_LINES)..].iter().map(|l| l.to_string()).collect()
}

impl Workspace {
    /// A workspace with the files git tracks in `checkout`.
    pub fn new(store: &Store, checkout: &Path, like: &Spec, name: &str) -> Result<Workspace, String> {
        let spec = Spec { command: name.to_string(), engine: like.engine, ..Spec::default() };
        let job = runner::prepare(store, &spec, crate::rights::Asked::Judged, |work| runner::copy_checkout(crate::file_worker::Worker::of(store)?, checkout, work))?;
        let shared = job.make_shared().map_err(|e| format!("the folders of job {}: {e}", job.code))?;
        // the steps run in guests of their own: this job has started when its workspace is ready
        let mut state = State::new(Status::Running);
        state.started_ms = now_ms();
        let _ = job.write_state(&state);
        Ok(Workspace { job, secrets: azlin_secrets::Zeroizing::new(Vec::new()), hosts: Vec::new(), via: None, shared })
    }

    pub fn work(&self) -> std::path::PathBuf {
        self.job.work()
    }

    /// Records how the whole run came out, so that `status` does not show the workspace as preparing for ever.
    pub fn finish(&self, status: Status) {
        let mut state = State::new(status);
        state.started_ms = match self.job.state().started_ms {
            0 => now_ms(),
            began => began,
        };
        state.ended_ms = now_ms();
        let _ = self.job.write_state(&state);
        let is_over = match status {
            Status::Passed | Status::Partly => true,
            // somebody may look into the files of one that did not
            Status::Failed | Status::Cancelled | Status::Lost | Status::Preparing | Status::Running => false,
        };
        drop_work_of_passed(&self.job, is_over, "the run is over; its files went to the step cache and the --collect folder");
    }

    /// Runs `command` in a guest on a copy of the workspace, and puts what it wrote into the workspace. A step that fails
    /// writes too: the next one sees the files as the failed step left them, as it does on GitHub when `continue-on-error`.
    pub fn run_step(&self, store: &Store, command: &str, like: &Spec, trace: bool) -> Result<StepRun, String> {
        self.exec(store, command, like, trace, true, None)
    }

    /// `run_step` without the trace, stopped when it has run for `limit_s` seconds.
    pub fn run_step_limited(&self, store: &Store, command: &str, like: &Spec, limit_s: u64) -> Result<StepRun, String> {
        self.exec(store, command, like, false, true, Some(limit_s))
    }

    /// The same step on the same files without the trace, and what it wrote is not kept: the next run of the step finds the
    /// files as they were. For the cost of the trace.
    pub fn run_step_apart(&self, store: &Store, command: &str, like: &Spec) -> Result<StepRun, String> {
        self.exec(store, command, like, false, false, None)
    }

    fn exec(&self, store: &Store, command: &str, like: &Spec, trace: bool, carry: bool, limit_s: Option<u64>) -> Result<StepRun, String> {
        // a step whose result is dropped leaves nothing in the folders that the others share
        let shared = carry.then(|| self.shared.clone());
        let spec = Spec { command: command.to_string(), trace, shared, ..like.clone() };
        let job = runner::prepare(store, &spec, crate::rights::Asked::Judged, |work| copy_tree(&self.work(), work))?;
        // until its files are in the workspace no sweep takes them, however full the disk is
        let _hold = crate::retention::Hold::on(&job);
        let before = scan(&job.work());
        // `ci cancel` looks here for the guest that is going
        let _ = fs::write(self.job.dir.join("current"), job.code.to_string());
        match &self.via {
            Some(via) => crate::door_guest::note(&job.work(), Some(via))?,
            None => crate::action_js::note_hosts(&job.work(), &self.hosts)?,
        }
        runner::launch(store, &job, &self.secrets)?;
        let mut limited = false;
        let state = match limit_s {
            None => runner::wait(&job),
            Some(limit) => {
                let began = std::time::Instant::now();
                while !job.state().status.is_final() {
                    if began.elapsed().as_secs() >= limit && !job.cancel_requested() {
                        let _ = job.request_cancel();
                        limited = true;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                job.state()
            }
        };
        let wall_ms = state.duration_ms();
        let (reads, trace_bytes, parse_ms) = if trace {
            let bytes = fs::metadata(job.trace_path()).map(|m| m.len()).unwrap_or(0);
            let began = std::time::Instant::now();
            let reads = read_trace(&job);
            let parse_ms = began.elapsed().as_millis() as u64;
            // a trace is large and has done its work
            let _ = fs::remove_file(job.trace_path());
            (reads, bytes, parse_ms)
        } else {
            (Reads::default(), 0, 0)
        };
        // a folder that is gone would read as a step that removed every file
        if !job.work().is_dir() {
            return Err(format!("the files of the step are gone (job {})", job.code));
        }
        let writes = changes(&before, &scan(&job.work()));
        if carry {
            apply(&writes, &job.work(), &self.work())?;
        }
        let log = job.log_path();
        let tail = tail_in(&log, &state.printed);
        let exit = state.exit;
        let why = if carry { "the step passed; its files are in the workspace" } else { "the step passed; the files of a run apart are dropped" };
        drop_work_of_passed(&job, state.status == Status::Passed, why);
        Ok(StepRun { code: job.code, passed: state.status == Status::Passed, state, wall_ms, reads, trace_bytes, parse_ms, writes, tail, log, exit, limited })
    }
}

/// The last lines of a log as one text.
pub fn last_lines(log: &Path) -> String {
    tail_of(log).join("\n")
}

#[cfg(test)]
#[path = "stepwise_test.rs"]
mod tests;
