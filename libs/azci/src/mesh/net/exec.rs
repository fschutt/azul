//! What runs a job on a box. The seam has two ends: `RunnerExecutor` is the runner of AzCI (Wasmer, no network, /work),
//! the one that every job of `azci run` goes through; the tests put a stand-in on the same seam, so the protocol is
//! proven without a Wasmer.
//!
//! The secrets of a job come packed beside it; they go to the runner over the standard input of its process.
//!
//! A job is known by its code on the box. `Executor::open` finds a job again from its code, for a message that comes after
//! the submitter went away, on another connection, or after the box was started again.

use std::{
    fs,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

use crate::{
    ci_ask, ci_box,
    file_worker::Worker,
    job::{Code, Job, Printed, Spec, Status, Store},
    native_sent, own_lane,
    refusal::{Fault, Refusal},
    runner,
    step_read::{self, Stands},
};

use super::{talk::JobStatus, util::plain_relative};

/// How a job ended, and where its files are.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finished {
    pub status: JobStatus,
    pub exit: Option<i32>,
    /// The folder of the job's files.
    pub work: PathBuf,
    /// The files the job wrote, as paths below `work`.
    pub outputs: Vec<String>,
    /// How long the command ran.
    pub seconds: u64,
}

/// A job that was started.
pub trait Running: Send {
    /// The code of the job on this machine.
    fn code(&self) -> String;
    /// The log from byte `offset` on, at most a few MiB of it.
    fn read_log(&self, offset: u64) -> Vec<u8>;
    /// `Some` once the job has ended.
    fn finished(&mut self) -> Option<Finished>;
    /// Stops the job. An error: nobody told it to stop.
    fn cancel(&mut self) -> Result<(), Fault>;
    /// The machine that sent the job asked for it just now.
    fn heard(&self) {}
    /// The machine that sent the job has its files.
    fn fetched(&self) {}
}

/// Starts jobs.
pub trait Executor: Send + Sync {
    /// Whether the disk has room for the job. It is asked before the files of the job are fetched. Blocks while it counts.
    fn room(&self, spec: &Spec) -> Result<(), Refusal> {
        let _ = spec;
        Ok(())
    }
    /// Who writes the files of the sender into the folder of a job.
    fn worker(&self) -> Result<Worker, String>;
    /// Makes the job's folder, lets `fill` put the files in it and starts the command. Blocks while it does.
    fn start(&self, spec: &Spec, fill: &mut dyn FnMut(&Path) -> Result<(), String>) -> Result<Box<dyn Running>, String>;
    /// [`start`](Executor::start) with the packed secrets of the job and the id of the machine that sent it. A runner that cannot keep them out of its files refuses.
    fn start_with(&self, spec: &Spec, secrets: &[u8], sender: &str, fill: &mut dyn FnMut(&Path) -> Result<(), String>) -> Result<Box<dyn Running>, String> {
        let _ = sender;
        if secrets.is_empty() { self.start(spec, fill) } else { Err("this machine takes no job with secrets".to_string()) }
    }
    /// The job with this code, running or ended, or `None` when this machine has no such job.
    fn open(&self, code: &str) -> Option<Box<dyn Running>>;
}

/// The runner of AzCI.
pub struct RunnerExecutor {
    pub store: Store,
}

impl Executor for RunnerExecutor {
    fn worker(&self) -> Result<Worker, String> {
        Worker::of(&self.store)
    }

    fn room(&self, spec: &Spec) -> Result<(), Refusal> {
        // the other kinds of jobs make room when they start (`disk_guard.rs`)
        if native_sent::is_ask(&spec.command) { own_lane::room_for_a_member(&self.store.root) } else { Ok(()) }
    }

    fn start(&self, spec: &Spec, fill: &mut dyn FnMut(&Path) -> Result<(), String>) -> Result<Box<dyn Running>, String> {
        self.start_with(spec, &[], "", fill)
    }

