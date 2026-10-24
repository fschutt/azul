//! The runner: one azctl subprocess per job, on an azul `Thread`.
//!
//! [`job_thread`] spawns `azctl` with the job's arguments (stdin closed, or fed the job's text
//! once and closed; stdout and stderr piped), reads both pipes on two plain threads into a channel, and every [`POLL_MS`] hands the
//! window what arrived as ONE write-back ([`JobMsg`]): the stderr lines (a person's progress
//! under `--json`), and for a streaming job (`logs --follow`) the stdout lines as they come. The
//! last write-back carries the exit code, the whole stdout (the document), the stderr's tail,
//! the time it took and whether it was cancelled. The window cancels through the job's
//! [`JobInit::cancel`] flag (and azul's `TerminateThread` when the window goes): the child is
//! killed.
//!
//! The pure half (tested without a window): bytes become lines across reads ([`LineBuffer`]),
//! the last lines of a stream are kept ([`Tail`]).

use std::{
    collections::VecDeque,
    io::{Read, Write},
    path::PathBuf,
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    time::{Duration, Instant},
};

use azul::{
    callbacks::WriteBackCallbackType,
    prelude::RefAny,
    task::{ThreadReceiveMsg, ThreadReceiver, ThreadSendMsg, ThreadSender, ThreadWriteBackMsg},
};

/// How often the job thread looks at its child, its pipes and the cancel flag, ms.
pub const POLL_MS: u64 = 50;

/// The least time between two progress write-backs, ms (a chatty command does not rebuild
/// the window for every line).
pub const BATCH_MS: u64 = 200;

/// How many stderr lines a job keeps for the window.
pub const TAIL_LINES: usize = 40;

/// Splits a byte stream into lines across reads (`\n`, a `\r` before it dropped; invalid UTF-8
/// replaced, never lost).
#[derive(Debug, Default)]
pub struct LineBuffer {
    pending: Vec<u8>,
}

impl LineBuffer {
    /// The lines `bytes` completes.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<String> {
        self.pending.extend_from_slice(bytes);
        let mut lines = Vec::new();
        while let Some(at) = self.pending.iter().position(|b| *b == b'\n') {
            let mut line: Vec<u8> = self.pending.drain(..=at).collect();
            line.pop(); // the \n
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            lines.push(String::from_utf8_lossy(&line).into_owned());
        }
        lines
    }

    /// The last line, if the stream ended without a newline.
    #[must_use]
    pub fn finish(self) -> Option<String> {
        if self.pending.is_empty() {
            None
        } else {
            Some(String::from_utf8_lossy(&self.pending).into_owned())
        }
    }
}

/// The last `cap` lines of a stream, and how many there were.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tail {
    lines: VecDeque<String>,
    cap: usize,
    total: usize,
}

impl Tail {
    /// Keeps the last `cap` lines.
    #[must_use]
    pub fn new(cap: usize) -> Self {
        Self {
            lines: VecDeque::with_capacity(cap.min(256)),
            cap,
            total: 0,
        }
    }

    pub fn push(&mut self, line: String) {
        self.total += 1;
        if self.cap == 0 {
            return;
        }
        if self.lines.len() == self.cap {
            self.lines.pop_front();
        }
        self.lines.push_back(line);
    }

    /// The lines kept, oldest first.
    #[must_use]
    pub fn lines(&self) -> Vec<String> {
        self.lines.iter().cloned().collect()
    }

    /// How many lines went through.
    #[must_use]
    pub fn total(&self) -> usize {
        self.total
    }
}

// ==== the job thread (azul types from here on) ====

/// What a job thread is handed.
pub struct JobInit {
    pub id: u64,
    pub program: PathBuf,
    pub args: Vec<String>,
    /// Hand stdout over line by line (JSON lines) instead of whole at the end.
    pub stream: bool,
    /// Text written to the child's stdin, then closed (a passphrase; never logged).
    pub stdin: Option<String>,
    /// Set by the window to cancel the job.
    pub cancel: Arc<AtomicBool>,
    /// The window's write-back for every [`JobMsg`].
    pub on_event: WriteBackCallbackType,
}

/// How a job ended.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JobDone {
    /// The exit code; `None` when the child was killed (or never ran).
    pub exit: Option<i32>,
    /// The whole stdout (of a job that does not stream).
    pub stdout: String,
    /// The stderr's last lines.
    pub stderr_tail: Vec<String>,
    pub millis: u64,
    pub cancelled: bool,
    /// The child could not be started (no binary, not executable).
    pub spawn_error: Option<String>,
}

/// What happened in a job since its last write-back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobEvent {
    /// stderr lines: what the command says it is doing.
    Progress(Vec<String>),
    /// stdout lines of a streaming job.
    Lines(Vec<String>),
    Done(JobDone),
}

/// One write-back: a job's events, oldest first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JobMsg {
    pub id: u64,
    pub events: Vec<JobEvent>,
}

/// Which pipe a chunk came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pipe {
    Out,
    Err,
}

/// A chunk of a pipe, or its end.
enum Chunk {
    Bytes(Pipe, Vec<u8>),
    End(Pipe),
}

/// Reads `pipe` to its end into `tx` (on a plain thread: a blocking read).
fn read_pipe<R: Read + Send + 'static>(mut reader: R, pipe: Pipe, tx: mpsc::Sender<Chunk>) {
    std::thread::spawn(move || {
        let mut buf = [0u8; 8192];
        loop {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if tx.send(Chunk::Bytes(pipe, buf[..n].to_vec())).is_err() {
                        return;
                    }
                }
            }
        }
        let _ = tx.send(Chunk::End(pipe));
    });
}

