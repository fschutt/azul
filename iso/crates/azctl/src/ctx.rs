//! The run context: where one run of azctl writes, what it reads, which variables it sees, and
//! whether it was asked to stop.
//!
//! The CLI hands its run the process's own stdio ([`Io::stdio`]). The AzCtl GUI runs many
//! commands at once in its own process, one per job thread, and hands each its own writers
//! ([`Io::new`]), so two jobs never mix their output and a job never touches what the process
//! shares. Everything a command would otherwise take from the process lives here instead:
//!
//! - output: `say!`, `outln!`, `errln!` and the documents of `ctl::out` write to the run's sinks;
//! - input: a line a command reads (a passphrase on stdin, `init`'s answers) comes from the run's
//!   stdin, and a run without one reads an empty stream, as a closed stdin does;
//! - variables: [`set_var`] changes the run's own copy, never the process's; [`var`] reads that
//!   copy first; a child started through [`command`] gets it in its environment, unless it is a
//!   secret or another variable that azctl alone reads;
//! - the children that are azctl again (the dev stack's servers, the scheduled jobs, the CLI
//!   suites) start through [`self_command`]: the CLI is its own executable, the GUI its own
//!   executable with `--cli`;
//! - cancel: [`Io::cancel`] stops a command that only reads at its next await
//!   ([`block_on_value`]); a command that changes something is never dropped, it ends itself at
//!   its next [`checkpoint`] with the record of what it did, and the run's exit code is
//!   [`CANCELLED`] all the same; the loops that wait for minutes look at the flag between rounds
//!   ([`sleep`]); a program the command started (`ssh`, `scp`, `git`: `ctl::tools`) is still ended
//!   when the run is stopped, so the step it ran may be cut in the middle;
//! - the HTTP client and the `--json` state of `ctl::out` are per run.
//!
//! The context is a thread-local, set on the thread that calls [`crate::run`] and on every thread
//! of the run's tokio runtime (`on_thread_start`), so a task spawned anywhere in the run finds
//! it. Code that runs outside any run (a unit test calling a function directly) gets the
//! process's default context: the process's stdio, and variables written to the process
//! environment as before.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

/// The exit code of a run that was cancelled (128 + SIGINT, as a shell reports an interrupted
/// command). A cancelled run of a command that only reads prints no document; one that changed
/// something ended itself at a checkpoint and printed its error document first.
pub const CANCELLED: i32 = 130;

/// How often a cancel flag is looked at while a run waits.
pub const CANCEL_POLL: Duration = Duration::from_millis(50);

/// How long a cancelled or finished run's runtime may take to stop its blocking work before the
/// run returns without it.
pub const SHUTDOWN: Duration = Duration::from_secs(2);

/// What a command does, for what stopping it may do to it: the column of the command table
/// (`ctl::command_spec`, one row per command and per typed call) that the driver
/// ([`block_on_value`]) reads. Only a [`Effect::Read`] is dropped at an await when its run is
/// stopped; every other effect finishes the step it is in and ends itself at its next
/// [`checkpoint`] (REVIEW28 RF31; OPS-CMD-2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    /// Reads (and probes, and notifies); nothing an operator manages changes.
    Read,
    /// Changes this computer only: its files, its configuration, its keychain, the local stack.
    Local,
    /// Changes the environment: the control database, the nodes, a provider, the shared secrets.
    Change,
    /// Deletes, wipes or overwrites something that does not come back.
    Destructive,
    /// Spends money, books it, or changes what customers pay.
    Money,
}

impl Effect {
    /// Whether the command changes something outside this computer.
    #[must_use]
    pub const fn changes(self) -> bool {
        matches!(self, Effect::Change | Effect::Destructive | Effect::Money)
    }

    /// Whether a stopped run of this effect may be dropped at its next await: a read only. Any
    /// other run holds something half done (a lease, a drained node, a made file) that only the
    /// command knows how to put down.
    #[must_use]
    pub const fn droppable(self) -> bool {
        matches!(self, Effect::Read)
    }
}

