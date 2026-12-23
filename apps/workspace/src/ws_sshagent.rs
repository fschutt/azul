//! The key agent in the window, and what builds on it: the move of a key file into the keyring, the
//! replacement of a key on the hosts of the ssh config, the first sign-in with a server's password
//! and turning password sign-in off.
//!
//! - The agent (desktop, macOS and Linux) runs on a job of its own while the window runs. Its
//!   questions come back as answers of that job and wait in [`AgentUi::asks`]; the sheet's press
//!   sends the person's answer back. A question waits as long as the key's policy says (60 s by
//!   default); unanswered it is always a no.
//! - "Start at login" writes a login item that runs `AzWorkspace agent`: the agent without a window,
//!   with the keys the policy holds at login (by default those a program may use alone) and no
//!   questions: a question is a no, and for a key set to ask in the window AzWorkspace opens. The window's agent takes
//!   its socket over when it starts, and the one of the login item then ends.
//! - The keyring is reached only by work a press started.

use std::{
    path::{Path, PathBuf},
    sync::{mpsc::Sender, Arc},
};

use azul_storage::keyring::KeyringStore;
use azworkspace_core::{
    key_store::{load, KeyStore, MemoryKeyStore},
    limits::Limits,
    ssh::Target,
    ssh_agent_policy::{Answer, AtLogin, Confirm, KeyPolicy, LogLine, Peer, SignLog, ASK_SECONDS, ASK_SECONDS_MAX, ASK_SECONDS_MIN},
    ssh_keys::KeyRef,
    ssh_move::{self, Backup, MoveFs, Progress, RealFs},
    ssh_password,
    ssh_rotate,
    ssh_vault::{agent_keys, MovedKey},
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

use crate::{
    ws::{Sheet, Ws},
    ws_actions::{work, Effect},
    ws_jobs::{target_of, Next, WsJob},
    ws_keystore::KeyringKeys,
    ws_sshkeys::{SshAct, SshJob, SshSheet},
};

/// Lines of the signature log the Keys page shows.
pub(crate) const LOG_LINES: usize = 12;
/// Questions kept waiting at most; more are answered no at once.
pub(crate) const MAX_ASKS: usize = 16;

/// The agent while it runs: its socket, how many keys it holds, and the handle that stops it
/// (none in a sample run, which only shows it).
#[derive(Clone)]
pub(crate) struct RunningAgent {
    pub(crate) socket: PathBuf,
    pub(crate) keys: usize,
    #[cfg(unix)]
    pub(crate) control: Option<Arc<unix::Control>>,
}

impl std::fmt::Debug for RunningAgent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RunningAgent").field("socket", &self.socket).field("keys", &self.keys).finish_non_exhaustive()
    }
}

/// A question of the agent, as the sheet shows it, and where the answer goes.
#[derive(Clone, Debug)]
pub(crate) struct Asked {
    pub(crate) key: String,
    pub(crate) comment: String,
    /// The server's name when the host key is one of the workspace, else the host key's code, a
    /// file namespace, or empty (unknown).
    pub(crate) dest: String,
    pub(crate) dest_kind: DestKind,
    pub(crate) user: String,
    pub(crate) peer: Peer,
    pub(crate) reply: Sender<Answer>,
}

/// What a signature is for, as the sheet says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DestKind {
    Host,
    Forwarded,
    File,
    Unknown,
}

/// The texts typed for the keys. The secrets are cleared as soon as a job took them.
#[derive(Clone, Default)]
pub(crate) struct SshDrafts {
    pub(crate) passphrase: String,
    pub(crate) backup_pass: String,
    pub(crate) backup_again: String,
    pub(crate) backup_path: String,
    pub(crate) password: String,
}

impl std::fmt::Debug for SshDrafts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SshDrafts").field("backup_path", &self.backup_path).finish_non_exhaustive()
    }
}

/// The fields of the keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SshField {
    Passphrase,
    BackupPass,
    BackupAgain,
    BackupPath,
    Password,
}

impl SshDrafts {
    pub(crate) fn set(&mut self, field: SshField, text: &str) {
        let slot = match field {
            SshField::Passphrase => &mut self.passphrase,
            SshField::BackupPass => &mut self.backup_pass,
            SshField::BackupAgain => &mut self.backup_again,
            SshField::BackupPath => &mut self.backup_path,
            SshField::Password => &mut self.password,
        };
        slot.clear();
        slot.push_str(text);
    }

    #[cfg(test)]
    pub(crate) fn get(&self, field: SshField) -> &str {
        match field {
            SshField::Passphrase => &self.passphrase,
            SshField::BackupPass => &self.backup_pass,
            SshField::BackupAgain => &self.backup_again,
            SshField::BackupPath => &self.backup_path,
            SshField::Password => &self.password,
        }
    }
}

/// Takes a secret out of a draft: the draft is empty afterwards.
fn take(text: &mut String) -> Secret {
    let secret = Secret::new(text);
    text.clear();
    secret
}

/// Where a move stands in the sheet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MoveStep {
    Start,
    NeedsPassphrase,
    NotMoved(String),
    Backup,
    Test,
    Config,
    Delete,
    Done,
}

/// The backup the person picked in the sheet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BackupPick {
    File,
    Paper,
    Own,
}

/// The move in the sheet.
#[derive(Clone, Debug)]
pub(crate) struct MoveUi {
    pub(crate) path: String,
    pub(crate) hosts: Vec<String>,
    pub(crate) step: MoveStep,
    pub(crate) key: Option<KeyRef>,
    /// The paper code while the sheet shows it; dropped when the move goes on.
    pub(crate) paper: Option<String>,
    pub(crate) pick: Option<BackupPick>,
    /// Each host's test: `None` passed, else why not.
    pub(crate) tests: Vec<(String, Option<String>)>,
    pub(crate) progress: Progress,
}

