//! Programs that the backup commands start: a dump tool whose output is streamed, a hook, a
//! version probe. The program is a seam: the commands talk to a [`Runner`], the real one starts a
//! child process and a test hands in one that answers from a table.
//!
//! Rules for every child: no password on its command line (the engines put it in a file the tool
//! reads, or in a variable of the child only), standard input is closed, standard error is kept
//! (the last [`STDERR_TAIL_MAX`] bytes) so that a failure can say why, and a child that is still
//! running when the reader is dropped is stopped, with everything that it started.

use std::{
    ffi::OsStr,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

use azlin_run_program::{self as run_program, find_in, Cap, End, Env, Input, Output, Places, Program, Ran, Run, Time};

/// How much of the standard error of a child is kept for the message of a failure.
pub const STDERR_TAIL_MAX: usize = 4096;
/// How much of the standard output of a probe ([`Runner::capture`]) is kept.
pub const CAPTURE_MAX: usize = 64 * 1024;
/// How long a program has to answer a question ([`Runner::capture`]), for example `pg_dump --version` or `docker ps`.
pub const ANSWER_WITHIN: Duration = Duration::from_secs(120);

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
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExitInfo {
    pub end: End,
    /// The last bytes of its standard error, as text, control characters taken out.
    pub stderr_tail: String,
}

impl ExitInfo {
    fn of(ran: &Ran) -> ExitInfo {
        ExitInfo { end: ran.end, stderr_tail: clean(&ran.err.bytes) }
    }

    #[must_use]
    pub fn success(&self) -> bool {
        self.end == End::Code(0)
    }

    /// The end of a sentence that begins with the name of the program: `ended with status 1`, `did not end within 120s and was stopped`.
    #[must_use]
    pub fn how(&self) -> String {
        match self.end {
            End::Code(code) => format!("ended with status {code}"),
            End::Signal(_) => "ended with a signal".to_string(),
            End::OverTime(_) | End::Quiet(_) | End::TooMuch | End::Stopped | End::NotKnown(_) => self.end.to_string(),
        }
    }
}

/// What a probe printed.
#[derive(Clone, Debug, PartialEq, Eq)]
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

    /// Asks the program something and keeps the first [`CAPTURE_MAX`] bytes of its output. One that has not answered after [`ANSWER_WITHIN`] is
    /// stopped: `docker ps` waits forever when the service behind it hangs, and the backup of the night would wait with it.
    ///
    /// # Errors
    ///
    /// As [`Runner::start`].
    fn capture(&self, spec: &ProcSpec) -> io::Result<Captured>;

    /// As [`Runner::capture`], for work that may take hours: a dump into a file, the check of a large database, a command of the person.
    ///
    /// # Errors
    ///
    /// As [`Runner::start`].
    fn work(&self, spec: &ProcSpec) -> io::Result<Captured>;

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
            format!("{program} {}", exit.how())
        } else {
            format!("{program} {}: {tail}", exit.how())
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
    /// The `PATH` of every child, when it is not the one of this program.
    pub path_of_children: Option<String>,
}

/// A program that runs. Dropping it ends the program.
struct SystemChild(Option<run_program::Running>);

impl SystemChild {
    fn end(&mut self) -> ExitInfo {
        // asked for a second time, nobody knows any more
        self.0.take().map_or_else(|| ExitInfo { end: End::NotKnown(io::ErrorKind::NotFound), stderr_tail: String::new() }, |child| ExitInfo::of(&child.wait()))
    }
}

impl Running for SystemChild {
    fn take_stdout(&mut self) -> Box<dyn Read + Send> {
        match self.0.as_mut().and_then(|child| child.output().take()) {
            Some(out) => Box::new(out),
            None => Box::new(io::empty()),
        }
    }

    fn wait(&mut self) -> io::Result<ExitInfo> {
        Ok(self.end())
    }
}

impl Feeding for SystemChild {
    fn take_stdin(&mut self) -> Box<dyn Write + Send> {
        match self.0.as_mut().and_then(|child| child.input().take()) {
            Some(input) => Box::new(input),
            None => Box::new(io::sink()),
        }
    }

    fn wait(&mut self) -> io::Result<ExitInfo> {
        // The input is closed here too, so a tool that waits for the end of it can end.
        Ok(self.end())
    }
}

/// For a dump, a restore and a command of the person.
const AS_LONG_AS_IT_TAKES: Time = Time::NoLimit { because: "nobody knows how long the dump of a large database takes" };

impl SystemRunner {
    fn run(&self, spec: &ProcSpec, time: Time) -> Run {
        let env = Env::WholeOfThePerson { because: "PGHOST, MYSQL_HOME, DOCKER_HOST and others say which server the person means" };
        let mut run = Run::new(Program::named(&spec.program), &spec.args, env, time).err(Output::Kept(Cap::last(STDERR_TAIL_MAX)));
        if let Some(path) = &self.path_of_children {
            run = run.variable("PATH", path);
        }
        spec.env.iter().fold(run, |run, (name, value)| run.variable(name, value))
    }

    fn captured(run: Run) -> io::Result<Captured> {
        let ran = run.out(Output::Kept(Cap::first(CAPTURE_MAX))).run()?;
        let cut = match ran.out.rest {
            run_program::Rest::Complete => false,
            run_program::Rest::Dropped(_) | run_program::Rest::Broken(_) => true,
            run_program::Rest::StillOpen { dropped } => dropped > 0,
        };
        Ok(Captured { exit: ExitInfo::of(&ran), stdout: ran.out.bytes, cut })
    }
}

impl Runner for SystemRunner {
    fn start(&self, spec: &ProcSpec) -> io::Result<Box<dyn Running>> {
        let child = self.run(spec, AS_LONG_AS_IT_TAKES).out(Output::Read).start()?;
        Ok(Box::new(SystemChild(Some(child))))
    }

    fn start_feeding(&self, spec: &ProcSpec) -> io::Result<Box<dyn Feeding>> {
        let child = self.run(spec, AS_LONG_AS_IT_TAKES).input(Input::Written).out(Output::Dropped).start()?;
        Ok(Box::new(SystemChild(Some(child))))
    }

    fn capture(&self, spec: &ProcSpec) -> io::Result<Captured> {
        Self::captured(self.run(spec, Time::AtMost(ANSWER_WITHIN)))
    }

    fn work(&self, spec: &ProcSpec) -> io::Result<Captured> {
        // a command of the person may start a service again that was stopped for the backup
        Self::captured(self.run(spec, AS_LONG_AS_IT_TAKES).what_it_leaves_may_stay())
    }

    fn find(&self, program: &str) -> Option<PathBuf> {
        if program.contains('/') {
            return Some(Path::new(program)).filter(|path| path.is_file()).map(Path::to_path_buf);
        }
        find_in(program, Some(OsStr::new(self.path.as_deref()?)), Places::Path).ok()
    }

    fn keep_to(&mut self, path: &str) {
        self.path = Some(path.to_string());
        self.path_of_children = Some(path.to_string());
    }
}
