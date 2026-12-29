//! Programs that the backup commands start: a dump tool whose output is streamed, a hook, a
//! version probe. The program is a seam: the commands talk to a [`Runner`], the real one starts a
//! child process and a test hands in one that answers from a table.
//!
//! Rules for every child: no password on its command line (the engines put it in a file the tool
//! reads, or in a variable of the child only), standard input is closed, standard error is kept
//! (the last [`STDERR_TAIL_MAX`] bytes) so that a failure can say why, and a child that is still
//! running when the reader is dropped is stopped, together with what it started.

use std::{
    io::{self, IsTerminal, Read, Write},
    path::PathBuf,
    time::Duration,
};

use azlin_run_program::{self as run, Cap, End, Env, Input, Output, Program, Ran, Rest, Run, Time};

/// How much of the standard error of a child is kept for the message of a failure.
pub const STDERR_TAIL_MAX: usize = 4096;
/// How much of the standard output of a probe ([`Runner::capture`]) is kept.
pub const CAPTURE_MAX: usize = 64 * 1024;

/// The longest that a hook, a check or a question may take. The next backup of the night would wait for a program that hangs.
pub const LONGEST: Duration = Duration::from_secs(24 * 60 * 60);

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

/// The real runner: child processes of this operating system.
#[derive(Clone, Debug, Default)]
pub struct SystemRunner {
    /// The value of `PATH` to search; `None` searches nothing but a path with a `/`.
    pub path: Option<String>,
}

struct SystemChild {
    /// `None` after the wait. Dropping it ends the child.
    child: Option<run::Running>,
}

/// How a child ended. One that was stopped has no exit status, and its text says why.
fn ended(ran: &Ran) -> ExitInfo {
    let said = clean(&ran.err.bytes);
    match ran.end {
        End::Code(code) => ExitInfo { code: Some(code), stderr_tail: said },
        End::Signal(_) => ExitInfo { code: None, stderr_tail: said },
        End::OverTime(_) | End::Quiet(_) | End::TooMuch | End::Stopped | End::NotKnown(_) => ExitInfo { code: None, stderr_tail: format!("it {}\n{said}", ran.end) },
    }
}

fn wait(child: &mut Option<run::Running>) -> io::Result<ExitInfo> {
    let child = child.take().ok_or_else(|| io::Error::other("the program was waited for twice"))?;
    Ok(ended(&child.wait()))
}

impl Running for SystemChild {
    fn take_stdout(&mut self) -> Box<dyn Read + Send> {
        match self.child.as_mut().and_then(|child| child.output().take()) {
            Some(stdout) => Box::new(stdout),
            None => Box::new(io::empty()),
        }
    }

    fn wait(&mut self) -> io::Result<ExitInfo> {
        wait(&mut self.child)
    }
}

struct SystemFeeding {
    child: Option<run::Running>,
}

impl Feeding for SystemFeeding {
    fn take_stdin(&mut self) -> Box<dyn Write + Send> {
        match self.child.as_mut().and_then(|child| child.input().take()) {
            Some(stdin) => Box::new(stdin),
            None => Box::new(io::sink()),
        }
    }

    fn wait(&mut self) -> io::Result<ExitInfo> {
        wait(&mut self.child)
    }
}

impl SystemRunner {
    fn run(&self, spec: &ProcSpec, time: Time) -> Run {
        let env = Env::WholeOfThePerson { because: "the person's own hooks and the tools of a database read their settings there, for example PGSERVICEFILE" };
        let run = Run::new(Program::named(&spec.program), &spec.args, env, time).err(Output::Kept(Cap::last(STDERR_TAIL_MAX)));
        let run = spec.env.iter().fold(run, |run, (name, value)| run.variable(name, value));
        // `sudo` in a hook asks for the password at the terminal, when a person is there
        if io::stdin().is_terminal() { run.may_ask_at_the_terminal() } else { run }
    }
}

impl Runner for SystemRunner {
    fn start(&self, spec: &ProcSpec) -> io::Result<Box<dyn Running>> {
        let time = Time::NoLimit { because: "a dump takes as long as the database is large" };
        let child = self.run(spec, time).out(Output::Read).start()?;
        Ok(Box::new(SystemChild { child: Some(child) }))
    }

    fn start_feeding(&self, spec: &ProcSpec) -> io::Result<Box<dyn Feeding>> {
        let time = Time::NoLimit { because: "a restore takes as long as the database is large" };
        let child = self.run(spec, time).input(Input::Written).out(Output::Dropped).start()?;
        Ok(Box::new(SystemFeeding { child: Some(child) }))
    }

    fn capture(&self, spec: &ProcSpec) -> io::Result<Captured> {
        // a hook may start a service that goes on
        let ran = self.run(spec, Time::AtMost(LONGEST)).out(Output::Kept(Cap::first(CAPTURE_MAX))).what_it_leaves_may_stay().run()?;
        let cut = !matches!(ran.out.rest, Rest::Complete | Rest::StillOpen { dropped: 0 });
        Ok(Captured { exit: ended(&ran), stdout: ran.out.bytes, cut })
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
}
