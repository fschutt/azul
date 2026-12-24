//! Mail to the storage: the Sync tab of Mail. The copy program on the server (`azdrive`, its side
//! `deliver`) reads each new message, seals it to the drive's public key and hands it to the
//! other side (`sync`), which uploads it to the storage. This
//! tab shows what it did and lets the user say two things per mailbox: whether the copy on the
//! server is deleted once the storage has it, and how long the server waits first. The mail that was on the
//! server before is copied and stays; the user may have it deleted after the copy, like new mail.
//!
//! The server is asked with one read-only script (the status of the program and the last lines of
//! its log). The rule file `/etc/azlin/rules.json` is written whole from the saved settings, so
//! the file on the server equals what the user chose. The setting is saved in the workspace folder
//! only after the server took the rule.
//!
//! The log holds the time, the first 8 characters of a hash and a state. It never holds a subject
//! or an address.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use azlin_deliver::{
    journal::{Counts, Event, Step},
    rules::mailbox_id,
    status::{self, MailboxStatus, Status},
};
use azul::prelude::*;
use azul_appkit::{
    commands::{Choice, Command, Commands},
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    admin_model::Mailbox,
    checks::Level,
    limits::Limits,
    server_files::{self, Backlog, MailboxRule, Rules, BIN_DIR, DELIVER_UNIT, MAX_DELAY_SECONDS, SYNC_UNIT},
    ssh::Target,
    stalwart_plan::Mode,
    words::Words,
};
use serde::{Deserialize, Serialize};

use crate::{
    ws::{Services, Ws},
    ws_actions::{work, Act, Effect},
    ws_commands::{card_bar, choice, switch},
    ws_jobs::{self, Next, WsJob},
    ws_lines::{Line, Place},
    ws_look::{self, button, card, code, controls, dot, frame_page, grey_dot, heading, idle_button, muted, plain, primary},
    ws_nav::Section,
    Manager,
};

/// The one program on the server, and the two users its two sides run as (see CONTRACT.md of the
/// program). The state of each side is private to its user, so the script runs the program as it.
const PROGRAM: &str = "azdrive";
const DELIVER_USER: &str = "azlin-deliver";
const SYNC_USER: &str = "azlin-sync";

/// The file of the saved settings, in the workspace folder.
pub(crate) const SETTINGS_FILE: &str = "mail_sync.json";

/// The longest the file of the settings is read, in bytes.
const SETTINGS_FILE_MAX: u64 = 256 * 1024;

/// The most mailboxes a settings file holds (the program's own cap is 1000 too).
const SETTINGS_MAX: usize = 1000;

/// How many lines of the log the page shows.
const LOG_SHOWN: usize = 50;

/// How many bytes of each part of the answer are read.
const PART_MAX: usize = status::MAX_FILE_BYTES;

/// A side that has written no status for this many seconds does not run any more, whatever systemd says. One pass
/// over many big messages may take minutes.
const STILL_AFTER: u64 = 3600;

/// How long the tab waits before it looks again by itself, in seconds.
pub(crate) const LOOK_EVERY_SECS: u64 = 60;

/// The waits the page offers before a copy is deleted, in seconds (the program's cap is 30 days).
pub(crate) const DELAYS: [u64; 5] = [0, 3600, 24 * 3600, 7 * 24 * 3600, MAX_DELAY_SECONDS];

/// What the user chose for one mailbox.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Setting {
    pub(crate) address: String,
    pub(crate) delete_after_sync: bool,
    pub(crate) delay_seconds: u64,
    pub(crate) backlog: Backlog,
}

impl Setting {
    /// The rule the program reads for this setting. A mailbox that does not delete does not delete
    /// its old mail either.
    pub(crate) fn rule(&self) -> MailboxRule {
        let mut rule = MailboxRule::new(&self.address);
        rule.delete_after_sync = self.delete_after_sync;
        rule.delay_seconds = self.delay_seconds.min(MAX_DELAY_SECONDS);
        rule.backlog = if !self.delete_after_sync && self.backlog == Backlog::CopyDelete { Backlog::Copy } else { self.backlog };
        rule
    }
}

/// What the copy program is doing on the server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Program {
    /// The program is not on the server.
    Missing,
    /// It is there and has written no status yet.
    Idle,
    /// It runs; this is its status.
    Running(Box<Status>),
}

/// What the upload side of the program says (`azdrive sync status --json`): only the parts the
/// page shows. The side may run without the first one having written a status, and the other way
/// round, so every field has a default.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub(crate) struct UploadSide {
    /// `running`, or `waiting` when the link or the credentials are not usable.
    pub(crate) state: String,
    pub(crate) waiting: Option<String>,
    /// Sealed files that the storage has not acknowledged yet.
    pub(crate) pending_files: u64,
    pub(crate) failed_files: u64,
    /// Since when nothing reaches the storage (seconds since 1970).
    pub(crate) unreachable_since: Option<u64>,
    pub(crate) last_error: Option<String>,
}

/// What one look at the server found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Look {
    pub(crate) program: Program,
    /// The upload side, when it has written a status.
    pub(crate) upload: Option<UploadSide>,
    /// The last lines of the log about messages, newest first.
    pub(crate) journal: Vec<Event>,
    /// One of the two sides does not run, or has written nothing for [`STILL_AFTER`]: what the status says is old.
    pub(crate) stopped: bool,
}

/// The last look at one server: what it found, or why it found nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SyncLook {
    pub(crate) server: String,
    pub(crate) at: u64,
    pub(crate) result: Result<Look, Words>,
}

