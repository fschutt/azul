//! A program that is given text on its standard input and answers on its standard output - a formatter -
//! run to its end, with a time it has and a size it may write. Plain std; the thread it runs on is
//! [`crate::procrun::spawn_filter`].

use std::{
    io::{Read, Write},
    path::PathBuf,
    process::{Command, Stdio},
    sync::mpsc::{self, RecvTimeoutError},
    time::{Duration, Instant},
};

/// A program, what it is given, and its limits.
pub struct Filter {
    pub program: String,
    pub args: Vec<String>,
    /// The folder it runs in.
    pub folder: PathBuf,
    /// The PATH it gets (`None`: the app's own).
    pub path: Option<String>,
    /// What it reads.
    pub input: Vec<u8>,
    /// The time it has, and the bytes it may write.
    pub time: Duration,
    pub max_output: usize,
}

/// The time a filter has and the output it may write, unless the caller says otherwise.
pub const TIME: Duration = Duration::from_secs(30);
pub const MAX_OUTPUT: usize = 64 * 1024 * 1024;
/// The bytes of a filter's standard error that are kept.
const ERROR_BYTES: u64 = 64 * 1024;

/// How a filter ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilterEnd {
    /// The process ended with this exit code (`None`: a signal).
    Exited(Option<i32>),
    /// The process could not start: why.
    NotStarted(String),
    /// It did not end within its time and was killed.
    TimedOut,
    /// It wrote more than it may and was killed.
    TooLarge,
}

/// The reader of a pipe on its own thread: up to `cap` bytes, sent as `(is_stderr, bytes)`.
fn read_pipe(pipe: impl Read + Send + 'static, stderr: bool, cap: u64, tx: &mpsc::Sender<(bool, Vec<u8>)>) {
    let tx = tx.clone();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _read = pipe.take(cap).read_to_end(&mut bytes);
        let _sent = tx.send((stderr, bytes));
    });
}

/// The process of `filter` run to its end: how it ended, what it wrote (nothing when it was killed) and what
/// it said on its standard error.
#[must_use]
pub fn run(filter: Filter) -> (FilterEnd, Vec<u8>, String) {
    let mut command = Command::new(&filter.program);
    command
        .args(&filter.args)
        .current_dir(&filter.folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("NO_COLOR", "1")
        .env("TERM", "dumb");
    if let Some(path) = &filter.path {
        command.env("PATH", path);
    }
    let mut child = match azlin_start_mode::no_console_window(&mut command).spawn() {
        Ok(child) => child,
        Err(e) => return (FilterEnd::NotStarted(format!("{}: {e}", filter.program)), Vec::new(), String::new()),
    };
    let input = filter.input;
    if let Some(mut pipe) = child.stdin.take() {
        // A thread of its own: the process may write before it has read it all.
        std::thread::spawn(move || {
            let _written = pipe.write_all(&input);
        });
    }
    let (tx, rx) = mpsc::channel::<(bool, Vec<u8>)>();
    let cap = u64::try_from(filter.max_output).unwrap_or(u64::MAX).saturating_add(1);
    let mut readers = 0;
    if let Some(pipe) = child.stdout.take() {
        read_pipe(pipe, false, cap, &tx);
        readers += 1;
    }
    if let Some(pipe) = child.stderr.take() {
        read_pipe(pipe, true, ERROR_BYTES, &tx);
        readers += 1;
    }
    drop(tx);
    let started = Instant::now();
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let mut timed_out = false;
    while readers > 0 {
        match rx.recv_timeout(Duration::from_millis(20)) {
            Ok((true, bytes)) => {
                stderr = bytes;
                readers -= 1;
            }
            Ok((false, bytes)) => {
                stdout = bytes;
                readers -= 1;
                if stdout.len() > filter.max_output {
                    break;
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                if started.elapsed() > filter.time {
                    timed_out = true;
                    break;
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    let too_large = stdout.len() > filter.max_output;
    let end = if timed_out || too_large {
        let _killed = child.kill();
        let _waited = child.wait();
        if timed_out {
            FilterEnd::TimedOut
        } else {
            FilterEnd::TooLarge
        }
    } else {
        FilterEnd::Exited(child.wait().ok().and_then(|status| status.code()))
    };
    let stdout = if timed_out || too_large { Vec::new() } else { stdout };
    (end, stdout, String::from_utf8_lossy(&stderr).into_owned())
}

#[cfg(test)]
#[path = "filter_test.rs"]
mod tests;
