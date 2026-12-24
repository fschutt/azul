//! The log of changes: what was changed on this server, by whom and when. It is `control/changes.jsonl`, a line for each change, in the form of
//! the audit log of the relay ([`crate::relay::audit`]): a line carries the hash of the one before, so a line that was changed or taken out
//! is seen.
//!
//! In it: a version that goes live or waits, the share of the visitors that gets it and its way back, the approval of an admin, who may visit
//! a site (the mode of its sign-in), its deploy keys by their names, the server that runs its app, its mode, its previews, what its browsers are told, a site that is taken away, the settings of the server,
//! the database of a site and its approved statements, and a secret by its name. Never the value of a secret, the text of a statement, a file
//! of a page, or anything about a visitor.
//!
//! Who: the control key or the publisher key whose signature was checked, by the start of its fingerprint; the login that ran the command on
//! the server; azproxy itself for the way back of a version that failed.
//!
//! A line follows its change. A line that cannot be written is said by the command or in the log of the service; the change stays.
//!
//! `azproxy changes` prints the log, and from the owner's computer the logs of every server of a network as one.

use std::{
    io::Write,
    path::{Path, PathBuf},
};

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use azul_crypto::sig::VerifyKeys;
use serde_json::{json, Value};

use crate::{
    args::Parsed,
    cli::{say, Env},
    outcome::{self, Answer, Answers},
    records::{self, Body, PageState, Record},
    relay::audit::{self, AuditEvent, AuditLog, Decision},
    store::{valid_site_name, Store},
};

/// The file, in the folder `control` of the proxy.
pub static FILE: &str = "changes.jsonl";
/// The size of one file, and how many are kept: room for some thirty thousand changes.
const MAX_BYTES: u64 = 2 * 1024 * 1024;
const MAX_FILES: usize = 8;
/// The changes that are shown when nobody says how many, and the most.
const LIMIT: usize = 200;
const MOST: usize = 5_000;
/// The most bytes of an answer over ssh: over that the oldest changes of it are left out.
const MOST_JSON: usize = 900 * 1024;
/// The digits of a key that are shown.
const KEY_DIGITS: usize = 16;

/// What was changed, as the log names it.
pub mod what {
    /// A version is live, or waits for a share.
    pub static VERSION: &str = "version";
    pub static WAITING: &str = "version-waits";
    /// The share of the visitors that gets a version, and the way back of one that failed.
    pub static SHARE: &str = "share";
    pub static WENT_BACK: &str = "went-back";
    /// Whether a new version is live at once (`auto`) or waits (`staged`).
    pub static MODE: &str = "mode";
    /// The owner paused the site (`on`), or let it go on (`off`).
    pub static PAUSE: &str = "pause";
    pub static PREVIEW: &str = "preview";
    pub static PINNED: &str = "pinned";
    /// What the browsers that keep a site are told: `on`, `reload` or `off`.
    pub static BROWSERS: &str = "browsers";
    /// Who may visit a site: the mode of its sign-in.
    pub static ACCESS: &str = "access";
    /// The server that runs the app of a site.
    pub static RUNS_ON: &str = "runs-on";
    /// The build of a site that an admin approved; `off` for a site that needs no approval any more.
    pub static APPROVAL: &str = "approval";
    /// A preview that a deploy key made, by the number of the version.
    pub static KEY_PREVIEW: &str = "key-preview";
    /// The keys that put versions on a site without a login ([`crate::deploykey`]).
    pub static DEPLOY_KEYS: &str = "deploy-keys";
    pub static REMOVED: &str = "removed";
    /// The settings of the server, the key of its owner, the list of the servers of its network.
    pub static SETTINGS: &str = "settings";
    pub static OWNER_KEY: &str = "owner-key";
    pub static CONTROL_LINK: &str = "control-link";
    pub static NETWORK: &str = "network";
    /// The database of a site.
    pub static DATABASE: &str = "database";
    pub static NO_DATABASE: &str = "no-database";
    pub static DATABASE_SETTINGS: &str = "database-settings";
    pub static STATEMENTS: &str = "statements";
    pub static STATEMENT_ON: &str = "statement-on";
    pub static STATEMENT_OFF: &str = "statement-off";
    pub static SECRET: &str = "secret";
    /// The mail server of a site; `off` for one that was taken away.
    pub static MAIL: &str = "mail";
    /// The one-off setup of a site (`setup`), or a new password for its admin (`password`).
    pub static SETUP: &str = "setup";
}