/// Sends `events` of job `id` to the window; `false` when the window is gone.
fn deliver(
    sender: &mut ThreadSender,
    on_event: WriteBackCallbackType,
    id: u64,
    events: Vec<JobEvent>,
) -> bool {
    sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg::create(
        on_event,
        RefAny::new(JobMsg { id, events }),
    )))
}

/// Whether azul asked the thread to end (the window closes).
fn terminate_asked(receiver: &mut ThreadReceiver) -> bool {
    let mut asked = false;
    while let Some(message) = receiver.recv().into_option() {
        if matches!(message, ThreadSendMsg::TerminateThread) {
            asked = true;
        }
    }
    asked
}

/// The job thread: the child, its pipes, the write-backs, the cancel.
pub extern "C" fn job_thread(mut init: RefAny, mut sender: ThreadSender, mut receiver: ThreadReceiver) {
    let Some((id, program, args, stream, stdin, cancel, on_event)) =
        init.downcast_mut::<JobInit>().map(|mut i| {
            (
                i.id,
                std::mem::take(&mut i.program),
                std::mem::take(&mut i.args),
                i.stream,
                std::mem::take(&mut i.stdin),
                i.cancel.clone(),
                i.on_event,
            )
        })
    else {
        return;
    };
    let started = Instant::now();
    let elapsed = |at: Instant| u64::try_from(at.elapsed().as_millis()).unwrap_or(u64::MAX);
    let spawned = Command::new(&program)
        .args(&args)
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = match spawned {
        Ok(c) => c,
        Err(e) => {
            let done = JobDone {
                spawn_error: Some(format!("{}: {e}", program.display())),
                millis: elapsed(started),
                ..JobDone::default()
            };
            let _ = deliver(&mut sender, on_event, id, vec![JobEvent::Done(done)]);
            return;
        }
    };
    if let (Some(text), Some(mut pipe)) = (stdin, child.stdin.take()) {
        // written on its own thread: a child that reads nothing must not block us
        std::thread::spawn(move || {
            let _ = pipe.write_all(text.as_bytes());
        });
    }
    let (tx, rx) = mpsc::channel::<Chunk>();
    if let Some(out) = child.stdout.take() {
        read_pipe(out, Pipe::Out, tx.clone());
    }
    if let Some(err) = child.stderr.take() {
        read_pipe(err, Pipe::Err, tx.clone());
    }
    drop(tx);

    let mut out_lines = LineBuffer::default();
    let mut err_lines = LineBuffer::default();
    let mut stdout = String::new();
    let mut tail = Tail::new(TAIL_LINES);
    let mut progress: Vec<String> = Vec::new();
    let mut lines: Vec<String> = Vec::new();
    let mut last_batch = Instant::now();
    let mut cancelled = false;
    let mut ended = (false, false);
    let mut exit: Option<i32> = None;
    let mut exited_at: Option<Instant> = None;

    loop {
        // what the pipes brought
        loop {
            match rx.try_recv() {
                Ok(Chunk::Bytes(Pipe::Out, bytes)) => {
                    if stream {
                        lines.extend(out_lines.push(&bytes));
                    } else {
                        stdout.push_str(&String::from_utf8_lossy(&bytes));
                    }
                }
                Ok(Chunk::Bytes(Pipe::Err, bytes)) => {
                    for l in err_lines.push(&bytes) {
                        tail.push(l.clone());
                        progress.push(l);
                    }
                }
                Ok(Chunk::End(Pipe::Out)) => ended.0 = true,
                Ok(Chunk::End(Pipe::Err)) => ended.1 = true,
                Err(_) => break,
            }
        }
        // the window's wishes
        if !cancelled && (cancel.load(Ordering::Relaxed) || terminate_asked(&mut receiver)) {
            cancelled = true;
            let _ = child.kill();
        }
        // the child
        if exited_at.is_none() {
            match child.try_wait() {
                Ok(Some(status)) => {
                    exit = status.code();
                    exited_at = Some(Instant::now());
                }
                Ok(None) => {}
                Err(_) => exited_at = Some(Instant::now()),
            }
        }
        let pipes_done = ended.0 && ended.1;
        // a grandchild may hold a pipe open: give the pipes a second after the exit
        let finished = exited_at.is_some_and(|at| pipes_done || at.elapsed() > Duration::from_secs(1));
        if finished {
            break;
        }
        if (!progress.is_empty() || !lines.is_empty())
            && last_batch.elapsed() >= Duration::from_millis(BATCH_MS)
        {
            let mut events = Vec::new();
            if !progress.is_empty() {
                events.push(JobEvent::Progress(std::mem::take(&mut progress)));
            }
            if !lines.is_empty() {
                events.push(JobEvent::Lines(std::mem::take(&mut lines)));
            }
            last_batch = Instant::now();
            if !deliver(&mut sender, on_event, id, events) {
                // the window is gone
                let _ = child.kill();
                let _ = child.wait();
                return;
            }
        }
        std::thread::sleep(Duration::from_millis(POLL_MS));
    }
    if let Some(last) = out_lines.finish() {
        if stream {
            lines.push(last);
        }
    }
    if let Some(last) = err_lines.finish() {
        tail.push(last.clone());
        progress.push(last);
    }
    let mut events = Vec::new();
    if !progress.is_empty() {
        events.push(JobEvent::Progress(progress));
    }
    if !lines.is_empty() {
        events.push(JobEvent::Lines(lines));
    }
    events.push(JobEvent::Done(JobDone {
        exit: if cancelled { None } else { exit },
        stdout,
        stderr_tail: tail.lines(),
        millis: elapsed(started),
        cancelled,
        spawn_error: None,
    }));
    let _ = deliver(&mut sender, on_event, id, events);
}

#[cfg(test)]
#[path = "tests/runner_tests.rs"]
mod tests;
