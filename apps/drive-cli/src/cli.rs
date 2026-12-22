//! The commands of `azdrive sync` and what they print. The program hands the arguments after `sync`
//! to [`parse`], then calls [`execute`] or [`run_forever`], so tests run the same code against a
//! stand-in for the storage.
//!
//! Output is `KEY=value` lines on stdout; the Workspace app maps the codes to its own words.
//! Exit codes: 0 done, 1 failed while running, 2 a file is missing or refused, 64 usage, 75 the
//! storage did not answer.

use std::{path::PathBuf, time::Duration};

use serde_json::Value;

use crate::{
    check::check,
    link::LINK_VERSION,
    status::{self, Status},
    time::{Clock, SystemClock},
    units,
    upload::{Opener, PassReport, Paths, S3Opener, Uploader},
};


/// What a command is given.
pub struct Parts {
    pub clock: Box<dyn Clock>,
    pub opener: Box<dyn Opener>,
}

impl Parts {
    /// The real clock and the real bucket client.
    #[must_use]
    pub fn system() -> Parts {
        Parts {
            clock: Box::new(SystemClock),
            opener: Box::new(S3Opener::default()),
        }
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
    pub link: Option<PathBuf>,
    pub spool: Option<PathBuf>,
    pub state: Option<PathBuf>,
    pub online: bool,
    pub json: bool,
    /// `check` only: the file of a key that is tried in place of the one the link names.
    pub key: Option<PathBuf>,
}

impl Flags {
    #[must_use]
    pub fn paths(&self) -> Paths {
        let standard = Paths::standard();
        Paths {
            link: self.link.clone().unwrap_or(standard.link),
            spool: self.spool.clone().unwrap_or(standard.spool),
            state: self.state.clone().unwrap_or(standard.state),
        }
    }
}

/// A command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Run(Flags),
    Once(Flags),
    Check(Flags),
    Status(Flags),
    PrintUnit,
}

const USAGE: &str = "usage: azdrive sync run|once|check|status|print-unit [--link F] [--spool D] [--state D] [--online] [--json] [--key F]";

/// Reads the arguments (without the program name).
///
/// # Errors
///
/// A sentence that names the mistake, for stderr (exit 64).
pub fn parse(args: &[String]) -> Result<Command, String> {
    let Some(name) = args.first() else {
        return Err(USAGE.to_string());
    };
    let mut flags = Flags::default();
    let mut rest = args.iter().skip(1);
    while let Some(arg) = rest.next() {
        let mut value = |what: &str| -> Result<String, String> {
            rest.next()
                .cloned()
                .ok_or_else(|| format!("{what} needs a value"))
        };
        match arg.as_str() {
            "--link" => flags.link = Some(PathBuf::from(value("--link")?)),
            "--spool" => flags.spool = Some(PathBuf::from(value("--spool")?)),
            "--state" => flags.state = Some(PathBuf::from(value("--state")?)),
            "--online" => flags.online = true,
            "--json" => flags.json = true,
            "--key" if name == "check" => flags.key = Some(PathBuf::from(value("--key")?)),
            other => return Err(format!("unknown argument {other}")),
        }
    }
    match name.as_str() {
        "run" => Ok(Command::Run(flags)),
        "once" => Ok(Command::Once(flags)),
        "check" => Ok(Command::Check(flags)),
        "status" => Ok(Command::Status(flags)),
        "print-unit" => Ok(Command::PrintUnit),
        other => Err(format!("unknown command {other}. {USAGE}")),
    }
}

/// The line of `azdrive version` that belongs to the sync side: the version of the drive link file.
#[must_use]
pub fn version_lines() -> String {
    format!("LINK={LINK_VERSION}\n")
}

fn out(code: i32, stdout: String) -> Output {
    Output {
        stdout,
        stderr: String::new(),
        code,
    }
}

fn yes(flag: bool) -> &'static str {
    if flag {
        "yes"
    } else {
        "no"
    }
}