/// What the window holds of the agent and the moves.
#[derive(Clone, Debug, Default)]
pub(crate) struct AgentUi {
    pub(crate) running: Option<RunningAgent>,
    pub(crate) starting: bool,
    pub(crate) asks: Vec<Asked>,
    pub(crate) log: Vec<LogLine>,
    pub(crate) moving: Option<MoveUi>,
    pub(crate) drafts: SshDrafts,
    /// Servers and key files with work running now.
    pub(crate) busy: Vec<String>,
}

/// The presses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AgentAct {
    Start,
    Stop,
    ReadLog,
    Reply(Reply),
    SetConfirm(String, Confirm),
    ToggleAutomation(String),
    ToggleAnyDestination(String),
    /// The wait of a question for this key, in seconds.
    SetWait(String, u32),
    SetAtLogin(String, AtLogin),
    LoginItem,
    MoveAsk(String),
    MoveContinue(String),
    MoveRead,
    MovePick(BackupPick),
    MoveSaveBackup,
    MovePaperDone,
    MoveOwnDone,
    MoveNoHost,
    MoveTest,
    MoveConfig,
    MoveDelete,
    WriteBack(String),
    RotateAsk(String),
    Rotate(String),
    FirstLoginAsk(String),
    FirstLogin(String),
    PasswordOffAsk(String),
    PasswordOff(String),
    PasswordOn(String),
}

/// The person's answer to a question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reply {
    Once,
    TenMinutes,
    Deny,
}

/// The sheets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AgentSheet {
    Ask,
    Move,
    Rotate { path: String },
    FirstLogin { server: String },
    PasswordOff { server: String },
}

pub(crate) fn name(sheet: &AgentSheet) -> &'static str {
    match sheet {
        AgentSheet::Ask => "ssh-agent-ask",
        AgentSheet::Move => "ssh-move",
        AgentSheet::Rotate { .. } => "ssh-rotate",
        AgentSheet::FirstLogin { .. } => "ssh-first-login",
        AgentSheet::PasswordOff { .. } => "ssh-password-off",
    }
}

/// The work.
#[derive(Clone)]
pub(crate) enum AgentJob {
    Run { socket: PathBuf, log: PathBuf, keys: Vec<(KeyRef, KeyPolicy)>, names: Vec<(String, String)>, keyring: Option<Arc<dyn KeyringStore>> },
    Keep { path: String, label: String, passphrase: Option<Secret>, keyring: Option<Arc<dyn KeyringStore>> },
    Backup { key: KeyRef, path: String, passphrase: Secret, keyring: Option<Arc<dyn KeyringStore>> },
    Test { hosts: Vec<String>, socket: PathBuf, public_file: PathBuf, public_line: String, reload: Option<RunningAgent>, keys: Vec<(KeyRef, KeyPolicy)>, keyring: Option<Arc<dyn KeyringStore>> },
    Config { ssh_dir: PathBuf, socket: PathBuf, hosts: Vec<String> },
    Delete { path: String },
    WriteBack { key: KeyRef, path: String, keyring: Option<Arc<dyn KeyringStore>> },
    Rotate { path: String, public_line: String, hosts: Vec<String> },
    FirstLogin { server: String, target: Target, key: KeyRef, password: Secret, services: crate::ws::Services, keyring: Option<Arc<dyn KeyringStore>> },
    Password { server: String, target: Target, off: bool, services: crate::ws::Services },
}

/// What the work came to.
#[derive(Clone, Debug)]
pub(crate) enum AgentAnswer {
    Started(RunningAgent),
    Asked(Asked),
    Stopped(Result<(), Words>),
    Kept { path: String, result: Result<Kept, Words> },
    BackedUp(Result<String, Words>),
    Tested(Vec<(String, Option<String>)>),
    Configured(Result<(), Words>),
    Deleted { path: String, result: Result<(), Words> },
    WrittenBack { fingerprint: String, result: Result<(), Words> },
    Rotated { path: String, result: Result<ssh_rotate::Rotated, Words> },
    FirstLogin { server: String, result: Result<(), Words> },
    Password { server: String, off: bool, result: Result<(), Words> },
}

/// A key file, read.
#[derive(Clone, Debug)]
pub(crate) enum Kept {
    Key { key: KeyRef, paper: Option<String> },
    NeedsPassphrase,
    NotMoved(String),
}

/// Whether an answer ends no "running": `Started` ended it, and what comes after it is of an agent that serves. An agent that could not
/// start says only `Stopped(Err)`, and that ends it.
pub(crate) fn is_progress(answer: &AgentAnswer) -> bool {
    match answer {
        AgentAnswer::Asked(_) | AgentAnswer::Stopped(Ok(())) => true,
        AgentAnswer::Stopped(Err(_))
        | AgentAnswer::Started(_)
        | AgentAnswer::Kept { .. }
        | AgentAnswer::BackedUp(_)
        | AgentAnswer::Tested(_)
        | AgentAnswer::Configured(_)
        | AgentAnswer::Deleted { .. }
        | AgentAnswer::WrittenBack { .. }
        | AgentAnswer::Rotated { .. }
        | AgentAnswer::FirstLogin { .. }
        | AgentAnswer::Password { .. } => false,
    }
}

fn home() -> Option<PathBuf> {
    azul::file::FilePath::get_home_dir().into_option().map(|p| PathBuf::from(p.inner.as_str()))
}

/// The agent's socket: `~/.ssh/azlin-agent/agent.sock` (short enough for the 104 bytes of a socket
/// path, beside OpenSSH's own `~/.ssh/agent`).
pub(crate) fn socket_in(home: &Path) -> PathBuf {
    home.join(".ssh").join("azlin-agent").join("agent.sock")
}

/// The signature log beside the workspace file.
pub(crate) fn log_in(dir: &Path) -> PathBuf {
    dir.join("ssh-signatures.jsonl")
}