/// A change that was made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Change<'a> {
    pub who: &'a str,
    /// A word of [`what`].
    pub what: &'a str,
    /// The site; empty for the server itself.
    pub site: &'a str,
    /// What of it: the number of a version, the name of a secret, the id of a statement.
    pub name: &'a str,
    pub more: &'a str,
}

/// A line of the log.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    pub seq: u64,
    /// Seconds since 1970.
    pub at: u64,
    pub who: String,
    pub what: String,
    pub site: String,
    pub name: String,
    pub more: String,
    pub hash: String,
}

/// The log of one server, the newest change first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Log {
    pub server: String,
    /// Where the chain does not hold; `None` for a log that is whole.
    pub broken: Option<String>,
    pub entries: Vec<Entry>,
}

fn file_of(root: &Path) -> PathBuf {
    root.join("control").join(FILE)
}

fn failed(why: String) -> Failure {
    Failure::new(exit::IO, "changes", why)
}

/// Writes a line for a change on the server with the state folder `root`. Several programs write the log (the service, a push, a command), so
/// each opens it, writes and closes it under a lock.
///
/// # Errors
///
/// An IO failure (74): the change is made and is not in the log.
pub fn note(root: &Path, now: u64, change: &Change<'_>) -> Result<(), Failure> {
    // As the user the folder belongs to, and no other: what root makes there the service cannot write, and a link that the user of the proxy
    // put there would lead root to a file of its choice.
    crate::relay::command::as_owner(root, crate::relay::command::own_user())?;
    let file = file_of(root);
    if let Some(folder) = file.parent() {
        perm::make_private_dir(folder)?;
    }
    let held = azlin_sdt::filelock::hold(&azlin_sdt::filelock::beside(&file)).map_err(|error| failed(error.detail))?;
    let log = AuditLog::open(&file, MAX_BYTES, MAX_FILES).map_err(failed)?;
    let event = AuditEvent {
        site: change.site.to_string(),
        alias: change.who.to_string(),
        stmt: change.name.to_string(),
        kind: change.what.to_string(),
        decision: Decision::Allow,
        reason: change.more.to_string(),
        count: 1,
        rows: 0,
    };
    let written = log.append(&event, now).and_then(|_| log.flush()).map_err(failed);
    drop(held);
    written
}

/// [`note`] for a place that has no person to tell: what went wrong goes to the log of the service.
pub(crate) fn note_or_say(root: &Path, now: u64, change: &Change<'_>) {
    if let Err(failure) = note(root, now, change) {
        // Not `eprintln!`: it panics when nobody reads the standard error any more, and a panic ends the service.
        let _ = writeln!(std::io::stderr(), "azproxy: a change is not in the log of changes ({} {} {}): {}", change.what, change.site, change.name, failure.message);
    }
}

/// `control key 0123456789abcdef`.
#[must_use]
pub fn owner(key: &VerifyKeys) -> String {
    let print = records::fingerprint(&key.to_bytes());
    format!("control key {}", print.get(..KEY_DIGITS).unwrap_or(&print))
}

/// `publisher 0123456789abcdef`: the start of the public key itself, as `azproxy status` shows it.
#[must_use]
pub fn publisher(key: &[u8; 32]) -> String {
    let print = azlin_sdt::text::hex(key);
    format!("publisher {}", print.get(..KEY_DIGITS).unwrap_or(&print))
}

/// `login ada`: who runs this command on the server.
#[must_use]
pub fn login(env: &Env) -> String {
    let name = ["SUDO_USER", "USER", "LOGNAME"].iter().find_map(|name| env.vars.get(name).filter(|value| !value.is_empty()));
    name.map_or_else(|| "login unknown".to_string(), |name| format!("login {name}"))
}

/// The version of a build that the site has, as `7`; the start of its root when the server does not have it yet.
fn version_of(store: &Store, host: &str, root: &[u8; 32]) -> String {
    let dir = store.site(host).ok().and_then(|site| site.version_dir(root));
    let number = dir.and_then(|dir| dir.file_name()?.to_str()?.split('-').next()?.parse::<u64>().ok());
    number.map_or_else(|| azlin_sdt::text::hex(root).chars().take(12).collect(), |number| number.to_string())
}

