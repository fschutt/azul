//! What a press on the page of the keys changes in the keychain, in a file of this computer or on a server: a key is made, put on a
//! server, replaced on every server that it opens, deleted, or written back to its file; the first sign-in with the password of a server
//! puts the key there, and passwords are turned off or on.
//!
//! Every one of them starts with a press and runs on a worker. The keychain is read only for the key that the press is about. A key is
//! deleted in one place only ([`KeyAct::Delete`]), behind the question that names the servers it opens.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use azul_storage::keyring::KeyringStore;
use azworkspace_core::{
    key_files,
    key_list::can_be_put,
    key_store::{load, KeyStore, MemoryKeyStore},
    limits::Limits,
    ssh::{Output, Target},
    ssh_audit,
    ssh_keys::{self, KeyRef, OwnKey},
    ssh_move::{self, RealFs},
    ssh_password,
    ssh_rotate::{self, End, Reach, Replaced, SignIn, Spot, SpotState},
    ssh_upgrade,
    ssh_vault::{id_of, Listed, Name},
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

use crate::{
    ws::{Services, Sheet, Ws},
    ws_actions::{work, Effect},
    ws_jobs::{target_of, Next, WsJob},
    ws_keystore::KeyringKeys,
    ws_sshkeys::{listed_key, look_job, note_key, OpenKey, OpenedFrom, SshJob, SshSheet},
};

/// What is typed for the keys. A secret is cleared as soon as a job took it.
#[derive(Clone, Default)]
pub(crate) struct SshDrafts {
    pub(crate) password: String,
    /// The name of the new key.
    pub(crate) name: String,
    /// The file of a key of the person's own.
    pub(crate) file: String,
    /// The password of that key.
    pub(crate) file_password: String,
}

/// How the person gives a key of his own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum OwnWay {
    #[default]
    File,
    Text,
}

impl std::fmt::Debug for SshDrafts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SshDrafts").finish_non_exhaustive()
    }
}

/// The fields of the keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SshField {
    /// The password of a server, for the first sign-in.
    Password,
    /// The name of a new key.
    Name,
    /// The file of a key of the person's own.
    File,
    /// The password of that key.
    FilePassword,
}

impl SshDrafts {
    pub(crate) fn set(&mut self, field: SshField, text: &str) {
        let slot = match field {
            SshField::Password => &mut self.password,
            SshField::Name => &mut self.name,
            SshField::File => &mut self.file,
            SshField::FilePassword => &mut self.file_password,
        };
        slot.clear();
        slot.push_str(text);
    }

    #[cfg(test)]
    pub(crate) fn get(&self, field: SshField) -> &str {
        match field {
            SshField::Password => &self.password,
            SshField::Name => &self.name,
            SshField::File => &self.file,
            SshField::FilePassword => &self.file_password,
        }
    }
}

/// Takes a secret out of a draft: the draft is empty afterwards.
fn take(text: &mut String) -> Secret {
    let secret = Secret::new(text);
    text.clear();
    secret
}

/// The presses. A key is named by its id on the page, a server by its id in the workspace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum KeyAct {
    NewAsk,
    /// Makes a key with the name that was typed.
    New,
    PutAsk(String),
    /// Puts the public half of a key on a server, with the key that the app signs in with.
    Put { key: String, server: String },
    DeleteAsk(String),
    Delete(String),
    /// Closes the file of a key to the other users of this computer.
    Protect(String),
    /// The same for the folder of the keys.
    ProtectFolder(String),
    /// The server that is being added gets this key.
    UseForServer(String),
    /// A key of the person's own comes from a file, or as a text.
    OwnBy(OwnWay),
    /// "Save as file again": a key of the keychain goes back to the file it was in.
    WriteBack(String),
    ReplaceAsk(String),
    Replace(String),
    FirstLoginAsk(String),
    FirstLogin(String),
    PasswordOffAsk(String),
    PasswordOff(String),
    PasswordOn(String),
}

/// The sheets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum KeySheet {
    New,
    Put { key: String },
    Delete { key: String },
    Replace { key: String },
    FirstLogin { server: String },
    PasswordOff { server: String },
}