fn store(keyring: Option<Arc<dyn KeyringStore>>) -> Box<dyn KeyStore> {
    match keyring {
        Some(keyring) => Box::new(KeyringKeys::new(keyring)),
        None => Box::new(MemoryKeyStore::new()),
    }
}

fn act(a: AgentAct) -> SshAct {
    SshAct::Agent(a)
}

/// The login item: its file and its text. macOS: a LaunchAgent; Linux: an autostart entry.
pub(crate) fn login_item(home: &Path, exe: &Path, macos: bool) -> (PathBuf, String) {
    let exe = exe.display().to_string();
    if macos {
        let escaped = exe.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        let text = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n  <key>Label</key><string>io.azlin.workspace.agent</string>\n  <key>ProgramArguments</key><array><string>{escaped}</string><string>agent</string></array>\n  <key>RunAtLoad</key><true/>\n</dict>\n</plist>\n"
        );
        (home.join("Library/LaunchAgents/io.azlin.workspace.agent.plist"), text)
    } else {
        // the Exec rules: \ " ` $ escaped inside the quotes, % doubled; then the file's own \ escape
        let mut quoted = String::new();
        for c in exe.chars() {
            match c {
                '\\' | '"' | '`' | '$' => {
                    quoted.push('\\');
                    quoted.push(c);
                }
                '%' => quoted.push_str("%%"),
                _ => quoted.push(c),
            }
        }
        let quoted = quoted.replace('\\', "\\\\");
        let text = format!("[Desktop Entry]\nType=Application\nName=Azlin Workspace key agent\nExec=\"{quoted}\" agent\nNoDisplay=true\nX-GNOME-Autostart-enabled=true\n");
        (home.join(".config/autostart/io.azlin.workspace.agent.desktop"), text)
    }
}

