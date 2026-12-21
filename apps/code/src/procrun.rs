//! A process run off the UI thread, its output streamed back a hundred milliseconds at a time: the compile
//! loop's `cargo check` and `go build ./...`. The thread reads both pipes, hands the lines over in batches,
//! and ends with the exit code. A stop kills the process (and gives up on what it left running).
//!
//! A Dock or Finder start of a Mac app has a short PATH (no `~/.cargo/bin`): the first run asks the user's
//! login shell for its PATH once, and the window keeps it for the runs after.

use std::{
    io::BufReader,
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
        Arc,
    },
    time::{Duration, Instant},
};

use azul::{
    callbacks::{CallbackInfo, RefAny, WriteBackCallbackType},
    task::{Thread, ThreadId, ThreadReceiveMsg, ThreadReceiver, ThreadSender, ThreadWriteBackMsg},
};

use crate::{filter::{Filter, FilterEnd}, linereader::read_lines};

/// Lines in one batch at the most, and the time a line waits for its batch.
const BATCH_LINES: usize = 200;
const BATCH_WAIT: Duration = Duration::from_millis(100);
/// How long a stopped run is waited for (a child of the process may keep the pipes open).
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
/// the UI thread (take it with [`take_reply`]); `cancel` set makes the thread kill the process.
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
    let mut command = Command::new(&spec.program);
    command
        .args(&spec.args)
        .current_dir(&spec.folder)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("CARGO_TERM_COLOR", "never")
        .env("NO_COLOR", "1")
        .env("TERM", "dumb");
    if let Some(path) = &path {
        command.env("PATH", path);
    }
    let mut child = match azlin_start_mode::no_console_window(&mut command).spawn() {
        Ok(child) => child,
        Err(e) => {
            send(Chunk::Ended { code: None, failure: Some(format!("{}: {e}", spec.program)) });
            return;
        }
    };
    let (tx, rx) = mpsc::channel::<Line>();
    let readers = [child.stdout.take().map(|p| (false, Box::new(p) as Box<dyn std::io::Read + Send>)), child.stderr.take().map(|p| (true, Box::new(p) as Box<dyn std::io::Read + Send>))];
    for (stderr, pipe) in readers.into_iter().flatten() {
        let tx = tx.clone();
        std::thread::spawn(move || {
            let _read = read_lines(BufReader::new(pipe), |text, _cut| tx.send(Line { text, stderr }).is_ok());
        });
    }
    drop(tx);
    let mut batch: Vec<Line> = Vec::new();
    let mut last_sent = Instant::now();
    let mut stopped_at: Option<Instant> = None;
    loop {
        if stopped_at.is_none() && cancel.load(Ordering::Relaxed) {
            let _killed = child.kill();
            stopped_at = Some(Instant::now());
        }
        if stopped_at.is_some_and(|at| at.elapsed() > STOP_GRACE) {
            break;
        }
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
    if !batch.is_empty() {
        send(Chunk::Lines(batch));
    }
    let code = if stopped_at.is_some() {
        let _killed = child.kill();
        let _waited = child.wait();
        None
    } else {
        child.wait().ok().and_then(|status| status.code())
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
    let mut child: Child = Command::new(shell)
        .args(["-ilc", "printf '__AZPATH__%s__AZPATH__' \"$PATH\""])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut pipe = child.stdout.take()?;
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _read = std::io::Read::read_to_end(&mut std::io::Read::take(&mut pipe, 1 << 20), &mut bytes);
        let _sent = tx.send(bytes);
    });
    let Ok(bytes) = rx.recv_timeout(SHELL_WAIT) else {
        let _killed = child.kill();
        return None;
    };
    let _waited = child.wait();
    path_between_markers(&String::from_utf8_lossy(&bytes))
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
