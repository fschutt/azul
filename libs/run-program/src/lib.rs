//! Runs another program and says how that went.
//!
//! ```no_run
//! use std::time::Duration;
//! use azlin_run_program::{End, Env, Program, Run, Time, SYSTEM};
//!
//! let ten_seconds = Time::AtMost(Duration::from_secs(10));
//! let git = Run::new(Program::on_path("git"), ["status", "--porcelain"], Env::ours(&[SYSTEM]), ten_seconds);
//! match git.folder("/home/ada/letters").run() {
//!     Ok(ran) if ran.end == End::Code(0) => println!("{}", ran.out.text()),
//!     Ok(ran) => println!("git: {}, {}", ran.end, ran.err.text()),
//!     Err(why) => println!("{why}"), // "git is not on this machine"
//! }
//! ```
//!
//! Each run says which variables the program gets ([`Env`]) and how long it may take ([`Time`]). Whoever passes on the whole environment, or wants no
//! limit, writes down why.
//!
//! What each run has besides, without being asked for it:
//!
//! - Both outputs are read while the program runs, and each is capped. A program that prints more keeps running, and [`Printed::rest`] says how many
//!   bytes were dropped. Its input is written at the same time, so neither side waits for the other.
//! - The input is closed. Bytes, a file, or our own input are given with [`Run::input`].
//! - It ends with everything that it started. `sh -c "server & exit 0"` ends the server too, unless [`Run::what_it_leaves_may_stay`] is called.
//!   On Unix the program gets a session of its own: SIGTERM goes to its group, and SIGKILL after [`Limits::grace`]. A child that makes a new session
//!   for itself leaves this group and lives on; the caller waits for its open pipe no longer than [`Limits::drain`] ([`Rest::StillOpen`]). On Windows
//!   the program is in a job object, which ends all of them by force at once.
//! - With a session of its own it has no terminal: `ssh` and `git` fail with a sentence where they would ask for a password. Ctrl+C at our terminal
//!   then ends only us: on Linux the kernel ends a program that we wait for in [`Run::run`], on macOS it runs on. A tool for the terminal calls
//!   [`Run::may_ask_at_the_terminal`], which keeps the program in our session, where it can ask and Ctrl+C ends it too.
//! - On Windows no console window opens.
//! - A program that cannot be started is an answer of its own ([`Why`]).
//!
//! For git in a folder that a stranger can have written there is [`git::in_a_folder_of_anyone`].
//!
//! A program that runs beside this one is started with [`Run::start`]. One that belongs to the person and lives on, for example the browser, is
//! started with [`Run::leave`].

mod env;
mod find;
pub mod git;
#[cfg(windows)]
pub mod job;
pub mod peer;
mod pipes;
pub mod process;
mod running;
#[cfg(not(any(unix, windows)))]
#[path = "sys_none.rs"]
mod sys;
#[cfg(unix)]
#[path = "sys_unix.rs"]
mod sys;
#[cfg(windows)]
#[path = "sys_windows.rs"]
mod sys;
mod sys_process;
pub mod variables;
pub mod window_thread;

use std::{
    borrow::Cow,
    ffi::{OsStr, OsString},
    fmt,
    fs::File,
    io::{self, BufRead},
    path::{Path, PathBuf},
    process::Command,
    sync::{atomic::Ordering, Arc},
    time::Duration,
};

pub use env::{Env, DESKTOP, GIT, NETWORK, SSH, SYSTEM};
pub use find::{find, find_in, installed_with, NotFound, Places};
pub use running::Running;
use variables::{NotSet, Variables};
pub use zeroize::Zeroizing;

