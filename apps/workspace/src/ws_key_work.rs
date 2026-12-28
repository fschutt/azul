//! What a press on the page of the keys changes in the keychain, in a file of this computer or on a server: a key is made, put on a
//! server, replaced on every server that it opens, deleted, or written back to its file; the first sign-in with the password of a server
//! puts the key there, and passwords are turned off or on.
//!
//! Every one of them starts with a press and runs on a worker. The keychain is read only for the key that the press is about. A key is
//! deleted by [`KeyAct::Delete`], behind the question that names the servers it opens, and with "Remove old key" on the page of a server
//! ([`crate::ws_sshkeys::SshAct::RemoveClassical`]) when nothing else is known to use it.
//!
//! A key of the keychain is replaced in two pieces of work. The first makes the new key, and every server lets both in. The new key is put
//! into the list, and when that is written down ([`after_save`]) the second takes the old key off the servers. So the app never depends on
//! a key that is in no list, wherever the work is cut off.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use azul_storage::keyring::KeyringStore;
use azworkspace_core::{
    admin_model::LoginPassword,
    key_files,
    key_list::{can_be_put, same_file, ListedKey, Role, UsedOn},
    key_store::{load, KeyStore, MemoryKeyStore},
    limits::Limits,
    ssh::{Output, SshTransport, TakesPasswords, Target},
    ssh_audit,
    ssh_keys::{self, KeyRef},
    ssh_move::{self, RealFs},
    ssh_password::{self, FirstIn},
    ssh_rotate::{self, End, Reach, Replaced, SignIn, Spot, SpotResult, SpotState},
    ssh_upgrade,
    ssh_vault::{id_of, Listed, Name},
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

use crate::{
    ws::{PasswordShown, Services, Sheet, Ws},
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
}

impl SshDrafts {
    pub(crate) fn set(&mut self, field: SshField, text: &str) {
        let slot = match field {
            SshField::Password => &mut self.password,
            SshField::Name => &mut self.name,
        };
        slot.clear();
        slot.push_str(text);
    }

    #[cfg(test)]
    pub(crate) fn get(&self, field: SshField) -> &str {
        match field {
            SshField::Password => &self.password,
            SshField::Name => &self.name,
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
    /// "Save as file again": a key of the keychain goes back to the file it was in.
    WriteBack(String),
    ReplaceAsk(String),
    Replace(String),
    FirstLoginAsk(String),
    FirstLogin(String),
    PasswordOffAsk(String),
    PasswordOff(String),
    PasswordOn(String),
    NewPasswordAsk(String),
    /// The login of the server gets a new password, which the app keeps.
    NewPassword(String),
    /// Shows the password that the app made for the login of the server.
    ShowPassword(String),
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
    NewPassword { server: String },
}

pub(crate) const fn name(sheet: &KeySheet) -> &'static str {
    match sheet {
        KeySheet::New => "ssh-new-key",
        KeySheet::Put { .. } => "ssh-put-key",
        KeySheet::Delete { .. } => "ssh-delete-key",
        KeySheet::Replace { .. } => "ssh-rotate",
        KeySheet::FirstLogin { .. } => "ssh-first-login",
        KeySheet::PasswordOff { .. } => "ssh-password-off",
        KeySheet::NewPassword { .. } => "ssh-new-password",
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
    /// What holds the keys of the keychain that were used, by their names there. A key is read once and stays in memory until the work is over: a
    /// sign-out in the middle does not close the way back.
    held: Arc<Mutex<BTreeMap<String, Arc<dyn SshTransport>>>>,
}

impl Ways {
    fn to(ws: &Ws, spots: &[Spot]) -> Ways {
        let target = |spot: &Spot| match spot {
            Spot::Server { id, .. } => target_of(ws, id).map(|target| (id.clone(), target)),
            Spot::Host(_) => None,
        };
        Ways { services: ws.services.clone(), targets: spots.iter().filter_map(target).collect(), held: Arc::default() }
    }

    fn kept(&self, key: &KeyRef) -> Arc<dyn SshTransport> {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        held.entry(key.store_name().unwrap_or_else(|| key.path.clone())).or_insert_with(|| self.services.for_key(Some(key)).ssh).clone()
    }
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
                    SignIn::Kept(key) => (self.kept(key), PathBuf::from(&key.path)),
                };
                ssh.run(&Target { key_path, ..target.clone() }, script, SCRIPT_TIME).map_err(|words| words.key)
            }
        }
    }
}