/// What one run of azctl is handed: its writers, its input, its cancel flag.
pub struct Io {
    /// Where the command's document and a person's text go (the CLI: the process's stdout).
    pub stdout: Box<dyn Write + Send>,
    /// Where progress, warnings and text errors go (the CLI: the process's stderr). Under
    /// `--json` this is the only place a person's text goes.
    pub stderr: Box<dyn Write + Send>,
    /// The input a command reads lines from (a passphrase with `--passphrase-stdin`). `None`
    /// reads as an empty stream.
    pub stdin: Option<Box<dyn BufRead + Send>>,
    /// Set from outside to stop the run. A command that only reads stops at its next await and
    /// the run returns [`CANCELLED`]; a command that changes something goes on to its next
    /// [`checkpoint`], ends there with the record of what it did ([`Cancelled`]) and releases
    /// what it holds (the driver, [`block_on_value`]); the run returns [`CANCELLED`] too, with
    /// that record on stderr (as an error document under `--json`).
    pub cancel: Arc<AtomicBool>,
    /// Whether a person at a terminal answers questions. Without one, a command that would ask
    /// (a hidden passphrase, `init`'s prompts) fails with what to pass instead.
    pub terminal: bool,
    /// Whether this run is the only one in its process (the CLI). The server roles (`token`,
    /// `dev-lb`, `proxy`, `acme-mock`, `pay-sandbox`) install a process-wide logger and run until
    /// the process ends, so they refuse to run inside another program's process.
    pub owns_process: bool,
    /// How the run starts azctl again as a child process.
    pub self_command: SelfCommand,
    /// Variables the run sees on top of the process's environment (a test's config dir).
    pub vars: Vec<(OsString, OsString)>,
    /// Variables of the process's environment the run does not see, though the process has them
    /// (a test of what a run does where one is not set; one the run sets itself shows again).
    pub hidden: Vec<OsString>,
    /// The local environment's settings a GUI keeps: the whole truth for the dev commands of
    /// the run (the process's variables do not reach them). None: the CLI, whose variables are
    /// its settings.
    pub local: Option<crate::localcfg::LocalConfig>,
    /// The key store the run reads its secrets from. None: this computer's keychain, whose
    /// unlocked signing keys every run of the process shares.
    #[cfg(feature = "host")]
    pub keyring: Option<Arc<crate::ctl::keychain::Keyring>>,
}

impl Io {
    /// The process's own stdin, stdout and stderr, a terminal when stdin is one: the CLI.
    #[must_use]
    pub fn stdio() -> Io {
        use std::io::IsTerminal;
        Io {
            stdout: Box::new(std::io::stdout()),
            stderr: Box::new(std::io::stderr()),
            stdin: Some(Box::new(std::io::BufReader::new(std::io::stdin()))),
            cancel: Arc::new(AtomicBool::new(false)),
            terminal: std::io::stdin().is_terminal(),
            owns_process: true,
            self_command: SelfCommand::current_exe(),
            vars: Vec::new(),
            hidden: Vec::new(),
            local: None,
            #[cfg(feature = "host")]
            keyring: None,
        }
    }

    /// A run inside another program: its writers, no stdin, no terminal, its own cancel flag,
    /// and this executable as azctl until [`Io::with_self_command`] says otherwise.
    #[must_use]
    pub fn new(stdout: impl Write + Send + 'static, stderr: impl Write + Send + 'static) -> Io {
        Io {
            stdout: Box::new(stdout),
            stderr: Box::new(stderr),
            stdin: None,
            cancel: Arc::new(AtomicBool::new(false)),
            terminal: false,
            owns_process: false,
            self_command: SelfCommand::current_exe(),
            vars: Vec::new(),
            hidden: Vec::new(),
            local: None,
            #[cfg(feature = "host")]
            keyring: None,
        }
    }

    /// The input the run reads its lines from.
    #[must_use]
    pub fn with_stdin(mut self, stdin: impl BufRead + Send + 'static) -> Io {
        self.stdin = Some(Box::new(stdin));
        self
    }

    /// The flag that cancels the run (the caller keeps a clone and sets it).
    #[must_use]
    pub fn with_cancel(mut self, cancel: Arc<AtomicBool>) -> Io {
        self.cancel = cancel;
        self
    }

    /// How the run starts azctl again as a child.
    #[must_use]
    pub fn with_self_command(mut self, command: SelfCommand) -> Io {
        self.self_command = command;
        self
    }

    /// A variable the run sees instead of the process's.
    #[must_use]
    pub fn with_var(mut self, name: impl Into<OsString>, value: impl Into<OsString>) -> Io {
        self.vars.push((name.into(), value.into()));
        self
    }

    /// A variable of the process the run does not see: [`var`] says it is not set and a child of
    /// the run does not get it (the run's own [`Io::with_var`] of the name still shows).
    #[must_use]
    pub fn without_var(mut self, name: impl Into<OsString>) -> Io {
        self.hidden.push(name.into());
        self
    }