/// A press.
pub(crate) fn reduce(ws: &mut Ws, a: AgentAct, out: &mut Vec<Effect>) {
    let sample = ws.services.sample_dns.is_some();
    let keyring = ws.services.keyring_for_jobs();
    match a {
        AgentAct::Start => {
            if ws.ssh_ui.agent.running.is_some() || ws.ssh_ui.agent.starting || sample {
                return;
            }
            let Some(home) = home() else { return };
            let keys = agent_keys(&ws.workspace);
            let names = ws.workspace.servers.iter().filter_map(|s| Some((s.host_key.clone()?, s.name.clone()))).collect();
            ws.ssh_ui.agent.starting = true;
            let job = AgentJob::Run { socket: socket_in(&home), log: log_in(&ws.dir), keys, names, keyring };
            work(ws, "azworkspace-busy-agent", job_of(job), out);
        }
        AgentAct::Stop => {
            #[cfg(unix)]
            if let Some(control) = ws.ssh_ui.agent.running.as_ref().and_then(|r| r.control.clone()) {
                control.stop();
            }
            ws.ssh_ui.agent.running = None;
            for asked in ws.ssh_ui.agent.asks.drain(..) {
                let _ = asked.reply.send(Answer::Deny);
            }
        }
        AgentAct::ReadLog => ws.ssh_ui.agent.log = SignLog::new(log_in(&ws.dir)).newest(LOG_LINES),
        AgentAct::Reply(reply) => {
            if ws.ssh_ui.agent.asks.is_empty() {
                return;
            }
            let asked = ws.ssh_ui.agent.asks.remove(0);
            let answer = match reply {
                Reply::Once => Answer::AllowOnce,
                Reply::TenMinutes => Answer::AllowForMinutes(10),
                Reply::Deny => Answer::Deny,
            };
            let _ = asked.reply.send(answer);
            ws.sheet = if ws.ssh_ui.agent.asks.is_empty() { Sheet::None } else { Sheet::Ssh(SshSheet::Agent(AgentSheet::Ask)) };
            ws.ssh_ui.agent.log = SignLog::new(log_in(&ws.dir)).newest(LOG_LINES);
        }
        AgentAct::SetConfirm(fp, confirm) => set_policy(ws, &fp, |p| p.confirm = confirm, out),
        AgentAct::ToggleAutomation(fp) => set_policy(ws, &fp, |p| p.automation = !p.automation, out),
        AgentAct::ToggleAnyDestination(fp) => set_policy(ws, &fp, |p| p.automation_any_destination = !p.automation_any_destination, out),
        AgentAct::SetWait(fp, seconds) => set_policy(ws, &fp, |p| p.ask_seconds = if seconds == ASK_SECONDS { 0 } else { seconds.clamp(ASK_SECONDS_MIN, ASK_SECONDS_MAX) }, out),
        AgentAct::SetAtLogin(fp, at_login) => set_policy(ws, &fp, |p| p.at_login = at_login, out),
        AgentAct::LoginItem => {
            let on = !ws.workspace.ssh.agent_at_login;
            if !sample {
                let (Some(home), Ok(exe)) = (home(), std::env::current_exe()) else { return };
                let (path, text) = login_item(&home, &exe, cfg!(target_os = "macos"));
                let written = if on {
                    path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| RealFs.replace(&path, text.as_bytes()))
                } else {
                    std::fs::remove_file(&path).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) })
                };
                if let Err(e) = written {
                    ws.notice = Some(Words::new("azworkspace-agent-login-failed").arg("reason", e.to_string()));
                    return;
                }
            }
            ws.workspace.ssh.agent_at_login = on;
            out.push(Effect::Save);
        }
        AgentAct::MoveAsk(path) => {
            let hosts = ws.ssh_ui.audit.as_ref().and_then(|r| r.keys.iter().find(|k| k.path == path)).map(|k| k.hosts.clone()).unwrap_or_default();
            ws.ssh_ui.agent.moving = Some(MoveUi { path, hosts, step: MoveStep::Start, key: None, paper: None, pick: None, tests: Vec::new(), progress: Progress::default() });
            ws.sheet = Sheet::Ssh(SshSheet::Agent(AgentSheet::Move));
        }
        AgentAct::MoveContinue(fp) => {
            let Some(moved) = ws.workspace.ssh.moved.iter().find(|m| m.key.fingerprint.as_deref() == Some(fp.as_str())) else { return };
            let p = &moved.progress;
            let step = if p.deleted {
                MoveStep::Done
            } else if p.backup.is_none() {
                MoveStep::Backup
            } else if p.passed.is_empty() && !p.no_host {
                MoveStep::Test
            } else if !p.config_written && !p.no_host {
                MoveStep::Config
            } else {
                MoveStep::Delete
            };
            ws.ssh_ui.agent.moving = Some(MoveUi { path: moved.file.clone(), hosts: moved.hosts.clone(), step, key: Some(moved.key.clone()), paper: None, pick: None, tests: Vec::new(), progress: p.clone() });
            ws.sheet = Sheet::Ssh(SshSheet::Agent(AgentSheet::Move));
        }
        AgentAct::MoveRead => {
            let Some(moving) = &ws.ssh_ui.agent.moving else { return };
            let passphrase = (!ws.ssh_ui.agent.drafts.passphrase.is_empty()).then(|| take(&mut ws.ssh_ui.agent.drafts.passphrase));
            let label = Path::new(&moving.path).file_name().map_or_else(|| "key".to_string(), |n| n.to_string_lossy().into_owned());
            let job = AgentJob::Keep { path: moving.path.clone(), label, passphrase, keyring };
            work(ws, "azworkspace-busy-move", job_of(job), out);
        }
        AgentAct::MovePick(pick) => {
            if let Some(moving) = ws.ssh_ui.agent.moving.as_mut() {
                moving.pick = Some(pick);
            }
        }
        AgentAct::MoveSaveBackup => {
            let Some(key) = ws.ssh_ui.agent.moving.as_ref().and_then(|m| m.key.clone()) else { return };
            let drafts = &mut ws.ssh_ui.agent.drafts;
            if drafts.backup_pass != drafts.backup_again {
                ws.notice = Some(Words::new("azworkspace-keymove-backup-differ"));
                return;
            }
            let path = drafts.backup_path.trim().to_string();
            if path.is_empty() {
                ws.notice = Some(Words::new("azworkspace-keymove-backup-no-path"));
                return;
            }
            drafts.backup_again.clear();
            let passphrase = take(&mut drafts.backup_pass);
            work(ws, "azworkspace-busy-move", job_of(AgentJob::Backup { key, path, passphrase, keyring }), out);
        }
        AgentAct::MovePaperDone => finish_backup(ws, Backup::Paper, out),
        AgentAct::MoveOwnDone => finish_backup(ws, Backup::Own, out),
        AgentAct::MoveNoHost => {
            if let Some(moving) = ws.ssh_ui.agent.moving.as_mut() {
                moving.progress.no_host = true;
                moving.step = MoveStep::Delete;
            }
            keep_progress(ws, out);
        }
        AgentAct::MoveTest => {
            let (Some(moving), Some(home)) = (&ws.ssh_ui.agent.moving, home()) else { return };
            let Some(running) = ws.ssh_ui.agent.running.clone() else {
                ws.notice = Some(Words::new("azworkspace-keymove-agent-first"));
                return;
            };
            let Some(public_line) = moving.key.as_ref().and_then(|k| k.public_line.clone()) else { return };
            let job = AgentJob::Test {
                hosts: moving.hosts.clone(),
                socket: socket_in(&home),
                public_file: PathBuf::from(format!("{}.pub", moving.path)),
                public_line,
                reload: Some(running),
                keys: agent_keys(&ws.workspace),
                keyring,
            };
            work(ws, "azworkspace-busy-move-test", job_of(job), out);
        }
        AgentAct::MoveConfig => {
            let (Some(moving), Some(home)) = (&ws.ssh_ui.agent.moving, home()) else { return };
            let job = AgentJob::Config { ssh_dir: home.join(".ssh"), socket: socket_in(&home), hosts: moving.hosts.clone() };
            work(ws, "azworkspace-busy-move", job_of(job), out);
        }
        AgentAct::MoveDelete => {
            let Some(moving) = &ws.ssh_ui.agent.moving else { return };
            if !moving.progress.may_delete() {
                return;
            }
            let job = AgentJob::Delete { path: moving.path.clone() };
            work(ws, "azworkspace-busy-move", job_of(job), out);
        }
        AgentAct::WriteBack(fp) => {
            let Some(moved) = ws.workspace.ssh.moved.iter().find(|m| m.key.fingerprint.as_deref() == Some(fp.as_str())) else { return };
            let job = AgentJob::WriteBack { key: moved.key.clone(), path: moved.file.clone(), keyring };
            work(ws, "azworkspace-busy-move", job_of(job), out);
        }
        AgentAct::RotateAsk(path) => ws.sheet = Sheet::Ssh(SshSheet::Agent(AgentSheet::Rotate { path })),
        AgentAct::Rotate(path) => {
            ws.sheet = Sheet::None;
            let hosts = ws.ssh_ui.audit.as_ref().and_then(|r| r.keys.iter().find(|k| k.path == path)).map(|k| k.hosts.iter().filter(|h| !h.contains(['*', '?', '!'])).cloned().collect()).unwrap_or_default();
            let public_line = std::fs::read_to_string(format!("{path}.pub")).unwrap_or_default().trim().to_string();
            if sample || ws.ssh_ui.agent.busy.contains(&path) {
                return;
            }
            ws.ssh_ui.agent.busy.push(path.clone());
            work(ws, "azworkspace-busy-rotate", job_of(AgentJob::Rotate { path, public_line, hosts }), out);
        }
        AgentAct::FirstLoginAsk(server) => ws.sheet = Sheet::Ssh(SshSheet::Agent(AgentSheet::FirstLogin { server })),
        AgentAct::FirstLogin(server) => {
            ws.sheet = Sheet::None;
            let password = take(&mut ws.ssh_ui.agent.drafts.password);
            let (Some(target), Some(key)) = (target_of(ws, &server), ws.workspace.server(&server).and_then(|s| s.key.clone())) else { return };
            let job = AgentJob::FirstLogin { server: server.clone(), target, key, password, services: ws.services_for(&server), keyring };
            work(ws, "azworkspace-busy-first-login", job_of(job), out);
        }
        AgentAct::PasswordOffAsk(server) => ws.sheet = Sheet::Ssh(SshSheet::Agent(AgentSheet::PasswordOff { server })),
        AgentAct::PasswordOff(server) => password_job(ws, server, true, out),
        AgentAct::PasswordOn(server) => password_job(ws, server, false, out),
    }
}

