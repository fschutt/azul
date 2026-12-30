//! `azdrive monitor`: the third thing the one program does. It keeps a small history of this
//! server, so that the Workspace app can draw graphs of the time it was closed.
//!
//! ```text
//! azdrive monitor sample      [--state D] [--spool D] [--mail] [--unit NAME]...
//! azdrive monitor dump        [--state D] [--since SECONDS] [--bytes N]
//! azdrive monitor check       [--state D]
//! azdrive monitor print-unit | print-timer
//! ```
//!
//! `sample` is what the timer runs once a minute. It looks at the machine as `azlin-root` does when the app asks
//! (`azlin_metrics::host::look`), reads the names in the spool folder, and appends one record to
//! the ring file (`<state>/metrics.azm`). `dump` prints what is newer than a time, as lines the app
//! reads, and stops after `--bytes`. `check` says whether the timer is alive. Nothing here is secret and nothing is encrypted:
//! the file holds numbers and the names of services. The file is made for its own user (mode 0600),
//! and `azlin-root` reads it with `dump` as that user.
//!
//! Output is `KEY=value` lines on stdout, like the other two sides. Exit codes: 0 done, 1 failed
//! (the file cannot be written), 2 the file is of a newer version or the timer is not alive,
//! 64 usage.

use std::{
    fs,
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
    time::Duration,
};

use azlin_metrics::{
    dump::page,
    host::{look, Ended, Got, Machine, Paper, Question, Role, UnitName, UNITS_MAX},
    journal::{read_file, Journal},
    Limits, Refusal, Retention,
};
use azlin_run_program::{self as run, Cap, End, Env, Program, Run, Time, SYSTEM};

use crate::time::{Clock, SystemClock};

pub mod spool;

pub use azlin_metrics::units;

/// The folder of the ring file.
pub static STATE_DIR: &str = "/var/lib/azlin/monitor";
/// The folder of the spool of the mail to the drive.
pub static SPOOL_DIR: &str = "/var/lib/azlin/spool";
/// The name of the ring file in the state folder.
pub static FILE_NAME: &str = "metrics.azm";
/// The most bytes of a file of `/proc`, and of what a program prints, that are read.
pub const ANSWER_MAX: usize = 1024 * 1024;
/// How long one program may take: a `df` on a network drive that is gone never ends, and the rest of the look is still wanted. The service that
/// runs the look ends it after a minute (`TimeoutStartSec`).
const ASK_WITHIN: Duration = Duration::from_secs(10);
/// A look older than this is "the timer is not alive" (seconds).
pub const STALE_AFTER: u64 = 10 * 60;

const USAGE: &str = "usage: azdrive monitor sample|dump|check|print-unit|print-timer [--state D] [--spool D] [--mail] [--unit NAME] [--since SECONDS] [--bytes N]";

/// This machine: its files, and its programs from the `PATH` of the service.
#[derive(Clone, Copy, Debug, Default)]
pub struct ThisMachine;

fn text_of(bytes: &[u8]) -> String {
    String::from_utf8_lossy(&bytes[..bytes.len().min(ANSWER_MAX)]).into_owned()
}

fn missing(why: &std::io::Error) -> Got {
    if why.kind() == ErrorKind::NotFound { Got::NotThere } else { Got::NotKnown }
}

impl Machine for ThisMachine {
    fn read(&mut self, paper: Paper) -> Got {
        let mut bytes = Vec::new();
        match fs::File::open(paper.path()).and_then(|file| file.take(ANSWER_MAX as u64).read_to_end(&mut bytes)) {
            Ok(_) => Got::Text(text_of(&bytes)),
            Err(why) => missing(&why),
        }
    }

