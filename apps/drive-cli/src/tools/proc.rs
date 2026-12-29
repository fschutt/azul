//! Programs that the backup commands start: a dump tool whose output is streamed, a hook, a
//! version probe. The program is a seam: the commands talk to a [`Runner`], the real one starts a
//! child process and a test hands in one that answers from a table.
//!
//! Rules for every child: no password on its command line (the engines put it in a file the tool
//! reads, or in a variable of the child only), standard input is closed, standard error is kept
//! (the last [`STDERR_TAIL_MAX`] bytes) so that a failure can say why, and a child that is still
//! running when the reader is dropped is stopped.

use std::{
    io::{self, Read, Write},
    path::PathBuf,
    process::{Child, ChildStdin, Command, Stdio},
    sync::{Arc, Mutex},
    thread::JoinHandle,
};

/// How much of the standard error of a child is kept for the message of a failure.
pub const STDERR_TAIL_MAX: usize = 4096;
/// How much of the standard output of a probe ([`Runner::capture`]) is kept.
pub const CAPTURE_MAX: usize = 64 * 1024;

/// What to start.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProcSpec {
    /// A program name (looked up on `PATH`) or a path.
    pub program: String,
    pub args: Vec<String>,
    /// Variables set for the child only. A value may be a secret: it is never printed.
    pub env: Vec<(String, String)>,
}

impl ProcSpec {
    #[must_use]
    pub fn new(program: &str, args: &[&str]) -> ProcSpec {
        ProcSpec {
            program: program.to_string(),
            args: args.iter().map(|a| (*a).to_string()).collect(),
            env: Vec::new(),
        }
    }
}

/// How a child ended.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExitInfo {
    /// The exit status; `None` when a signal ended it.
    pub code: Option<i32>,
    /// The last bytes of its standard error, as text, control characters taken out.
    pub stderr_tail: String,
}

impl ExitInfo {
    #[must_use]
    pub fn success(&self) -> bool {
        self.code == Some(0)
    }

    /// `status 1` or `a signal`.
    #[must_use]
    pub fn describe(&self) -> String {
        match self.code {
            Some(code) => format!("status {code}"),
            None => "a signal".to_string(),
        }
    }
}

/// What a probe printed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Captured {
    pub exit: ExitInfo,
    pub stdout: Vec<u8>,
    /// The program printed more than is kept: `stdout` is its beginning only.
    pub cut: bool,
}

/// A child whose standard output the caller reads.
pub trait Running {
    /// The standard output. Taken once.
    fn take_stdout(&mut self) -> Box<dyn Read + Send>;
    /// Waits for the end of the child. Call it after the standard output is read to its end.
    ///
    /// # Errors
    ///
    /// A read error of the system.
    fn wait(&mut self) -> io::Result<ExitInfo>;
}

/// A child whose standard input the caller writes: a restore tool that reads the dump.
pub trait Feeding {
    /// The standard input. Taken once. Dropping it ends the input, and the tool then ends.
    fn take_stdin(&mut self) -> Box<dyn Write + Send>;
    /// Waits for the end of the child. Call it after the standard input is dropped.
    ///
    /// # Errors
    ///
    /// A read error of the system.
    fn wait(&mut self) -> io::Result<ExitInfo>;
}

/// Starts programs.
pub trait Runner {
    /// Starts the program with standard input closed and standard output piped.
    ///
    /// # Errors
    ///
    /// `NotFound` when the program is not there, `PermissionDenied` when it cannot be run.
    fn start(&self, spec: &ProcSpec) -> io::Result<Box<dyn Running>>;

    /// Starts the program with standard input piped to the caller and standard output thrown away.
    ///
    /// # Errors
    ///
    /// As [`Runner::start`].
    fn start_feeding(&self, spec: &ProcSpec) -> io::Result<Box<dyn Feeding>>;

    /// Runs the program to its end and keeps the first [`CAPTURE_MAX`] bytes of its output.
    ///
    /// # Errors
    ///
    /// As [`Runner::start`].
    fn capture(&self, spec: &ProcSpec) -> io::Result<Captured>;

