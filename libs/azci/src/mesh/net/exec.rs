//! What runs a job on a box. The seam has two ends: `RunnerExecutor` is the runner of AzCI (Wasmer, no network, /work),
//! the one that every job of `azci run` goes through; the tests put a stand-in on the same seam, so the protocol is
//! proven without a Wasmer.
//!
//! A job on a box gets NO secret: the pack handed to the runner is empty.

use std::{
    fs,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

use crate::{
    job::{Job, Spec, Store},
    runner,
};

use super::util::plain_relative;

/// How a job ended, and where its files are.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finished {
    /// `passed`, `failed`, `cancelled` or `lost`.
    pub status: String,
    pub exit: Option<i32>,
    /// The folder of the job's files.
    pub work: PathBuf,
    /// The files the job wrote, as paths below `work`.
    pub outputs: Vec<String>,
}

/// A job that was started.
pub trait Running: Send {
    /// The log bytes since the last call.
    fn log(&mut self) -> Vec<u8>;
    /// `Some` once the job has ended.
    fn finished(&mut self) -> Option<Finished>;
    /// Stops the job.
    fn cancel(&mut self);
}

/// Starts jobs.
pub trait Executor: Send + Sync {
    /// Makes the job's folder, lets `fill` put the files in it and starts the command. Blocks while it does.
    fn start(&self, spec: &Spec, fill: &mut dyn FnMut(&Path) -> Result<(), String>) -> Result<Box<dyn Running>, String>;
}

/// The runner of AzCI.
pub struct RunnerExecutor {
    pub store: Store,
}

impl Executor for RunnerExecutor {
    fn start(&self, spec: &Spec, fill: &mut dyn FnMut(&Path) -> Result<(), String>) -> Result<Box<dyn Running>, String> {
        runner::find_wasmer(&self.store).map_err(|why| format!("this machine cannot run jobs: {why}"))?;
        let mut spec = spec.clone();
        // the runner keeps the list of the files the job wrote
        spec.outputs = true;
        let job = runner::start(&self.store, &spec, &[], |work| fill(work))?;
        Ok(Box::new(RunnerRunning { job, offset: 0 }))
    }
}

struct RunnerRunning {
    job: Job,
    offset: u64,
}

impl Running for RunnerRunning {
    fn log(&mut self) -> Vec<u8> {
        let Ok(mut file) = fs::File::open(self.job.log_path()) else { return Vec::new() };
        if file.seek(SeekFrom::Start(self.offset)).is_err() {
            return Vec::new();
        }
        let mut bytes = Vec::new();
        // at most 4 MiB a time, so that one poll never holds the loop for long
        if file.by_ref().take(4 << 20).read_to_end(&mut bytes).is_err() {
            return Vec::new();
        }
        self.offset += bytes.len() as u64;
        bytes
    }

    fn finished(&mut self) -> Option<Finished> {
        let state = self.job.state();
        if !state.status.is_final() {
            return None;
        }
        let work = self.job.work();
        Some(Finished { status: state.status.name().to_string(), exit: state.exit, outputs: written(&self.job, &work), work })
    }

    fn cancel(&mut self) {
        let _ = runner::cancel(&self.job);
    }
}

/// The files a job wrote that are plain files below its folder.
fn written(job: &Job, work: &Path) -> Vec<String> {
    let Ok(list) = fs::read_to_string(job.dir.join("outputs")) else { return Vec::new() };
    list.split_terminator('\0')
        .filter(|name| plain_relative(name))
        .filter(|name| fs::symlink_metadata(work.join(name)).is_ok_and(|m| m.is_file()))
        .map(str::to_string)
        .collect()
}
