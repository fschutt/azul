//! A process run off the UI thread, its output streamed back a hundred milliseconds at a time: the compile
//! loop's `cargo check` and `go build ./...`. The thread reads both pipes, hands the lines over in batches,
//! and ends with the exit code. A stop ends the process and everything it started, for example the compilers of `cargo`.
//!
//! A Dock or Finder start of a Mac app has a short PATH (no `~/.cargo/bin`): the first run asks the user's
//! login shell for its PATH once, and the window keeps it for the runs after.

use std::{
    io::BufReader,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
        Arc,
    },
    time::{Duration, Instant},
};

use azlin_run_program::{End, Env, Output, Program, Run, Stop, Time};
use azul::{
    callbacks::{CallbackInfo, RefAny, WriteBackCallbackType},
    task::{Thread, ThreadId, ThreadReceiveMsg, ThreadReceiver, ThreadSender, ThreadWriteBackMsg},
};

use crate::{filter::{Filter, FilterEnd}, linereader::read_lines};

/// Lines in one batch at the most, and the time a line waits for its batch.
const BATCH_LINES: usize = 200;
const BATCH_WAIT: Duration = Duration::from_millis(100);
/// How long the last lines are waited for (a child of the process may keep the pipes open).
const STOP_GRACE: Duration = Duration::from_millis(1500);
/// How long the login shell has to say its PATH.
const SHELL_WAIT: Duration = Duration::from_secs(5);

/// What to run.
pub struct Spec {
    pub program: String,
    pub args: Vec<String>,
    /// The folder it runs in.
    pub folder: PathBuf,
    /// The PATH it gets, when the window knows the user's (`None`: the app's own, or ask the shell on a Mac).
    pub path: Option<String>,
}

/// One line the process printed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub text: String,
    /// It came from the process's standard error.
    pub stderr: bool,
}

/// What a thread tells the window.
#[derive(Debug)]
pub enum Chunk {
    /// The PATH the user's shell has (to keep for the next runs).
    Path(String),
    /// Lines of output.
    Lines(Vec<Line>),
    /// The end: the exit code (`None`: stopped or killed by a signal), or why the process could not start.
    Ended { code: Option<i32>, failure: Option<String> },
    /// The end of a [`Filter`]: what it wrote (its standard output whole, its standard error as text).
    Filtered { end: FilterEnd, stdout: Vec<u8>, stderr: String },
}

/// A chunk of run number `generation`.
pub struct Reply {
    pub generation: u64,
    chunk: Option<Chunk>,
}

impl Reply {
    /// The chunk (once).
    pub fn take(&mut self) -> Option<Chunk> {
        self.chunk.take()
    }
}

/// Takes the reply out of a write-back's message.
#[must_use]
pub fn take_reply(msg: &mut RefAny) -> Option<(u64, Chunk)> {
    let mut guard = msg.downcast_mut::<Reply>()?;
    let generation = guard.generation;
    guard.take().map(|chunk| (generation, chunk))
}

struct Init {
    spec: Option<Spec>,
    generation: u64,
    cancel: Arc<AtomicBool>,
    on_chunk: WriteBackCallbackType,
}

/// Runs `spec` on an azul Thread as run number `generation`: `on_chunk(reply_to, reply, info)` gets every chunk on
/// the UI thread (take it with [`take_reply`]); `cancel` set makes the thread end the process.
pub fn spawn(
    info: &mut CallbackInfo,
    spec: Spec,
    generation: u64,
    cancel: Arc<AtomicBool>,
    reply_to: RefAny,
    on_chunk: WriteBackCallbackType,
) {
    info.add_thread(
        ThreadId::unique(),
        Thread::create(
            RefAny::new(Init { spec: Some(spec), generation, cancel, on_chunk }),
            reply_to,
            run_thread,
        ),
    );
}