/// Notes a signed record that was applied.
pub(crate) fn note_record(store: &Store, now: u64, owner_key: &VerifyKeys, record: &Record) -> Result<(), Failure> {
    let who = owner(owner_key);
    let signed = format!("signed {}, number {}", crate::http::http_date(record.issued), record.seq);
    let (what, site, name, more) = match &record.body {
        Body::Page { host, state: PageState::Removed } => (what::REMOVED, host.as_str(), String::new(), String::new()),
        Body::Page { host, state: PageState::Live } => (what::MODE, host.as_str(), "auto".to_string(), String::new()),
        Body::Page { host, state } => (what::MODE, host.as_str(), state.word().to_string(), String::new()),
        Body::Proxy { limits } => (what::SETTINGS, "", String::new(), limits.iter().map(|(name, value)| format!("{name}={value}")).collect::<Vec<_>>().join(" ")),
        Body::Rollout { host, new, percent, .. } => (what::SHARE, host.as_str(), version_of(store, host, new), format!("{percent} %")),
        Body::Preview { host, grants } => (what::PREVIEW, host.as_str(), grants.len().to_string(), String::new()),
        Body::Approval { host, build } => (what::APPROVAL, host.as_str(), build.as_ref().map_or_else(|| "off".to_string(), |build| version_of(store, host, &build.root)), String::new()),
        Body::AskAgain { host, publisher } => (what::APPROVAL, host.as_str(), "ask-again".to_string(), format!("publisher {}", &azlin_sdt::text::hex(publisher)[..12])),
        Body::Client { host, order } => (what::BROWSERS, host.as_str(), order.word().to_string(), String::new()),
        Body::Setup { host, order } => (what::SETUP, host.as_str(), order.what.word().to_string(), String::new()),
        Body::Pin { host, pinned } => (what::PINNED, host.as_str(), if *pinned { "on" } else { "off" }.to_string(), String::new()),
    };
    let more = if more.is_empty() { signed } else { format!("{more}; {signed}") };
    note(store.proxy_root(), now, &Change { who: &who, what, site, name: &name, more: &more })
}

/// The newest changes of the server with the state folder `root`, of one site or of all.
///
/// # Errors
///
/// An IO failure (74) for a log that cannot be read.
pub fn read(root: &Path, site: Option<&str>, limit: usize) -> Result<Log, Failure> {
    let file = file_of(root);
    if !file.is_file() {
        return Ok(Log::default());
    }
    // The lock is a file that is made: root would make it where a link of the user of the proxy leads.
    crate::relay::command::as_owner(root, crate::relay::command::own_user())?;
    let lock = azlin_sdt::filelock::hold(&azlin_sdt::filelock::beside(&file)).map_err(|error| failed(error.detail))?;
    let broken = audit::verify_all(&file).err().map(|tamper| tamper.to_string());
    let records = audit::read_records(&file).map_err(failed)?;
    drop(lock);
    // What the log says of itself (its end was cut off) belongs to every site.
    let wanted = records.into_iter().rev().filter(|record| site.is_none_or(|site| record.site == site || record.kind == "audit")).take(limit.min(MOST));
    let entries = wanted
        .map(|record| Entry { seq: record.seq, at: record.ts, who: record.alias, what: record.kind, site: record.site, name: record.stmt, more: record.reason, hash: record.hash })
        .collect();
    Ok(Log { server: String::new(), broken, entries })
}

impl Log {
    /// The log as JSON, for a program that asked over a connection.
    #[must_use]
    pub fn to_json(&self) -> Value {
        let row = |entry: &Entry| json!([entry.seq, entry.at, entry.who, entry.what, entry.site, entry.name, entry.more, entry.hash]);
        json!({ "format": 1, "server": self.server, "broken": self.broken, "entries": self.entries.iter().map(row).collect::<Vec<_>>() })
    }