/// Which program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Program {
    /// This file. The path has to be absolute.
    File(PathBuf),
    /// The first one with this name in the folders of `PATH`. Folders of `PATH` that are empty or relative are left out: they would mean the folder
    /// that the program is started in, and that may hold files of a stranger.
    OnPath(Cow<'static, str>),
    /// As [`Program::OnPath`], then the folders where programs usually are ([`Places::PathAndUsual`]). For an app: one that is started from the Finder
    /// has a `PATH` without Homebrew.
    Usual(Cow<'static, str>),
    /// One of the system itself, whatever `PATH` says ([`Places::OfTheSystem`]). For `sudo` and its like.
    OfTheSystem(Cow<'static, str>),
}

impl Program {
    pub fn file(path: impl Into<PathBuf>) -> Program {
        Program::File(path.into())
    }

    #[must_use]
    pub const fn on_path(name: &'static str) -> Program {
        Program::OnPath(Cow::Borrowed(name))
    }

    #[must_use]
    pub const fn usual(name: &'static str) -> Program {
        Program::Usual(Cow::Borrowed(name))
    }

    #[must_use]
    pub const fn of_the_system(name: &'static str) -> Program {
        Program::OfTheSystem(Cow::Borrowed(name))
    }

    /// What a setting or a person names: `git` is looked for on `PATH`, `/opt/git/bin/git` is that file, and `./git` the one in our current folder.
    #[must_use]
    pub fn named(text: &str) -> Program {
        let path = Path::new(text);
        if path.file_name() == Some(OsStr::new(text)) {
            return Program::OnPath(Cow::Owned(text.to_string()));
        }
        // it fails for an empty text only
        Program::File(std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf()))
    }

    fn name(&self) -> String {
        match self {
            Program::File(path) => path.display().to_string(),
            Program::OnPath(name) | Program::Usual(name) | Program::OfTheSystem(name) => name.to_string(),
        }
    }
}

/// How long a program may run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Time {
    AtMost(Duration),
    /// As long as it wants, and the reason why that is right here.
    NoLimit { because: &'static str },
}

/// What the program reads.
#[derive(Debug, Default)]
pub enum Input {
    /// The end of the input, at once.
    #[default]
    Closed,
    /// These bytes, then the end. They are wiped from the memory afterwards.
    Bytes(Zeroizing<Vec<u8>>),
    File(File),
    /// What the caller writes into [`Running::input`]. Only with [`Run::start`].
    Written,
    /// Our own input: the terminal, for example for an editor, or the pipe that we were given. The program then stays in our session, where Ctrl-C reaches
    /// it too, and only the program itself is ended, not what it started.
    Ours,
}

/// Where an output goes.
#[derive(Debug)]
pub enum Output {
    /// Into [`Ran`], up to a cap.
    Kept(Cap),
    Dropped,
    /// What the caller reads from [`Running::output`] or [`Running::error_output`], for example a dump of a database that goes on into a file. Only with
    /// [`Run::start`]. The silence that [`Run::quiet`] measures does not know of it.
    Read,
    /// To the same place as our own output.
    Ours,
    File(File),
}

/// How much of an output is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cap {
    pub bytes: usize,
    pub keep: Keep,
    pub over: OverCap,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keep {
    First,
    /// For a long log, whose end says what went wrong.
    Last,
}

impl Cap {
    #[must_use]
    pub fn first(bytes: usize) -> Cap {
        Cap { bytes, keep: Keep::First, over: OverCap::GoesOn }
    }

    #[must_use]
    pub fn last(bytes: usize) -> Cap {
        Cap { bytes, keep: Keep::Last, over: OverCap::GoesOn }
    }

    /// The program is ended as soon as this output is over the cap.
    #[must_use]
    pub fn ends_over(self) -> Cap {
        Cap { over: OverCap::Ends, ..self }
    }
}

/// Which of the two outputs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stream {
    Out,
    Err,
}

/// Whether a run goes on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    GoOn,
    Now,
}

/// What becomes of a program that prints more than its cap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverCap {
    /// It goes on, and the rest is dropped.
    GoesOn,
    /// It is ended. For an answer that is of no use when it is cut, for example JSON.
    Ends,
}