    fn start_with(&self, spec: &Spec, secrets: &[u8], sender: &str, fill: &mut dyn FnMut(&Path) -> Result<(), String>) -> Result<Box<dyn Running>, String> {
        if native_sent::is_ask(&spec.command) {
            let job = native_sent::start(&self.store, spec, secrets, sender, fill)?;
            return Ok(Box::new(RunnerRunning { store: self.store.clone(), job }));
        }
        runner::find_wasmer(&self.store).map_err(|why| format!("this machine cannot run jobs: {why}"))?;
        if ci_ask::is_ask(&spec.command) {
            let job = ci_box::start(&self.store, spec, secrets, sender, fill)?;
            return Ok(Box::new(RunnerRunning { store: self.store.clone(), job }));
        }
        let mut spec = spec.clone();
        // the runner keeps the list of the files the job wrote
        spec.outputs = true;
        let job = runner::start(&self.store, &spec, secrets, crate::rights::Asked::By(crate::rights::Origin::Member(sender)), |work| fill(work))?;
        Ok(Box::new(RunnerRunning { store: self.store.clone(), job }))
    }

    fn open(&self, code: &str) -> Option<Box<dyn Running>> {
        let job = self.store.job(Code::parse(code)?).ok()?;
        Some(Box::new(RunnerRunning { store: self.store.clone(), job }))
    }
}

struct RunnerRunning {
    store: Store,
    job: Job,
}

impl Running for RunnerRunning {
    fn code(&self) -> String {
        self.job.code.text()
    }

    fn read_log(&self, offset: u64) -> Vec<u8> {
        let Ok(mut file) = fs::File::open(self.job.log_path()) else { return Vec::new() };
        if file.seek(SeekFrom::Start(offset)).is_err() {
            return Vec::new();
        }
        let mut bytes = Vec::new();
        // at most 4 MiB a time, so that one poll never holds the loop for long
        if file.by_ref().take(4 << 20).read_to_end(&mut bytes).is_err() {
            return Vec::new();
        }
        bytes
    }

    fn finished(&mut self) -> Option<Finished> {
        let state = self.job.state();
        if !state.status.is_final() {
            return None;
        }
        let ci = ci_box::is_one(&self.job);
        if ci && state.status == Status::Lost {
            ci_box::reap(&self.store, &self.job);
        }
        let work = if ci { ci_box::out_of(&self.job) } else { self.job.work() };
        let (mut status, mut exit) = (JobStatus::of(state.status), state.exit);
        // the report of a workflow job says itself which of its steps did not start
        if let (Status::Failed, Printed::NotStarted(_), false) = (state.status, &state.printed, ci) {
            (status, exit) = (JobStatus::NotStarted, None);
        }
        // a job whose list of files was not written (a full disk) passed in part: its files would be missing without a word
        if status == JobStatus::Passed && !self.job.dir.join("outputs").is_file() {
            (status, exit) = (JobStatus::Partly, Some(i32::from(crate::end::LEFT_OUT_EXIT)));
        }
        Some(Finished { status, exit, outputs: written(&self.job, &work), work, seconds: state.duration_ms() / 1000 })
    }

    fn cancel(&mut self) -> Result<(), Fault> {
        runner::cancel(&self.job).map(|_| ()).map_err(Fault::System)
    }

    fn heard(&self) {
        if ci_box::is_one(&self.job) {
            ci_box::heard(&self.job);
        }
    }

    fn fetched(&self) {
        ci_box::fetched(&self.job);
    }
}

/// The files a job wrote that are plain files below its folder. One that cannot be looked at stays in the list: the box says of it why it does not
/// come back.
fn written(job: &Job, work: &Path) -> Vec<String> {
    let Ok(list) = fs::read_to_string(job.dir.join("outputs")) else { return Vec::new() };
    list.split_terminator('\0')
        .filter(|name| plain_relative(name))
        .filter(|name| matches!(step_read::below(work, name), Ok(Stands::File(_)) | Err(_)))
        .map(str::to_string)
        .collect()
}