/// What the window knows of the mail copy.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SyncState {
    pub(crate) looks: Vec<SyncLook>,
    pub(crate) settings: Vec<Setting>,
    /// When the tab looked last in this run (0: not yet).
    pub(crate) at: u64,
    /// The mailboxes a rule was sent for in this run because the server had none: each once.
    pub(crate) ruled: Vec<String>,
}

impl SyncState {
    /// The state of a window that opens on `dir`: the saved settings of an earlier run.
    pub(crate) fn open(dir: &Path) -> SyncState {
        SyncState { settings: load_settings(dir), ..SyncState::default() }
    }
}

/// An address that may be written into a script: one `@`, then letters, digits and `. _ + -`.
fn plain_address(address: &str) -> bool {
    let mut parts = address.split('@');
    let (Some(local), Some(domain), None) = (parts.next(), parts.next(), parts.next()) else { return false };
    !local.is_empty() && !domain.is_empty() && address.len() <= 254 && address.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'+' | b'-' | b'@'))
}

/// The settings of an earlier run. A file that is missing, too big or not readable is no answer.
pub(crate) fn load_settings(dir: &Path) -> Vec<Setting> {
    let path = dir.join(SETTINGS_FILE);
    let Ok(meta) = std::fs::metadata(&path) else { return Vec::new() };
    if meta.len() > SETTINGS_FILE_MAX {
        return Vec::new();
    }
    let Ok(bytes) = std::fs::read(path) else { return Vec::new() };
    let mut settings: Vec<Setting> = serde_json::from_slice(&bytes).unwrap_or_default();
    settings.retain(|s| plain_address(&s.address));
    settings.truncate(SETTINGS_MAX);
    for setting in &mut settings {
        setting.delay_seconds = setting.delay_seconds.min(MAX_DELAY_SECONDS);
    }
    settings
}

/// Keeps the settings in their file. A file that cannot be written costs nothing: the setting is
/// on the server, and the next run reads the defaults.
fn keep_settings(path: &Path, settings: &[Setting]) {
    if let Ok(text) = serde_json::to_vec_pretty(settings) {
        let _kept = azul_appkit::update::write_bytes(path, &text);
    }
}

/// A storage is linked: the first setup got an answer to the storage question.
pub(crate) fn linked(ws: &Ws) -> bool {
    let storage = &ws.workspace.onboarding.storage;
    !storage.skipped && !storage.drive.trim().is_empty()
}

/// The addresses of the people whose mailbox is made. A mailbox whose last change failed (a new password that was not
/// set) is there all the same: it is left out only when the program says that the server has no rule for it.
pub(crate) fn addresses(ws: &Ws) -> Vec<String> {
    let known = whole_status(ws);
    let there = |address: &str| known.is_none_or(|status| status.mailboxes.iter().any(|m| m.id == mailbox_id(address)));
    ws.workspace
        .people
        .iter()
        .filter_map(|p| Some((&p.mail.as_ref()?.mailbox, p.address()?)))
        .filter(|(mailbox, address)| match mailbox {
            Mailbox::Yes => true,
            Mailbox::No => false,
            Mailbox::Failed(_) => there(address),
        })
        .map(|(_, address)| address)
        .collect()
}

/// The last status of the program, when it names every mailbox it has a rule for: a program that waits, or a pass that
/// ended because nothing could be written, names fewer.
fn whole_status(ws: &Ws) -> Option<&Status> {
    let server = &crate::ws_lines::mail_server(&ws.workspace)?.id;
    let Program::Running(status) = &look_of(ws, server)?.result.as_ref().ok()?.program else { return None };
    let ended = |code: &str| ["spool-write", "journal-write", "entropy-failed"].iter().any(|c| code.starts_with(c));
    let codes = status.last_error.iter().chain(status.mailboxes.iter().filter_map(|m| m.last_error.as_ref()));
    (status.state == "running" && !codes.into_iter().any(|c| ended(c))).then_some(&**status)
}

/// What is chosen for `address`: the setting saved on this computer, else the one the server has (another
/// administrator chose it), else the default (delete after a day when a storage is linked, and the old mail copied
/// and kept).
pub(crate) fn setting_of(ws: &Ws, address: &str) -> Setting {
    let own = || ws.sync.settings.iter().find(|s| s.address == address).cloned();
    own().or_else(|| on_server(ws, address)).unwrap_or_else(|| Setting {
        address: address.to_string(),
        delete_after_sync: linked(ws),
        delay_seconds: DELAYS[2],
        backlog: Backlog::Copy,
    })
}

/// The status of the mailbox in the last look at the mail server.
fn status_of<'a>(ws: &'a Ws, address: &str) -> Option<&'a MailboxStatus> {
    let server = &crate::ws_lines::mail_server(&ws.workspace)?.id;
    match &look_of(ws, server)?.result.as_ref().ok()?.program {
        Program::Running(status) => status.mailboxes.iter().find(|m| m.id == mailbox_id(address)),
        _ => None,
    }
}

/// The rule the server has for the mailbox.
fn on_server(ws: &Ws, address: &str) -> Option<Setting> {
    let own = status_of(ws, address)?;
    let backlog = match own.backlog {
        azlin_deliver::rules::Backlog::CopyDelete => Backlog::CopyDelete,
        _ => Backlog::Copy,
    };
    Some(Setting { address: address.to_string(), delete_after_sync: own.delete_after_sync, delay_seconds: own.delay_seconds, backlog })
}