    /// The local environment's settings the run works with ([`Io::local`]).
    #[must_use]
    pub fn with_local(mut self, settings: crate::localcfg::LocalConfig) -> Io {
        self.local = Some(settings);
        self
    }

    /// The key store the run reads its secrets from ([`Io::keyring`]).
    #[cfg(feature = "host")]
    #[must_use]
    pub fn with_keyring(mut self, keyring: Arc<crate::ctl::keychain::Keyring>) -> Io {
        self.keyring = Some(keyring);
        self
    }
}

/// The program and leading arguments that run azctl as a child process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelfCommand {
    /// The executable: azctl itself, or a program that links it (AzCtl).
    pub program: PathBuf,
    /// The arguments before azctl's own (`--cli` for AzCtl; none for azctl).
    pub prefix: Vec<String>,
}

impl SelfCommand {
    /// This executable, as azctl.
    #[must_use]
    pub fn current_exe() -> SelfCommand {
        SelfCommand {
            program: std::env::current_exe().unwrap_or_else(|_| PathBuf::from("azctl")),
            prefix: Vec::new(),
        }
    }

    /// The words a command line starts with: the program, then the prefix.
    #[must_use]
    pub fn words(&self) -> Vec<String> {
        let mut w = vec![self.program.display().to_string()];
        w.extend(self.prefix.iter().cloned());
        w
    }
}

/// One run's state, shared by the threads that work for it.
pub(crate) struct Run {
    /// [`Io::stdout`]; locked per write, so the lines of two threads of a run never interleave.
    out: Mutex<Box<dyn Write + Send>>,
    /// [`Io::stderr`], locked the same way.
    err: Mutex<Box<dyn Write + Send>>,
    /// [`Io::stdin`]; `None` reads as an empty stream.
    stdin: Mutex<Option<Box<dyn BufRead + Send>>>,
    /// [`Io::cancel`]; also set when nobody reads stdout any more.
    cancel: Arc<AtomicBool>,
    /// [`Io::terminal`]: whether a hidden passphrase or an editor may use the terminal.
    terminal: bool,
    /// [`Io::owns_process`]: whether the server roles may run.
    owns_process: bool,
    /// [`Io::self_command`]: how children that are azctl again start.
    self_command: SelfCommand,
    /// The variables this run set or was handed, on top of the process's environment.
    vars: Mutex<BTreeMap<OsString, OsString>>,
    /// [`Io::hidden`]: the process's variables this run does not see.
    hidden: BTreeSet<OsString>,
    /// [`Io::local`]: the settings the dev commands take (`ctl::localrun`).
    local: Option<Arc<crate::localcfg::LocalConfig>>,
    /// [`Io::keyring`].
    #[cfg(feature = "host")]
    keyring: Option<Arc<crate::ctl::keychain::Keyring>>,
    /// The process's default context: variables go to the process environment, as they did
    /// before runs had their own (unit tests read them back with `std::env`).
    process_default: bool,
    /// `--json` is on (`ctl::out`).
    pub(crate) json: AtomicBool,
    /// A document went to stdout (`ctl::main` prints `{"exit": code}` for a run that printed none).
    pub(crate) emitted: AtomicBool,
    /// A command finished but not whole (`Action::degraded`): the run exits 1 with its document.
    pub(crate) degraded: AtomicBool,
    /// The command path and the environment of the run, for the documents' envelope.
    pub(crate) envelope: Mutex<(Option<String>, Option<String>)>,
    /// The environment whose live gate this run passed (`ctl::command_spec`): an arm that still
    /// guards itself does not ask a second time.
    pub(crate) admitted: Mutex<Option<String>>,
    /// What the run does, as far as the driver knows it ([`declare_effect`]): a run that is not a
    /// read is not dropped when it is cancelled.
    effect: Mutex<Effect>,
    /// The run's HTTP client (`ctl::http`): a client keeps its connections on the runtime that
    /// opened them, so one per run, never shared with a run whose runtime has ended.
    pub(crate) http: OnceLock<reqwest::Client>,
}