    /// Where `program` is on the search path, or `None`.
    fn find(&self, program: &str) -> Option<PathBuf>;

    /// From now on programs are searched in the folders of `path` alone, by this runner and by every program it starts.
    fn keep_to(&mut self, path: &str);
}

/// The reader of a started child: its standard output, and a failure at the end when the child
/// did not end well. A caller that must tell a failed tool from a failed disk keeps the reader and
/// asks [`ChildReader::failure`] after the read.
pub struct ChildReader {
    program: String,
    child: Box<dyn Running>,
    out: Option<Box<dyn Read + Send>>,
    failed: Option<ExitInfo>,
}

impl ChildReader {
    /// Wraps a started child; `program` names it in messages.
    #[must_use]
    pub fn new(program: &str, mut child: Box<dyn Running>) -> ChildReader {
        let out = child.take_stdout();
        ChildReader {
            program: program.to_string(),
            child,
            out: Some(out),
            failed: None,
        }
    }

    /// How the child ended, when it ended with an error.
    #[must_use]
    pub fn failure(&self) -> Option<&ExitInfo> {
        self.failed.as_ref()
    }

    /// The sentence for a child that ended with an error.
    #[must_use]
    pub fn failure_message(program: &str, exit: &ExitInfo) -> String {
        let tail = exit.stderr_tail.trim();
        if tail.is_empty() {
            format!("{program} ended with {}", exit.describe())
        } else {
            format!("{program} ended with {}: {tail}", exit.describe())
        }
    }
}

impl Read for ChildReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let Some(out) = self.out.as_mut() else {
            return Ok(0);
        };
        let n = out.read(buf)?;
        if n > 0 || buf.is_empty() {
            return Ok(n);
        }
        // The end of the output: the child's own end decides whether it was a whole dump.
        self.out = None;
        let exit = self.child.wait()?;
        if exit.success() {
            return Ok(0);
        }
        let message = ChildReader::failure_message(&self.program, &exit);
        self.failed = Some(exit);
        Err(io::Error::other(message))
    }
}

/// The text of a standard error: control characters other than a line break become a space.
fn clean(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .chars()
        .map(|c| if c.is_control() && c != '\n' { ' ' } else { c })
        .collect()
}

fn keep_tail(tail: &Mutex<Vec<u8>>, chunk: &[u8]) {
    if let Ok(mut held) = tail.lock() {
        held.extend_from_slice(chunk);
        if held.len() > STDERR_TAIL_MAX {
            let cut = held.len() - STDERR_TAIL_MAX;
            held.drain(..cut);
        }
    }
}

/// The real runner: child processes of this operating system.
#[derive(Clone, Debug, Default)]
pub struct SystemRunner {
    /// The value of `PATH` to search; `None` searches nothing but a path with a `/`.
    pub path: Option<String>,
    /// The `PATH` of every child, when it is not the one of this program.
    pub path_of_children: Option<String>,
}

struct SystemChild {
    child: Child,
    stdout: Option<Box<dyn Read + Send>>,
    tail: Arc<Mutex<Vec<u8>>>,
    drain: Option<JoinHandle<()>>,
}

impl Running for SystemChild {
    fn take_stdout(&mut self) -> Box<dyn Read + Send> {
        self.stdout.take().unwrap_or_else(|| Box::new(io::empty()))
    }

    fn wait(&mut self) -> io::Result<ExitInfo> {
        let status = self.child.wait()?;
        if let Some(drain) = self.drain.take() {
            let _ = drain.join();
        }
        let tail = self.tail.lock().map(|t| clean(&t)).unwrap_or_default();
        Ok(ExitInfo {
            code: status.code(),
            stderr_tail: tail,
        })
    }
}