/// Where the key that is replaced lies.
#[derive(Clone)]
pub(crate) enum Old {
    /// `others`: the key files of the servers that this replace does not go to.
    File { path: String, public_line: String, others: Vec<KeyFile> },
    Kept { key: KeyRef, keyring: Option<Arc<dyn KeyringStore>> },
}

/// The file that the app signs in to a server with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct KeyFile {
    server: String,
    path: String,
}

impl KeyFile {
    /// Whether `file` is this one, also under another name (a link, a path from another folder).
    fn is(&self, file: &str) -> bool {
        let real = |path: &str| std::fs::canonicalize(path).ok();
        same_file(&self.path, file) || real(&self.path).is_some_and(|own| real(file) == Some(own))
    }
}

/// The key files of the servers of the workspace, without those of `except`.
fn key_files_of(ws: &Ws, except: &[Spot]) -> Vec<KeyFile> {
    let is_meant = |id: &str| except.iter().any(|spot| matches!(spot, Spot::Server { id: there, .. } if there == id));
    let of = |key: &KeyRef| key.store_name().is_none().then(|| key.path.clone());
    let others = ws.workspace.servers.iter().filter(|server| !is_meant(&server.id));
    others.filter_map(|server| Some(KeyFile { server: server.name.clone(), path: server.key.as_ref().and_then(of)? })).collect()
}

/// Where a server is signed in to: what a record of azproxy knows it by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Login {
    /// `user@host`.
    pub(crate) who: String,
    pub(crate) port: u16,
}

/// The logins of the servers of the workspace that do not get the new key, when the servers `with_new` (their ids) get it.
pub(crate) fn logins_without(ws: &Ws, with_new: &[&str]) -> Vec<Login> {
    let of = |is_new: bool| {
        let servers = ws.workspace.servers.iter().filter(move |server| with_new.contains(&server.id.as_str()) == is_new);
        servers.map(|server| Login { who: format!("{}@{}", server.user, server.host), port: server.port }).collect::<Vec<Login>>()
    };
    let new = of(true);
    of(false).into_iter().filter(|login| !new.contains(login)).collect()
}

/// The second half of a replace in the keychain: what is left to do once the new key is written down.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OldLines {
    /// The old key, by its id in the list.
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) old: KeyRef,
    pub(crate) new: KeyRef,
    pub(crate) spots: Vec<Spot>,
}

/// The work.
#[derive(Clone)]
pub(crate) enum KeyJob {
    Make { name: String, keyring: Option<Arc<dyn KeyringStore>> },
    Put { key: String, public_line: String, server: String, target: Target, services: Services },
    /// `kept`: it is in the keychain. `files`: it lies there. `needed`: the files that the app signs in with.
    Delete { key: String, fingerprint: Option<String>, kept: Option<KeyRef>, files: Vec<String>, needed: Vec<KeyFile>, keyring: Option<Arc<dyn KeyringStore>> },
    Protect { what: Closed, paths: Vec<String> },
    WriteBack { key: KeyRef, path: String, keyring: Option<Arc<dyn KeyringStore>> },
    Replace { key: String, name: String, old: Box<Old>, spots: Vec<Spot>, ways: Box<Ways> },
    /// `stays`: the logins that do not get the new key.
    TakeOldOff { lines: Box<OldLines>, stays: Vec<Login>, ways: Box<Ways> },
    FirstLogin { server: String, target: Target, key: KeyRef, password: Secret, services: Services, keyring: Option<Arc<dyn KeyringStore>> },
    Passwords { server: String, target: Target, to: Passwords, services: Services },
    NewPassword { server: String, target: Target, services: Services, keyring: Option<Arc<dyn KeyringStore>> },
    ShowPassword { server: String, target: Target, keyring: Option<Arc<dyn KeyringStore>> },
}