impl Run {
    fn from_io(io: Io) -> Run {
        Run {
            out: Mutex::new(io.stdout),
            err: Mutex::new(io.stderr),
            stdin: Mutex::new(io.stdin),
            cancel: io.cancel,
            terminal: io.terminal,
            owns_process: io.owns_process,
            self_command: io.self_command,
            vars: Mutex::new(io.vars.into_iter().collect()),
            hidden: io.hidden.into_iter().collect(),
            local: io.local.map(Arc::new),
            #[cfg(feature = "host")]
            keyring: io.keyring,
            process_default: false,
            json: AtomicBool::new(false),
            emitted: AtomicBool::new(false),
            degraded: AtomicBool::new(false),
            envelope: Mutex::new((None, None)),
            admitted: Mutex::new(None),
            effect: Mutex::new(Effect::Read),
            http: OnceLock::new(),
        }
    }

    /// Whether the run may be dropped at an await once it is cancelled. A lock that cannot be read
    /// says no: nothing is dropped on a guess.
    fn droppable(&self) -> bool {
        self.effect.lock().is_ok_and(|e| e.droppable())
    }

    /// The run does `effect` ([`declare_effect`]): never loosened once it is not a read.
    fn declare(&self, effect: Effect) {
        if let Ok(mut e) = self.effect.lock() {
            if e.droppable() {
                *e = effect;
            }
        }
    }
}

thread_local! {
    /// The run this thread works for.
    static CURRENT: RefCell<Option<Arc<Run>>> = const { RefCell::new(None) };
}

/// The context of code that runs outside any run (a unit test calling a function directly).
fn process_default() -> Arc<Run> {
    static DEFAULT: OnceLock<Arc<Run>> = OnceLock::new();
    DEFAULT
        .get_or_init(|| {
            #[allow(unused_mut)]
            let mut io = Io::stdio();
            // the test harness captures what a test prints only through `print!`
            #[cfg(test)]
            {
                io.stdout = Box::new(TestCapture { stderr: false });
                io.stderr = Box::new(TestCapture { stderr: true });
            }
            let mut run = Run::from_io(io);
            run.process_default = true;
            Arc::new(run)
        })
        .clone()
}

/// A unit test's output through `print!` / `eprint!`, which the test harness captures per test.
#[cfg(test)]
struct TestCapture {
    stderr: bool,
}

#[cfg(test)]
impl Write for TestCapture {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let text = String::from_utf8_lossy(buf);
        if self.stderr {
            eprint!("{text}");
        } else {
            print!("{text}");
        }
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The run this thread works for, else the process's default.
pub(crate) fn current() -> Arc<Run> {
    CURRENT
        .try_with(|c| c.borrow().clone())
        .ok()
        .flatten()
        .unwrap_or_else(process_default)
}

/// The run this thread works for, if any (a thread started by hand carries it over with
/// [`enter`]).
#[cfg_attr(not(feature = "local"), allow(dead_code))]
pub(crate) fn current_run() -> Option<Arc<Run>> {
    CURRENT.try_with(|c| c.borrow().clone()).ok().flatten()
}

fn set_thread(run: Option<Arc<Run>>) -> Option<Arc<Run>> {
    CURRENT.try_with(|c| c.replace(run)).ok().flatten()
}

/// This thread works for `run` until the guard goes.
pub(crate) struct Entered {
    before: Option<Arc<Run>>,
}

/// Makes `run` this thread's context (`None`: the process default) until the guard is dropped.
pub(crate) fn enter(run: Option<Arc<Run>>) -> Entered {
    Entered {
        before: set_thread(run),
    }
}

impl Drop for Entered {
    fn drop(&mut self) {
        set_thread(self.before.take());
    }
}

/// Builds the context of one run from `io` and makes it this thread's until the guard goes.
pub(crate) fn begin(io: Io) -> (Arc<Run>, Entered) {
    let run = Arc::new(Run::from_io(io));
    let entered = enter(Some(run.clone()));
    (run, entered)
}

// ---- output ------------------------------------------------------------------------------------

/// `text` into `sink`. Nobody reading stdout any more (`azctl logs --follow | head`) cancels the
/// run, so a follow ends instead of writing into the void; a stderr that is gone only loses the
/// text.
///
/// The text holds what servers and providers answered, so a control character in it is written as
/// its number ([`azlin_proto::scrub::visible_lines`]): a server cannot clear the line that says
/// what it did.
fn write_to(run: &Run, sink: &Mutex<Box<dyn Write + Send>>, text: &str, stdout: bool) {
    let text = azlin_proto::scrub::visible_lines(text);
    let Ok(mut w) = sink.lock() else { return };
    let written = w.write_all(text.as_bytes()).and_then(|()| w.flush());
    if let Err(e) = written {
        if stdout && e.kind() == std::io::ErrorKind::BrokenPipe {
            run.cancel.store(true, Ordering::Relaxed);
        }
    }
}

/// `text` on the run's stdout, without a newline added.
pub fn out_str(text: &str) {
    let run = current();
    write_to(&run, &run.out, text, true);
}

/// `line` and a newline on the run's stdout.
pub fn out_line(line: &str) {
    out_str(&format!("{line}\n"));
}

/// `text` on the run's stderr, without a newline added.
pub fn err_str(text: &str) {
    let run = current();
    write_to(&run, &run.err, text, false);
}

/// `line` and a newline on the run's stderr.
pub fn err_line(line: &str) {
    err_str(&format!("{line}\n"));
}

// ---- input -------------------------------------------------------------------------------------

/// One line of the run's stdin into `line` (with its newline), as `BufRead::read_line`: the bytes
/// read, 0 at the end of the input or for a run without one.
pub fn read_line(line: &mut String) -> std::io::Result<usize> {
    let run = current();
    let mut stdin = run
        .stdin
        .lock()
        .map_err(|_| std::io::Error::other("stdin: a reader panicked"))?;
    match stdin.as_mut() {
        Some(r) => r.read_line(line),
        None => Ok(0),
    }
}

/// `f` with the run's stdin (an empty reader for a run without one).
pub fn with_stdin<T>(f: impl FnOnce(&mut dyn BufRead) -> T) -> T {
    let run = current();
    let mut guard = match run.stdin.lock() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    };
    match guard.as_mut() {
        Some(r) => f(r.as_mut()),
        None => f(&mut std::io::empty()),
    }
}

