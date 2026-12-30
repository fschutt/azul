//! SSH keys in the window: where to put a new key at a hosting company, the move of a server to the
//! hybrid post-quantum key, the removal of its old Ed25519 line behind a confirmation, and what the
//! page of the keys knows of the keys of this computer.
//!
//! The keyring is touched only by work a press started: the key upgrade follows the look at a
//! server (which the person started by adding or checking it), and the removal needs its own press.
//! The look at the keys of this computer starts by itself when the page of the keys is opened
//! ([`opened`]), never with the window; it reads files only, no keyring. A sample run reads no file of
//! the computer: its audit is [`sample_audit`].

use std::{path::PathBuf, sync::Arc};

use azul_storage::keyring::KeyringStore;
use azworkspace_core::{
    checks::{Check, Level},
    key_list::{self, ListedKey, UsedOn},
    key_store::{KeyStore, MemoryKeyStore},
    limits::Limits,
    ssh_audit::{self, AuditInput, AuditLimits, AuditReport, AuditedKey, ConfigIssue, KeyIssue, RealFs},
    ssh_keys::{is_post_quantum, openssh_takes_hybrid, KeyRef},
    ssh_upgrade::{self, KeyWay},
    ssh_vault::{id_of, Listed, Name},
    words::Words,
};

use crate::{
    ws::{Services, Sheet, Ws},
    ws_actions::{work, work_quietly, Act, Effect},
    ws_jobs::{Next, WsJob, WsResult},
    ws_key_records::Records,
    ws_key_way::ToServer,
    ws_key_work::{logins_without, Login},
    ws_keystore::KeyringKeys,
    ws_nav::{self, Section, View},
    ws_sign_out::{Kind, Left},
};

/// What the window holds of the SSH keys.
#[derive(Clone, Debug, Default)]
pub(crate) struct SshUi {
    /// The hosting company whose steps the form shows.
    pub(crate) provider: Option<String>,
    /// What the last look at the keys of this computer found.
    pub(crate) audit: Option<AuditReport>,
    /// A look is on its way.
    pub(crate) looking: bool,
    /// The key whose details are open.
    pub(crate) open: Option<OpenKey>,
    /// The notes about the config of ssh are unfolded.
    pub(crate) config_open: bool,
    /// The servers whose key is being moved to the hybrid now.
    pub(crate) upgrading: Vec<String>,
    /// The keys that are being replaced on their servers now, by their ids in the list.
    pub(crate) replacing: Vec<String>,
    /// Replaced keys that go off their servers as soon as the new ones are written down ([`crate::ws_key_work::after_save`]).
    pub(crate) old_lines: Vec<crate::ws_key_work::OldLines>,
    pub(crate) drafts: crate::ws_key_work::SshDrafts,
    /// The sheet of the lock down of a server. It goes on without the sheet when somebody closes that.
    pub(crate) lock: Option<crate::ws_orders::LockUi>,
    /// Another signing key for this computer, after the recovery code.
    pub(crate) new_key: crate::ws_new_key::NewKeyUi,
    /// Whose orders each server takes, by the id of the server, as it said when this window last asked it.
    pub(crate) signers: std::collections::BTreeMap<String, azworkspace_core::server_orders::signers::Signers>,
    /// The servers on which the key of this computer opens a shell for a script.
    pub(crate) shells: std::collections::BTreeMap<String, crate::ws_orders::OpenShell>,
    /// The servers that kept an old program for orders: its version, and why it stayed when that is known.
    pub(crate) old_programs: std::collections::BTreeMap<String, Vec<azworkspace_core::words::Words>>,
    /// The public lines shown whole (by the line itself); every other long line is shortened.
    pub(crate) whole_keys: Vec<String>,
}