pub(crate) const fn name(sheet: &KeySheet) -> &'static str {
    match sheet {
        KeySheet::New => "ssh-new-key",
        KeySheet::Put { .. } => "ssh-put-key",
        KeySheet::Delete { .. } => "ssh-delete-key",
        KeySheet::Replace { .. } => "ssh-rotate",
        KeySheet::FirstLogin { .. } => "ssh-first-login",
        KeySheet::PasswordOff { .. } => "ssh-password-off",
    }
}

/// Whether a server takes passwords.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Passwords {
    Off,
    On,
}

/// What is closed to the other users of this computer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Closed {
    File,
    Folder,
}

/// The way to the servers of a replace: a host of the config of ssh with the person's own ssh, a server of the workspace as the app
/// signs in to it.
#[derive(Clone)]
pub(crate) struct Ways {
    services: Services,
    targets: BTreeMap<String, Target>,
}

/// How long one of the small scripts of a replace may take.
const SCRIPT_TIME: Duration = Duration::from_secs(60);

impl Reach for Ways {
    fn run(&self, spot: &Spot, with: SignIn<'_>, script: &str) -> Result<Output, String> {
        match (spot, with) {
            (Spot::Host(host), SignIn::File(file)) => ssh_rotate::own_ssh(host, file, script),
            // `ListedKey::replaced_on` names no host for a key of the keychain
            (Spot::Host(host), SignIn::Kept(_)) => Err(host.clone()),
            (Spot::Server { id, .. }, with) => {
                let target = self.targets.get(id).ok_or_else(|| id.clone())?;
                let (ssh, key_path) = match with {
                    SignIn::File(file) => (self.services.ssh.clone(), file.to_path_buf()),
                    SignIn::Kept(key) => (self.services.for_key(Some(key)).ssh, PathBuf::from(&key.path)),
                };
                ssh.run(&Target { key_path, ..target.clone() }, script, SCRIPT_TIME).map_err(|words| words.key)
            }
        }
    }
}

/// Where the key that is replaced lies.
#[derive(Clone)]
pub(crate) enum Old {
    File { path: String, public_line: String },
    Kept { key: KeyRef, keyring: Option<Arc<dyn KeyringStore>> },
}

/// The work.
#[derive(Clone)]
pub(crate) enum KeyJob {
    Make { name: String, keyring: Option<Arc<dyn KeyringStore>> },
    Put { key: String, public_line: String, server: String, target: Target, services: Services },
    /// `kept`: it is in the keychain. `files`: it lies there.
    Delete { key: String, fingerprint: Option<String>, kept: Option<KeyRef>, files: Vec<String>, keyring: Option<Arc<dyn KeyringStore>> },
    Protect { what: Closed, paths: Vec<String> },
    WriteBack { key: KeyRef, path: String, keyring: Option<Arc<dyn KeyringStore>> },
    Replace { key: String, name: String, old: Box<Old>, spots: Vec<Spot>, ways: Box<Ways> },
    FirstLogin { server: String, target: Target, key: KeyRef, password: Secret, services: Services, keyring: Option<Arc<dyn KeyringStore>> },
    Passwords { server: String, target: Target, to: Passwords, services: Services },
}

/// What the work came to.
#[derive(Clone, Debug)]
pub(crate) enum KeyAnswer {
    Made { name: String, result: Result<KeyRef, Words> },
    Put { key: String, server: String, result: Result<(), Words> },
    Deleted { key: String, result: Result<(), Words> },
    Protected { result: Result<(), Words> },
    WrittenBack { fingerprint: String, result: Result<(), Words> },
    /// `records`: whether azproxy's records of the servers name the new key.
    Replaced { key: String, name: String, result: Result<Replaced, Words>, records: Result<(), Words> },
    FirstLogin { server: String, result: Result<(), Words> },
    Passwords { server: String, to: Passwords, result: Result<(), Words> },
}

fn store(keyring: Option<Arc<dyn KeyringStore>>) -> Box<dyn KeyStore> {
    match keyring {
        Some(keyring) => Box::new(KeyringKeys::new(keyring)),
        None => Box::new(MemoryKeyStore::new()),
    }
}

fn job_of(job: KeyJob) -> WsJob {
    WsJob::Ssh(Box::new(SshJob::Key(Box::new(job))))
}

fn open_sheet(ws: &mut Ws, sheet: KeySheet) {
    ws.sheet = Sheet::Ssh(SshSheet::Key(sheet));
}