/// The rule file again when a mailbox was made since it was written: without a rule its mail is not copied. Each
/// mailbox asks once in a run: the program needs a moment until its status names it.
fn missing_rules(ws: &mut Ws) -> Option<WsJob> {
    if !ws.may_change_drive() || crate::ws_drive_key::note_of(ws).is_none() {
        return None;
    }
    let (server, target) = server_target(ws)?;
    whole_status(ws)?;
    let new: Vec<String> = addresses(ws).into_iter().filter(|a| status_of(ws, a).is_none() && !ws.sync.ruled.contains(a)).collect();
    if new.is_empty() {
        return None;
    }
    let settings = ws.sync.settings.clone();
    let rules = Box::new(rules_of(ws, &settings));
    ws.sync.ruled.extend(new);
    let services = ws.services_for(&server);
    Some(WsJob::Sync(Box::new(Job::Rules { target, rules, previous: settings.clone(), settings, store: None, services })))
}

/// The rule file for the mailboxes there are.
pub(crate) fn rules_of(ws: &Ws, settings: &[Setting]) -> Rules {
    let mut rules = Rules::default();
    for address in addresses(ws) {
        let setting = settings.iter().find(|s| s.address == address).cloned().unwrap_or_else(|| setting_of(ws, &address));
        rules.mailboxes.push(setting.rule());
    }
    rules
}

/// The last look at `server`.
pub(crate) fn look_of<'a>(ws: &'a Ws, server: &str) -> Option<&'a SyncLook> {
    ws.sync.looks.iter().find(|l| l.server == server)
}

// ---- the server ----

/// The script that reads the status of both sides of the copy program and the last lines of the
/// log of the first. It changes nothing. Each side is run as its own user, which owns its state.
pub(crate) fn read_script() -> String {
    let bin = format!("{BIN_DIR}/{PROGRAM}");
    let run = |user: &str| format!("$SUDO runuser -u {user} -- {bin}");
    let (deliver, sync) = (run(DELIVER_USER), run(SYNC_USER));
    format!(
        "set -u\nif [ \"$(id -u)\" = 0 ]; then SUDO=''; else SUDO='sudo -n'; fi\nif [ ! -x {bin} ]; then echo AZ-SYNC=missing; exit 0; fi\necho AZ-SYNC=ok\necho AZ-STATUS-BEGIN\n{deliver} deliver status --json 2>/dev/null || true\necho AZ-STATUS-END\necho AZ-UPLOAD-BEGIN\n{sync} sync status --json 2>/dev/null || true\necho AZ-UPLOAD-END\necho AZ-JOURNAL-BEGIN\n{deliver} deliver journal --tail {LOG_SHOWN} 2>/dev/null || true\necho AZ-JOURNAL-END\necho AZ-UNITS-BEGIN\nfor u in {DELIVER_UNIT} {SYNC_UNIT}; do systemctl is-active \"$u.service\" 2>/dev/null || true; done\necho AZ-UNITS-END\necho \"AZ-NOW=$(date +%s)\"\n"
    )
}

/// The script that stops (`on`) or goes on with the deleting of one mailbox.
pub(crate) fn hold_script(address: &str, on: bool) -> Option<String> {
    if !plain_address(address) {
        return None;
    }
    let bin = format!("{BIN_DIR}/{PROGRAM}");
    let verb = if on { "hold" } else { "release" };
    Some(format!("set -eu\nif [ \"$(id -u)\" = 0 ]; then SUDO=''; else SUDO='sudo -n'; fi\n$SUDO runuser -u {DELIVER_USER} -- {bin} deliver {verb} --mailbox '{address}'\n"))
}

/// The text between two marker lines.
fn between<'a>(text: &'a str, begin: &str, end: &str) -> &'a str {
    let Some(start) = text.find(begin).map(|i| i + begin.len()) else { return "" };
    let rest = &text[start..];
    let stop = rest.find(end).unwrap_or(rest.len());
    &rest[..stop]
}

/// A part of the answer, cut at the cap (at a character).
fn capped(text: &str) -> &str {
    match text.char_indices().find(|(at, _)| *at >= PART_MAX) {
        Some((at, _)) => &text[..at],
        None => text,
    }
}

/// Reads what [`read_script`] printed. A status that cannot be read is no status: the program
/// has not written one yet.
pub(crate) fn parse(stdout: &str) -> Look {
    if stdout.lines().any(|l| l.trim() == "AZ-SYNC=missing") {
        return Look { program: Program::Missing, upload: None, journal: Vec::new(), stopped: false };
    }
    let status_text = capped(between(stdout, "AZ-STATUS-BEGIN", "AZ-STATUS-END")).trim();
    // `null` is what a side prints before its first pass
    let status: Option<Status> = serde_json::from_str(status_text).ok();
    // the clock of the server: ours may be another one
    let now = stdout.lines().find_map(|l| l.trim().strip_prefix("AZ-NOW=")?.parse::<u64>().ok());
    let still = status.as_ref().zip(now).is_some_and(|(s, now)| now.saturating_sub(s.updated) > STILL_AFTER);
    let stopped = still || capped(between(stdout, "AZ-UNITS-BEGIN", "AZ-UNITS-END")).split_whitespace().any(|state| state != "active");
    let program = status.map_or(Program::Idle, |s| Program::Running(Box::new(s)));
    let upload: Option<UploadSide> = serde_json::from_str(capped(between(stdout, "AZ-UPLOAD-BEGIN", "AZ-UPLOAD-END")).trim()).ok();
    let mut journal: Vec<Event> = capped(between(stdout, "AZ-JOURNAL-BEGIN", "AZ-JOURNAL-END"))
        .lines()
        .filter_map(|line| serde_json::from_str::<Event>(line.trim()).ok())
        .filter(|event| event.s.is_message())
        .collect();
    journal.reverse();
    journal.truncate(LOG_SHOWN);
    Look { program, upload, journal, stopped }
}