/// What the work came to.
#[derive(Clone, Debug)]
pub(crate) enum KeyAnswer {
    Made { name: String, result: Result<KeyRef, Words> },
    Put { key: String, server: String, result: Result<(), Words> },
    Deleted { key: String, result: Result<(), Words> },
    Protected { result: Result<(), Words> },
    WrittenBack { fingerprint: String, result: Result<(), Words> },
    Replaced { key: String, name: String, result: Result<Replaced, Words> },
    OldOff { lines: OldLines, result: Result<Vec<SpotResult>, Words> },
    FirstLogin { server: String, result: Result<FirstIn, Words> },
    Passwords { server: String, to: Passwords, result: Result<(), Words> },
    NewPassword { server: String, result: Result<(), Words> },
    ShowPassword { server: String, result: Result<Secret, Words> },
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
            let files: Vec<String> = key.files().map(str::to_string).collect();
            // the files of a sample are not there
            if !files.is_empty() && ws.services.sample_dns.is_some() {
                return;
            }
            let kept = key.is_kept().then(|| kept_ref(ws, &id)).flatten();
            let needed = key_files_of(ws, &[]);
            work(ws, "azworkspace-busy-key-delete", job_of(KeyJob::Delete { key: id, fingerprint: key.fingerprint, kept, files, needed, keyring }), out);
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
            if let Some(server) = has_older(ws, &key) {
                ws.notice = Some(Words::new("azworkspace-rotate-older-first").arg("server", server));
                return;
            }
            let (Ok(spots), Some(public_line)) = (key.replaced_on(), key.public_line.clone()) else { return };
            let old = match (key.file(), kept_ref(ws, &id)) {
                (Some(path), _) => Old::File { path: path.to_string(), public_line, others: key_files_of(ws, &spots) },
                (None, Some(key)) => Old::Kept { key, keyring },
                (None, None) => return,
            };
            // a sample has no host of an ssh config to go to
            let leaves = matches!(old, Old::File { .. }) && ws.services.sample_dns.is_some();
            if leaves || ws.ssh_ui.replacing.contains(&id) {
                return;
            }
            let ways = Box::new(Ways::to(ws, &spots));
            ws.ssh_ui.replacing.push(id.clone());
            work(ws, "azworkspace-busy-rotate", job_of(KeyJob::Replace { key: id, name: key.name, old: Box::new(old), spots, ways }), out);
        }
        KeyAct::FirstLoginAsk(server) => open_sheet(ws, KeySheet::FirstLogin { server }),
        KeyAct::FirstLogin(server) => {
            ws.sheet = Sheet::None;
            if let Some(job) = first_login_job(ws, &server) {
                work(ws, "azworkspace-busy-first-login", job, out);
            }
        }
        KeyAct::PasswordOffAsk(server) => open_sheet(ws, KeySheet::PasswordOff { server }),
        KeyAct::PasswordOff(server) => passwords(ws, server, Passwords::Off, out),
        KeyAct::PasswordOn(server) => passwords(ws, server, Passwords::On, out),
        KeyAct::NewPasswordAsk(server) => open_sheet(ws, KeySheet::NewPassword { server }),
        KeyAct::NewPassword(server) => {
            ws.sheet = Sheet::None;
            if let Some(target) = target_of(ws, &server) {
                let services = ws.services_for(&server);
                work(ws, "azworkspace-busy-login-password", job_of(KeyJob::NewPassword { server, target, services, keyring }), out);
            }
        }
        KeyAct::ShowPassword(server) => {
            if let Some(target) = target_of(ws, &server) {
                work(ws, "azworkspace-busy-login-password", job_of(KeyJob::ShowPassword { server, target, keyring }), out);
            }
        }
    }
}