fn password_job(ws: &mut Ws, server: String, off: bool, out: &mut Vec<Effect>) {
    ws.sheet = Sheet::None;
    let Some(target) = target_of(ws, &server) else { return };
    let job = AgentJob::Password { server: server.clone(), target, off, services: ws.services_for(&server) };
    work(ws, "azworkspace-busy-sign-in", job_of(job), out);
}

fn job_of(job: AgentJob) -> WsJob {
    WsJob::Ssh(Box::new(SshJob::Agent(Box::new(job))))
}

fn set_policy(ws: &mut Ws, fp: &str, change: impl FnOnce(&mut KeyPolicy), out: &mut Vec<Effect>) {
    let current = agent_keys(&ws.workspace).into_iter().find(|(k, _)| k.fingerprint.as_deref() == Some(fp)).map(|(_, p)| p).unwrap_or_default();
    let policy = ws.workspace.ssh.policies.entry(fp.to_string()).or_insert(current);
    change(policy);
    #[cfg(unix)]
    if let Some(control) = ws.ssh_ui.agent.running.as_ref().and_then(|r| r.control.clone()) {
        control.vault.set_policy(fp, policy.clone());
    }
    out.push(Effect::Save);
}

fn finish_backup(ws: &mut Ws, backup: Backup, out: &mut Vec<Effect>) {
    if let Some(moving) = ws.ssh_ui.agent.moving.as_mut() {
        moving.progress.backup = Some(backup);
        moving.paper = None;
        moving.step = MoveStep::Test;
    }
    keep_progress(ws, out);
}

/// Writes the sheet's progress into the moved key of the workspace.
fn keep_progress(ws: &mut Ws, out: &mut Vec<Effect>) {
    let Some(moving) = &ws.ssh_ui.agent.moving else { return };
    let Some(fp) = moving.key.as_ref().and_then(|k| k.fingerprint.clone()) else { return };
    if let Some(moved) = ws.workspace.ssh.moved.iter_mut().find(|m| m.key.fingerprint.as_deref() == Some(fp.as_str())) {
        moved.progress = moving.progress.clone();
        out.push(Effect::Save);
    }
}

/// Runs the work. `emit` carries the agent's start and its questions while it runs.
pub(crate) fn run(job: AgentJob, limits: &Limits, emit: &mut dyn FnMut(AgentAnswer)) -> AgentAnswer {
    match job {
        AgentJob::Run { socket, log, keys, names, keyring } => run_agent(socket, log, keys, names, keyring, emit),
        AgentJob::Keep { path, label, passphrase, keyring } => AgentAnswer::Kept { result: keep(&path, &label, passphrase.as_ref(), keyring), path },
        AgentJob::Backup { key, path, passphrase, keyring } => AgentAnswer::BackedUp(backup(&key, &path, &passphrase, keyring)),
        AgentJob::Test { hosts, socket, public_file, public_line, reload, keys, keyring } => {
            #[cfg(unix)]
            if let Some(control) = reload.and_then(|r| r.control) {
                let _ = control.vault.replace_from(store(keyring).as_ref(), &keys);
            }
            #[cfg(not(unix))]
            let _ = (reload, keys, keyring);
            if !RealFs.exists(&public_file) {
                let _ = RealFs.write_new(&public_file, format!("{public_line}\n").as_bytes());
            }
            let tests = hosts.iter().map(|h| (h.clone(), ssh_move::TestLogin::try_host(&ssh_move::SshProgram, h, &socket, &public_file).err())).collect();
            AgentAnswer::Tested(tests)
        }
        AgentJob::Config { ssh_dir, socket, hosts } => {
            let now = azul_appkit::update::unix_now();
            AgentAnswer::Configured(ssh_move::write_config(&RealFs, &ssh_dir, &socket, &hosts, now).map(|_| ()))
        }
        AgentJob::Delete { path } => {
            let result = RealFs.wipe(Path::new(&path)).map_err(|e| Words::new("azworkspace-keymove-delete-failed").arg("path", path.as_str()).arg("reason", e.to_string()));
            AgentAnswer::Deleted { path, result }
        }
        AgentJob::WriteBack { key, path, keyring } => {
            let result = key.store_name().ok_or_else(|| Words::new("azworkspace-agent-key-not-kept").arg("key", key.label.as_str())).and_then(|name| load(store(keyring).as_ref(), &name)).and_then(|pem| ssh_move::write_back(&RealFs, Path::new(&path), pem.expose()));
            AgentAnswer::WrittenBack { fingerprint: key.fingerprint.unwrap_or_default(), result }
        }
        AgentJob::Rotate { path, public_line, hosts } => {
            let result = ssh_rotate::rotate(&ssh_rotate::SshShell, &RealFs, Path::new(&path), &public_line, &hosts);
            AgentAnswer::Rotated { path, result }
        }
        AgentJob::FirstLogin { server, target, key, password, services, keyring } => {
            let result = first_login(&target, &key, password, &services, keyring, limits);
            AgentAnswer::FirstLogin { server, result }
        }
        AgentJob::Password { server, target, off, services } => {
            let result = if off { ssh_password::turn_off_password(services.ssh.as_ref(), &target, limits) } else { ssh_password::turn_on_password(services.ssh.as_ref(), &target, limits) };
            AgentAnswer::Password { server, off, result }
        }
    }
}