// ---- jobs ----

/// One piece of work on the server.
#[derive(Clone)]
pub(crate) enum Job {
    /// Read the status and the log.
    Look { server: String, target: Target, services: Services },
    /// Write the rule file. When the server took it, the settings go to `store`.
    Rules { target: Target, rules: Box<Rules>, settings: Vec<Setting>, previous: Vec<Setting>, store: Option<PathBuf>, services: Services },
    /// Stop (`on`) or go on with the deleting of a mailbox.
    Hold { target: Target, address: String, on: bool, services: Services },
}

/// What a job found.
#[derive(Clone, Debug)]
pub(crate) enum Answer {
    Looked { server: String, result: Result<Box<Look>, Words>, at: u64 },
    /// The rule file was written, or why not; `previous` are the settings from before.
    Written { result: Result<(), Words>, previous: Vec<Setting> },
    Held { on: bool, result: Result<(), Words> },
}

/// Runs a script that has to end well.
fn run_script(services: &Services, target: &Target, script: &str, failed: &str) -> Result<String, Words> {
    let output = services.ssh.run(target, script, Duration::from_secs(60))?;
    if output.code != 0 {
        return Err(Words::new(failed));
    }
    Ok(output.stdout)
}

/// Runs `job`. Blocking.
pub(crate) fn run(job: Job, limits: &Limits) -> Answer {
    match job {
        Job::Look { server, target, services } => {
            let result = run_script(&services, &target, &read_script(), "azworkspace-sync-read-failed").map(|text| Box::new(parse(&text)));
            Answer::Looked { server, result, at: azul_appkit::update::unix_now() }
        }
        Job::Rules { target, rules, settings, previous, store, services } => {
            let result = server_files::rules_script(&rules, Mode::Apply, limits)
                .and_then(|step| run_script(&services, &target, &step.script, "azworkspace-sync-write-failed"))
                .map(|_| {
                    if let Some(path) = store {
                        keep_settings(&path, &settings);
                    }
                });
            Answer::Written { result, previous }
        }
        Job::Hold { target, address, on, services } => {
            let result = hold_script(&address, on).ok_or_else(|| Words::new("azworkspace-sync-write-failed")).and_then(|script| run_script(&services, &target, &script, "azworkspace-sync-write-failed")).map(|_| ());
            Answer::Held { on, result }
        }
    }
}

/// The server the mail copy runs on, and its way in.
pub(crate) fn server_target(ws: &Ws) -> Option<(String, Target)> {
    let server = crate::ws_lines::mail_server(&ws.workspace)?;
    server.host_key.as_ref()?;
    let id = server.id.clone();
    let target = ws_jobs::target_of(ws, &id)?;
    Some((id, target))
}

/// The job that looks at the copy on the mail server.
pub(crate) fn look_job(ws: &Ws) -> Option<WsJob> {
    let (server, target) = server_target(ws)?;
    let services = ws.services_for(&server);
    Some(WsJob::Sync(Box::new(Job::Look { server, target, services })))
}

/// Puts an answer into the state. A look follows a change.
pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    let mut next = Next::default();
    match answer {
        Answer::Looked { server, result, at } => {
            let look = SyncLook { server: server.clone(), at, result: result.map(|l| *l) };
            match ws.sync.looks.iter_mut().find(|l| l.server == server) {
                Some(entry) => *entry = look,
                None => ws.sync.looks.push(look),
            }
            next.jobs.extend(missing_rules(ws));
            next.jobs.extend(crate::ws_team_mail::job(ws));
        }
        Answer::Written { result, previous } => match result {
            Ok(()) => {
                ws.notice = Some(Words::new("azworkspace-sync-saved"));
                next.jobs.extend(look_job(ws));
            }
            Err(words) => {
                // the server did not take the rule: the setting goes back
                ws.sync.settings = previous;
                ws.notice = Some(words);
            }
        },
        Answer::Held { on, result } => match result {
            Ok(()) => {
                ws.notice = Some(Words::new(if on { "azworkspace-sync-held-now" } else { "azworkspace-sync-released-now" }));
                next.jobs.extend(look_job(ws));
            }
            Err(words) => ws.notice = Some(words),
        },
    }
    next
}

// ---- what a button does ----

/// What a button of the tab does.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SyncAct {
    /// Reads the status and the log again.
    Look,
    /// Delete the copy on the server of this mailbox once the storage has it (or not).
    Delete(String, bool),
    /// Wait this many seconds before deleting.
    Delay(String, u64),
    /// What to do with the old mail of this mailbox.
    Backlog(String, Backlog),
    /// Stop (`true`) or go on with deleting.
    Hold(String, bool),
    /// Copies the log as text.
    Export,
    /// Goes to the page where a storage is chosen.
    AddStorage,
}

/// Changes the setting of `address` and has the server take the new rule file.
fn change(ws: &mut Ws, address: &str, edit: impl FnOnce(&mut Setting), out: &mut Vec<Effect>) {
    let Some((server, target)) = server_target(ws) else {
        ws.notice = Some(Words::new("azworkspace-sync-needs-server"));
        return;
    };
    let services = ws.services_for(&server);
    let previous = ws.sync.settings.clone();
    let mut setting = setting_of(ws, address);
    edit(&mut setting);
    // a mailbox that does not delete does not delete its old mail either
    if !setting.delete_after_sync && setting.backlog == Backlog::CopyDelete {
        setting.backlog = Backlog::Copy;
    }
    let mut settings = previous.clone();
    match settings.iter_mut().find(|s| s.address == address) {
        Some(entry) => *entry = setting,
        None => settings.push(setting),
    }
    settings.truncate(SETTINGS_MAX);
    let rules = Box::new(rules_of(ws, &settings));
    ws.sync.settings = settings.clone();
    let store = ws.services.sample_dns.is_none().then(|| ws.dir.join(SETTINGS_FILE));
    let job = WsJob::Sync(Box::new(Job::Rules { target, rules, settings, previous, store, services }));
    work(ws, "azworkspace-busy-sync-write", job, out);
}