/// The first sign-in to `server` with the password that was typed: it puts the key of the server there. The password goes with the job and is
/// kept nowhere.
pub(crate) fn first_login_job(ws: &mut Ws, server: &str) -> Option<WsJob> {
    let password = take(&mut ws.ssh_ui.drafts.password);
    let (target, key) = (target_of(ws, server)?, ws.workspace.server(server)?.key.clone()?);
    let (services, keyring) = (ws.services_for(server), ws.services.keyring_for_jobs());
    Some(job_of(KeyJob::FirstLogin { server: server.to_string(), target, key, password, services, keyring }))
}

pub(crate) fn too_many() -> Words {
    Words::new("azworkspace-keys-full").arg("max", azworkspace_core::ssh_vault::MAX_KEPT)
}

/// The server that signs in with this key and lets an older one in too. A server has a place for one old key: with a third one, nobody could
/// say any more that the first is still on it.
pub(crate) fn has_older(ws: &Ws, key: &ListedKey) -> Option<String> {
    let signs_in = |server: &str| key.used_on.iter().any(|used| matches!(used, UsedOn::Server { id, role: Role::SignsIn, .. } if id == server));
    ws.workspace.servers.iter().find(|server| server.classical_key.is_some() && signs_in(&server.id)).map(|server| server.name.clone())
}

/// The workspace is written down as it is now: what waited for that begins.
pub(crate) fn after_save(ws: &mut Ws) -> Vec<WsJob> {
    let waiting = std::mem::take(&mut ws.ssh_ui.old_lines);
    let job = |lines: OldLines| {
        let servers: Vec<&str> = lines.spots.iter().filter_map(|spot| if let Spot::Server { id, .. } = spot { Some(id.as_str()) } else { None }).collect();
        let (stays, ways) = (logins_without(ws, &servers), Box::new(Ways::to(ws, &lines.spots)));
        job_of(KeyJob::TakeOldOff { lines: Box::new(lines), stays, ways })
    };
    waiting.into_iter().map(job).collect()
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
        KeyJob::Delete { key, fingerprint, kept, files, needed, keyring } => KeyAnswer::Deleted { result: delete(fingerprint.as_deref(), kept.as_ref(), &files, &needed, keyring), key },
        KeyJob::Protect { what, paths } => {
            let close = |path: &String| match what {
                Closed::File => key_files::protect_file(Path::new(path)),
                Closed::Folder => key_files::protect_folder(Path::new(path)),
            };
            KeyAnswer::Protected { result: paths.iter().try_for_each(close) }
        }
        KeyJob::WriteBack { key, path, keyring } => KeyAnswer::WrittenBack { result: write_back(&key, &path, keyring), fingerprint: key.fingerprint.unwrap_or_default() },
        KeyJob::Replace { key, name, old, spots, ways } => {
            let result = match *old {
                // a server would be left with a file that holds a key it does not know
                Old::File { path, others, .. } if others.iter().any(|other| other.is(&path)) => Err(Words::new("azworkspace-key-replace-two-places")),
                Old::File { path, public_line, .. } => ssh_rotate::replace_file(&*ways, &RealFs, Path::new(&path), &public_line, &spots),
                Old::Kept { key, keyring } => ssh_rotate::put_new_kept(&*ways, store(keyring).as_ref(), &key, &spots),
            };
            KeyAnswer::Replaced { key, name, result }
        }
        KeyJob::TakeOldOff { lines, stays, ways } => {
            // the records first: with the old key off its server, azproxy would have no way in
            let result = records_follow(ways.services.proxy_home.as_deref(), &lines.old, &lines.new, &stays).and_then(|()| ssh_rotate::take_old_off(&*ways, &lines.old, &lines.new, &lines.spots));
            KeyAnswer::OldOff { lines: *lines, result }
        }
        KeyJob::FirstLogin { server, target, key, password, services, keyring } => KeyAnswer::FirstLogin { server, result: first_login(&target, &key, password, &services, keyring, limits) },
        KeyJob::Passwords { server, target, to, services } => {
            let result = match to {
                Passwords::Off => ssh_password::turn_off_password(services.ssh.as_ref(), &target, limits),
                Passwords::On => ssh_password::turn_on_password(services.ssh.as_ref(), &target, limits),
            };
            KeyAnswer::Passwords { server, to, result }
        }
        KeyJob::NewPassword { server, target, services, keyring } => {
            // a sample run has no keyring, and its server is none
            let result = if keyring.is_none() { Ok(()) } else { ssh_password::new_password(services.ssh.as_ref(), store(keyring).as_ref(), &target, limits) };
            KeyAnswer::NewPassword { server, result }
        }
        KeyJob::ShowPassword { server, target, keyring } => KeyAnswer::ShowPassword { server, result: ssh_password::kept_password(store(keyring).as_ref(), &target) },
    }
}

