//! The one log of a workflow job. Each step runs in a guest of its own with a log of its own; while a step runs, what it prints is added
//! to the log of the job as well, so `azci logs CODE -f` shows the whole job as it goes on. On a machine that runs the job for another one
//! the lines go to the error output too, which is the log that the other machine follows.
//!
//! The secrets of a step are blanked in its log already, so they are blanked here.

use std::{
    fs,
    io::{Read, Seek, SeekFrom, Write},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::Duration,
};

use crate::job::{Code, Job, Store};

const LOOK: Duration = Duration::from_millis(200);
/// The most bytes that are copied in one go.
const PIECE: u64 = 1 << 20;

/// Whether the lines go to the error output as well.
fn to_stderr() -> bool {
    std::env::var(crate::ci_box::STEP_LOG).is_ok_and(|to| to == "stderr")
}

/// The code of the guest that the job has going, as its folder says.
fn current(job: &Job) -> Option<Code> {
    Code::parse(fs::read_to_string(job.dir.join("current")).ok()?.trim())
}

/// Adds `bytes` to the log of the job.
fn add(job: &Job, stderr: bool, bytes: &[u8]) {
    if let Ok(mut log) = crate::private::append(&job.log_path()) {
        let _ = log.write_all(bytes);
    }
    if stderr {
        let _ = std::io::stderr().lock().write_all(bytes);
    }
}

/// A line of azci in the log of the job.
pub fn line(job: &Job, text: &str) {
    add(job, to_stderr(), format!("== {}\n", crate::terminal::plain(text)).as_bytes());
}

/// Copies the log of a step that has ended into the log of its job.
pub fn whole(job: &Job, log: &std::path::Path) {
    let (path, stderr, mut at) = (log.to_path_buf(), to_stderr(), 0);
    while let Some(bytes) = piece(&path, at) {
        at += bytes.len() as u64;
        add(job, stderr, &bytes);
    }
}

/// Copies the log of the step that runs into the log of its job, until it is dropped.
pub struct Weave {
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Weave {
    /// Called before the step starts: the guest that is noted now is the one of the step before.
    pub fn start(store: &Store, job: &Job) -> Weave {
        Weave::with(store, job, to_stderr())
    }

    pub fn with(store: &Store, job: &Job, stderr: bool) -> Weave {
        let stop = Arc::new(AtomicBool::new(false));
        let (store, job, ending, before) = (store.clone(), job.clone(), stop.clone(), current(job));
        let thread = thread::Builder::new().name("weave".to_string()).spawn(move || {
            let (mut log, mut at): (Option<PathBuf>, u64) = (None, 0);
            loop {
                // read before the copy: what was written until the end is copied then
                let last = ending.load(Ordering::Acquire);
                if log.is_none() {
                    log = current(&job).filter(|code| Some(*code) != before).and_then(|code| store.job(code).ok()).map(|step| step.log_path());
                }
                if let Some(path) = &log {
                    while let Some(bytes) = piece(path, at) {
                        at += bytes.len() as u64;
                        add(&job, stderr, &bytes);
                    }
                }
                if last {
                    return;
                }
                thread::sleep(LOOK);
            }
        });
        Weave { stop, thread: thread.ok() }
    }
}

/// The next bytes of the log from `at` on; `None` when there are none now.
fn piece(path: &PathBuf, at: u64) -> Option<Vec<u8>> {
    let mut file = fs::File::open(path).ok()?;
    file.seek(SeekFrom::Start(at)).ok()?;
    let mut bytes = Vec::new();
    file.take(PIECE).read_to_end(&mut bytes).ok()?;
    (!bytes.is_empty()).then_some(bytes)
}

impl Drop for Weave {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
#[path = "ci_log_test.rs"]
mod tests;