/// A press.
pub(crate) fn reduce(ws: &mut Ws, act: KeyAct, out: &mut Vec<Effect>) {
    let keyring = ws.services.keyring_for_jobs();
    match act {
        KeyAct::NewAsk if !ws.workspace.ssh.has_room() => ws.notice = Some(too_many()),
        KeyAct::NewAsk => {
            ws.ssh_ui.drafts.name.clear();
            ws.notice = None;
            open_sheet(ws, KeySheet::New);
        }
        KeyAct::New => {
            let name: String = ws.ssh_ui.drafts.name.trim().chars().take(ws.limits.name_chars).collect();
            if name.is_empty() {
                ws.notice = Some(Words::new("azworkspace-key-name-empty"));
                return;
            }
            ws.ssh_ui.drafts.name.clear();
            ws.notice = None;
            ws.sheet = Sheet::None;
            work(ws, "azworkspace-busy-key", job_of(KeyJob::Make { name, keyring }), out);
        }
        KeyAct::PutAsk(key) => open_sheet(ws, KeySheet::Put { key }),
        KeyAct::Put { key: id, server } => {
            ws.sheet = Sheet::None;
            let Some(key) = listed_key(ws, &id) else { return };
            let is_open = ws.workspace.server(&server).is_some_and(|server| can_be_put(&key, server).is_ok());
            let (true, Some(public_line), Some(target)) = (is_open, key.public_line, target_of(ws, &server)) else { return };
            let services = ws.services_for(&server);
            work(ws, "azworkspace-busy-key-put", job_of(KeyJob::Put { key: id, public_line, server, target, services }), out);
        }
        KeyAct::DeleteAsk(key) => open_sheet(ws, KeySheet::Delete { key }),
        KeyAct::Delete(id) => {
            ws.sheet = Sheet::None;
            // the sheet does not open for a key that must stay; between the question and the answer a server may have got it
            let Some(key) = listed_key(ws, &id).filter(|key| key.may_be_deleted().is_ok()) else { return };
            let files = key.files().map(str::to_string).collect();
            let kept = key.is_kept().then(|| kept_ref(ws, &id)).flatten();
            work(ws, "azworkspace-busy-key-delete", job_of(KeyJob::Delete { key: id, fingerprint: key.fingerprint, kept, files, keyring }), out);
        }
        KeyAct::Protect(id) => {
            if let Some(key) = listed_key(ws, &id) {
                protect(ws, Closed::File, key.files().map(str::to_string).collect(), out);
            }
        }
        KeyAct::ProtectFolder(path) => protect(ws, Closed::Folder, vec![path], out),
        KeyAct::UseForServer(id) => {
            if let Some(key) = kept_ref(ws, &id) {
                if ws.onboarding_open {
                    ws.pending_key = Some(key);
                } else {
                    crate::ws_vm_picker::take_own(ws, key);
                }
            }
        }
        KeyAct::OwnBy(way) => ws.ssh_ui.own = way,
        KeyAct::WriteBack(fingerprint) => {
            let Some(moved) = ws.workspace.ssh.moved.iter().find(|moved| moved.key.fingerprint.as_ref() == Some(&fingerprint)) else { return };
            let job = KeyJob::WriteBack { key: moved.key.clone(), path: moved.file.clone(), keyring };
            work(ws, "azworkspace-busy-move", job_of(job), out);
        }
        KeyAct::ReplaceAsk(key) => open_sheet(ws, KeySheet::Replace { key }),
        KeyAct::Replace(id) => {
            ws.sheet = Sheet::None;
            // the old key stays in the list beside the new one
            if !ws.workspace.ssh.has_room() {
                ws.notice = Some(too_many());
                return;
            }
            let Some(key) = listed_key(ws, &id) else { return };
            let (Ok(spots), Some(public_line)) = (key.replaced_on(), key.public_line.clone()) else { return };
            let old = match (key.file(), kept_ref(ws, &id)) {
                (Some(path), _) => Old::File { path: path.to_string(), public_line },
                (None, Some(key)) => Old::Kept { key, keyring },
                (None, None) => return,
            };
            // a sample has no host of an ssh config to go to
            let leaves = matches!(old, Old::File { .. }) && ws.services.sample_dns.is_some();
            if leaves || ws.ssh_ui.replacing.contains(&id) {
                return;
            }
            let targets = spots.iter().filter_map(|spot| if let Spot::Server { id, .. } = spot { target_of(ws, id).map(|target| (id.clone(), target)) } else { None }).collect();
            let ways = Box::new(Ways { services: ws.services.clone(), targets });
            ws.ssh_ui.replacing.push(id.clone());
            work(ws, "azworkspace-busy-rotate", job_of(KeyJob::Replace { key: id, name: key.name, old: Box::new(old), spots, ways }), out);
        }
        KeyAct::FirstLoginAsk(server) => open_sheet(ws, KeySheet::FirstLogin { server }),
        KeyAct::FirstLogin(server) => {
            ws.sheet = Sheet::None;
            let password = take(&mut ws.ssh_ui.drafts.password);
            let (Some(target), Some(key)) = (target_of(ws, &server), ws.workspace.server(&server).and_then(|s| s.key.clone())) else { return };
            let services = ws.services_for(&server);
            work(ws, "azworkspace-busy-first-login", job_of(KeyJob::FirstLogin { server, target, key, password, services, keyring }), out);
        }
        KeyAct::PasswordOffAsk(server) => open_sheet(ws, KeySheet::PasswordOff { server }),
        KeyAct::PasswordOff(server) => passwords(ws, server, Passwords::Off, out),
        KeyAct::PasswordOn(server) => passwords(ws, server, Passwords::On, out),
    }
}