/// The limits of a run besides the caps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub time: Time,
    /// It is ended when it has printed nothing for this long.
    pub quiet: Option<Duration>,
    /// How long it has between the word to end (SIGTERM) and the end by force. git uses it to remove its lock files. Zero: by force at once.
    pub grace: Duration,
    /// How long its outputs are read after it has ended.
    pub drain: Duration,
}

/// 4 MiB of each output is kept unless the caller says otherwise.
pub const KEPT_BYTES: usize = 4 << 20;

type Heard = Arc<dyn Fn(Stream, &[u8]) + Send + Sync>;

/// A program that is about to run.
pub struct Run {
    program: Program,
    words: Vec<OsString>,
    folder: Option<PathBuf>,
    around: Around,
    /// On top of those in `around`.
    variables: Variables,
    /// The first variable that could not be set.
    not_set: Option<NotSet>,
    input: Input,
    out: Output,
    err: Output,
    heard: Option<Heard>,
    /// For [`Run::read_by`].
    pieces: Option<pipes::Give>,
    session: Session,
    left: Left,
    limits: Limits,
}

/// What becomes of the programs that it started and left running, when it ends by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Left {
    Ends,
    Stays,
}

/// What is in the environment besides [`Run::variables`].
#[derive(Clone, Debug, PartialEq, Eq)]
enum Around {
    Bare,
    /// Our own environment without these.
    Ours { without: Vec<OsString> },
}

/// Whose session it runs in (Unix). Only a process of our own session can read from the terminal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Session {
    Own,
    Ours,
}

impl Run {
    /// Which program, the words after its name, which variables it gets, and how long it may run.
    pub fn new(program: Program, words: impl IntoIterator<Item = impl AsRef<OsStr>>, env: Env, time: Time) -> Run {
        let (around, variables) = match env {
            Env::Empty => (Around::Bare, Variables::none()),
            Env::Named(variables) => (Around::Bare, variables),
            Env::WholeOfThePerson { because: _ } => (Around::Ours { without: Vec::new() }, Variables::none()),
        };
        Run {
            program,
            words: words.into_iter().map(|word| word.as_ref().to_os_string()).collect(),
            folder: None,
            around,
            variables,
            not_set: None,
            input: Input::Closed,
            out: Output::Kept(Cap::first(KEPT_BYTES)),
            err: Output::Kept(Cap::first(KEPT_BYTES)),
            heard: None,
            pieces: None,
            session: Session::Own,
            left: Left::Ends,
            limits: Limits { time, quiet: None, grace: Duration::from_secs(3), drain: Duration::from_secs(2) },
        }
    }

    /// The folder that it runs in. Without this it is ours.
    #[must_use]
    pub fn folder(mut self, folder: impl Into<PathBuf>) -> Run {
        self.folder = Some(folder.into());
        self
    }

    /// One variable more, or another value for one that it has. A name that the system cannot hold, for example one with `=`, is told at the start
    /// ([`Why::Variable`]).
    #[must_use]
    pub fn variable(mut self, name: impl AsRef<OsStr>, value: impl AsRef<OsStr>) -> Run {
        if let Err(why) = self.variables.set(name, value) {
            self.not_set.get_or_insert(why);
        }
        self
    }

    /// It does not get this variable, also when [`Run::new`] was told to pass it on.
    #[must_use]
    pub fn without(mut self, name: impl AsRef<OsStr>) -> Run {
        let name = name.as_ref();
        self.variables.remove(name);
        if let Around::Ours { without } = &mut self.around {
            without.push(name.to_os_string());
        }
        self
    }

    /// Its messages are in English and its numbers have a point, whatever language the machine has. For output that a program reads.
    #[must_use]
    pub fn plain_words(self) -> Run {
        self.variable("LC_ALL", "C").without("LANGUAGE")
    }

    #[must_use]
    pub fn input(mut self, input: Input) -> Run {
        self.input = input;
        self
    }