impl SshUi {
    /// Work on a key was dropped before it began: the page does not wait for it.
    pub(crate) fn never_began(&mut self, job: &crate::ws_key_work::KeyJob) {
        match job {
            crate::ws_key_work::KeyJob::Replace { key, .. } => self.replacing.retain(|id| id != key),
            // the servers name the old key, with the button that takes it off
            crate::ws_key_work::KeyJob::TakeOldOff { lines, .. } => self.replacing.retain(|id| *id != lines.id),
            crate::ws_key_work::KeyJob::Lock(job) => {
                self.lock = None;
                crate::ws_orders::never_closed(&mut self.shells, job);
            }
            crate::ws_key_work::KeyJob::NewKey(_) => self.new_key = crate::ws_new_key::NewKeyUi::default(),
            crate::ws_key_work::KeyJob::Make { .. }
            | crate::ws_key_work::KeyJob::Put { .. }
            | crate::ws_key_work::KeyJob::Delete { .. }
            | crate::ws_key_work::KeyJob::Protect { .. }
            | crate::ws_key_work::KeyJob::WriteBack { .. }
            | crate::ws_key_work::KeyJob::FirstLogin { .. } => {}
        }
    }

    /// The person signed out: what was typed and what was open goes, and the next opening of the page looks again.
    pub(crate) fn signed_out(&mut self) {
        self.drafts = crate::ws_key_work::SshDrafts::default();
        self.open = None;
        self.looking = false;
        self.lock = None;
        self.new_key = crate::ws_new_key::NewKeyUi::default();
    }
}

/// A key whose details are open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OpenKey {
    /// Its id in the list.
    pub(crate) id: String,
    pub(crate) from: OpenedFrom,
}

/// Where a key was opened, and where "Back" goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum OpenedFrom {
    List,
    /// The page of this server.
    Server(String),
}

/// A public line longer than this is shown shortened (a hybrid key is about 1,800 characters).
pub(crate) const SHORT_KEY_CHARS: usize = 120;
/// Lines shown whole at most; an older choice is forgotten first.
const MAX_WHOLE_KEYS: usize = 8;

/// The public line as the page shows it: whole when short or asked for, else the type, the start
/// and the end of the key and the comment.
#[must_use]
pub(crate) fn shown_key(line: &str, whole: bool) -> String {
    if whole || line.chars().count() <= SHORT_KEY_CHARS {
        return line.to_string();
    }
    let mut parts = line.splitn(3, ' ');
    let (kind, body, comment) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    let chars: Vec<char> = body.chars().collect();
    if chars.len() <= 48 {
        return line.to_string();
    }
    let start: String = chars.iter().take(32).collect();
    let end: String = chars.iter().skip(chars.len() - 16).collect();
    format!("{kind} {start}\u{2026}{end} {comment}").trim_end().to_string()
}

/// The presses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SshAct {
    /// The steps of this hosting company (`None`: no company chosen).
    PickProvider(Option<String>),
    /// The details of a key, on the page of the keys.
    OpenKey(OpenKey),
    /// Back to where the key was opened.
    CloseKey,
    /// The page of a server that uses the open key.
    OpenServer(String),
    /// Unfolds the notes about the config of ssh, or folds them.
    ConfigNotes,
    /// "Remove the Ed25519 key from the server": the question first.
    AskRemoveClassical(String),
    /// "Remove it": the person confirmed.
    RemoveClassical(String),
    /// What changes a key or a sign-in.
    Key(crate::ws_key_work::KeyAct),
    /// "Show the whole key" / "Show less" for this public line.
    WholeKey(String),
}

/// The sheets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SshSheet {
    /// "Remove the Ed25519 key from <server>?"
    RemoveClassical { server: String },
    Key(crate::ws_key_work::KeySheet),
}

/// The name of a sheet in the state of the scenarios.
pub(crate) fn name(sheet: &SshSheet) -> &'static str {
    match sheet {
        SshSheet::RemoveClassical { .. } => "ssh-remove-classical",
        SshSheet::Key(sheet) => crate::ws_key_work::name(sheet),
    }
}