pub(crate) fn too_many() -> Words {
    Words::new("azworkspace-keys-full").arg("max", azworkspace_core::ssh_vault::MAX_KEPT)
}

/// What the workspace knows of a key of the keychain, by its id in the list.
fn kept_ref(ws: &Ws, id: &str) -> Option<KeyRef> {
    let vault = &ws.workspace.ssh;
    let of_servers = ws.workspace.servers.iter().flat_map(|server| server.key.iter().chain(&server.classical_key));
    let all = vault.kept.iter().map(|kept| &kept.key).chain(vault.moved.iter().map(|moved| &moved.key)).chain(of_servers);
    all.filter(|key| key.store_name().is_some()).find(|key| id_of(key) == id).cloned()
}

fn protect(ws: &mut Ws, what: Closed, paths: Vec<String>, out: &mut Vec<Effect>) {
    // the files of a sample are not there
    if ws.services.sample_dns.is_none() {
        work(ws, "azworkspace-busy-key", job_of(KeyJob::Protect { what, paths }), out);
    }
}

fn passwords(ws: &mut Ws, server: String, to: Passwords, out: &mut Vec<Effect>) {
    ws.sheet = Sheet::None;
    let Some(target) = target_of(ws, &server) else { return };
    let services = ws.services_for(&server);
    work(ws, "azworkspace-busy-sign-in", job_of(KeyJob::Passwords { server, target, to, services }), out);
}

/// Runs the work.
pub(crate) fn run(job: KeyJob, limits: &Limits) -> KeyAnswer {
    match job {
        KeyJob::Make { name, keyring } => {
            let result = ssh_keys::generate_in_store(store(keyring).as_ref(), &name);
            KeyAnswer::Made { name, result }
        }
        KeyJob::Put { key, public_line, server, target, services } => {
            let result = ssh_upgrade::put_line(services.ssh.as_ref(), &target, &public_line, limits);
            KeyAnswer::Put { key, server, result }
        }
        KeyJob::Delete { key, fingerprint, kept, files, keyring } => KeyAnswer::Deleted { result: delete(fingerprint.as_deref(), kept.as_ref(), &files, keyring), key },
        KeyJob::Protect { what, paths } => {
            let close = |path: &String| match what {
                Closed::File => key_files::protect_file(Path::new(path)),
                Closed::Folder => key_files::protect_folder(Path::new(path)),
            };
            KeyAnswer::Protected { result: paths.iter().try_for_each(close) }
        }
        KeyJob::WriteBack { key, path, keyring } => KeyAnswer::WrittenBack { result: write_back(&key, &path, keyring), fingerprint: key.fingerprint.unwrap_or_default() },
        KeyJob::Replace { key, name, old, spots, ways } => {
            let old_ref = match old.as_ref() {
                Old::File { .. } => None,
                Old::Kept { key, .. } => Some(key.clone()),
            };
            let result = match *old {
                Old::File { path, public_line } => ssh_rotate::replace_file(&*ways, &RealFs, Path::new(&path), &public_line, &spots),
                Old::Kept { key, keyring } => ssh_rotate::replace_kept(&*ways, store(keyring).as_ref(), &key, &spots),
            };
            let records = match (&old_ref, &result) {
                (Some(old), Ok(Replaced { end: End::Kept(new), .. })) => records_follow(ways.services.proxy_home.as_deref(), old, new),
                (_, Ok(_) | Err(_)) => Ok(()),
            };
            KeyAnswer::Replaced { key, name, result, records }
        }
        KeyJob::FirstLogin { server, target, key, password, services, keyring } => KeyAnswer::FirstLogin { server, result: first_login(&target, &key, password, &services, keyring, limits) },
        KeyJob::Passwords { server, target, to, services } => {
            let result = match to {
                Passwords::Off => ssh_password::turn_off_password(services.ssh.as_ref(), &target, limits),
                Passwords::On => ssh_password::turn_on_password(services.ssh.as_ref(), &target, limits),
            };
            KeyAnswer::Passwords { server, to, result }
        }
    }
}