    fn ask(&mut self, question: &Question) -> Got {
        let (program, args) = question.command();
        let ran = Run::new(Program::on_path(program), args, Env::ours(&[SYSTEM]), Time::AtMost(ASK_WITHIN))
            .plain_words()
            .out(run::Output::Kept(Cap::first(ANSWER_MAX)))
            .err(run::Output::Dropped)
            .run();
        match ran {
            Ok(ran) => match ran.end {
                End::Code(0) => Got::printed(ran.out.text().into_owned(), Ended::Well),
                End::Code(_) => Got::printed(ran.out.text().into_owned(), Ended::WithError),
                End::Signal(_) | End::OverTime(_) | End::Quiet(_) | End::TooMuch | End::Stopped | End::NotKnown(_) => Got::NotKnown,
            },
            Err(why) => missing(&std::io::Error::from(why)),
        }
    }

    fn wait(&mut self) {
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// What a command is given.
pub struct Parts {
    pub clock: Box<dyn Clock>,
    pub machine: Box<dyn Machine>,
}

impl Parts {
    /// The real clock and this machine.
    #[must_use]
    pub fn system() -> Parts {
        Parts { clock: Box::new(SystemClock), machine: Box::new(ThisMachine) }
    }
}

/// What a command gives back.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Output {
    pub stdout: String,
    pub stderr: String,
    pub code: i32,
}

/// The flags.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Flags {
    pub state: Option<PathBuf>,
    pub spool: Option<PathBuf>,
    /// The machine is a mail server (`--mail`): its mail ports are looked at.
    pub role: Role,
    /// The services whose state is read.
    pub units: Vec<UnitName>,
    pub since: Option<u64>,
    /// The most bytes of the lines of a dump.
    pub bytes: Option<usize>,
}

impl Flags {
    fn state_dir(&self) -> PathBuf {
        self.state.clone().unwrap_or_else(|| PathBuf::from(STATE_DIR))
    }

    fn file(&self) -> PathBuf {
        self.state_dir().join(FILE_NAME)
    }

    fn spool_dir(&self) -> PathBuf {
        self.spool.clone().unwrap_or_else(|| PathBuf::from(SPOOL_DIR))
    }
}

/// A command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Sample(Flags),
    Dump(Flags),
    Check(Flags),
    PrintUnit,
    PrintTimer,
}

/// Reads the arguments (without the program name and without `monitor`).
///
/// # Errors
///
/// A sentence that names the mistake, for stderr (exit 64).
pub fn parse(args: &[String]) -> Result<Command, String> {
    let Some(name) = args.first() else { return Err(USAGE.to_string()) };
    let mut flags = Flags::default();
    let mut rest = args.iter().skip(1);
    while let Some(arg) = rest.next() {
        let mut value = |what: &str| -> Result<String, String> { rest.next().cloned().ok_or_else(|| format!("{what} needs a value")) };
        match arg.as_str() {
            "--state" => flags.state = Some(PathBuf::from(value("--state")?)),
            "--spool" => flags.spool = Some(PathBuf::from(value("--spool")?)),
            "--mail" => flags.role = Role::Mail,
            "--unit" => {
                let unit = value("--unit")?;
                if flags.units.len() >= UNITS_MAX {
                    return Err(format!("at most {UNITS_MAX} units"));
                }
                flags.units.push(UnitName::new(&unit).map_err(|_| format!("{unit} is not the name of a unit"))?);
            }
            "--since" => {
                let text = value("--since")?;
                flags.since = Some(text.parse().map_err(|_| format!("--since needs a number of seconds, not {text}"))?);
            }
            "--bytes" => {
                let text = value("--bytes")?;
                flags.bytes = Some(text.parse().map_err(|_| format!("--bytes needs a number of bytes, not {text}"))?);
            }
            other => return Err(format!("unknown argument {other}")),
        }
    }
    match name.as_str() {
        "sample" => Ok(Command::Sample(flags)),
        "dump" => Ok(Command::Dump(flags)),
        "check" => Ok(Command::Check(flags)),
        "print-unit" => Ok(Command::PrintUnit),
        "print-timer" => Ok(Command::PrintTimer),
        other => Err(format!("unknown command {other}. {USAGE}")),
    }
}

fn out(code: i32, stdout: String) -> Output {
    Output { stdout, stderr: String::new(), code }
}