/// The private key out of the keychain.
fn kept(key: &KeyRef, keyring: Option<Arc<dyn KeyringStore>>) -> Outcome<Secret> {
    let name = key.store_name().ok_or_else(|| Words::new("azworkspace-agent-key-not-kept").arg("key", key.label.as_str()))?;
    load(store(keyring).as_ref(), &name)
}

/// azproxy has a list of its own, and it names the key that each server is reached with: the servers that were reached with `old` are
/// reached with `new` from now on. Without this the websites of a server could not be changed any more once the old key is off it. One key
/// may open several servers: those at `stays` do not know the new one, and their records stay as they are.
///
/// # Errors
///
/// `azworkspace-key-records-failed`, with the records that could not be read or written. All the others were changed.
pub(crate) fn records_follow(home: Option<&Path>, old: &KeyRef, new: &KeyRef, stays: &[Login]) -> Outcome<()> {
    /// Records that are named at most.
    const NAMED: usize = 3;
    let (Some(home), Some(old), Some(new)) = (home, old.store_name(), new.store_name()) else { return Ok(()) };
    let home = azproxy::home::Home::new(home);
    let (old, new) = (PathBuf::from(format!("store:{old}")), PathBuf::from(format!("store:{new}")));
    let follow = |name: &str| -> Result<(), azproxy::Failure> {
        let mut record = home.record(name)?;
        if record.key != old || stays.iter().any(|login| login.port == record.ssh_port && login.who.eq_ignore_ascii_case(&record.login)) {
            return Ok(());
        }
        record.key.clone_from(&new);
        home.save_record(&record)
    };
    let mut failed: Vec<String> = home.names().iter().filter_map(|name| follow(name).err().map(|failure| format!("{name}: {}", failure.message))).collect();
    if failed.is_empty() {
        Ok(())
    } else {
        failed.truncate(NAMED);
        Err(Words::new("azworkspace-key-records-failed").arg("reason", failed.join("; ")))
    }
}