/// The private key out of the keychain.
fn kept(key: &KeyRef, keyring: Option<Arc<dyn KeyringStore>>) -> Outcome<Secret> {
    let name = key.store_name().ok_or_else(|| Words::new("azworkspace-agent-key-not-kept").arg("key", key.label.as_str()))?;
    load(store(keyring).as_ref(), &name)
}

/// azproxy has a list of its own, and it names the key that each server is reached with: the servers that were reached with `old` are
/// reached with `new` from now on. Without this the websites of a server could not be changed any more once the old key is off it.
///
/// # Errors
///
/// `azworkspace-key-records-failed`, with the reason.
pub(crate) fn records_follow(home: Option<&Path>, old: &KeyRef, new: &KeyRef) -> Outcome<()> {
    let (Some(home), Some(old), Some(new)) = (home, old.store_name(), new.store_name()) else { return Ok(()) };
    let failed = |failure: azproxy::Failure| Words::new("azworkspace-key-records-failed").arg("reason", failure.message);
    let home = azproxy::home::Home::new(home);
    let old = PathBuf::from(format!("store:{old}"));
    for name in home.names() {
        let mut record = home.record(&name).map_err(failed)?;
        if record.key == old {
            record.key = PathBuf::from(format!("store:{new}"));
            home.save_record(&record).map_err(failed)?;
        }
    }
    Ok(())
}

/// The key off this computer: its files first, since a file may hold another key by now, and then nothing more is deleted.
fn delete(fingerprint: Option<&str>, kept: Option<&KeyRef>, files: &[String], keyring: Option<Arc<dyn KeyringStore>>) -> Outcome<()> {
    for file in files {
        key_files::delete_file(&ssh_audit::RealFs, &RealFs, Path::new(file), fingerprint)?;
    }
    match kept.and_then(KeyRef::store_name) {
        Some(name) => store(keyring).remove(&name),
        None => Ok(()),
    }
}

fn write_back(key: &KeyRef, path: &str, keyring: Option<Arc<dyn KeyringStore>>) -> Outcome<()> {
    ssh_move::write_back(&RealFs, Path::new(path), kept(key, keyring)?.expose())
}

fn first_login(target: &Target, key: &KeyRef, password: Secret, services: &Services, keyring: Option<Arc<dyn KeyringStore>>, limits: &Limits) -> Outcome<()> {
    let secret = kept(key, keyring)?;
    let now = azul_appkit::update::unix_now();
    let with_password = azworkspace_core::ssh_russh::RusshSsh::new(&secret, None, now)?.with_password(password);
    ssh_password::first_login(&with_password, services.ssh.as_ref(), target, key.public_line.as_deref().unwrap_or_default(), limits)
}

fn name_of(ws: &Ws, server: &str) -> String {
    ws.workspace.server(server).map(|s| s.name.clone()).unwrap_or_default()
}

/// Whether a server that is not in the list yet has this key already, or is to get it.
pub(crate) fn waits(ws: &Ws, id: &str) -> bool {
    ws.pending_key.as_ref().is_some_and(|key| id_of(key) == id) || crate::ws_vm_picker::waits(ws, id)
}