fn failed(code: i32, refusal: &Refusal) -> Output {
    out(code, format!("AZ-ERROR={}\n", refusal.code()))
}

/// Runs a command.
#[must_use]
pub fn execute(command: &Command, parts: &mut Parts) -> Output {
    match command {
        Command::Sample(flags) => sample(flags, parts),
        Command::Dump(flags) => dump_command(flags, parts.clock.now()),
        Command::Check(flags) => check(flags, parts.clock.now()),
        Command::PrintUnit => out(0, units::SERVICE.to_string()),
        Command::PrintTimer => out(0, units::TIMER.to_string()),
    }
}

/// One look: the machine, the spool folder, one record in the file, and a snapshot when one is due.
fn sample(flags: &Flags, parts: &mut Parts) -> Output {
    let now = parts.clock.now();
    let limits = Limits::default();
    let (mut journal, notes) = match Journal::open(&flags.file(), &limits, Retention::default()) {
        Ok(opened) => opened,
        Err(refusal @ Refusal::FileNewer(_)) => return failed(2, &refusal),
        Err(refusal) => return failed(1, &refusal),
    };
    let mut text = String::new();
    let mut problems: Vec<String> = Vec::new();
    let mut samples = look(&mut *parts.machine, flags.role, &flags.units, &limits);
    samples.extend(spool::samples(&flags.spool_dir(), now, &limits));
    let refused = journal.record(now, &samples);
    let mut code = 0;
    if refused.iter().any(|r| matches!(r, Refusal::Io(_))) {
        code = 1;
    }
    if journal.compaction_due(now) {
        if let Err(refusal) = journal.compact(now) {
            problems.push(format!("AZ-ERROR={}\n", refusal.code()));
            code = 1;
        }
    }
    text.push_str(&format!("SAMPLES={}\nREFUSED={}\n", samples.len(), refused.len()));
    for note in notes.iter().chain(refused.iter()) {
        text.push_str(&format!("AZ-NOTE={}\n", note.code()));
    }
    for problem in problems {
        text.push_str(&problem);
    }
    out(code, text)
}

fn dump_command(flags: &Flags, now: u64) -> Output {
    let (store, _) = match read_file(&flags.file(), &Limits::default(), Retention::default()) {
        Ok(read) => read,
        Err(refusal @ Refusal::FileNewer(_)) => return failed(2, &refusal),
        Err(refusal) => return failed(1, &refusal),
    };
    out(0, page(&store, flags.since.unwrap_or(0), now, flags.bytes.unwrap_or(usize::MAX)).text)
}

/// Whether the timer is alive: the newest look is not older than [`STALE_AFTER`].
fn check(flags: &Flags, now: u64) -> Output {
    let path = flags.file();
    let (store, notes) = match read_file(&path, &Limits::default(), Retention::default()) {
        Ok(read) => read,
        Err(refusal @ Refusal::FileNewer(_)) => return failed(2, &refusal),
        Err(refusal) => return failed(1, &refusal),
    };
    let size = std::fs::metadata(&path).map_or(0, |m| m.len());
    let newest = store.newest(now);
    let state = if store.is_empty() {
        "none"
    } else if now.saturating_sub(newest) > STALE_AFTER {
        "stale"
    } else {
        "ok"
    };
    let mut text = format!("STATE={state}\nSERIES={}\nSIZE={size}\nRING=1\n", store.len());
    if newest > 0 {
        text.push_str(&format!("NEWEST={newest}\nAGE={}\n", now.saturating_sub(newest)));
    }
    for note in &notes {
        text.push_str(&format!("AZ-NOTE={}\n", note.code()));
    }
    out(if state == "ok" { 0 } else { 2 }, text)
}

/// The path of the ring file in a state folder.
#[must_use]
pub fn file_in(dir: &Path) -> PathBuf {
    dir.join(FILE_NAME)
}

/// The usage line of the monitor commands.
#[must_use]
pub fn usage() -> &'static str {
    USAGE
}