/// The work of a press, on a worker.
#[derive(Clone)]
pub(crate) enum SshJob {
    /// Reads `~/.ssh`, its config and the agent (`sample`: reads nothing, answers [`sample_audit`]).
    Audit { sample: bool },
    /// Moves `server` from `current` to a hybrid key. `stays`: the logins that go on with the key they have.
    Upgrade { server: String, way: ToServer, current: KeyRef, stays: Vec<Login>, services: Services, keyring: Option<Arc<dyn KeyringStore>> },
    /// Takes the line of `old` off `server`, signed in with `keep`.
    RemoveClassical { server: String, way: ToServer, old: KeyRef, keep: KeyRef, then: OldKey, stays: Vec<Login>, services: Services, keyring: Option<Arc<dyn KeyringStore>> },
    Key(Box<crate::ws_key_work::KeyJob>),
}

/// What becomes of an old key when its server no longer lets it in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OldKey {
    /// Nothing else is known to use it: it goes out of the keychain.
    Deleted,
    /// It stays: another server lets it in, it is a file, it waits for a new server, or azproxy or azci signs in with it.
    Stays,
}

impl SshJob {
    /// Whether it only looks at this computer. No page waits for it.
    pub(crate) const fn is_look(&self) -> bool {
        matches!(self, SshJob::Audit { .. })
    }

    /// What it does, as far as a sign-out goes.
    pub(crate) const fn kind(&self) -> Kind {
        match self {
            SshJob::Audit { .. } => Kind::Looks,
            SshJob::Upgrade { .. } | SshJob::RemoveClassical { .. } | SshJob::Key(_) => Kind::Changes,
        }
    }

    /// What is told when a sign-out drops it.
    pub(crate) fn left(&self) -> Left {
        match self {
            SshJob::Key(job) => job.left(),
            SshJob::Audit { .. } | SshJob::Upgrade { .. } | SshJob::RemoveClassical { .. } => Left::Keys,
        }
    }
}

/// What the work came to.
#[derive(Clone, Debug)]
pub(crate) enum SshAnswer {
    Audited(AuditReport),
    Upgraded { server: String, result: Result<KeyRef, Words> },
    Removed { server: String, result: Result<OldKey, Words> },
    Key(crate::ws_key_work::KeyAnswer),
}

/// The home folder of the person, from azul's file facade (the one reader of the environment).
fn home_dir() -> Option<PathBuf> {
    azul::file::FilePath::get_home_dir().into_option().map(|p| PathBuf::from(p.inner.as_str()))
}

fn key_store(keyring: Option<Arc<dyn KeyringStore>>) -> Box<dyn KeyStore> {
    match keyring {
        Some(keyring) => Box::new(KeyringKeys::new(keyring)),
        None => Box::new(MemoryKeyStore::new()),
    }
}

/// Every key that the app makes, or takes into the keychain, comes through here, whatever page asked for it: from then on it is in the
/// list, also when that page is closed or its server is gone again. A key in a file is found by the look at this computer.
pub(crate) fn note_key(ws: &mut Ws, key: &KeyRef, name: Name) -> Listed {
    if key.store_name().is_none() {
        return Listed::Known;
    }
    let listed = ws.workspace.ssh.keep(key, name, key.generated.then(azul_appkit::update::unix_now));
    if listed == Listed::NoRoom {
        ws.notice = Some(crate::ws_key_work::too_many());
    }
    listed
}

/// A server got this key. One that has no name yet is called like the server.
pub(crate) fn server_has(ws: &mut Ws, key: &KeyRef, name: &str) {
    note_key(ws, key, Name::Fixed(name.to_string()));
}

/// The keys as the page lists them: those of the workspace, and those of this computer as far as they were looked at.
#[must_use]
pub(crate) fn listed(ws: &Ws) -> Vec<ListedKey> {
    key_list::keys(&ws.workspace, ws.ssh_ui.audit.as_ref())
}

/// The key with this id in the list.
#[must_use]
pub(crate) fn listed_key(ws: &Ws, id: &str) -> Option<ListedKey> {
    listed(ws).into_iter().find(|key| key.id == id)
}

/// The place of the page of the keys among the views of its section.
pub(crate) fn tab() -> usize {
    ws_nav::place_of(View::Keys).map_or(0, |(_, number)| number)
}

/// The section that the page of the keys is in.
pub(crate) const PLACE: Section = Section::Settings;