    /// It stays in our session and can ask the person at the terminal, as `ssh` does for the passphrase of a key. At its end only the program itself is
    /// ended, not what it started: a group of its own would have no terminal.
    #[must_use]
    pub fn may_ask_at_the_terminal(mut self) -> Run {
        self.session = Session::Ours;
        self
    }

    /// A program that it started and left running lives on when it ends by itself, for example the service that a script of the person starts with `&`.
    /// When a limit or the caller ends it, that program still ends too.
    #[must_use]
    pub fn what_it_leaves_may_stay(mut self) -> Run {
        self.left = Left::Stays;
        self
    }

    /// Where its standard output goes.
    #[must_use]
    pub fn out(mut self, output: Output) -> Run {
        self.out = output;
        self
    }

    /// Where its error output goes.
    #[must_use]
    pub fn err(mut self, output: Output) -> Run {
        self.err = output;
        self
    }

    /// `heard` gets each piece of a kept output as it arrives, also what is past the cap. It runs on the thread that reads that output: while it does not
    /// return, the program can stop at a full pipe, until its time is over.
    #[must_use]
    pub fn heard(mut self, heard: impl Fn(Stream, &[u8]) + Send + Sync + 'static) -> Run {
        self.heard = Some(Arc::new(heard));
        self
    }

    /// It is ended when it has printed nothing for this long. For a download or a build whose whole time nobody can name.
    #[must_use]
    pub fn quiet(mut self, limit: Duration) -> Run {
        self.limits.quiet = Some(limit);
        self
    }

    /// How long it has to end by itself when we stop it: [`Limits::grace`].
    #[must_use]
    pub fn grace(mut self, grace: Duration) -> Run {
        self.limits.grace = grace;
        self
    }

    /// How long its outputs are read after its end: [`Limits::drain`].
    #[must_use]
    pub fn drain(mut self, drain: Duration) -> Run {
        self.limits.drain = drain;
        self
    }

    /// Runs it to its end.
    ///
    /// # Errors
    ///
    /// It did not start.
    pub fn run(self) -> Result<Ran, NotStarted> {
        self.run_until(&|| Stop::GoOn)
    }

    /// As [`Run::run`], and ends it as soon as `stop` says so, for example when the person presses Cancel. `stop` is asked about 50 times a second.
    ///
    /// # Errors
    ///
    /// It did not start.
    pub fn run_until(mut self, stop: &dyn Fn() -> Stop) -> Result<Ran, NotStarted> {
        self.not_on_the_window_thread()?;
        self.close_what_only_start_has();
        Ok(running::start(self, sys::Life::OfThisThread)?.wait_until(stop))
    }

    /// With [`Run::start`] the caller holds the other end of these pipes. Here nobody does.
    fn close_what_only_start_has(&mut self) {
        if matches!(self.input, Input::Written) {
            self.input = Input::Closed;
        }
        for output in [&mut self.out, &mut self.err] {
            if matches!(output, Output::Read) {
                *output = Output::Dropped;
            }
        }
    }

    fn not_on_the_window_thread(&self) -> Result<(), NotStarted> {
        let is_short = matches!(self.limits.time, Time::AtMost(limit) if limit <= window_thread::MOST);
        if window_thread::is_here() && !is_short { Err(NotStarted { program: self.program.name(), why: Why::OnTheWindowThread }) } else { Ok(()) }
    }