fn first_login(target: &Target, key: &KeyRef, password: Secret, services: &crate::ws::Services, keyring: Option<Arc<dyn KeyringStore>>, limits: &Limits) -> Outcome<()> {
    let name = key.store_name().ok_or_else(|| Words::new("azworkspace-agent-key-not-kept").arg("key", key.label.as_str()))?;
    let secret = load(store(keyring).as_ref(), &name)?;
    let now = azul_appkit::update::unix_now();
    let with_password = azworkspace_core::ssh_russh::RusshSsh::new(&secret, None, now)?.with_password(password);
    ssh_password::first_login(&with_password, services.ssh.as_ref(), target, key.public_line.as_deref().unwrap_or_default(), limits)
}

fn keep(path: &str, label: &str, passphrase: Option<&Secret>, keyring: Option<Arc<dyn KeyringStore>>) -> Result<Kept, Words> {
    let file = Path::new(path);
    match ssh_move::read_private(&RealFs, file, passphrase.map(Secret::expose))? {
        ssh_move::Readable::NeedsPassphrase => Ok(Kept::NeedsPassphrase),
        ssh_move::Readable::NotMoved(algorithm) => Ok(Kept::NotMoved(algorithm)),
        ssh_move::Readable::Ready { pem, public_line, algorithm } => {
            let key = ssh_move::keep_in_store(store(keyring).as_ref(), label, file, &pem, &public_line, &algorithm)?;
            let paper = ssh_move::paper_code(&pem).map(|p| p.to_string());
            Ok(Kept::Key { key, paper })
        }
    }
}

fn backup(key: &KeyRef, path: &str, passphrase: &Secret, keyring: Option<Arc<dyn KeyringStore>>) -> Result<String, Words> {
    let name = key.store_name().ok_or_else(|| Words::new("azworkspace-agent-key-not-kept").arg("key", key.label.as_str()))?;
    let pem = load(store(keyring).as_ref(), &name)?;
    let text = ssh_move::backup_seal(pem.expose(), key.fingerprint.as_deref().unwrap_or_default(), &key.label, passphrase.expose(), &ssh_move::BACKUP_COST)?;
    RealFs.write_new(Path::new(path), text.as_bytes()).map_err(|e| Words::new("azworkspace-keymove-backup-write-failed").arg("path", path).arg("reason", e.to_string()))?;
    Ok(path.to_string())
}

#[cfg(unix)]
fn run_agent(socket: PathBuf, log: PathBuf, keys: Vec<(KeyRef, KeyPolicy)>, names: Vec<(String, String)>, keyring: Option<Arc<dyn KeyringStore>>, emit: &mut dyn FnMut(AgentAnswer)) -> AgentAnswer {
    unix::run(&socket, log, &keys, &names, store(keyring).as_ref(), emit)
}

#[cfg(not(unix))]
fn run_agent(_socket: PathBuf, _log: PathBuf, _keys: Vec<(KeyRef, KeyPolicy)>, _names: Vec<(String, String)>, _keyring: Option<Arc<dyn KeyringStore>>, _emit: &mut dyn FnMut(AgentAnswer)) -> AgentAnswer {
    AgentAnswer::Stopped(Err(Words::new("azworkspace-agent-not-here")))
}