/// The local settings this run was handed, if any (a GUI's run).
pub fn local() -> Option<Arc<crate::localcfg::LocalConfig>> {
    current().local.clone()
}

/// The key store this run was handed, if any (a test's).
#[cfg(feature = "host")]
pub(crate) fn keyring() -> Option<Arc<crate::ctl::keychain::Keyring>> {
    current().keyring.clone()
}

/// Whether a person at a terminal answers this run's questions.
pub fn terminal() -> bool {
    current().terminal
}

/// Whether this run is the only one in its process (the CLI).
pub fn owns_process() -> bool {
    current().owns_process
}

// ---- variables ---------------------------------------------------------------------------------

/// The variable `name` as this run sees it: its own value, else the process's unless the run
/// does not see that one ([`Io::without_var`]).
pub fn var_os(name: impl AsRef<OsStr>) -> Option<OsString> {
    let name = name.as_ref();
    let run = current();
    if let Some(v) = run.vars.lock().ok().and_then(|m| m.get(name).cloned()) {
        return Some(v);
    }
    if run.hidden.contains(name) {
        return None;
    }
    std::env::var_os(name)
}

/// [`var_os`] as text, with `std::env::var`'s errors.
pub fn var(name: impl AsRef<OsStr>) -> Result<String, std::env::VarError> {
    match var_os(name) {
        Some(v) => v.into_string().map_err(std::env::VarError::NotUnicode),
        None => Err(std::env::VarError::NotPresent),
    }
}

/// Sets `name` for this run and the children it starts through [`command`] (not a secret, which
/// stays in the run); the process's
/// environment stays as it was (outside a run it is the process's, as before).
pub fn set_var(name: impl AsRef<OsStr>, value: impl AsRef<OsStr>) {
    let run = current();
    if run.process_default {
        std::env::set_var(name, value);
        return;
    }
    // A statement, not the block's tail: the lock guard must drop before `run` does.
    if let Ok(mut m) = run.vars.lock() {
        m.insert(name.as_ref().to_os_string(), value.as_ref().to_os_string());
    };
}

/// The variables this run set or was handed, its secrets too.
pub fn vars() -> Vec<(OsString, OsString)> {
    current()
        .vars
        .lock()
        .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
        .unwrap_or_default()
}

// ---- children ----------------------------------------------------------------------------------

/// A child process of this run that is not azctl: `program` with the run's variables in its
/// environment, without those azctl alone reads ([`Reader::AzctlAlone`]). A window hands a run a
/// new server's IPMI password in `AZLIN_IPMI_PASSWORD`; the `ssh-keygen`, `git` or `cargo` the run
/// starts must not find it in its environment, where every program of the same user can read it.
/// The variables of the process are left out the same way. A child that needs one of them is
/// handed it by name, with `.env(..)` at the call.
pub fn command(program: impl AsRef<OsStr>) -> std::process::Command {
    child(program, process_names(), Reader::is_any_program)
}