    /// The log of [`Log::to_json`]; `None` for a value that is none.
    #[must_use]
    pub fn of_json(value: &Value) -> Option<Log> {
        let text = |value: &Value| value.as_str().map(|text| azlin_sdt::text::plain_words(text, 256));
        if value["format"] != 1 {
            return None;
        }
        let entry = |row: &Value| {
            Some(Entry { seq: row.get(0)?.as_u64()?, at: row.get(1)?.as_u64()?, who: text(row.get(2)?)?, what: text(row.get(3)?)?, site: text(row.get(4)?)?, name: text(row.get(5)?)?, more: text(row.get(6)?)?, hash: text(row.get(7)?)? })
        };
        Some(Log { server: text(&value["server"])?, broken: text(&value["broken"]), entries: value["entries"].as_array()?.iter().take(MOST).map(entry).collect::<Option<_>>()? })
    }
}

/// The JSON of a log for an answer with a cap: the oldest changes are left out until it fits.
fn json_of(log: &Log) -> String {
    let mut log = log.clone();
    loop {
        let text = crate::json::pretty(&log.to_json());
        if text.len() <= MOST_JSON || log.entries.is_empty() {
            return text;
        }
        log.entries.truncate(log.entries.len() / 2);
    }
}

/// The changes of several servers as one list, the newest first: the name of the server and the change.
#[must_use]
pub fn joined(logs: &[Log]) -> Vec<(&str, &Entry)> {
    let mut all: Vec<(&str, &Entry)> = logs.iter().flat_map(|log| log.entries.iter().map(|entry| (log.server.as_str(), entry))).collect();
    all.sort_by(|a, b| b.1.at.cmp(&a.1.at).then_with(|| a.0.cmp(b.0)).then_with(|| b.1.seq.cmp(&a.1.seq)));
    all
}

/// `2026-12-22T13:05:00Z`.
pub(crate) fn stamp(at: u64) -> String {
    let (year, month, day) = azlin_metrics::tally::shelf::date_of(u32::try_from(at / 3_600).unwrap_or(u32::MAX));
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z", at / 3_600 % 24, at / 60 % 60, at % 60)
}

/// The changes as CSV.
#[must_use]
pub fn csv(logs: &[Log]) -> String {
    let mut out = String::from("at_utc,server,site,what,name,who,more,number,hash\r\n");
    for (server, entry) in joined(logs) {
        let fields = [stamp(entry.at), audit::csv_cell(server), audit::csv_cell(&entry.site), audit::csv_cell(&entry.what), audit::csv_cell(&entry.name), audit::csv_cell(&entry.who), audit::csv_cell(&entry.more), entry.seq.to_string(), audit::csv_cell(&entry.hash)];
        out.push_str(&fields.join(","));
        out.push_str("\r\n");
    }
    out
}

/// The table of the command line.
fn table(logs: &[Log], silent: &[String]) -> String {
    let mut out = String::new();
    for (server, entry) in joined(logs) {
        let words = [stamp(entry.at).as_str(), server, entry.site.as_str(), entry.what.as_str(), entry.name.as_str(), entry.more.as_str()].iter().filter(|word| !word.is_empty()).copied().collect::<Vec<_>>().join("  ");
        out.push_str(&format!("{words}  ({})\n", entry.who));
    }
    for log in logs {
        if let Some(broken) = &log.broken {
            out.push_str(&format!("{}: the log was changed by somebody else: {broken}\n", if log.server.is_empty() { "this server" } else { &log.server }));
        }
    }
    for line in silent {
        out.push_str(&format!("{line}\n"));
    }
    if out.is_empty() { "no change is written down yet\n".to_string() } else { out }
}