/// The key off this computer: its files first, since a file may hold another key by now, and then nothing more is deleted. A file that the
/// app signs in with stays, whatever name it has there.
fn delete(fingerprint: Option<&str>, kept: Option<&KeyRef>, files: &[String], needed: &[KeyFile], keyring: Option<Arc<dyn KeyringStore>>) -> Outcome<()> {
    let signs_in: Vec<&str> = needed.iter().filter(|needed| files.iter().any(|file| needed.is(file))).map(|needed| needed.server.as_str()).collect();
    if !signs_in.is_empty() {
        return Err(Words::new("azworkspace-key-delete-signs-in").arg("servers", signs_in.join(", ")));
    }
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

fn first_login(target: &Target, key: &KeyRef, password: Secret, services: &Services, keyring: Option<Arc<dyn KeyringStore>>, limits: &Limits) -> Outcome<FirstIn> {
    // a sample run has no keyring, and its server takes every password
    if keyring.is_none() {
        return Ok(FirstIn::KeyAdded);
    }
    let secret = kept(key, keyring.clone())?;
    let now = azul_appkit::update::unix_now();
    let with_password = azworkspace_core::ssh_russh::RusshSsh::new(&secret, None, now)?.with_password(password);
    ssh_password::first_login(&with_password, services.ssh.as_ref(), store(keyring).as_ref(), target, key.public_line.as_deref().unwrap_or_default(), limits)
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

/// The new key is in its place: the servers that the app signs in to with the old one take the new one from now on, and the servers that
/// still let the old one in have it as their old key.
fn note_new(ws: &mut Ws, id: &str, name: &str, done: &Replaced) {
    if let End::Left { new, on } = &done.end {
        note_left(ws, name, new, on);
        return;
    }
    let now = azul_appkit::update::unix_now();
    let before = kept_ref(ws, id);
    let has_old = |server: &str| match &done.end {
        // the old lines go later ([`after_save`])
        End::AsBefore | End::Left { .. } | End::Kept(_) => true,
        End::File { .. } => done.spots.iter().any(|one| matches!((&one.spot, &one.state), (Spot::Server { id, .. }, SpotState::OldLineKept(_)) if id == server)),
    };
    let is_it = |key: &KeyRef| match &done.end {
        // whatever the server knew of the key, it is the one in this file
        End::File { file, .. } if key.store_name().is_none() => id_of(key) == id || same_file(&key.path, &file.to_string_lossy()),
        End::AsBefore | End::Left { .. } | End::File { .. } | End::Kept(_) => id_of(key) == id,
    };
    let mut new_id = None;
    for server in &mut ws.workspace.servers {
        let Some(old) = server.key.clone().filter(|key| is_it(key)) else { continue };
        let (new, old) = match &done.end {
            End::AsBefore | End::Left { .. } => return,
            End::File { public_line, old: aside, .. } => match old.with_line(public_line) {
                Ok(new) => (new, KeyRef { path: aside.to_string_lossy().into_owned(), ..old }),
                Err(_) => continue,
            },
            End::Kept(new) => (new.clone(), old),
        };
        new_id = Some(id_of(&new));
        server.checks.retain(|check| !check.id.starts_with("auth-key"));
        server.checks.push(ssh_upgrade::auth_check(&new, &server.openssh));
        server.key = Some(new);
        if has_old(&server.id) && server.classical_key.is_none() {
            server.classical_key = Some(old);
        }
    }
    let vault = &mut ws.workspace.ssh;
    let put_on = vault.put_on.get(id).cloned().unwrap_or_default();
    match &done.end {
        End::AsBefore | End::Left { .. } => return,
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
        if !has_old(&server) {
            vault.note_off(id, &server);
        }
    }
}

/// The new key opens nothing that the app needs, and the keychain did not let it go: it stands in the list, with the servers that may still
/// let it in.
fn note_left(ws: &mut Ws, name: &str, new: &KeyRef, on: &[Spot]) {
    note_key(ws, new, Name::Fixed(name.to_string()));
    for spot in on {
        match spot {
            Spot::Server { id, .. } => ws.workspace.ssh.note_put(&id_of(new), id),
            // a key of the keychain goes to no host
            Spot::Host(_) => {}
        }
    }
}

/// The server no longer lets the key in.
fn gave_up(ws: &mut Ws, server: &str, id: &str) {
    ws.workspace.ssh.note_off(id, server);
    if let Some(server) = ws.workspace.server_mut(server) {
        if server.classical_key.as_ref().is_some_and(|old| id_of(old) == id) {
            server.classical_key = None;
        }
    }
}

/// What is said when the new key is in its place: the servers in `spots` that still let the old one in are named.
fn replaced_words(name: &str, spots: &[SpotResult]) -> Words {
    let left: Vec<&str> = spots.iter().filter(|one| matches!(one.state, SpotState::OldLineKept(_))).map(|one| one.spot.name()).collect();
    if left.is_empty() {
        Words::new("azworkspace-rotate-done").arg("key", name)
    } else {
        Words::new("azworkspace-rotate-done-except").arg("key", name).arg("hosts", left.join(", "))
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
        KeyAnswer::Replaced { key, name, result } => {
            let done = match result {
                Ok(done) => done,
                Err(words) => {
                    ws.ssh_ui.replacing.retain(|id| *id != key);
                    ws.notice = Some(words);
                    return Next { jobs: look_job(ws).into_iter().collect(), ..Next::nothing() };
                }
            };
            let before = kept_ref(ws, &key);
            ws.notice = match &done.end {
                End::AsBefore | End::Left { .. } => Some(Words::new("azworkspace-rotate-kept").arg("key", &name).arg("hosts", done.refused().join(", "))),
                End::File { .. } => Some(replaced_words(&name, &done.spots)),
                // half of it: the rest is said when it is done
                End::Kept(_) => None,
            };
            note_new(ws, &key, &name, &done);
            if let (End::Kept(new), Some(old)) = (done.end, before) {
                let spots = done.spots.into_iter().map(|one| one.spot).collect();
                ws.ssh_ui.old_lines.push(OldLines { id: key, name, old, new, spots });
            } else {
                ws.ssh_ui.replacing.retain(|id| *id != key);
            }
            Next { jobs: look_job(ws).into_iter().collect(), ..Next::save() }
        }
        KeyAnswer::OldOff { lines, result } => {
            ws.ssh_ui.replacing.retain(|id| *id != lines.id);
            ws.notice = Some(match result {
                Ok(spots) => {
                    for one in &spots {
                        if let (Spot::Server { id, .. }, SpotState::Done) = (&one.spot, &one.state) {
                            gave_up(ws, id, &lines.id);
                        }
                    }
                    replaced_words(&lines.name, &spots)
                }
                // the new key is in its place, and every server still lets the old one in
                Err(words) => words,
            });
            Next { jobs: look_job(ws).into_iter().collect(), ..Next::save() }
        }
        KeyAnswer::FirstLogin { server, result } => match result {
            // the key is on it: what the server is, the look says
            Ok(first_in) => {
                let (said, login) = match first_in {
                    FirstIn::KeyAdded => ("azworkspace-first-login-done", Some(LoginPassword::Typed)),
                    FirstIn::Renewed => ("azworkspace-first-login-renewed", Some(LoginPassword::Kept)),
                    FirstIn::KeyWasThere => ("azworkspace-first-login-was-there", None),
                };
                ws.notice = Some(Words::new(said).arg("server", name_of(ws, &server)));
                if let (Some(entry), Some(login)) = (ws.workspace.server_mut(&server), login) {
                    entry.login_password = login;
                    entry.note_door();
                }
                Next { jobs: crate::ws_jobs::host_check_job(ws, &server).into_iter().collect(), ..Next::save() }
            }
            // it stands at the server, with the way to try once more
            Err(words) => {
                if let Some(entry) = ws.workspace.server_mut(&server) {
                    entry.checks = vec![crate::ws_jobs::no_connection(words)];
                }
                Next::save()
            }
        },
        KeyAnswer::Passwords { server, to, result } => {
            let name = name_of(ws, &server);
            if let (Some(entry), Ok(())) = (ws.workspace.server_mut(&server), &result) {
                entry.passwords = match to {
                    Passwords::Off => TakesPasswords::No,
                    Passwords::On => TakesPasswords::Yes,
                };
                entry.note_door();
            }
            ws.notice = Some(match (result, to) {
                (Ok(()), Passwords::Off) => Words::new("azworkspace-password-off-done").arg("server", name.as_str()),
                (Ok(()), Passwords::On) => Words::new("azworkspace-password-on-done").arg("server", name.as_str()),
                (Err(words), Passwords::Off | Passwords::On) => words,
            });
            Next::save()
        }
        KeyAnswer::NewPassword { server, result } => {
            let name = name_of(ws, &server);
            ws.notice = Some(match result {
                Ok(()) => {
                    if let Some(entry) = ws.workspace.server_mut(&server) {
                        entry.login_password = LoginPassword::Kept;
                        entry.note_door();
                    }
                    Words::new("azworkspace-login-password-done").arg("server", name)
                }
                Err(words) => words,
            });
            Next::save()
        }
        KeyAnswer::ShowPassword { server, result } => {
            match result {
                Ok(password) => {
                    let login = ws.workspace.server(&server).map(|entry| format!("{}@{}", entry.user, entry.host)).unwrap_or_default();
                    ws.sheet = Sheet::Password { address: login, password: password.expose().to_string(), shown: PasswordShown::Kept };
                }
                Err(words) => ws.notice = Some(words),
            }
            Next::nothing()
        }
    }
}

#[cfg(test)]
#[path = "ws_key_work_test.rs"]
mod ws_key_work_test;