/// The exit code of a pass.
#[must_use]
pub fn exit_of(report: &PassReport) -> i32 {
    if report.waiting.is_some() {
        2
    } else if report.errors.is_empty() {
        0
    } else if report.down && report.errors.iter().all(|e| e == "storage-down") {
        75
    } else {
        1
    }
}

fn pass_text(report: &PassReport) -> String {
    let mut text = format!(
        "UPLOADED={}\nACKED={}\nFAILED={}\n",
        report.uploaded, report.acked, report.failed
    );
    if let Some(code) = &report.waiting {
        text.push_str(&format!("AZ-WAITING={code}\n"));
    }
    for code in &report.errors {
        text.push_str(&format!("AZ-ERROR={code}\n"));
    }
    text
}

/// Runs a command that ends.
#[must_use]
pub fn execute(command: &Command, parts: Parts) -> Output {
    match command {
        Command::Run(flags) | Command::Once(flags) => {
            let mut uploader = Uploader::new(flags.paths(), parts.clock, parts.opener);
            let report = uploader.pass();
            out(exit_of(&report), pass_text(&report))
        }
        Command::Check(flags) => {
            let report = check(
                &flags.paths(),
                flags.key.as_deref(),
                parts.clock.now(),
                flags.online.then_some(parts.opener.as_ref()),
            );
            out(report.exit_code(), report.text())
        }
        Command::Status(flags) => status_output(flags),
        Command::PrintUnit => out(0, units::SYNC.to_string()),
    }
}

fn status_output(flags: &Flags) -> Output {
    let paths = flags.paths();
    let sync = status::read(&paths.state);
    if flags.json {
        let value = sync
            .as_ref()
            .and_then(|s| serde_json::to_value(s).ok())
            .unwrap_or(Value::Null);
        return out(0, format!("{value}\n"));
    }
    let Some(status) = sync else {
        return out(0, "STATE=none\n".to_string());
    };
    out(0, status_lines(&status))
}

fn status_lines(status: &Status) -> String {
    let mut text = String::new();
    let mut line = |key: &str, value: String| text.push_str(&format!("{key}={value}\n"));
    line("STATE", status.state.clone());
    if let Some(waiting) = &status.waiting {
        line("WAITING", waiting.clone());
    }
    line("UPDATED", status.updated.to_string());
    line("STARTED", status.started.to_string());
    line("PID", status.pid.to_string());
    line("DRIVE", status.drive.clone());
    line("PENDING_FILES", status.pending_files.to_string());
    line("PENDING_BYTES", status.pending_bytes.to_string());
    if let Some(age) = status.oldest_pending_age {
        line("OLDEST_PENDING_AGE", age.to_string());
    }
    line("UPLOADED", status.uploaded.to_string());
    line("ACKED", status.acked.to_string());
    line("FAILED_FILES", status.failed_files.to_string());
    if let Some(at) = status.unreachable_since {
        line("UNREACHABLE_SINCE", at.to_string());
    }
    if let Some(at) = status.credentials_expire {
        line("CREDENTIALS_EXPIRE", at.to_string());
    }
    if let Some(code) = &status.last_error {
        line("LAST_ERROR", code.clone());
    }
    line(
        "ONLINE",
        yes(status.unreachable_since.is_none() && status.waiting.is_none()).to_string(),
    );
    text
}

/// `run`: passes for ever. Prints a line to stderr when the set of problems changes.
#[must_use]
pub fn run_forever(flags: &Flags, parts: Parts) -> i32 {
    let mut uploader = Uploader::new(flags.paths(), parts.clock, parts.opener);
    let mut last: Vec<String> = Vec::new();
    uploader.run(&mut |report, poll| {
        let mut now: Vec<String> = report.errors.clone();
        if let Some(code) = &report.waiting {
            now.push(format!("waiting:{code}"));
        }
        now.sort();
        now.dedup();
        if now != last {
            if now.is_empty() {
                eprintln!("azdrive sync: all well");
            }
            for code in &now {
                eprintln!("azdrive sync: problem {code}");
            }
            last = now;
        }
        std::thread::sleep(Duration::from_secs(poll));
        true
    });
    0
}
