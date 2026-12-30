//! The commands of `azdrive deliver` and what they print. The program (`azdrive`, crate
//! `azlin-drive-cli`) hands the arguments after `deliver` to [`parse`], then calls [`execute`] or
//! [`run_forever`], so tests run the same code with a stand-in for Stalwart.
//!
//! Output is `KEY=value` lines on stdout. A word for a person is never printed: the Workspace app
//! maps the codes (`AZ-ERROR=<code>`) to its own words. Exit codes: 0 done, 1 failed while running,
//! 2 a file is missing or refused, 64 usage, 75 Stalwart did not answer.

use std::{
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

use azlin_drop::{Entropy, OsEntropy};
use azlin_regbase::new_key_suite;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::{json, Value};

use crate::{
    check::check,
    disk,
    engine::{lock_state, Engine, PassReport, Paths},
    jmap::{HttpConnect, JmapConnect},
    journal, letter,
    proof::{NoPapers, Papers},
    restore,
    rules::{mailbox_id, RULES_VERSION},
    status::{self, Status},
    time::{Clock, SystemClock},
    units,
};

/// The most lines `journal --all` prints.
pub const MAX_JOURNAL_LINES: usize = 1_000_000;
/// The lines `journal` prints without `--tail`.
pub const DEFAULT_TAIL: usize = 50;

/// What a command is given.
pub struct Parts {
    pub clock: Box<dyn Clock>,
    pub connect: Box<dyn JmapConnect>,
    pub entropy: Box<dyn Entropy>,
    /// The check of what the servers of the storage have signed.
    pub papers: Box<dyn Papers>,
}

impl Parts {
    /// The real clock, the real HTTP client, the operating system's random source. There is no check of the receipts in this
    /// version, so mails are copied and none is deleted.
    #[must_use]
    pub fn system() -> Parts {
        Parts {
            clock: Box::new(SystemClock),
            connect: Box::new(HttpConnect),
            entropy: Box::new(OsEntropy),
            papers: Box::new(NoPapers),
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
    pub rules: Option<PathBuf>,
    pub drop_file: Option<PathBuf>,
    pub spool: Option<PathBuf>,
    pub state: Option<PathBuf>,
    pub online: bool,
    pub json: bool,
    pub all: bool,
    pub tail: Option<usize>,
    pub mailbox: Option<String>,
}

impl Flags {
    #[must_use]
    pub fn paths(&self) -> Paths {
        let standard = Paths::standard();
        Paths {
            rules: self.rules.clone().unwrap_or(standard.rules),
            drop_file: self.drop_file.clone().unwrap_or(standard.drop_file),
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
    Journal(Flags),
    Backlog(Flags),
    Hold(Flags),
    Release(Flags),
    /// Puts messages of the storage back into a mailbox; they come on the standard input.
    Restore(Flags),
    /// Prints the public key with which this server signs the mails, and makes the key when there is none.
    Key(Flags),
    PrintUnit,
}

const USAGE: &str = "usage: azdrive deliver run|once|check|status|journal|backlog|hold|release|restore|key|print-unit [--rules F] [--drop F] [--spool D] [--state D] [--online] [--json] [--tail N] [--all] [--mailbox ADDRESS]";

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
            "--rules" => flags.rules = Some(PathBuf::from(value("--rules")?)),
            "--drop" => flags.drop_file = Some(PathBuf::from(value("--drop")?)),
            "--spool" => flags.spool = Some(PathBuf::from(value("--spool")?)),
            "--state" => flags.state = Some(PathBuf::from(value("--state")?)),
            "--mailbox" => flags.mailbox = Some(value("--mailbox")?),
            "--tail" => {
                flags.tail = Some(
                    value("--tail")?
                        .parse::<usize>()
                        .map_err(|_| "--tail needs a number".to_string())?,
                )
            }
            "--online" => flags.online = true,
            "--json" => flags.json = true,
            "--all" => flags.all = true,
            other => return Err(format!("unknown argument {other}")),
        }
    }
    match name.as_str() {
        "run" => Ok(Command::Run(flags)),
        "once" => Ok(Command::Once(flags)),
        "check" => Ok(Command::Check(flags)),
        "status" => Ok(Command::Status(flags)),
        "journal" => Ok(Command::Journal(flags)),
        "backlog" => Ok(Command::Backlog(flags)),
        "hold" => Ok(Command::Hold(flags)),
        "release" => Ok(Command::Release(flags)),
        "restore" if flags.mailbox.is_none() => Err("restore needs --mailbox ADDRESS".to_string()),
        "restore" => Ok(Command::Restore(flags)),
        "key" => Ok(Command::Key(flags)),
        "print-unit" => Ok(Command::PrintUnit),
        other => Err(format!("unknown command {other}. {USAGE}")),
    }
}

/// The lines of `azdrive version` that belong to the deliver side: the suite of the keys it seals to, the
/// version of the rule file and of the drop file it reads.
#[must_use]
pub fn version_lines() -> String {
    format!(
        "SUITES={}\nRULES={RULES_VERSION}\nDROP_FILE={}\n",
        new_key_suite().0,
        crate::dropfile::DROP_FILE_VERSION
    )
}

fn out(code: i32, stdout: String) -> Output {
    Output {
        stdout,
        stderr: String::new(),
        code,
    }
}

fn error_line(code: &str) -> String {
    format!("AZ-ERROR={code}\n")
}

fn yes(flag: bool) -> &'static str {
    if flag {
        "yes"
    } else {
        "no"
    }
}

/// The engine for these flags.
///
/// # Errors
///
/// The output to give when the journal cannot be opened.
pub fn engine_for(flags: &Flags, parts: Parts) -> Result<Engine, Output> {
    Engine::new(flags.paths(), parts.clock, parts.connect, parts.entropy, parts.papers).map_err(|why| Output {
        stdout: error_line("state-unusable"),
        stderr: format!("azdrive deliver: the state folder cannot be used: {why}\n"),
        code: 1,
    })
}

/// The exit code of a pass.
#[must_use]
pub fn exit_of(report: &PassReport) -> i32 {
    if report.waiting.is_some() {
        2
    } else if report.errors.is_empty() {
        0
    } else if report.down && report.errors.iter().all(|e| e.starts_with("jmap-down:")) {
        75
    } else {
        1
    }
}

fn pass_text(report: &PassReport) -> String {
    let mut text = format!(
        "NOTICED={}\nSEALED={}\nVERIFIED={}\nDELETED={}\nSKIPPED={}\n",
        report.noticed, report.sealed, report.verified, report.deleted, report.skipped
    );
    if let Some(code) = &report.waiting {
        text.push_str(&format!("AZ-WAITING={code}\n"));
    }
    for code in &report.errors {
        text.push_str(&error_line(code));
    }
    text
}

/// Runs a command that ends.
#[must_use]
pub fn execute(command: &Command, parts: Parts) -> Output {
    match command {
        Command::Run(flags) | Command::Once(flags) => match engine_for(flags, parts) {
            Err(output) => output,
            Ok(mut engine) => {
                let report = engine.pass();
                out(exit_of(&report), pass_text(&report))
            }
        },
        Command::Check(flags) => {
            let paths = flags.paths();
            let free = disk::free_bytes(&paths.spool);
            let report = check(&paths, flags.online.then_some(parts.connect.as_ref()), free);
            out(report.exit_code(), report.text())
        }
        Command::Status(flags) => status_output(flags),
        Command::Journal(flags) => journal_output(flags),
        Command::Backlog(flags) => match engine_for(flags, parts) {
            Err(output) => output,
            Ok(mut engine) => match engine.backlog_counts() {
                Err(code) => out(2, error_line(&code)),
                Ok(rows) => {
                    let wanted = flags.mailbox.as_ref().map(|a| mailbox_id(a));
                    let list: Vec<Value> = rows
                        .iter()
                        .filter(|row| wanted.as_ref().is_none_or(|id| &row.id == id))
                        .map(|row| {
                            json!({
                                "id": row.id, "address": row.address, "inbox": row.inbox, "junk": row.junk, "old": row.old,
                                "backlog": serde_json::to_value(row.backlog).unwrap_or(Value::Null), "error": row.error,
                            })
                        })
                        .collect();
                    out(0, format!("{}\n", json!({ "mailboxes": list })))
                }
            },
        },
        Command::Hold(flags) => hold_output(flags, true),
        Command::Release(flags) => hold_output(flags, false),
        Command::Restore(flags) => {
            restore_output(flags, &parts, &mut std::io::BufReader::new(std::io::stdin()))
        }
        Command::Key(flags) => key_output(flags, parts),
        Command::PrintUnit => out(0, units::DELIVER.to_string()),
    }
}

/// `key`: the app writes this public key into the request that takes the mails in, as its only sender.
fn key_output(flags: &Flags, mut parts: Parts) -> Output {
    match letter::sender(&flags.paths().state, &mut *parts.entropy) {
        Ok(key) => out(0, format!("SENDER={}\n", STANDARD.encode(key.public().to_bytes()))),
        Err(why) => out(1, error_line(why.code())),
    }
}

/// `restore`: what [`restore::run`] did with the frames of `input`.
#[must_use]
pub fn restore_output(flags: &Flags, parts: &Parts, input: &mut dyn std::io::Read) -> Output {
    let address = flags.mailbox.as_deref().unwrap_or_default();
    match restore::run(
        &flags.paths(),
        address,
        parts.clock.as_ref(),
        parts.connect.as_ref(),
        input,
    ) {
        Ok(done) => {
            let mut text = format!(
                "RESTORED={}\nPRESENT={}\nFAILED={}\n",
                done.restored, done.present, done.failed
            );
            for code in &done.errors {
                text.push_str(&error_line(code));
            }
            out(i32::from(done.failed > 0), text)
        }
        Err(code) => {
            let exit = if code.starts_with("jmap-down") || code == "busy" {
                75
            } else {
                2
            };
            out(exit, error_line(&code))
        }
    }
}

fn status_output(flags: &Flags) -> Output {
    let paths = flags.paths();
    let deliver = status::read(&paths.state);
    if flags.json {
        let value = deliver
            .as_ref()
            .and_then(|s| serde_json::to_value(s).ok())
            .unwrap_or(Value::Null);
        return out(0, format!("{value}\n"));
    }
    let Some(status) = deliver else {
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
    if let Some(suite) = status.drop_suite {
        line("DROP_SUITE", suite.to_string());
    }
    if let Some(id) = &status.drop_key_id {
        line("DROP_KEY_ID", id.clone());
    }
    line("SPOOL_FILES", status.spool_files.to_string());
    line("SPOOL_BYTES", status.spool_bytes.to_string());
    line("SPOOL_CAP_BYTES", status.spool_cap_bytes.to_string());
    line("SPOOL_FULL", yes(status.spool_full).to_string());
    line("DISK_LOW", yes(status.disk_low).to_string());
    line("FOREIGN_ACKS", status.foreign_acks.to_string());
    line("JOURNAL_DAMAGED", status.journal_damaged.to_string());
    for note in &status.notes {
        line("NOTE", note.clone());
    }
    if let Some(code) = &status.last_error {
        line("LAST_ERROR", code.clone());
    }
    line("MAILBOXES", status.mailboxes.len().to_string());
    for m in &status.mailboxes {
        let key = |name: &str| format!("MBX.{}.{name}", m.id);
        line(&key("SEEN"), m.counts.seen.to_string());
        line(&key("SEALED"), m.counts.sealed.to_string());
        line(&key("VERIFIED"), m.counts.verified.to_string());
        line(&key("DELETED"), m.counts.deleted.to_string());
        line(&key("KEPT"), m.counts.kept.to_string());
        line(&key("SKIPPED"), m.counts.skipped.to_string());
        line(&key("FAILED"), m.counts.failed.to_string());
        line(&key("JMAP"), m.jmap.clone());
        line(&key("HELD"), yes(m.held).to_string());
        line(
            &key("DELETE_AFTER_SYNC"),
            yes(m.delete_after_sync).to_string(),
        );
        line(&key("DELAY_SECONDS"), m.delay_seconds.to_string());
        line(&key("BACKLOG_DONE"), yes(m.backlog_done).to_string());
        line(&key("BACKLOG_TOTAL"), m.backlog_total.to_string());
        if let Some(at) = m.last_verified_at {
            line(&key("LAST_VERIFIED_AT"), at.to_string());
        }
        if let Some(at) = m.next_delete_at {
            line(&key("NEXT_DELETE_AT"), at.to_string());
        }
        if let Some(age) = m.oldest_unverified_age {
            line(&key("OLDEST_UNVERIFIED_AGE"), age.to_string());
        }
        if let Some(code) = &m.last_error {
            line(&key("LAST_ERROR"), code.clone());
        }
    }
    text
}

fn journal_output(flags: &Flags) -> Output {
    let paths = flags.paths();
    let journal = match journal::Journal::open(&paths.state) {
        Ok(journal) => journal,
        Err(_) => return out(1, error_line("state-unusable")),
    };
    let count = if flags.all {
        MAX_JOURNAL_LINES
    } else {
        flags.tail.unwrap_or(DEFAULT_TAIL)
    };
    match journal.tail(count) {
        Ok(lines) => out(0, lines.iter().map(|l| format!("{l}\n")).collect()),
        Err(_) => out(1, error_line("state-unusable")),
    }
}

/// The flags in the folder `state`. A folder that is not there has none.
fn hold_files(state: &Path) -> io::Result<Vec<PathBuf>> {
    let entries = match fs::read_dir(state) {
        Ok(entries) => entries,
        Err(why) if why.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(why) => return Err(why),
    };
    let mut files = Vec::new();
    for entry in entries {
        let entry = entry?;
        let is_flag = entry.file_name().to_str().is_some_and(|n| {
            n == crate::engine::HOLD_FILE
                || n.starts_with(&format!("{}.", crate::engine::HOLD_FILE))
        });
        if is_flag {
            files.push(entry.path());
        }
    }
    Ok(files)
}

fn remove_flag(flag: &Path) -> io::Result<()> {
    match fs::remove_file(flag) {
        Ok(()) => Ok(()),
        Err(why) if why.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(why) => Err(why),
    }
}

/// The mail is still held, or not held, against what was asked.
fn flag_failed(what: &str, why: &io::Error) -> Output {
    Output {
        stdout: error_line("state-unusable"),
        stderr: format!("azdrive deliver: cannot {what} the flag: {why}\n"),
        code: 1,
    }
}

fn hold_output(flags: &Flags, on: bool) -> Output {
    let paths = flags.paths();
    let id = flags.mailbox.as_ref().map(|a| mailbox_id(a));
    let flag = paths.hold(id.as_deref());
    if on {
        if let Err(why) =
            fs::create_dir_all(&paths.state).and_then(|()| fs::write(&flag, b"held\n"))
        {
            return flag_failed("write", &why);
        }
        return out(0, "HOLD=on\n".to_string());
    }
    let released = if id.is_some() {
        remove_flag(&flag)
    } else {
        hold_files(&paths.state).and_then(|flags| flags.iter().try_for_each(|flag| remove_flag(flag)))
    };
    match released {
        Ok(()) => out(0, "HOLD=off\n".to_string()),
        Err(why) => flag_failed("remove", &why),
    }
}

/// `run`: passes for ever. Prints a line to stderr when the set of problems changes. Returns only
/// when the engine cannot be made.
#[must_use]
pub fn run_forever(flags: &Flags, parts: Parts) -> i32 {
    // one program at a time writes the journal; the lock is held as long as this runs
    let _lock = match lock_state(&flags.paths().state) {
        Ok(lock) => lock,
        Err(code) => {
            eprintln!("azdrive deliver: problem {code}");
            return 1;
        }
    };
    let mut engine = match engine_for(flags, parts) {
        Ok(engine) => engine,
        Err(output) => {
            eprint!("{}", output.stderr);
            return output.code;
        }
    };
    let mut last: Vec<String> = Vec::new();
    engine.run(&mut |report, poll| {
        let mut now: Vec<String> = report.errors.clone();
        if let Some(code) = &report.waiting {
            now.push(format!("waiting:{code}"));
        }
        if now != last {
            if now.is_empty() {
                eprintln!("azdrive deliver: all well");
            }
            for code in &now {
                eprintln!("azdrive deliver: problem {code}");
            }
            last = now;
        }
        std::thread::sleep(Duration::from_secs(poll));
        true
    });
    0
}