/// Who a variable is for, as far as the children of a run are concerned.
#[cfg_attr(
    not(feature = "host"),
    allow(
        dead_code,
        reason = "without the host commands no run has a secret of its own to keep from its children"
    )
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reader {
    /// Any program may see it (`PATH`, `AZLIN_TOKEN_URL`).
    Anyone,
    /// It points azctl itself elsewhere, and may carry an address with a password in it (the
    /// webhook of an alert channel); no other program reads it.
    AzctlAlone,
    /// A secret handed to one run.
    AzctlsSecret,
    /// The passphrase of the file key store: azctl started again opens the same file with it.
    AzctlsKeyStore,
}

impl Reader {
    /// Whether a program that is not azctl gets it.
    fn is_any_program(self) -> bool {
        match self {
            Reader::Anyone => true,
            Reader::AzctlAlone | Reader::AzctlsSecret | Reader::AzctlsKeyStore => false,
        }
    }

    /// Whether azctl started again gets it.
    fn is_azctl_again(self) -> bool {
        match self {
            Reader::Anyone | Reader::AzctlAlone | Reader::AzctlsKeyStore => true,
            Reader::AzctlsSecret => false,
        }
    }
}

/// The names of the variables a child would inherit from this process.
fn process_names() -> impl Iterator<Item = OsString> {
    std::env::vars_os().map(|(name, _)| name)
}

/// The variable whose value opens the file key store.
const KEY_STORE_PASSPHRASE: &str = "AZLIN_KEYCHAIN_PASSPHRASE";

/// Who reads the variable `name`, by azctl's list of its variables (`ctl::env::VARS`).
#[cfg(feature = "host")]
fn reader_of(name: &OsStr) -> Reader {
    use crate::ctl::env::{describe, Class};
    let name = name.to_string_lossy();
    // Windows does not tell `azlin_x` from `AZLIN_X`
    let name = if cfg!(windows) {
        name.to_ascii_uppercase()
    } else {
        name.into_owned()
    };
    if name == KEY_STORE_PASSPHRASE {
        return Reader::AzctlsKeyStore;
    }
    match describe(&name).map(|v| v.class) {
        Some(Class::Secret) => Reader::AzctlsSecret,
        Some(Class::Redirect) => Reader::AzctlAlone,
        Some(Class::Config | Class::Location | Class::TestOnly) | None => Reader::Anyone,
    }
}

/// A build without the commands knows none of their variables.
#[cfg(not(feature = "host"))]
fn reader_of(name: &OsStr) -> Reader {
    if name == KEY_STORE_PASSPHRASE {
        Reader::AzctlsKeyStore
    } else {
        Reader::Anyone
    }
}

/// `program` with the variables of the process, whose names are `inherited`, and of the run, as
/// far as `gets` says yes to them.
fn child(
    program: impl AsRef<OsStr>,
    inherited: impl Iterator<Item = OsString>,
    gets: fn(Reader) -> bool,
) -> std::process::Command {
    let mut c = std::process::Command::new(program);
    for name in &current().hidden {
        c.env_remove(name);
    }
    for name in inherited.filter(|name| !gets(reader_of(name))) {
        c.env_remove(name);
    }
    c.envs(vars().into_iter().filter(|(name, _)| gets(reader_of(name))));
    if let Some(path) = path_with_homebrew() {
        c.env("PATH", path);
    }
    c
}

/// The run's PATH with the Homebrew folders it lacks after it: AzCtl started from Finder has
/// /usr/bin:/bin only, and the programs a child looks for (QEMU, sqld, Node.js) are usually there.
#[cfg(unix)]
fn path_with_homebrew() -> Option<OsString> {
    let current = var_os("PATH").unwrap_or_default();
    let mut dirs: Vec<PathBuf> = std::env::split_paths(&current)
        .filter(|p| !p.as_os_str().is_empty())
        .collect();
    for b in crate::localcfg::HOMEBREW_BINS {
        let b = PathBuf::from(b);
        if !dirs.contains(&b) {
            dirs.push(b);
        }
    }
    std::env::join_paths(dirs).ok()
}

#[cfg(not(unix))]
fn path_with_homebrew() -> Option<OsString> {
    None
}

/// [`command`] for tokio.
pub fn async_command(program: impl AsRef<OsStr>) -> tokio::process::Command {
    tokio::process::Command::from(command(program))
}