extern "C" fn run_thread(mut init: RefAny, mut sender: ThreadSender, _receiver: ThreadReceiver) {
    let Some((spec, generation, cancel, on_chunk)) = init
        .downcast_mut::<Init>()
        .and_then(|mut i| Some((i.spec.take()?, i.generation, Arc::clone(&i.cancel), i.on_chunk)))
    else {
        return;
    };
    let mut send = |chunk: Chunk| {
        let _sent = sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg::create(
            on_chunk,
            RefAny::new(Reply { generation, chunk: Some(chunk) }),
        )));
    };
    let mut path = spec.path.clone();
    if path.is_none() && cfg!(target_os = "macos") {
        path = shell_path();
        if let Some(found) = &path {
            send(Chunk::Path(found.clone()));
        }
    }
    let env = Env::WholeOfThePerson { because: "it is a build tool of the person, which finds its own settings there, for example CARGO_HOME" };
    let mut run = Run::new(Program::named(&spec.program), &spec.args, env, Time::NoLimit { because: "a build can take hours; the person stops it" })
        .folder(&spec.folder)
        .out(Output::Read)
        .err(Output::Read)
        .variable("CARGO_TERM_COLOR", "never")
        .variable("NO_COLOR", "1")
        .variable("TERM", "dumb");
    if let Some(path) = &path {
        run = run.variable("PATH", path);
    }
    let mut running = match run.start() {
        Ok(running) => running,
        Err(not) => {
            send(Chunk::Ended { code: None, failure: Some(not.to_string()) });
            return;
        }
    };
    let (tx, rx) = mpsc::channel::<Line>();
    let out = running.output().take().map(|p| (false, Box::new(p) as Box<dyn std::io::Read + Send>));
    let err = running.error_output().take().map(|p| (true, Box::new(p) as Box<dyn std::io::Read + Send>));
    for (stderr, pipe) in [out, err].into_iter().flatten() {
        let tx = tx.clone();
        std::thread::spawn(move || {
            let _read = read_lines(BufReader::new(pipe), |text, _cut| tx.send(Line { text, stderr }).is_ok());
        });
    }
    drop(tx);
    let is_stopped = || cancel.load(Ordering::Relaxed);
    let mut batch: Vec<Line> = Vec::new();
    let mut last_sent = Instant::now();
    while !is_stopped() {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(line) => batch.push(line),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if !batch.is_empty() && (batch.len() >= BATCH_LINES || last_sent.elapsed() >= BATCH_WAIT) {
            send(Chunk::Lines(std::mem::take(&mut batch)));
            last_sent = Instant::now();
        }
    }
    let end = running.wait_until(&|| if is_stopped() { Stop::Now } else { Stop::GoOn }).end;
    // What it said last. Both pipes are closed now, except when a child in a session of its own holds one.
    let until = Instant::now() + STOP_GRACE;
    while let Ok(line) = rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
        batch.push(line);
    }
    if !batch.is_empty() {
        send(Chunk::Lines(batch));
    }
    let code = match end {
        End::Code(code) if !is_stopped() => Some(code),
        End::Code(_) | End::Signal(_) | End::OverTime(_) | End::Quiet(_) | End::TooMuch | End::Stopped | End::NotKnown(_) => None,
    };
    send(Chunk::Ended { code, failure: None });
}

struct FilterInit {
    filter: Option<Filter>,
    generation: u64,
    on_chunk: WriteBackCallbackType,
}

/// Runs `filter` on an azul Thread as run number `generation`: `on_chunk(reply_to, reply, info)` gets a
/// [`Chunk::Filtered`] when it ended (and a [`Chunk::Path`] before it when the shell was asked for the PATH).
pub fn spawn_filter(info: &mut CallbackInfo, filter: Filter, generation: u64, reply_to: RefAny, on_chunk: WriteBackCallbackType) {
    info.add_thread(
        ThreadId::unique(),
        Thread::create(RefAny::new(FilterInit { filter: Some(filter), generation, on_chunk }), reply_to, filter_thread),
    );
}

extern "C" fn filter_thread(mut init: RefAny, mut sender: ThreadSender, _receiver: ThreadReceiver) {
    let Some((filter, generation, on_chunk)) = init
        .downcast_mut::<FilterInit>()
        .and_then(|mut i| Some((i.filter.take()?, i.generation, i.on_chunk)))
    else {
        return;
    };
    let mut send = |chunk: Chunk| {
        let _sent = sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg::create(
            on_chunk,
            RefAny::new(Reply { generation, chunk: Some(chunk) }),
        )));
    };
    let mut filter = filter;
    if filter.path.is_none() && cfg!(target_os = "macos") {
        filter.path = shell_path();
        if let Some(found) = &filter.path {
            send(Chunk::Path(found.clone()));
        }
    }
    let (end, stdout, stderr) = crate::filter::run(filter);
    send(Chunk::Filtered { end, stdout, stderr });
}

/// The PATH of the user's login shell (what a terminal has), `None` when it does not say within [`SHELL_WAIT`].
fn shell_path() -> Option<String> {
    let shell = std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/zsh".to_string());
    let env = Env::WholeOfThePerson { because: "it is the login shell of the person" };
    let ask = ["-ilc", "printf '__AZPATH__%s__AZPATH__' \"$PATH\""];
    let ran = Run::new(Program::named(&shell), ask, env, Time::AtMost(SHELL_WAIT)).err(Output::Dropped).run().ok()?;
    path_between_markers(&ran.out.text())
}

/// The text between the two `__AZPATH__` markers of a shell's output (a shell may print noise around it).
fn path_between_markers(output: &str) -> Option<String> {
    let start = output.find("__AZPATH__")? + "__AZPATH__".len();
    let end = output[start..].find("__AZPATH__")? + start;
    let path = output[start..end].trim();
    (!path.is_empty()).then(|| path.to_string())
}

#[cfg(test)]
#[path = "procrun_test.rs"]
mod tests;