/// An answer.
pub(crate) fn apply(ws: &mut Ws, answer: AgentAnswer) -> Next {
    let agent = &mut ws.ssh_ui.agent;
    match answer {
        AgentAnswer::Started(running) => {
            agent.starting = false;
            agent.running = Some(running);
            agent.log = SignLog::new(log_in(&ws.dir)).newest(LOG_LINES);
            Next::default()
        }
        AgentAnswer::Asked(asked) => {
            if agent.asks.len() >= MAX_ASKS {
                let _ = asked.reply.send(Answer::Deny);
                return Next::default();
            }
            agent.asks.push(asked);
            if matches!(ws.sheet, Sheet::None) {
                ws.sheet = Sheet::Ssh(SshSheet::Agent(AgentSheet::Ask));
            }
            Next::default()
        }
        AgentAnswer::Stopped(result) => {
            agent.starting = false;
            agent.running = None;
            for asked in agent.asks.drain(..) {
                let _ = asked.reply.send(Answer::Deny);
            }
            if matches!(ws.sheet, Sheet::Ssh(SshSheet::Agent(AgentSheet::Ask))) {
                ws.sheet = Sheet::None;
            }
            if let Err(words) = result {
                ws.notice = Some(words);
            }
            Next::default()
        }
        AgentAnswer::Kept { path, result } => {
            let Some(moving) = agent.moving.as_mut().filter(|m| m.path == path) else { return Next::default() };
            match result {
                Ok(Kept::NeedsPassphrase) => moving.step = MoveStep::NeedsPassphrase,
                Ok(Kept::NotMoved(algorithm)) => moving.step = MoveStep::NotMoved(algorithm),
                Ok(Kept::Key { key, paper }) => {
                    moving.progress.kept = true;
                    moving.key = Some(key.clone());
                    moving.paper = paper;
                    moving.step = MoveStep::Backup;
                    let moved = MovedKey { key, file: path, hosts: moving.hosts.clone(), moved_at: azul_appkit::update::unix_now(), progress: moving.progress.clone() };
                    if !ws.workspace.ssh.put_moved(moved) {
                        ws.notice = Some(Words::new("azworkspace-keymove-too-many"));
                    }
                    return Next::save();
                }
                Err(words) => ws.notice = Some(words),
            }
            Next::default()
        }
        AgentAnswer::BackedUp(result) => {
            match result {
                Ok(path) => {
                    let mut out = Vec::new();
                    finish_backup(ws, Backup::File { path }, &mut out);
                    return Next::save();
                }
                Err(words) => ws.notice = Some(words),
            }
            Next::default()
        }
        AgentAnswer::Tested(tests) => {
            if let Some(moving) = agent.moving.as_mut() {
                moving.progress.passed = tests.iter().filter(|(_, p)| p.is_none()).map(|(h, _)| h.clone()).collect();
                if !moving.progress.passed.is_empty() {
                    moving.step = MoveStep::Config;
                }
                moving.tests = tests;
            }
            let mut out = Vec::new();
            keep_progress(ws, &mut out);
            Next::save()
        }
        AgentAnswer::Configured(result) => {
            match result {
                Ok(()) => {
                    if let Some(moving) = agent.moving.as_mut() {
                        moving.progress.config_written = true;
                        moving.step = MoveStep::Delete;
                    }
                    let mut out = Vec::new();
                    keep_progress(ws, &mut out);
                    return Next::save();
                }
                Err(words) => ws.notice = Some(words),
            }
            Next::default()
        }
        AgentAnswer::Deleted { path, result } => {
            match result {
                Ok(()) => {
                    if let Some(moving) = agent.moving.as_mut().filter(|m| m.path == path) {
                        moving.progress.deleted = true;
                        moving.step = MoveStep::Done;
                    }
                    let mut out = Vec::new();
                    keep_progress(ws, &mut out);
                    ws.notice = Some(Words::new("azworkspace-keymove-done").arg("path", path.as_str()));
                    return Next::save();
                }
                Err(words) => ws.notice = Some(words),
            }
            Next::default()
        }
        AgentAnswer::WrittenBack { fingerprint, result } => {
            match result {
                Ok(()) => {
                    if let Some(moved) = ws.workspace.ssh.moved.iter_mut().find(|m| m.key.fingerprint.as_deref() == Some(fingerprint.as_str())) {
                        moved.progress.deleted = false;
                        let file = moved.file.clone();
                        ws.notice = Some(Words::new("azworkspace-keymove-written-back").arg("path", file.as_str()));
                    }
                    return Next::save();
                }
                Err(words) => ws.notice = Some(words),
            }
            Next::default()
        }
        AgentAnswer::Rotated { path, result } => {
            agent.busy.retain(|p| *p != path);
            ws.notice = Some(match result {
                Ok(done) if done.replaced => Words::new("azworkspace-rotate-done").arg("path", path.as_str()).arg("type", done.algorithm.as_str()),
                Ok(done) => {
                    let failed: Vec<String> = done.hosts.iter().filter(|h| h.problem.is_some()).map(|h| h.host.clone()).collect();
                    Words::new("azworkspace-rotate-kept").arg("path", path.as_str()).arg("hosts", failed.join(", "))
                }
                Err(words) => words,
            });
            Next::default()
        }
        AgentAnswer::FirstLogin { server, result } => {
            let name = ws.workspace.server(&server).map(|s| s.name.clone()).unwrap_or_default();
            ws.notice = Some(match result {
                Ok(()) => Words::new("azworkspace-first-login-done").arg("server", name.as_str()),
                Err(words) => words,
            });
            Next::default()
        }
        AgentAnswer::Password { server, off, result } => {
            let name = ws.workspace.server(&server).map(|s| s.name.clone()).unwrap_or_default();
            ws.notice = Some(match result {
                Ok(()) if off => Words::new("azworkspace-password-off-done").arg("server", name.as_str()),
                Ok(()) => Words::new("azworkspace-password-on-done").arg("server", name.as_str()),
                Err(words) => words,
            });
            Next::default()
        }
    }
}

/// `AzWorkspace agent`: the agent without a window, for the login item. It holds the keys whose
/// policy says so ([`KeyPolicy::held_at_login`]) and asks nothing (a question is a no). It ends when the window's
/// agent takes its socket over. The exit code: 0 done, 1 no keys or no socket.
#[cfg(unix)]
pub(crate) fn headless(dir: PathBuf) -> i32 {
    let services = crate::ws::Services::real();
    let ws = Ws::open(dir.clone(), services.clone());
    let keys: Vec<(KeyRef, KeyPolicy)> = agent_keys(&ws.workspace).into_iter().filter(|(_, p)| p.held_at_login()).collect();
    let Some(home) = home() else { return 1 };
    if keys.is_empty() {
        eprintln!("[workspace agent] no key is held at login: nothing to serve");
        return 1;
    }
    let keyring: Arc<dyn KeyringStore> = services.keyring.clone();
    unix::headless(&socket_in(&home), log_in(&dir), &keys, KeyringKeys::new(keyring))
}

#[cfg(not(unix))]
pub(crate) fn headless(_dir: PathBuf) -> i32 {
    eprintln!("[workspace agent] the key agent runs on macOS and Linux");
    1
}

#[cfg(unix)]
pub(crate) mod unix {
    use std::{
        os::unix::fs::MetadataExt,
        path::{Path, PathBuf},
        sync::{
            atomic::{AtomicBool, Ordering},
            mpsc::{channel, Receiver, RecvTimeoutError, Sender},
            Arc, Mutex,
        },
        time::{Duration, Instant},
    };

    use azworkspace_core::{
        key_store::KeyStore,
        ssh_agent_policy::{answer_within, Answer, AtLogin, Grants, KeyPolicy, SignLog},
        ssh_agent_proto::Destination,
        ssh_agent_server::{start, Agent, Asker, KeyVault, Question},
        ssh_keys::{fingerprint, KeyRef},
        words::Words,
    };

    use super::{AgentAnswer, Asked, DestKind, RunningAgent};