/// A deleted key is for no new server any more. Answers what is to be written down.
fn for_no_server(ws: &mut Ws, id: &str) -> Vec<WsJob> {
    if ws.pending_key.as_ref().is_some_and(|key| id_of(key) == id) {
        ws.pending_key = None;
    }
    if ws.workspace.onboarding.typed.key.as_ref().is_some_and(|key| id_of(key) == id) {
        ws.workspace.onboarding.typed.key = None;
    }
    crate::ws_vm_picker::key_is_gone(ws, id).into_iter().collect()
}

/// The path as it was typed, from the home folder of the person when it begins with `~`.
fn path_of(typed: &str) -> PathBuf {
    let in_home = typed.strip_prefix("~/").and_then(|rest| crate::ws_sshkeys::home_dir().map(|home| home.join(rest)));
    in_home.unwrap_or_else(|| PathBuf::from(typed))
}

/// "Use this key": the file or the text of a key of the person's own goes into the keychain. A text and a password are gone from the
/// form; the path stays, for a password that was mistyped. `label`: what a pasted key is called.
pub(crate) fn use_own(ws: &mut Ws, label: String, out: &mut Vec<Effect>) {
    let password = take(&mut ws.ssh_ui.drafts.file_password);
    let (label, own) = match ws.ssh_ui.own {
        OwnWay::File => {
            let typed = ws.ssh_ui.drafts.file.trim();
            if typed.is_empty() {
                ws.notice = Some(Words::new("azworkspace-key-file-empty"));
                return;
            }
            let path = path_of(typed);
            (path.file_stem().map_or(label, |stem| stem.to_string_lossy().into_owned()), OwnKey::File(path))
        }
        OwnWay::Text => {
            let pasted = Secret::from_string(std::mem::take(&mut ws.drafts.key_text));
            if pasted.expose().trim().is_empty() {
                ws.notice = Some(Words::new("azworkspace-server-key-empty"));
                return;
            }
            (label, OwnKey::Text(pasted))
        }
    };
    let job = WsJob::ImportKey { label, own, password, keyring: ws.services.keyring_for_jobs() };
    work(ws, "azworkspace-busy-key", job, out);
}

/// The new key is in its place: the servers that the app signs in to with the old one take the new one from now on, and the servers that
/// did not let the old line go have it as their old key.
fn note_new(ws: &mut Ws, id: &str, name: &str, done: &Replaced) {
    let now = azul_appkit::update::unix_now();
    let before = kept_ref(ws, id);
    let line_kept = |server: &str| done.spots.iter().any(|one| matches!((&one.spot, &one.state), (Spot::Server { id, .. }, SpotState::OldLineKept(_)) if id == server));
    let mut new_id = None;
    for server in &mut ws.workspace.servers {
        let Some(old) = server.key.clone().filter(|key| id_of(key) == id) else { continue };
        let (new, old) = match &done.end {
            End::AsBefore => return,
            End::File { public_line, old: aside } => match old.with_line(public_line) {
                Ok(new) => (new, KeyRef { path: aside.to_string_lossy().into_owned(), ..old }),
                Err(_) => continue,
            },
            End::Kept(new) => (new.clone(), old),
        };
        new_id = Some(id_of(&new));
        server.checks.retain(|check| !check.id.starts_with("auth-key"));
        server.checks.push(ssh_upgrade::auth_check(&new, &server.openssh));
        server.key = Some(new);
        if line_kept(&server.id) && server.classical_key.is_none() {
            server.classical_key = Some(old);
        }
    }
    let vault = &mut ws.workspace.ssh;
    let put_on = vault.put_on.get(id).cloned().unwrap_or_default();
    match &done.end {
        End::AsBefore => return,
        End::File { public_line, .. } => new_id = new_id.or_else(|| ssh_keys::fingerprint_of_line(public_line).ok()),
        End::Kept(new) => {
            new_id = Some(id_of(new));
            let is_listed = before.is_none_or(|old| vault.keep(&old, Name::Fixed(name.to_string()), None) != Listed::NoRoom);
            if vault.keep(new, Name::Fixed(name.to_string()), Some(now)) == Listed::NoRoom || !is_listed {
                ws.notice = Some(too_many());
            }
        }
    }
    vault.note_replaced(id);
    for server in put_on {
        vault.note_put(new_id.as_deref().unwrap_or_default(), &server);
    }
}