    /// Runs it, and `read` gets its standard output while it is printed. For a long list: it takes little memory, and the program waits while `read` works.
    ///
    /// When `read` returns before the end of the output the program is ended, and [`Ran::end`] is [`End::Stopped`], or how it ended if it was quicker. An
    /// output can also end early because the time was over: look at [`Ran::end`] before you believe that it was whole. [`Ran::out`] is empty.
    ///
    /// ```no_run
    /// # use std::{io::BufRead, time::Duration};
    /// # use azlin_run_program::{Env, Program, Run, Time, SYSTEM};
    /// let git = Run::new(Program::on_path("git"), ["ls-files"], Env::ours(&[SYSTEM]), Time::AtMost(Duration::from_secs(60)));
    /// let (count, ran) = git.read_by(|out| out.lines().count())?;
    /// # Ok::<(), azlin_run_program::NotStarted>(())
    /// ```
    ///
    /// # Errors
    ///
    /// It did not start.
    pub fn read_by<T>(mut self, read: impl FnOnce(&mut dyn BufRead) -> T) -> Result<(T, Ran), NotStarted> {
        self.not_on_the_window_thread()?;
        self.close_what_only_start_has();
        let (give, mut pieces) = pipes::Pieces::new(self.limits.drain);
        self.pieces = Some(give);
        let (gone, left, program) = (pieces.gone(), pieces.left(), self.program.name());
        let running = running::start(self, sys::Life::OfThisThread)?;
        std::thread::scope(|scope| {
            let waits = pipes::thread("program end").spawn_scoped(scope, move || {
                let ran = running.wait_until(&|| if left.load(Ordering::Relaxed) { Stop::Now } else { Stop::GoOn });
                // drop: this is the only thread that sets it
                let _ = gone.set(std::time::Instant::now());
                ran
            });
            let waits = waits.map_err(|e| NotStarted { program, why: Why::Other(e.kind()) })?;
            let said = read(&mut pieces);
            drop(pieces);
            let unknown = |_| Ran { end: End::NotKnown(io::ErrorKind::Other), out: Printed::default(), err: Printed::default() };
            Ok((said, waits.join().unwrap_or_else(unknown)))
        })
    }

    /// Starts it and returns while it runs. It ends when the [`Running`] is dropped.
    ///
    /// # Errors
    ///
    /// It did not start.
    pub fn start(self) -> Result<Running, NotStarted> {
        running::start(self, sys::Life::OfTheValue)
    }

    /// Starts a program that lives on without us, for example the browser with a page, and gives its number. It gets no input, no limit counts, and its
    /// outputs are dropped unless they go into a file ([`Output::File`]). `ended` is called on a thread of its own when this program ends, also when
    /// what it opened goes on: `xdg-open` ends with the code 3 when there is no browser.
    ///
    /// # Errors
    ///
    /// It did not start.
    pub fn leave(self, ended: impl FnOnce(End) + Send + 'static) -> Result<u32, NotStarted> {
        running::leave(self, ended)
    }

    /// The path of a program, by the `PATH` that it is given, otherwise by ours.
    fn look_for(&self, name: &str, places: Places) -> Result<PathBuf, NotFound> {
        match self.variables.get("PATH") {
            Some(path) => find_in(name, Some(path), places),
            None => find(name, places),
        }
    }

    /// The command, and the name for messages.
    fn command(&self) -> Result<(Command, String), NotStarted> {
        let name = self.program.name();
        let not = |why| NotStarted { program: name.clone(), why };
        if let Some(why) = self.not_set {
            return Err(not(Why::Variable(why)));
        }
        let missing = |found: Result<PathBuf, NotFound>| {
            found.map_err(|e| not(match e {
                NotFound::Nowhere => Why::NoSuchProgram,
                NotFound::NeedsDeveloperTools => Why::NeedsDeveloperTools,
            }))
        };
        let file = match &self.program {
            Program::File(path) if path.is_absolute() => path.clone(),
            Program::File(_) => return Err(not(Why::NotAbsolute)),
            Program::OnPath(name) => missing(self.look_for(name, Places::Path))?,
            Program::Usual(name) => missing(self.look_for(name, Places::PathAndUsual))?,
            Program::OfTheSystem(name) => missing(find_in(name, None, Places::OfTheSystem))?,
        };
        let mut command = Command::new(file);
        command.args(&self.words);
        // `command` names each variable that the program gets: sys_unix.rs reads the list from it
        command.env_clear();
        match &self.around {
            Around::Bare => {
                // without it Windows does not find the libraries for random numbers and for the network
                #[cfg(windows)]
                {
                    command.env("SystemRoot", windows_folder());
                }
            }
            Around::Ours { without } => {
                command.envs(std::env::vars_os());
                without.iter().for_each(|name| {
                    command.env_remove(name);
                });
            }
        }
        command.envs(self.variables.iter());
        if let Some(folder) = &self.folder {
            command.current_dir(folder);
        }
        Ok((command, name))
    }
}