/// azctl again, as a child of this run: the program and prefix of [`Io::self_command`], ready
/// for azctl's own arguments. It sees the settings of the run and opens the same key store, but
/// no secret handed to this run: a server of the local stack runs for hours and would keep it.
pub fn self_command() -> std::process::Command {
    let sc = current().self_command.clone();
    let mut c = child(&sc.program, process_names(), Reader::is_azctl_again);
    c.args(&sc.prefix);
    c
}

/// [`self_command`] for tokio.
pub fn async_self_command() -> tokio::process::Command {
    tokio::process::Command::from(self_command())
}

/// How this run starts azctl again (its program and prefix).
pub fn self_program() -> SelfCommand {
    current().self_command.clone()
}

/// `f` on a new thread that works for this run, as `std::thread::Builder::spawn` (the
/// simulation's seeds).
#[cfg_attr(not(feature = "dev"), allow(dead_code))]
pub fn spawn_thread<T: Send + 'static>(
    builder: std::thread::Builder,
    f: impl FnOnce() -> T + Send + 'static,
) -> std::io::Result<std::thread::JoinHandle<T>> {
    let run = current_run();
    builder.spawn(move || {
        let _entered = enter(run);
        f()
    })
}

// ---- cancel and the runtime --------------------------------------------------------------------

/// Whether the run was asked to stop.
pub fn cancelled() -> bool {
    current().cancel.load(Ordering::Relaxed)
}

/// The error of a [`checkpoint`]: the run was asked to stop and the command stopped itself. A
/// typed error, so the typed calls report the stop as a stop ([`CANCELLED`], `api::CANCELLED_KIND`)
/// together with what the command did before it, and nobody sorts it by its text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cancelled;

impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("cancelled")
    }
}

impl std::error::Error for Cancelled {}

/// A place where a command may give up: an error once the run was asked to stop, none before.
/// The driver ([`block_on_value`]) never drops a command that changes something at an await (a
/// change in the middle of an external step must not suffer it); such a command asks here before
/// each step (`fleet::flash` before every copy and before the script, `wait_ssh` at each try),
/// stops at a boundary it can describe, and never starts a step it was told not to (REVIEW28
/// RF31). The error is [`Cancelled`].
///
/// # Errors
/// The run was cancelled.
pub fn checkpoint() -> anyhow::Result<()> {
    if cancelled() {
        return Err(anyhow::Error::new(Cancelled));
    }
    Ok(())
}

/// Tells the driver what the run does, once the run knows it (the CLI: after it parsed its
/// command and found its row in the command table; a typed call passes its row's effect to
/// [`block_on_value`]). A run that is not a read stays one that is not dropped: this never turns a
/// run back into a read.
pub(crate) fn declare_effect(effect: Effect) {
    current().declare(effect);
}

/// Waits `d`, or less when the run is cancelled meanwhile: `true` when it was.
pub async fn sleep(d: Duration) -> bool {
    let deadline = tokio::time::Instant::now() + d;
    loop {
        if cancelled() {
            return true;
        }
        let now = tokio::time::Instant::now();
        if now >= deadline {
            return false;
        }
        tokio::time::sleep((deadline - now).min(CANCEL_POLL)).await;
    }
}

/// [`sleep`] for code that is not async (a program's wait loop): waits `d`, or less when the run
/// is cancelled meanwhile; `true` when it was.
pub fn sleep_blocking(d: Duration) -> bool {
    let deadline = std::time::Instant::now() + d;
    loop {
        if cancelled() {
            return true;
        }
        let now = std::time::Instant::now();
        if now >= deadline {
            return false;
        }
        std::thread::sleep((deadline - now).min(CANCEL_POLL));
    }
}

/// A multi-thread runtime whose threads work for `run`.
fn runtime(run: &Arc<Run>) -> std::io::Result<tokio::runtime::Runtime> {
    let started = run.clone();
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .on_thread_start(move || {
            set_thread(Some(started.clone()));
        })
        .on_thread_stop(|| {
            set_thread(None);
        })
        .build()
}

/// How a run's future ended when it did not answer.
pub(crate) enum Halt {
    /// The run's cancel flag stopped it.
    Cancelled,
    /// Its error.
    Failed(anyhow::Error),
}