/// An answer. After a change in the folder of the keys the page looks again.
pub(crate) fn apply(ws: &mut Ws, answer: KeyAnswer) -> Next {
    match answer {
        KeyAnswer::Made { name, result } => match result {
            Ok(key) => {
                match note_key(ws, &key, Name::Fixed(name)) {
                    // what comes next stands on its page: copy it, put it on a server
                    Listed::New | Listed::Known => ws.ssh_ui.open = Some(OpenKey { id: id_of(&key), from: OpenedFrom::List }),
                    // said already
                    Listed::NoRoom => {}
                }
                Next::save()
            }
            Err(words) => {
                ws.notice = Some(words);
                Next::nothing()
            }
        },
        KeyAnswer::Put { key, server, result } => match result {
            Ok(()) => {
                ws.workspace.ssh.note_put(&key, &server);
                ws.notice = Some(Words::new("azworkspace-key-put-done").arg("server", name_of(ws, &server)));
                Next::save()
            }
            Err(words) => {
                ws.notice = Some(words);
                Next::nothing()
            }
        },
        KeyAnswer::Deleted { key, result } => match result {
            Ok(()) => {
                ws.workspace.ssh.forget(&key);
                let mut jobs = for_no_server(ws, &key);
                if ws.ssh_ui.open.as_ref().is_some_and(|open| open.id == key) {
                    ws.ssh_ui.open = None;
                }
                ws.notice = Some(Words::new("azworkspace-key-deleted"));
                jobs.extend(look_job(ws));
                Next { jobs, ..Next::save() }
            }
            Err(words) => {
                ws.notice = Some(words);
                Next { jobs: look_job(ws).into_iter().collect(), ..Next::nothing() }
            }
        },
        KeyAnswer::Protected { result } => {
            if let Err(words) = result {
                ws.notice = Some(words);
            }
            Next { jobs: look_job(ws).into_iter().collect(), ..Next::nothing() }
        }
        KeyAnswer::WrittenBack { fingerprint, result } => {
            if let Err(words) = result {
                ws.notice = Some(words);
                return Next::nothing();
            }
            if let Some(moved) = ws.workspace.ssh.moved.iter_mut().find(|moved| moved.key.fingerprint.as_ref() == Some(&fingerprint)) {
                moved.progress.deleted = false;
                ws.notice = Some(Words::new("azworkspace-keymove-written-back").arg("path", moved.file.as_str()));
            }
            Next { jobs: look_job(ws).into_iter().collect(), ..Next::save() }
        }
        KeyAnswer::Replaced { key, name, result, records } => {
            ws.ssh_ui.replacing.retain(|id| *id != key);
            let done = match result {
                Ok(done) => done,
                Err(words) => {
                    ws.notice = Some(words);
                    return Next { jobs: look_job(ws).into_iter().collect(), ..Next::nothing() };
                }
            };
            let left: Vec<&str> = done.spots.iter().filter(|one| matches!(one.state, SpotState::OldLineKept(_))).map(|one| one.spot.name()).collect();
            ws.notice = Some(match &done.end {
                End::AsBefore => Words::new("azworkspace-rotate-kept").arg("key", &name).arg("hosts", done.refused().join(", ")),
                End::File { .. } | End::Kept(_) if left.is_empty() => Words::new("azworkspace-rotate-done").arg("key", &name),
                End::File { .. } | End::Kept(_) => Words::new("azworkspace-rotate-done-except").arg("key", &name).arg("hosts", left.join(", ")),
            });
            note_new(ws, &key, &name, &done);
            if let Err(words) = records {
                ws.notice = Some(words);
            }
            Next { jobs: look_job(ws).into_iter().collect(), ..Next::save() }
        }
        KeyAnswer::FirstLogin { server, result } => {
            let name = name_of(ws, &server);
            ws.notice = Some(match result {
                Ok(()) => Words::new("azworkspace-first-login-done").arg("server", name.as_str()),
                Err(words) => words,
            });
            Next::nothing()
        }
        KeyAnswer::Passwords { server, to, result } => {
            let name = name_of(ws, &server);
            ws.notice = Some(match (result, to) {
                (Ok(()), Passwords::Off) => Words::new("azworkspace-password-off-done").arg("server", name.as_str()),
                (Ok(()), Passwords::On) => Words::new("azworkspace-password-on-done").arg("server", name.as_str()),
                (Err(words), Passwords::Off | Passwords::On) => words,
            });
            Next::nothing()
        }
    }
}

#[cfg(test)]
#[path = "ws_key_work_test.rs"]
mod ws_key_work_test;