/// The folder of Windows itself, `C:\Windows`. Only an administrator writes there, so a program that starts in it finds no file of a stranger.
#[must_use]
pub fn windows_folder() -> PathBuf {
    std::env::var_os("SystemRoot").map(PathBuf::from).filter(|folder| folder.is_absolute()).unwrap_or_else(|| PathBuf::from("C:\\Windows"))
}

/// What came of a run.
#[derive(Debug)]
pub struct Ran {
    pub end: End,
    pub out: Printed,
    pub err: Printed,
}

impl Ran {
    /// Whether it ended by itself with the code 0.
    #[must_use]
    pub fn went_well(&self) -> bool {
        self.end == End::Code(0)
    }
}

/// How it ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Code(i32),
    /// Another process, or the system, ended it with this signal (Unix).
    Signal(i32),
    /// We ended it: it ran longer than this.
    OverTime(Duration),
    /// We ended it: it printed nothing for this long.
    Quiet(Duration),
    /// An output was over its cap ([`OverCap::Ends`]). We ended it, unless it was quicker.
    TooMuch,
    /// We ended it, because the caller said so.
    Stopped,
    /// The system does not say.
    NotKnown(io::ErrorKind),
}

impl End {
    fn of(status: std::process::ExitStatus) -> End {
        #[cfg(unix)]
        if let Some(signal) = std::os::unix::process::ExitStatusExt::signal(&status) {
            return End::Signal(signal);
        }
        status.code().map_or(End::NotKnown(io::ErrorKind::Other), End::Code)
    }
}

impl fmt::Display for End {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            End::Code(code) => write!(f, "ended with the code {code}"),
            End::Signal(signal) => write!(f, "was ended by the signal {signal}"),
            End::OverTime(limit) => write!(f, "did not end within {limit:?} and was stopped"),
            End::Quiet(limit) => write!(f, "printed nothing for {limit:?} and was stopped"),
            End::TooMuch => f.write_str("printed more than is read"),
            End::Stopped => f.write_str("was stopped"),
            End::NotKnown(error) => write!(f, "ended, and the system does not say how ({error})"),
        }
    }
}

/// What it printed. The first 64 KiB of an output are collected in one place that does not move, so a caller who asked for a secret can wipe `bytes`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Printed {
    pub bytes: Vec<u8>,
    pub rest: Rest,
}

/// What [`Printed::bytes`] does not hold.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Rest {
    /// It is all there.
    #[default]
    Complete,
    /// So many bytes were over the cap.
    Dropped(u64),
    /// A process that it left behind still has the output open; more may come that nobody reads. So many bytes were over the cap.
    StillOpen { dropped: u64 },
    /// The output could not be read to its end.
    Broken(io::ErrorKind),
}

impl Printed {
    /// Whether bytes were over the cap.
    pub(crate) fn is_cut(&self) -> bool {
        match self.rest {
            Rest::Complete | Rest::Broken(_) => false,
            Rest::Dropped(count) | Rest::StillOpen { dropped: count } => count > 0,
        }
    }