/// `act` on the state.
pub(crate) fn reduce(ws: &mut Ws, act: SyncAct, out: &mut Vec<Effect>) {
    match act {
        SyncAct::Look => {
            ws.sync.at = azul_appkit::update::unix_now();
            if let Some(job) = look_job(ws) {
                work(ws, "azworkspace-busy-sync", job, out);
            }
        }
        SyncAct::Delete(address, on) => change(ws, &address, |s| s.delete_after_sync = on, out),
        SyncAct::Delay(address, seconds) => change(ws, &address, |s| s.delay_seconds = seconds.min(MAX_DELAY_SECONDS), out),
        SyncAct::Backlog(address, backlog) => change(ws, &address, |s| s.backlog = backlog, out),
        SyncAct::Hold(address, on) => {
            let Some((server, target)) = server_target(ws) else {
                ws.notice = Some(Words::new("azworkspace-sync-needs-server"));
                return;
            };
            let services = ws.services_for(&server);
            let job = WsJob::Sync(Box::new(Job::Hold { target, address, on, services }));
            work(ws, "azworkspace-busy-sync-write", job, out);
        }
        SyncAct::Export => {
            let text = server_target(ws).and_then(|(server, _)| look_of(ws, &server)).and_then(|l| l.result.as_ref().ok()).map(|l| log_text(&l.journal)).unwrap_or_default();
            if text.is_empty() {
                ws.notice = Some(Words::new("azworkspace-sync-log-empty"));
            } else {
                out.push(Effect::Copy(text));
                ws.notice = Some(Words::new("azworkspace-sync-exported"));
            }
        }
        SyncAct::AddStorage => ws.open_view(Section::Settings, crate::ws_nav::View::Storage),
    }
}

/// Adds a problem code once.
fn note<'a>(codes: &mut Vec<&'a str>, code: &'a str) {
    if !codes.contains(&code) {
        codes.push(code);
    }
}

/// The lines of the copy program that need a look: its own problem, a mailbox it cannot read, or a
/// wait for its rules. They stand among the other lines of the window (the Overview, the mark of
/// Mail), and only once the program has told what it is doing.
pub(crate) fn lines(ws: &Ws) -> Vec<Line> {
    if !linked(ws) {
        return Vec::new();
    }
    let Some(server) = crate::ws_lines::mail_server(&ws.workspace) else { return Vec::new() };
    let Some(Ok(found)) = look_of(ws, &server.id).map(|l| &l.result) else { return Vec::new() };
    let mut codes: Vec<&str> = Vec::new();
    // without a key it is meant to stand still
    if found.stopped && crate::ws_drive_key::note_of(ws).is_some() {
        note(&mut codes, "stopped");
    }
    if let Program::Running(status) = &found.program {
        let waiting = if status.state == "running" { None } else { status.waiting.as_deref() };
        for code in waiting.into_iter().chain(status.last_error.as_deref()).chain(status.mailboxes.iter().filter_map(|m| m.last_error.as_deref())) {
            note(&mut codes, code);
        }
    }
    if let Some(upload) = &found.upload {
        let waiting = if upload.state == "running" { None } else { upload.waiting.as_deref() };
        for code in waiting.into_iter().chain(upload.last_error.as_deref()) {
            note(&mut codes, code);
        }
        if upload.unreachable_since.is_some() {
            note(&mut codes, "storage-down");
        }
    }
    codes
        .into_iter()
        .enumerate()
        .map(|(i, code)| Line { id: format!("sync:{}:{i}", server.id), level: Level::Warn, source: server.name.clone(), words: code_words(code), fix: None, place: Place::Mail })
        .collect()
}

/// Whether the tab looks now: it is open, a storage is linked, nothing runs, and the last look is
/// old (or there was none in this run).
pub(crate) fn due(ws: &Ws, now: u64) -> bool {
    if ws.services.sample_dns.is_some() || ws.running > 0 || ws.flows.shown().is_some() || ws.servers_wait_for_keys() {
        return false;
    }
    if ws.section != Section::Mail || ws.view() != crate::ws_nav::View::Sync || !linked(ws) {
        return false;
    }
    ws.sync.at == 0 || now.saturating_sub(ws.sync.at) >= LOOK_EVERY_SECS
}

// ---- the page ----

/// The words of a code the copy program prints. The program prints codes and the app owns the
/// words; a code it does not know is shown as it is.
pub(crate) fn code_words(code: &str) -> Words {
    let name = code.split(':').next().unwrap_or(code);
    let key = match name {
        "storage-down" => "azworkspace-sync-code-storage-down",
        "storage-denied" => "azworkspace-sync-code-storage-denied",
        "storage-full" | "storage-readonly" => "azworkspace-sync-code-storage-full",
        "clock-skew" => "azworkspace-sync-code-clock",
        "credentials-expired" | "credentials-missing" => "azworkspace-sync-code-credentials",
        "drop-suite-unknown" | "drop-key-bad" => "azworkspace-sync-code-update",
        "spool-full" | "disk-low" => "azworkspace-sync-code-disk",
        "jmap-down" => "azworkspace-sync-code-jmap-down",
        "jmap-denied" | "jmap-refused" | "password-missing" | "password-bad" => "azworkspace-sync-code-jmap-denied",
        "rules-missing" | "link-missing" | "rules-bad" | "link-bad" => "azworkspace-sync-code-waiting",
        "message-too-large" | "file-too-large" => "azworkspace-sync-code-large",
        "readback-denied" | "etag-unproven" => "azworkspace-sync-code-unproven",
        "storage-unsupported" => "azworkspace-sync-code-unsupported",
        "trust-unreadable" => "azworkspace-sync-code-trust",
        "stopped" => "azworkspace-sync-code-stopped",
        _ => return Words::new("azworkspace-sync-code-other").arg("code", name),
    };
    Words::new(key)
}