/// `azproxy changes [--site HOST] [--limit N] [--json | --csv] (--root DIR | --proxy NAME | --network NAME)`.
///
/// # Errors
///
/// A usage failure (64), the failure of the disk or of the connection.
pub fn run(parsed: &Parsed, env: &Env, out: &mut dyn Write) -> Result<i32, Failure> {
    let site = parsed.value("site");
    if site.is_some_and(|host| !valid_site_name(host)) {
        return Err(Failure::usage("changes: --site is the name of a site, as pages.example.org"));
    }
    let limit = match parsed.value("limit") {
        None => LIMIT,
        Some(text) => text.parse::<usize>().ok().filter(|limit| (1..=MOST).contains(limit)).ok_or_else(|| Failure::usage(format!("changes: --limit is from 1 to {MOST}")))?,
    };
    // Where the logs were read, how the reading ended, and what each server said that gave none.
    let (logs, shown, status, silent) = match parsed.value("root") {
        Some(root) => {
            let log = read(Path::new(root), site, limit)?;
            let status = if log.broken.is_some() && !parsed.has("json") { exit::REFUSED } else { exit::OK };
            let shown = json_of(&log);
            (vec![log], shown, status, Vec::new())
        }
        None => {
            let answers = remote(parsed, env, site, limit)?;
            env.heard.note(&answers);
            let (mut logs, mut silent) = (Vec::new(), Vec::new());
            for (server, answer) in answers.rows() {
                match answer {
                    Answer::Done(log) | Answer::Partly { did: log, .. } => logs.push(log.clone()),
                    Answer::Refused(_) | Answer::Failed(_) | Answer::NoAnswer { .. } | Answer::NotKnown(_) | Answer::NotAsked(_) => silent.push(format!("{server}: {}", answer.trouble().unwrap_or_default())),
                }
            }
            (logs, crate::json::pretty(&outcome::to_value_with(&answers, Log::to_json)), answers.end().code(), silent)
        }
    };
    let text = match (parsed.has("json"), parsed.has("csv")) {
        (true, false) => shown,
        (false, true) => {
            // A file for a spreadsheet has no place for it, and a status alone says nothing.
            for (log, broken) in logs.iter().filter_map(|log| Some((log, log.broken.as_ref()?))) {
                let _ = writeln!(std::io::stderr(), "azproxy: {}: the log was changed by somebody else: {broken}", if log.server.is_empty() { "this server" } else { &log.server });
            }
            for line in &silent {
                // drop: a reader of the error output that went away ends no command, and the status says it too
                let _ = writeln!(std::io::stderr(), "azproxy: {line}");
            }
            csv(&logs)
        }
        (false, false) => table(&logs, &silent),
        (true, true) => return Err(Failure::usage("changes: give --json or --csv, not both")),
    };
    say(out, &text)?;
    Ok(status)
}

#[cfg(feature = "install")]
fn remote(parsed: &Parsed, env: &Env, site: Option<&str>, limit: usize) -> Result<Answers<Log>, Failure> {
    let servers = crate::relay::remote::servers_of(parsed)?.ok_or_else(|| Failure::usage("changes: say where: --proxy NAME or --network NAME, or on the server itself --root DIR"))?;
    fetch(&crate::cli::CliSsh::of(env), &crate::cli::home_of(env)?, &servers, site, limit)
}

#[cfg(not(feature = "install"))]
fn remote(_parsed: &Parsed, _env: &Env, _site: Option<&str>, _limit: usize) -> Result<Answers<Log>, Failure> {
    Err(Failure::usage("changes: on the server itself give --root DIR"))
}

/// The logs of all of these servers. One that somebody changed is shown, with that as what is wrong with it.
///
/// # Errors
///
/// A refusal for an unknown server or network.
#[cfg(feature = "install")]
pub fn fetch(ssh: &dyn azworkspace_core::ssh::SshTransport, home: &crate::home::Home, servers: &crate::relay::remote::Servers, site: Option<&str>, limit: usize) -> Result<Answers<Log>, Failure> {
    let limit = limit.clamp(1, MOST).to_string();
    let mut words = vec!["changes", "--limit", &limit, "--json"];
    if let Some(site) = site {
        words.extend(["--site", site]);
    }
    let of = |name: &str| {
        crate::relay::remote::shown(ssh, home, name, &words).then(|value| {
            let log = Log::of_json(&value).ok_or_else(|| Failure::new(exit::FAILED, "changes", format!("the answer of {name} is not the one of this command: update it (azproxy update {name})")));
            outcome::of(log.map(|log| Log { server: name.to_string(), ..log }))
        })
    };
    Ok(Answers::ask(&crate::relay::remote::names_of(home, servers)?, |name| {
        of(name).then(|log| {
            let left = log.broken.iter().map(|why| outcome::Left::Undone(outcome::Reason::new(outcome::Cause::LogBroken, format!("the log was changed by somebody else: {why}")))).collect();
            Answer::with_left(log, left)
        })
    }))
}

#[cfg(test)]
#[path = "changes_test.rs"]
mod tests;
