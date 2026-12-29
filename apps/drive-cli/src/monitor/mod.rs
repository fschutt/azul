//! `azdrive monitor`: the third thing the one program does. It keeps a small history of this
//! server, so that the Workspace app can draw graphs of the time it was closed.
//!
//! ```text
//! azdrive monitor sample      [--state D] [--spool D] [--mail] [--unit NAME]...
//! azdrive monitor dump        [--state D] [--since SECONDS]
//! azdrive monitor check       [--state D]
//! azdrive monitor print-unit | print-timer
//! ```
//!
//! `sample` is what the timer runs once a minute. It runs the same script the app runs over SSH
//! (`azlin_metrics::host::script`), reads the names in the spool folder, and appends one record to
//! the ring file (`<state>/metrics.azm`). `dump` prints what is newer than a time, as lines the app
//! reads. `check` says whether the timer is alive. Nothing here is secret and nothing is encrypted:
//! the file holds numbers and the names of services. The file is made for its own user (mode 0600),
//! and the app reads it over SSH with `dump`.
//!
//! Output is `KEY=value` lines on stdout, like the other two sides. Exit codes: 0 done, 1 failed
//! (the file cannot be written), 2 the file is of a newer version or the timer is not alive,
//! 64 usage.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use azlin_metrics::{
    dump::dump,
    host::{self, Options},
    journal::{read_file, Journal},
    Limits, Refusal, Retention,
};
use azlin_run_program::{self as run, Cap, End, Env, Input, Program, Run, Time, Zeroizing, SYSTEM};

use crate::time::{Clock, SystemClock};

pub mod spool;
pub mod units;

/// The folder of the ring file.
pub static STATE_DIR: &str = "/var/lib/azlin/monitor";
/// The folder of the spool of the mail to the drive.
pub static SPOOL_DIR: &str = "/var/lib/azlin/spool";
/// The name of the ring file in the state folder.
pub static FILE_NAME: &str = "metrics.azm";
/// The most bytes of what the script prints that are read.
pub const SCRIPT_OUTPUT_MAX: usize = 1024 * 1024;
/// How long it may take, for example `df` on a drive that does not answer. Less than [`STALE_AFTER`], so that the failure is seen.
pub const SCRIPT_LIMIT: Duration = Duration::from_secs(5 * 60);
/// The most `--unit` names (the names go into a script).
pub const UNITS_MAX: usize = 16;
/// A look older than this is "the timer is not alive" (seconds).
pub const STALE_AFTER: u64 = 10 * 60;

const USAGE: &str = "usage: azdrive monitor sample|dump|check|print-unit|print-timer [--state D] [--spool D] [--mail] [--unit NAME] [--since SECONDS]";

/// Runs the script of the look at the machine and returns what it printed.
pub trait Runner {
    /// # Errors
    ///
    /// A code that says why the script could not run.
    fn run(&self, script: &str) -> Result<String, String>;
}

/// The real thing: `/bin/sh -s` with the script on its standard input.
#[derive(Clone, Copy, Debug, Default)]
pub struct ShellRunner;

impl Runner for ShellRunner {
    fn run(&self, script: &str) -> Result<String, String> {
        let run = Run::new(Program::file("/bin/sh"), ["-s"], Env::ours(&[SYSTEM]), Time::AtMost(SCRIPT_LIMIT))
            .input(Input::Bytes(Zeroizing::new(script.as_bytes().to_vec())))
            .out(run::Output::Kept(Cap::first(SCRIPT_OUTPUT_MAX)))
            .err(run::Output::Dropped);
        let ran = run.run().map_err(|not| format!("spawn-{}", std::io::Error::from(not).kind()))?;
        match ran.end {
            // the script prints what it could find out, also when its last question had no answer
            End::Code(_) => Ok(ran.out.text().into_owned()),
            End::OverTime(_) => Err("no-end".to_string()),
            End::Signal(_) | End::Quiet(_) | End::TooMuch | End::Stopped | End::NotKnown(_) => Err("ended-early".to_string()),
        }
    }
}

/// What a command is given.
pub struct Parts {
    pub clock: Box<dyn Clock>,
    pub runner: Box<dyn Runner>,
}

impl Parts {
    /// The real clock and the real shell.
    #[must_use]
    pub fn system() -> Parts {
        Parts { clock: Box::new(SystemClock), runner: Box::new(ShellRunner) }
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
    /// The machine is a mail server: its mail ports are looked at.
    pub mail: bool,
    /// The services whose state is read.
    pub units: Vec<String>,
    pub since: Option<u64>,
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
            "--mail" => flags.mail = true,
            "--unit" => {
                let unit = value("--unit")?;
                if flags.units.len() >= UNITS_MAX {
                    return Err(format!("at most {UNITS_MAX} units"));
                }
                if host::plain_units(&[unit.as_str()]).is_empty() {
                    return Err(format!("{unit} is not the name of a unit"));
                }
                flags.units.push(unit);
            }
            "--since" => {
                let text = value("--since")?;
                flags.since = Some(text.parse().map_err(|_| format!("--since needs a number of seconds, not {text}"))?);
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
pub fn execute(command: &Command, parts: &Parts) -> Output {
    match command {
        Command::Sample(flags) => sample(flags, parts),
        Command::Dump(flags) => dump_command(flags, parts.clock.now()),
        Command::Check(flags) => check(flags, parts.clock.now()),
        Command::PrintUnit => out(0, units::SERVICE.to_string()),
        Command::PrintTimer => out(0, units::TIMER.to_string()),
    }
}

/// One look: the script, the spool folder, one record in the file, and a snapshot when one is due.
fn sample(flags: &Flags, parts: &Parts) -> Output {
    let now = parts.clock.now();
    let limits = Limits::default();
    let (mut journal, notes) = match Journal::open(&flags.file(), &limits, Retention::default()) {
        Ok(opened) => opened,
        Err(refusal @ Refusal::FileNewer(_)) => return failed(2, &refusal),
        Err(refusal) => return failed(1, &refusal),
    };
    let units: Vec<&str> = flags.units.iter().map(String::as_str).collect();
    let mut text = String::new();
    let mut problems: Vec<String> = Vec::new();
    let mut samples = match parts.runner.run(&host::script(&units)) {
        Ok(printed) => host::parse(&printed, &Options { mail: flags.mail }, &limits),
        Err(code) => {
            problems.push(format!("AZ-ERROR=script-{code}\n"));
            Vec::new()
        }
    };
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
    out(0, dump(&store, flags.since.unwrap_or(0), now).text)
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
    let newest = store.high();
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