/// The words of a step of a message.
fn step_words(step: Step) -> &'static str {
    match step {
        Step::Seen => "azworkspace-sync-step-seen",
        Step::Sealing | Step::Sealed => "azworkspace-sync-step-sealed",
        Step::Verified => "azworkspace-sync-step-verified",
        Step::Deleted => "azworkspace-sync-step-deleted",
        Step::Kept => "azworkspace-sync-step-kept",
        Step::Skipped => "azworkspace-sync-step-skipped",
        Step::Failed => "azworkspace-sync-step-failed",
        Step::Baseline | Step::Cursor | Step::Bpos | Step::Bdone | Step::Account | Step::Drive => "azworkspace-sync-step-seen",
    }
}

/// The mark of a step: green once the storage has the message, grey on the way, amber and red when
/// it was left or given up.
fn step_dot(step: Step) -> Dom {
    match step {
        Step::Verified | Step::Deleted | Step::Kept => dot(Level::Ok),
        Step::Skipped => dot(Level::Warn),
        Step::Failed => dot(Level::Fail),
        _ => grey_dot(),
    }
}

/// The name of a step in the log text (the program's own word).
fn step_name(step: Step) -> &'static str {
    match step {
        Step::Seen => "seen",
        Step::Sealing => "sealing",
        Step::Sealed => "sealed",
        Step::Verified => "verified",
        Step::Deleted => "deleted",
        Step::Kept => "kept",
        Step::Skipped => "skipped",
        Step::Failed => "failed",
        Step::Baseline => "baseline",
        Step::Cursor => "cursor",
        Step::Bpos => "bpos",
        Step::Bdone => "bdone",
        Step::Account => "account",
        Step::Drive => "drive",
    }
}

/// The log as text, newest first: the time (seconds since 1970), the hash and the state.
pub(crate) fn log_text(journal: &[Event]) -> String {
    journal.iter().map(|e| format!("{}  {}  {}\n", e.t, if e.h.is_empty() { "--------" } else { e.h.as_str() }, step_name(e.s))).collect()
}

/// The numbers over all mailboxes of a status.
fn totals(statuses: &[&MailboxStatus]) -> Counts {
    let mut sum = Counts::default();
    for s in statuses {
        sum.seen += s.counts.seen;
        sum.sealed += s.counts.sealed;
        sum.verified += s.counts.verified;
        sum.deleted += s.counts.deleted;
        sum.kept += s.counts.kept;
        sum.skipped += s.counts.skipped;
        sum.failed += s.counts.failed;
    }
    sum
}

/// A number with what it counts under it.
fn count_box(id: &str, number: u64, label: &str) -> Dom {
    pieces::column("gap: 2px; min-width: 96px;", vec![pieces::block("font-weight: bold; font-size: 22px;", pieces::text(number.to_string())), muted(&t(label))]).with_id(id)
}

/// The page: what the copy does, per mailbox, and what it did.
pub(crate) fn page(m: &Manager, app: &RefAny) -> Dom {
    let ws = &m.ws;
    let busy = ws.running > 0;
    let mut children = vec![controls(vec![if busy {
        idle_button(app, "azworkspace-check-now", "workspace-sync-look", Act::Sync(SyncAct::Look), "azworkspace-busy")
    } else {
        button(app, "azworkspace-check-now", "workspace-sync-look", Act::Sync(SyncAct::Look))
    }])];
    let people = addresses(ws);
    if ws.workspace.servers.is_empty() || people.is_empty() {
        children.push(card("workspace-sync-nothing", vec![plain(&t("azworkspace-sync-nothing")), muted(&t("azworkspace-sync-nothing-note"))]));
        return frame_page("workspace-page-sync", children);
    }
    if !linked(ws) {
        children.push(not_set_up(app));
        return frame_page("workspace-page-sync", children);
    }
    if crate::ws_drive_ui::shown(ws) {
        children.push(crate::ws_drive_ui::card_of(ws, app));
    }
    children.extend(crate::ws_team_mail::card_of(ws, app));
    let server = crate::ws_lines::mail_server(&ws.workspace).map(|s| s.id.clone()).unwrap_or_default();
    match look_of(ws, &server) {
        None => children.push(card("workspace-sync-wait", vec![muted(&t("azworkspace-sync-not-looked"))])),
        Some(look) => match &look.result {
            Err(words) => children.push(card(
                "workspace-sync-failed",
                vec![pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Warn), plain(&t("azworkspace-sync-read-failed"))]), muted(&ws_look::say(words))],
            )),
            Ok(found) => match &found.program {
                Program::Missing => children.push(card("workspace-sync-missing", vec![heading(&t("azworkspace-sync-missing-title"))])),
                Program::Idle => {
                    children.push(card("workspace-sync-idle", vec![heading(&t("azworkspace-sync-idle-title")), plain(&t("azworkspace-sync-idle"))]));
                    children.extend(people.iter().enumerate().map(|(i, address)| setting_card(ws, app, i, address, None)));
                }
                Program::Running(status) => children.extend(running(ws, app, &people, status, look)),
            },
        },
    }
    frame_page("workspace-page-sync", children)
}