    /// The handle of a running agent.
    pub(crate) struct Control {
        stop: AtomicBool,
        pub(crate) vault: Arc<KeyVault>,
    }

    impl Control {
        pub(crate) fn stop(&self) {
            self.stop.store(true, Ordering::SeqCst);
            self.vault.lock();
        }
    }

    /// Questions go over a channel to the job's thread, which hands them to the window.
    struct ChannelAsker {
        to_window: Mutex<Sender<(Question, Sender<Answer>)>>,
    }

    impl Asker for ChannelAsker {
        fn ask(&self, question: &Question) -> Answer {
            let (reply, answer) = channel();
            let sent = self.to_window.lock().map(|tx| tx.send((question.clone(), reply)).is_ok()).unwrap_or(false);
            if !sent {
                return Answer::Deny;
            }
            answer_within(&answer, Duration::from_secs(u64::from(question.wait_seconds)))
        }
    }

    /// No window: every question is a no. For a key set to ask in the window, AzWorkspace opens (at
    /// most once a minute) so the person can start its agent and try again.
    struct NoAsker {
        window_keys: Vec<String>,
        exe: Option<PathBuf>,
        opened: Mutex<Option<Instant>>,
    }

    impl Asker for NoAsker {
        fn ask(&self, question: &Question) -> Answer {
            if let Some(exe) = &self.exe {
                if self.window_keys.contains(&question.key) {
                    if let Ok(mut opened) = self.opened.lock() {
                        if opened.is_none_or(|at| at.elapsed() >= Duration::from_secs(60)) {
                            *opened = Some(Instant::now());
                            let _ = std::process::Command::new(exe).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
                        }
                    }
                }
            }
            Answer::Deny
        }
    }

    fn now() -> u64 {
        azul_appkit::update::unix_now()
    }

    fn asked(question: Question, reply: Sender<Answer>, names: &[(String, String)]) -> Asked {
        let (dest, dest_kind, user) = match &question.dest {
            Destination::Host { host_key, user, forwarded } => {
                let fp = fingerprint(host_key);
                let name = names.iter().find(|(f, _)| *f == fp).map_or(fp, |(_, n)| n.clone());
                (name, if *forwarded { DestKind::Forwarded } else { DestKind::Host }, user.clone())
            }
            Destination::File { namespace } => (namespace.clone(), DestKind::File, String::new()),
            Destination::Unknown => (String::new(), DestKind::Unknown, String::new()),
        };
        Asked { key: question.key, comment: question.comment, dest, dest_kind, user, peer: question.peer, reply }
    }

    /// The agent of the window: runs until the window stops it.
    pub(crate) fn run(socket: &Path, log: PathBuf, keys: &[(KeyRef, KeyPolicy)], names: &[(String, String)], store: &dyn KeyStore, emit: &mut dyn FnMut(AgentAnswer)) -> AgentAnswer {
        let (vault, problems) = KeyVault::load(store, keys);
        if vault.is_empty() {
            return AgentAnswer::Stopped(Err(problems.into_iter().next().unwrap_or_else(|| Words::new("azworkspace-agent-no-keys"))));
        }
        let vault = Arc::new(vault);
        let (tx, rx): (Sender<(Question, Sender<Answer>)>, Receiver<(Question, Sender<Answer>)>) = channel();
        let agent = Arc::new(Agent { vault: vault.clone(), asker: Arc::new(ChannelAsker { to_window: Mutex::new(tx) }), log: Some(SignLog::new(log)), grants: Mutex::new(Grants::default()), now: Box::new(now) });
        let running = match start(socket, agent) {
            Ok(running) => running,
            Err(words) => return AgentAnswer::Stopped(Err(words)),
        };
        let control = Arc::new(Control { stop: AtomicBool::new(false), vault: vault.clone() });
        emit(AgentAnswer::Started(RunningAgent { socket: socket.to_path_buf(), keys: vault.len(), control: Some(control.clone()) }));
        loop {
            if control.stop.load(Ordering::SeqCst) {
                break;
            }
            match rx.recv_timeout(Duration::from_millis(300)) {
                Ok((question, reply)) => emit(AgentAnswer::Asked(asked(question, reply, names))),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        running.stop();
        vault.lock();
        AgentAnswer::Stopped(Ok(()))
    }

    /// The agent of the login item: no window, no question; ends when its socket is taken over.
    pub(crate) fn headless(socket: &Path, log: PathBuf, keys: &[(KeyRef, KeyPolicy)], store: impl KeyStore) -> i32 {
        let (vault, problems) = KeyVault::load(&store, keys);
        for words in &problems {
            eprintln!("[workspace agent] {}", words.key);
        }
        if vault.is_empty() {
            return 1;
        }
        let window_keys: Vec<String> = keys.iter().filter(|(_, p)| p.at_login == AtLogin::AskInWindow).filter_map(|(k, _)| k.fingerprint.clone()).collect();
        let asker = NoAsker { window_keys, exe: std::env::current_exe().ok(), opened: Mutex::new(None) };
        let agent = Arc::new(Agent { vault: Arc::new(vault), asker: Arc::new(asker), log: Some(SignLog::new(log)), grants: Mutex::new(Grants::default()), now: Box::new(now) });
        let running = match start(socket, agent) {
            Ok(running) => running,
            Err(words) => {
                eprintln!("[workspace agent] {}", words.key);
                return 1;
            }
        };
        let ours = std::fs::symlink_metadata(socket).map(|m| m.ino()).ok();
        loop {
            std::thread::sleep(Duration::from_secs(5));
            let now_there = std::fs::symlink_metadata(socket).map(|m| m.ino()).ok();
            if now_there != ours {
                // the window's agent took the socket: leave its file alone
                std::mem::forget(running);
                return 0;
            }
        }
    }
}

#[cfg(test)]
#[path = "ws_sshagent_test.rs"]
mod ws_sshagent_test;