/// The press that opens the page of the keys.
#[must_use]
pub(crate) fn open_page() -> Act {
    Act::OpenView(PLACE, tab())
}

/// The page of the keys was opened: the list shows, and this computer is looked at beside it. What is wrong stands at its key when it is
/// known.
pub(crate) fn opened(ws: &mut Ws, out: &mut Vec<Effect>) {
    ws.ssh_ui.open = None;
    if let Some(job) = look_job(ws) {
        work_quietly(ws, job, out);
    }
}

/// One step back on a phone: from a key to where it was opened, from the list to the page of the settings that opens it.
pub(crate) fn step_back(ws: &mut Ws) {
    match ws.ssh_ui.open.take().map(|key| key.from) {
        Some(OpenedFrom::Server(server)) => {
            ws.open_section(Section::Servers);
            ws.server_open = ws.workspace.server(&server).map(|server| server.id.clone());
        }
        Some(OpenedFrom::List) => {}
        None => {
            ws.open_section(PLACE);
            ws.tab = ws_nav::place_of(View::Advanced).map_or(0, |(_, number)| number);
        }
    }
}

/// Goes to the page of a server; to the list of the servers when it is gone.
fn open_server(ws: &mut Ws, server: String, out: &mut Vec<Effect>) {
    ws.ssh_ui.open = None;
    ws.open_section(Section::Servers);
    if ws.workspace.server(&server).is_some() {
        out.extend(crate::ws_actions::reduce(ws, Act::OpenServer(server)));
    } else {
        ws.server_open = None;
    }
}

/// The look at the keys of this computer; `None` while one is on its way.
#[must_use]
pub(crate) fn look_job(ws: &mut Ws) -> Option<WsJob> {
    if ws.ssh_ui.looking {
        return None;
    }
    ws.ssh_ui.looking = true;
    Some(WsJob::Ssh(Box::new(SshJob::Audit { sample: ws.services.sample_dns.is_some() })))
}

/// Runs the work. `emit` gets what the servers said of themselves.
pub(crate) fn run(job: SshJob, limits: &Limits, emit: &mut dyn FnMut(WsResult)) -> SshAnswer {
    match job {
        SshJob::Key(job) => SshAnswer::Key(crate::ws_key_work::run(*job, limits, emit)),
        SshJob::Audit { sample: true } => SshAnswer::Audited(sample_audit()),
        SshJob::Audit { sample: false } => {
            let Some(home) = home_dir() else { return SshAnswer::Audited(AuditReport::default()) };
            let caps = AuditLimits::default();
            let input = AuditInput { ssh_dir: home.join(".ssh"), home, agent_lines: ssh_audit::agent_lines(caps.agent_keys) };
            SshAnswer::Audited(ssh_audit::audit(&RealFs, &input, &caps))
        }
        SshJob::Upgrade { server, way, current, stays, services, keyring } => {
            let store = key_store(keyring);
            let with = |key: &KeyRef| -> Box<dyn KeyWay> { Box::new(way.with_key(&services, key)) };
            let result = ssh_upgrade::upgrade_to_hybrid(&way.with_key(&services, &current), way.host(), &current, store.as_ref(), &with).inspect(|new| {
                // the old key opens the server until the person takes it off, and that asks for the records again
                let _later = crate::ws_key_work::records_follow(services.proxy_home.as_deref(), &current, new, &stays);
            });
            way.tell(emit);
            SshAnswer::Upgraded { server, result }
        }
        SshJob::RemoveClassical { server, way, old, keep, then, stays, services, keyring } => {
            let result = crate::ws_key_work::records_follow(services.proxy_home.as_deref(), &old, &keep, &stays)
                .and_then(|()| way.with_key(&services, &keep).take_out(old.public_line.as_deref().unwrap_or_default()))
                .and_then(|()| match (then, old.store_name()) {
                    // a machine of azci on the same server signs in to an account of its own, and only with this key
                    (OldKey::Deleted, Some(_)) if crate::ws_key_work::others_sign_in(&Records::of(&services), &old) => Ok(OldKey::Stays),
                    (OldKey::Deleted, Some(name)) => key_store(keyring).remove(&name).map(|()| then),
                    (OldKey::Deleted, None) | (OldKey::Stays, _) => Ok(then),
                });
            way.tell(emit);
            SshAnswer::Removed { server, result }
        }
    }
}