impl Drop for SystemChild {
    fn drop(&mut self) {
        // A child that is still running when its reader is dropped is stopped, never left behind.
        if matches!(self.child.try_wait(), Ok(None)) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

struct SystemFeeding {
    child: Child,
    stdin: Option<ChildStdin>,
    tail: Arc<Mutex<Vec<u8>>>,
    drain: Option<JoinHandle<()>>,
}

impl Feeding for SystemFeeding {
    fn take_stdin(&mut self) -> Box<dyn Write + Send> {
        match self.stdin.take() {
            Some(stdin) => Box::new(stdin),
            None => Box::new(io::sink()),
        }
    }

    fn wait(&mut self) -> io::Result<ExitInfo> {
        // The input is closed here too, so a tool that waits for the end of it can end.
        self.stdin = None;
        let status = self.child.wait()?;
        if let Some(drain) = self.drain.take() {
            let _ = drain.join();
        }
        let tail = self.tail.lock().map(|t| clean(&t)).unwrap_or_default();
        Ok(ExitInfo {
            code: status.code(),
            stderr_tail: tail,
        })
    }
}

impl Drop for SystemFeeding {
    fn drop(&mut self) {
        self.stdin = None;
        if matches!(self.child.try_wait(), Ok(None)) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

/// Keeps the tail of a standard error in the background, so a full pipe never stops the child.
fn drain_stderr(child: &mut Child, tail: &Arc<Mutex<Vec<u8>>>) -> Option<JoinHandle<()>> {
    child.stderr.take().map(|mut stderr| {
        let tail = Arc::clone(tail);
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n) = stderr.read(&mut buf) {
                if n == 0 {
                    break;
                }
                keep_tail(&tail, buf.get(..n).unwrap_or(&[]));
            }
        })
    })
}

impl SystemRunner {
    fn command(&self, spec: &ProcSpec) -> Command {
        let mut command = Command::new(&spec.program);
        command.args(&spec.args);
        if let Some(path) = &self.path_of_children {
            command.env("PATH", path);
        }
        for (name, value) in &spec.env {
            command.env(name, value);
        }
        command.stdin(Stdio::null());
        command
    }
}

impl Runner for SystemRunner {
    fn start(&self, spec: &ProcSpec) -> io::Result<Box<dyn Running>> {
        let mut command = self.command(spec);
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = command.spawn()?;
        let stdout: Option<Box<dyn Read + Send>> = child.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>);
        let tail = Arc::new(Mutex::new(Vec::new()));
        let drain = drain_stderr(&mut child, &tail);
        Ok(Box::new(SystemChild {
            child,
            stdout,
            tail,
            drain,
        }))
    }

    fn start_feeding(&self, spec: &ProcSpec) -> io::Result<Box<dyn Feeding>> {
        let mut command = self.command(spec);
        command.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped());
        let mut child = command.spawn()?;
        let stdin = child.stdin.take();
        let tail = Arc::new(Mutex::new(Vec::new()));
        let drain = drain_stderr(&mut child, &tail);
        Ok(Box::new(SystemFeeding {
            child,
            stdin,
            tail,
            drain,
        }))
    }

    fn capture(&self, spec: &ProcSpec) -> io::Result<Captured> {
        let mut command = self.command(spec);
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        let output = command.output()?;
        let mut stdout = output.stdout;
        let cut = stdout.len() > CAPTURE_MAX;
        stdout.truncate(CAPTURE_MAX);
        let tail_from = output.stderr.len().saturating_sub(STDERR_TAIL_MAX);
        Ok(Captured {
            exit: ExitInfo {
                code: output.status.code(),
                stderr_tail: clean(output.stderr.get(tail_from..).unwrap_or(&[])),
            },
            stdout,
            cut,
        })
    }

    fn find(&self, program: &str) -> Option<PathBuf> {
        if program.contains('/') {
            let path = PathBuf::from(program);
            return path.is_file().then_some(path);
        }
        let search = self.path.as_deref()?;
        std::env::split_paths(search)
            .map(|dir| dir.join(program))
            .find(|candidate| candidate.is_file())
    }

    fn keep_to(&mut self, path: &str) {
        self.path = Some(path.to_string());
        self.path_of_children = Some(path.to_string());
    }
}