/// "Not set up yet": calm, with the one button that sets it up.
fn not_set_up(app: &RefAny) -> Dom {
    card(
        "workspace-sync-none",
        vec![
            heading(&t("azworkspace-sync-none-title")),
            plain(&t("azworkspace-sync-none-lead")),
            controls(vec![primary(app, "azworkspace-sync-add-storage", "workspace-sync-add-storage", Act::Sync(SyncAct::AddStorage))]),
        ],
    )
}

/// The cards of a program that runs.
fn running(ws: &Ws, app: &RefAny, people: &[String], status: &Status, look: &SyncLook) -> Vec<Dom> {
    let mut out = Vec::new();
    if look.result.as_ref().is_ok_and(|found| found.stopped) {
        out.push(card("workspace-sync-stopped", vec![pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Fail), plain(&ws_look::say(&code_words("stopped")))])]));
    }
    if status.state != "running" {
        let words = status.waiting.as_deref().map_or_else(|| t("azworkspace-sync-idle"), |code| ws_look::say(&code_words(code)));
        out.push(card("workspace-sync-waiting", vec![pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Warn), plain(&words)])]));
    }
    if let Some(code) = &status.last_error {
        out.push(card("workspace-sync-error", vec![pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Warn), plain(&ws_look::say(&code_words(code)))])]));
    }
    let statuses: Vec<&MailboxStatus> = people.iter().filter_map(|address| status.mailboxes.iter().find(|m| m.id == mailbox_id(address))).collect();
    for (i, address) in people.iter().enumerate() {
        let own = status.mailboxes.iter().find(|m| m.id == mailbox_id(address));
        out.push(setting_card(ws, app, i, address, own));
    }
    for (i, address) in people.iter().enumerate() {
        if let Some(own) = status.mailboxes.iter().find(|m| m.id == mailbox_id(address)) {
            if let Some(card) = backlog_card(ws, app, i, address, own) {
                out.push(card);
            }
        }
    }
    out.push(progress_card(&statuses, look));
    out.push(log_card(app, look));
    out
}

/// The words of a wait.
fn delay_words(seconds: u64) -> &'static str {
    match seconds {
        0 => "azworkspace-sync-delay-none",
        3600 => "azworkspace-sync-delay-hour",
        86_400 => "azworkspace-sync-delay-day",
        604_800 => "azworkspace-sync-delay-week",
        _ => "azworkspace-sync-delay-month",
    }
}

/// `act`, after a question: mail is deleted on the server.
fn asked(act: SyncAct) -> Act {
    Act::Ask(Box::new(Act::Sync(act)))
}

/// What can be done with the backup of one mailbox.
fn mailbox_commands(ws: &Ws, id: &str, address: &str, own: &MailboxStatus) -> Commands<Act> {
    let hold = |on: bool| Act::Sync(SyncAct::Hold(address.to_string(), on));
    let list = Commands::of(id, address);
    let list = if own.held {
        list.main(Command::new(format!("{id}-go-on"), "azworkspace-sync-go-on", "play_arrow", hold(false)))
    } else {
        list.with_some(setting_of(ws, address).delete_after_sync.then(|| Command::new(format!("{id}-stop"), "azworkspace-sync-stop", "pause", hold(true))))
    };
    list.with(crate::ws_mail_back::ask(ws, address, &format!("{id}-back")))
}

/// The setting of one mailbox: delete the copy on the server once it is safe, how long to wait,
/// and the stop button.
fn setting_card(ws: &Ws, app: &RefAny, index: usize, address: &str, own: Option<&MailboxStatus>) -> Dom {
    let setting = setting_of(ws, address);
    // the id holds the place of the mailbox in the list: an address has characters an id cannot take
    let id = format!("workspace-sync-{index}");
    let turn = SyncAct::Delete(address.to_string(), !setting.delete_after_sync);
    let turn = if setting.delete_after_sync { Act::Sync(turn) } else { asked(turn) };
    let mut rows = vec![heading(address), switch(app, &format!("{id}-on"), "azworkspace-sync-setting-title", setting.delete_after_sync, turn)];
    // the same words once: the cards of the other mailboxes hold only their own choice
    if index == 0 {
        rows.push(muted(&t("azworkspace-sync-setting-lead")));
    }
    if setting.delete_after_sync {
        rows.push(muted(&t("azworkspace-sync-wait-label")));
        let waits: Vec<Choice<Act>> = DELAYS.iter().map(|seconds| Choice::new(format!("{id}-wait-{seconds}"), delay_words(*seconds), Act::Sync(SyncAct::Delay(address.to_string(), *seconds)))).collect();
        let at = DELAYS.iter().position(|seconds| setting.delay_seconds == *seconds);
        rows.push(controls(vec![choice(app, &format!("{id}-wait"), "azworkspace-sync-wait-label", &waits, at)]));
    }
    if let Some(own) = own {
        if own.held {
            rows.push(muted(&t("azworkspace-sync-held")));
        }
        if let Some(code) = own.last_error.as_deref() {
            rows.push(pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Warn), muted(&ws_look::say(&code_words(code)))]));
        }
        rows.push(card_bar(app, &mailbox_commands(ws, &id, address, own)));
    } else {
        rows.push(pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Warn), muted(&t("azworkspace-sync-not-yet"))]).with_id(format!("{id}-not-yet").as_str()));
    }
    card(&id, rows)
}