    /// As text. Bytes that are no UTF-8 become `U+FFFD`.
    #[must_use]
    pub fn text(&self) -> Cow<'_, str> {
        String::from_utf8_lossy(&self.bytes)
    }

    /// The bytes, when all of them are there. For output that is only right as a whole, for example JSON.
    ///
    /// # Errors
    ///
    /// Why it is not whole.
    pub fn whole(&self) -> Result<&[u8], Rest> {
        match self.rest {
            Rest::Complete => Ok(&self.bytes),
            rest => Err(rest),
        }
    }
}

/// It did not start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotStarted {
    pub program: String,
    pub why: Why,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    NoSuchProgram,
    /// macOS has only the placeholder of this program, which opens a window that asks to install Apple's command line tools.
    NeedsDeveloperTools,
    /// The program is there. Its first line (`#!`) names another one that is missing, or the loader that it needs is.
    NoInterpreter,
    /// The folder that it shall run in is missing.
    NoFolder,
    NotAllowed,
    /// It is built for another processor or another system. On Unix also a script without a first line like `#!/bin/sh`.
    OtherMachine,
    /// Its file is still being written, for longer than a second.
    Busy,
    /// [`Program::File`] with a path that is not absolute.
    NotAbsolute,
    /// This thread draws the window, which would stand still until the program ends. Only a run of at most half a second is allowed there
    /// ([`window_thread::MOST`]).
    OnTheWindowThread,
    /// A variable for it has a name or a value that the system cannot hold.
    Variable(NotSet),
    /// The system could not put it into a group or job of its own, so its children could not be ended.
    NoGroup(io::ErrorKind),
    Other(io::ErrorKind),
}

impl fmt::Display for NotStarted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let NotStarted { program, why } = self;
        match why {
            Why::NoSuchProgram => write!(f, "{program} is not on this machine"),
            Why::NeedsDeveloperTools => write!(f, "{program} comes with Apple's command line tools, and they are not installed"),
            Why::NoInterpreter => write!(f, "{program} is there, and the program that has to run it is not"),
            Why::NoFolder => write!(f, "{program} did not start: the folder for it does not exist"),
            Why::NotAllowed => write!(f, "{program} did not start: this user may not run it"),
            Why::OtherMachine if cfg!(windows) => write!(f, "{program} is made for another processor or system"),
            Why::OtherMachine => write!(f, "{program} is made for another processor or system, or it is a script without a first line like #!/bin/sh"),
            Why::Busy => write!(f, "{program} did not start: its file is still being written"),
            Why::NotAbsolute => write!(f, "{program} is not a full path"),
            Why::OnTheWindowThread => write!(f, "{program} was not started: the window would stand still"),
            Why::Variable(NotSet::BadName) => write!(f, "{program} was not started: a variable for it has a name that is not allowed"),
            Why::Variable(NotSet::BadValue) => write!(f, "{program} was not started: a variable for it holds a zero byte"),
            Why::Variable(NotSet::OthersCouldRead) => write!(f, "{program} was not started: other programs could read the secret in a variable for it"),
            Why::NoGroup(error) => write!(f, "{program} did not start: the system gives it no group of its own ({error})"),
            Why::Other(error) => write!(f, "{program} did not start: {error}"),
        }
    }
}

impl std::error::Error for NotStarted {}

/// `NotFound` stands for a missing program only, not for a missing folder.
impl From<NotStarted> for io::Error {
    fn from(not: NotStarted) -> io::Error {
        let kind = match not.why {
            Why::NoSuchProgram | Why::NeedsDeveloperTools => io::ErrorKind::NotFound,
            Why::NoFolder => io::ErrorKind::NotADirectory,
            Why::NotAllowed => io::ErrorKind::PermissionDenied,
            Why::Busy => io::ErrorKind::ExecutableFileBusy,
            Why::NotAbsolute | Why::Variable(_) => io::ErrorKind::InvalidInput,
            Why::NoGroup(kind) | Why::Other(kind) => kind,
            Why::NoInterpreter | Why::OtherMachine | Why::OnTheWindowThread => io::ErrorKind::Other,
        };
        io::Error::new(kind, not)
    }
}