/// A press.
pub(crate) fn reduce(ws: &mut Ws, act: SshAct, out: &mut Vec<Effect>) {
    match act {
        SshAct::PickProvider(provider) => ws.ssh_ui.provider = provider,
        SshAct::WholeKey(line) => {
            let whole = &mut ws.ssh_ui.whole_keys;
            if let Some(at) = whole.iter().position(|l| *l == line) {
                whole.remove(at);
            } else {
                if whole.len() >= MAX_WHOLE_KEYS {
                    whole.remove(0);
                }
                whole.push(line);
            }
        }
        SshAct::OpenKey(key) => {
            if ws.view() != View::Keys {
                out.extend(crate::ws_actions::reduce(ws, open_page()));
            }
            ws.ssh_ui.open = Some(key);
        }
        SshAct::CloseKey => match ws.ssh_ui.open.take().map(|key| key.from) {
            Some(OpenedFrom::Server(server)) => open_server(ws, server, out),
            Some(OpenedFrom::List) | None => {}
        },
        SshAct::OpenServer(server) => open_server(ws, server, out),
        SshAct::ConfigNotes => ws.ssh_ui.config_open = !ws.ssh_ui.config_open,
        SshAct::Key(act) => crate::ws_key_work::reduce(ws, act, out),
        SshAct::AskRemoveClassical(server) => ws.sheet = Sheet::Ssh(SshSheet::RemoveClassical { server }),
        SshAct::RemoveClassical(server) => {
            ws.sheet = Sheet::None;
            let Some(entry) = ws.workspace.server(&server) else { return };
            let (Some(old), Some(keep)) = (entry.classical_key.clone(), entry.key.clone()) else { return };
            let Some(way) = ToServer::to(ws, &server) else { return };
            let elsewhere = |used: &UsedOn| !matches!(used, UsedOn::Server { id, .. } if *id == server);
            let is_used = listed_key(ws, &id_of(&old)).is_some_and(|key| key.used_on.iter().any(elsewhere) || key.file().is_some());
            // its public half may be at the company that sets up the next server
            let is_used = is_used || crate::ws_key_work::waits(ws, &id_of(&old));
            let then = if is_used { OldKey::Stays } else { OldKey::Deleted };
            let stays = logins_without(ws, &[server.as_str()]);
            let job = SshJob::RemoveClassical { server: server.clone(), way, old, keep, then, stays, services: ws.services_for(&server), keyring: ws.services.keyring_for_jobs() };
            work(ws, "azworkspace-busy-key", WsJob::Ssh(Box::new(job)), out);
        }
    }
}

/// The line of the sign-in key of a server after a look, and the move to the hybrid key when the
/// server takes it and the key is one the app made (a key the person brought stays theirs).
pub(crate) fn after_look(ws: &mut Ws, server: &str, openssh: &str) -> Option<WsJob> {
    let entry = ws.workspace.server_mut(server)?;
    entry.openssh = openssh.to_string();
    let key = entry.key.clone()?;
    entry.checks.retain(|c| !c.id.starts_with("auth-key"));
    entry.checks.push(ssh_upgrade::auth_check(&key, openssh));
    // a server has a place for one old key: the one that is still on it goes first
    let is_free = entry.classical_key.is_none();
    let movable = is_free && openssh_takes_hybrid(openssh) && key.generated && key.store_name().is_some() && !is_post_quantum(&key.algorithm);
    if !movable || ws.ssh_ui.upgrading.iter().any(|s| s == server) {
        return None;
    }
    let way = ToServer::to(ws, server)?;
    ws.ssh_ui.upgrading.push(server.to_string());
    let stays = logins_without(ws, &[server]);
    Some(WsJob::Ssh(Box::new(SshJob::Upgrade { server: server.to_string(), way, current: key, stays, services: ws.services_for(server), keyring: ws.services.keyring_for_jobs() })))
}