/// What happens to the old mail, when the program found some, and the button that changes it.
fn backlog_card(ws: &Ws, app: &RefAny, index: usize, address: &str, own: &MailboxStatus) -> Option<Dom> {
    let setting = setting_of(ws, address);
    let id = format!("workspace-sync-old-{index}");
    // the total is 0 until the old mail was counted to its end
    if own.backlog_total == 0 {
        return None;
    }
    let count = Arg::from(own.backlog_total);
    let mut rows = vec![heading(&t("azworkspace-sync-old-title"))];
    match setting.backlog {
        Backlog::Undecided => {
            rows.push(plain(&t_args("azworkspace-sync-old-lead", &[("count", count)])));
            rows.push(controls(vec![
                primary(app, "azworkspace-sync-old-keep", &format!("{id}-keep"), Act::Sync(SyncAct::Backlog(address.to_string(), Backlog::Copy))),
                if setting.delete_after_sync {
                    button(app, "azworkspace-sync-old-delete", &format!("{id}-delete"), asked(SyncAct::Backlog(address.to_string(), Backlog::CopyDelete)))
                } else {
                    idle_button(app, "azworkspace-sync-old-delete", &format!("{id}-delete"), asked(SyncAct::Backlog(address.to_string(), Backlog::CopyDelete)), "azworkspace-sync-old-needs-delete")
                },
            ]));
        }
        Backlog::Copy => {
            rows.push(plain(&t_args("azworkspace-sync-old-kept", &[("count", count)])));
            if setting.delete_after_sync {
                rows.push(controls(vec![button(app, "azworkspace-sync-old-delete", &format!("{id}-delete"), asked(SyncAct::Backlog(address.to_string(), Backlog::CopyDelete)))]));
            }
        }
        Backlog::CopyDelete => {
            rows.push(plain(&t_args("azworkspace-sync-old-deleted", &[("count", count)])));
            rows.push(controls(vec![button(app, "azworkspace-sync-old-keep", &format!("{id}-keep"), Act::Sync(SyncAct::Backlog(address.to_string(), Backlog::Copy)))]));
        }
    }
    Some(card(&id, rows))
}

/// When the storage last confirmed a message: what the program says, or the last such line of the log (a
/// program before 0.5.0 says nothing).
fn last_copy(statuses: &[&MailboxStatus], journal: &[Event]) -> Option<u64> {
    let said = statuses.iter().filter_map(|s| s.last_verified_at);
    let logged = journal.iter().filter(|e| e.s == Step::Verified).map(|e| e.t);
    said.chain(logged).max()
}

/// What the copy did so far, over all mailboxes.
fn progress_card(statuses: &[&MailboxStatus], look: &SyncLook) -> Dom {
    let sum = totals(statuses);
    let journal = look.result.as_ref().map_or(&[][..], |found| found.journal.as_slice());
    let last = match last_copy(statuses, journal) {
        Some(at) => t_args("azworkspace-sync-last-copy", &[("ago", Arg::from(ws_look::ago_seconds(look.at.saturating_sub(at)).as_str()))]),
        None => t("azworkspace-sync-no-copy"),
    };
    let mut rows = vec![
        heading(&t("azworkspace-sync-progress-title")),
        plain(&last).with_id("workspace-sync-last-copy"),
        pieces::flex_row(
            "gap: 18px; flex-wrap: wrap;",
            vec![
                count_box("workspace-sync-count-copying", sum.seen + sum.sealed, "azworkspace-sync-count-copying"),
                count_box("workspace-sync-count-waiting", sum.verified, "azworkspace-sync-count-waiting"),
                count_box("workspace-sync-count-deleted", sum.deleted, "azworkspace-sync-count-deleted"),
                count_box("workspace-sync-count-kept", sum.kept, "azworkspace-sync-count-kept"),
            ],
        ),
    ];
    if sum.skipped + sum.failed > 0 {
        rows.push(pieces::flex_row(
            "gap: 8px; align-items: center;",
            vec![dot(Level::Warn), plain(&t_args("azworkspace-sync-problems", &[("count", Arg::from(sum.skipped + sum.failed))]))],
        ));
    }
    card("workspace-sync-progress", rows)
}

/// The last lines of the log.
fn log_card(app: &RefAny, look: &SyncLook) -> Dom {
    let found = look.result.as_ref().ok();
    let lines = found.map_or(&[][..], |l| l.journal.as_slice());
    let mut rows = vec![pieces::flex_row(
        "gap: 10px; align-items: center; flex-wrap: wrap;",
        vec![heading(&t("azworkspace-sync-log-title")), button(app, "azworkspace-sync-export", "workspace-sync-export", Act::Sync(SyncAct::Export))],
    )];
    if lines.is_empty() {
        rows.push(muted(&t("azworkspace-sync-log-empty")));
    }
    for (i, event) in lines.iter().enumerate() {
        let ago = ws_look::ago_seconds(look.at.saturating_sub(event.t));
        let mut words = t(step_words(event.s));
        if let Some(code) = event.c.as_deref().filter(|_| matches!(event.s, Step::Skipped | Step::Failed)) {
            words = format!("{words}: {}", ws_look::say(&code_words(code)));
        }
        let hash = if event.h.is_empty() { "--------" } else { event.h.as_str() };
        rows.push(
            pieces::flex_row(
                "gap: 10px; align-items: center; flex-wrap: wrap; padding: 6px 8px; border: 1px solid rgba(127, 127, 127, 0.3); border-radius: 6px;",
                vec![step_dot(event.s), muted(&ago), code(hash), plain(&words)],
            )
            .with_id(format!("workspace-sync-log-{i}").as_str()),
        );
    }
    card("workspace-sync-log", rows)
}

#[cfg(test)]
#[path = "ws_sync_test.rs"]
mod ws_sync_test;