/// Runs `f` to its end on a runtime of its own ([`drive`] inside it). A run of `effect`
/// [`Effect::Read`] that is cancelled is dropped at its next await: its answer, or why there is
/// none. Every other effect is never dropped: the command finishes the step it is in and ends
/// itself at its next [`checkpoint`], with the error [`Cancelled`] and the record of what it did,
/// and the caller finds the lease released and the record written (OPS-CMD-2).
///
/// "Finishes the step it is in" is true of what the command itself does, not of a program it
/// started: `ctl::tools::run` ends a child process (SIGTERM, then kill) as soon as the run is
/// stopped, so an `scp` of the disk image or the provisioning script on a rescue system is cut
/// where it is, and the command says so in the record of what it did (`Progress::maybe`,
/// X-DELTA-STRUCT-KIT-5). No signal handler is installed: the CLI stops at ctrl-c because the
/// process does, a program that links azctl stops a run with its cancel flag.
pub(crate) fn block_on_value<T, F>(effect: Effect, f: F) -> Result<T, Halt>
where
    F: std::future::Future<Output = anyhow::Result<T>>,
{
    let run = current();
    let rt = runtime(&run).map_err(|e| Halt::Failed(anyhow::anyhow!("tokio runtime: {e}")))?;
    let result = rt.block_on(drive(effect, f));
    // blocking work that does not stop (a read that never returns) is left behind, not waited for
    rt.shutdown_timeout(SHUTDOWN);
    result
}

/// The driver itself, for the runtime [`block_on_value`] builds (and for a test that already has
/// one): `f` as a run of `effect`. The run's cancel flag is looked at every [`CANCEL_POLL`]; once it
/// is set and the run may be dropped (a read, [`Effect::droppable`]), `f` is dropped at its next
/// await and the answer is [`Halt::Cancelled`]. A run of any other effect is never dropped: it is
/// polled to its end, and a flag set meanwhile reaches it only through its own [`checkpoint`]s.
pub(crate) async fn drive<T, F>(effect: Effect, f: F) -> Result<T, Halt>
where
    F: std::future::Future<Output = anyhow::Result<T>>,
{
    let run = current();
    run.declare(effect);
    let watch = async move {
        // the flag is looked at every poll, the effect with it: a run that declared a change
        // after it started (the CLI, once it knows its command) is not dropped from then on
        while !(run.cancel.load(Ordering::Relaxed) && run.droppable()) {
            tokio::time::sleep(CANCEL_POLL).await;
        }
    };
    tokio::select! {
        biased;
        () = watch => Err(Halt::Cancelled),
        r = f => r.map_err(Halt::Failed),
    }
}

/// Whether `e` is the stop of a run that ended itself at a [`checkpoint`] (its chain holds
/// [`Cancelled`], whatever context the command put around it).
#[must_use]
pub fn was_cancelled(e: &anyhow::Error) -> bool {
    e.chain().any(|c| c.is::<Cancelled>())
}

/// The exit code of a run that ended with the error `e`: [`CANCELLED`] when the command ended
/// itself at a [`checkpoint`] because the run was stopped, 1 for any other error (X-DELTA-STRUCT-KIT-4:
/// a stop that reached a checkpoint exited 1, and the window read an exit of 1 as "the command ended
/// by itself" and wrote "the stop came too late" under a run that ended because of the stop). Usage
/// errors, which exit 2, are the CLI's own (`ctl::main`).
#[must_use]
pub(crate) fn exit_of(e: &anyhow::Error) -> i32 {
    if was_cancelled(e) {
        CANCELLED
    } else {
        1
    }
}

/// [`block_on_value`] of a command: its exit code, [`CANCELLED`], or its error on the run's stderr
/// (1; [`CANCELLED`] when the error is the stop of a checkpoint, [`exit_of`]), through the
/// scrubber's secret rules as every error azctl shows (ARCH27 RF10). The CLI's command declares its
/// effect once it has found its row ([`declare_effect`]); until it does, and for the server roles
/// that have no row, the run is a read.
pub(crate) fn block_on<F>(f: F) -> i32
where
    F: std::future::Future<Output = anyhow::Result<i32>>,
{
    match block_on_value(Effect::Read, f) {
        Ok(code) => code,
        Err(Halt::Cancelled) => CANCELLED,
        Err(Halt::Failed(e)) => {
            err_line(&format!(
                "error: {}",
                azlin_proto::scrub::scrub_secrets(&format!("{e:#}"))
            ));
            exit_of(&e)
        }
    }
}

#[cfg(test)]
#[path = "ctx_tests.rs"]
mod tests;