/// An answer.
pub(crate) fn apply(ws: &mut Ws, answer: SshAnswer) -> Next {
    match answer {
        SshAnswer::Key(answer) => crate::ws_key_work::apply(ws, answer),
        SshAnswer::Audited(report) => {
            ws.ssh_ui.looking = false;
            ws.ssh_ui.audit = Some(report);
            Next::default()
        }
        SshAnswer::Upgraded { server, result } => {
            ws.ssh_ui.upgrading.retain(|s| *s != server);
            let Some(entry) = ws.workspace.server_mut(&server) else { return Next::default() };
            entry.checks.retain(|c| !c.id.starts_with("auth-key"));
            match result {
                Ok(new) => {
                    entry.checks.push(ssh_upgrade::auth_check(&new, &entry.openssh));
                    let name = entry.name.clone();
                    let old = entry.key.replace(new.clone());
                    entry.classical_key.clone_from(&old);
                    let called = old.and_then(|old| ws.workspace.ssh.kept_key(&id_of(&old)).map(|kept| kept.name.clone())).unwrap_or_else(|| Name::Fixed(name.clone()));
                    ws.notice = Some(Words::new("azworkspace-ssh-upgraded").arg("server", &name));
                    note_key(ws, &new, called);
                }
                Err(words) => entry.checks.push(Check::new("auth-key-classical", Level::Warn, words)),
            }
            Next::save()
        }
        SshAnswer::Removed { server, result } => {
            match result {
                Ok(then) => {
                    let old = ws.workspace.server_mut(&server).and_then(|entry| entry.classical_key.take());
                    match (then, old) {
                        (OldKey::Deleted, Some(old)) => ws.workspace.ssh.forget(&id_of(&old)),
                        (OldKey::Stays, Some(old)) => ws.workspace.ssh.note_off(&id_of(&old), &server),
                        (OldKey::Deleted | OldKey::Stays, None) => {}
                    }
                    ws.notice = Some(Words::new("azworkspace-ssh-classical-removed"));
                }
                Err(words) => ws.notice = Some(words),
            }
            Next::save()
        }
    }
}

/// The look of the sample run: a computer with three keys, made up here (no file is read, no key exists).
#[must_use]
pub(crate) fn sample_audit() -> AuditReport {
    let key = |path: &str, algorithm: &str, bits: Option<u32>, hosts: &[&str], issues: &[KeyIssue]| {
        let body: String = path.bytes().cycle().map(|b| char::from(b'A' + b % 26)).take(43).collect();
        AuditedKey {
            path: path.to_string(),
            algorithm: algorithm.to_string(),
            bits,
            fingerprint: Some(format!("SHA256:{body}")),
            public_line: Some(format!("{algorithm} AAAA{body} anna@laptop")),
            comment: "anna@laptop".to_string(),
            modified: 1_700_000_000,
            hosts: hosts.iter().map(|h| (*h).to_string()).collect(),
            in_agent: false,
            issues: issues.to_vec(),
        }
    };
    AuditReport {
        keys: vec![
            key("~/.ssh/id_ed25519", "ssh-ed25519", None, &["*"], &[KeyIssue::NoPassword]),
            key("~/.ssh/old_dsa", "ssh-dss", Some(1024), &[], &[KeyIssue::Broken]),
            key("~/.ssh/work_rsa", "ssh-rsa", Some(2048), &["build", "vps"], &[KeyIssue::Readable { mode: 0o644 }, KeyIssue::Short { bits: 2048 }]),
        ],
        config: vec![ConfigIssue::HostsNotChecked { hosts: vec!["*".to_string()] }, ConfigIssue::KeyMissing { file: "~/.ssh/gone".to_string(), hosts: vec!["old-box".to_string()] }],
        configs: vec!["~/.ssh/config".to_string()],
        truncated: false,
    }
}

#[cfg(test)]
#[path = "ws_sshkeys_test.rs"]
mod ws_sshkeys_test;
