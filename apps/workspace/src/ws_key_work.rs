//! What a press on the page of the keys changes in the keychain, in a file of this computer or on a server: a key is made, put on a
//! server, replaced on every server that it opens, deleted, or written back to its file; the first sign-in with the password of a server
//! puts the key there. The lock down of a server, after which no password opens it, is in [`crate::ws_orders`].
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
};

use azul_storage::keyring::KeyringStore;
use azworkspace_core::{
    key_files,
    key_list::{can_be_put, same_file, ListedKey, NotReplaced, Role, UsedOn},
    key_store::{load, KeyStore, MemoryKeyStore},
    limits::Limits,
    ssh::{SshTransport, Target},
    ssh_audit,
    ssh_keys::{self, KeyRef},
    ssh_move::{self, RealFs},
    ssh_password,
    ssh_rotate::{self, End, OwnHost, Reach, Replaced, SignIn, Spot, SpotResult, SpotState, MAX_SPOTS},
    ssh_upgrade::{self, KeyWay},
    ssh_vault::{id_of, Listed, Name},
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

use crate::{
    ws::{Services, Sheet, Ws},
    ws_actions::{work, Effect},
    ws_jobs::{target_of, Next, WsJob, WsResult},
    ws_key_records::Records,
    ws_key_way::{ToServer, WithKey},
    ws_keystore::KeyringKeys,
    ws_new_key::{NewKeyAct, NewKeyAnswer, NewKeyJob},
    ws_orders::{LockAct, LockAnswer, LockJob},
    ws_sign_out::Left,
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
    Lock(LockAct),
    /// Another signing key for this computer.
    NewKey(NewKeyAct),
}

/// The sheets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum KeySheet {
    New,
    Put { key: String },
    Delete { key: String },
    Replace { key: String },
    FirstLogin { server: String },
    LockDown { server: String },
    NewKey,
}

pub(crate) const fn name(sheet: &KeySheet) -> &'static str {
    match sheet {
        KeySheet::New => "ssh-new-key",
        KeySheet::Put { .. } => "ssh-put-key",
        KeySheet::Delete { .. } => "ssh-delete-key",
        KeySheet::Replace { .. } => "ssh-rotate",
        KeySheet::FirstLogin { .. } => "ssh-first-login",
        KeySheet::LockDown { .. } => "server-lock-down",
        KeySheet::NewKey => "signing-new-key",
    }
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
    servers: BTreeMap<String, ToServer>,
    /// What holds the keys of the keychain that were used, by their names there. A key is read once and stays in memory until the work is over: a
    /// sign-out in the middle does not close the way back.
    held: Arc<Mutex<BTreeMap<String, Arc<dyn SshTransport>>>>,
}

impl Ways {
    pub(crate) fn to(ws: &Ws, spots: &[Spot]) -> Ways {
        let to = |spot: &Spot| match spot {
            Spot::Server { id, .. } => Some((id.clone(), ToServer::to(ws, id)?)),
            Spot::Host(_) => None,
        };
        Ways { services: ws.services.clone(), servers: spots.iter().filter_map(to).collect(), held: Arc::default() }
    }

    /// Tells the window what the servers said of themselves.
    pub(crate) fn tell(&self, emit: &mut dyn FnMut(WsResult)) {
        for server in self.servers.values() {
            server.tell(emit);
        }
    }

    fn kept(&self, key: &KeyRef) -> Arc<dyn SshTransport> {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        held.entry(key.store_name().unwrap_or_else(|| key.path.clone())).or_insert_with(|| self.services.for_key(Some(key)).ssh).clone()
    }
}

/// The way to one server of a replace.
enum To<'a> {
    Host(OwnHost<'a>),
    Server(WithKey),
}

impl To<'_> {
    fn change(&self, host: impl FnOnce(&OwnHost<'_>) -> Result<(), String>, server: impl FnOnce(&WithKey) -> Outcome<()>) -> Result<(), String> {
        match self {
            To::Host(one) => host(one),
            To::Server(one) => server(one).map_err(|words| words.key),
        }
    }
}

impl Ways {
    fn way<'a>(&self, spot: &'a Spot, with: SignIn<'a>) -> Result<To<'a>, String> {
        match (spot, with) {
            (Spot::Host(name), SignIn::File { path, line }) => Ok(To::Host(OwnHost { name, file: path, line })),
            // `ListedKey::replaced_on` names no host for a key of the keychain
            (Spot::Host(host), SignIn::Kept(_)) => Err(host.clone()),
            (Spot::Server { id, .. }, with) => {
                let server = self.servers.get(id).ok_or_else(|| id.clone())?;
                let (ssh, path) = match with {
                    SignIn::File { path, .. } => (self.services.ssh.clone(), path.to_path_buf()),
                    SignIn::Kept(key) => (self.kept(key), PathBuf::from(&key.path)),
                };
                Ok(To::Server(server.with(ssh, path, with.line())))
            }
        }
    }
}

impl Reach for Ways {
    fn openssh(&self, spot: &Spot, with: SignIn<'_>) -> String {
        match (spot, self.way(spot, with)) {
            (_, Ok(To::Host(host))) => host.openssh(),
            // every look at a server notes its version
            (Spot::Server { id, .. }, Ok(To::Server(_))) => self.servers.get(id).map(|server| server.openssh.clone()).unwrap_or_default(),
            (Spot::Host(_), Ok(To::Server(_))) | (_, Err(_)) => String::new(),
        }
    }

    fn here(&self) -> String {
        ssh_rotate::own_version()
    }

    fn let_in(&self, spot: &Spot, with: SignIn<'_>, line: &str) -> Result<(), String> {
        self.way(spot, with)?.change(|host| host.let_in(line), |server| server.let_in(line))
    }

    fn signs_in(&self, spot: &Spot, with: SignIn<'_>) -> Result<(), String> {
        self.way(spot, with)?.change(|host| host.signs_in(), WithKey::signs_in)
    }

    fn take_out(&self, spot: &Spot, with: SignIn<'_>, old: &str) -> Result<(), String> {
        self.way(spot, with)?.change(|host| host.take_out(old), |server| server.take_out(old))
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
        same_key_file(&self.path, file)
    }
}

/// Whether both paths lead to one file.
fn same_key_file(one: &str, other: &str) -> bool {
    let real = |path: &str| std::fs::canonicalize(path).ok();
    same_file(one, other) || real(one).is_some_and(|one| real(other) == Some(one))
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
    /// `own`: the key that signs in at the server.
    Put { key: String, public_line: String, server: String, own: Box<KeyRef>, way: Box<ToServer>, services: Services },
    /// `kept`: it is in the keychain. `files`: it lies there. `needed`: the files that the app signs in with.
    Delete { key: String, fingerprint: Option<String>, kept: Option<KeyRef>, files: Vec<String>, needed: Vec<KeyFile>, records: Records, keyring: Option<Arc<dyn KeyringStore>> },
    Protect { what: Closed, paths: Vec<String> },
    WriteBack { key: KeyRef, path: String, keyring: Option<Arc<dyn KeyringStore>> },
    Replace { key: String, name: String, old: Box<Old>, spots: Vec<Spot>, ways: Box<Ways> },
    /// `stays`: the logins that do not get the new key.
    TakeOldOff { lines: Box<OldLines>, stays: Vec<Login>, ways: Box<Ways> },
    FirstLogin { server: String, target: Target, key: KeyRef, password: Secret, services: Services, keyring: Option<Arc<dyn KeyringStore>> },
    Lock(Box<LockJob>),
    NewKey(Box<NewKeyJob>),
}

impl KeyJob {
    /// What is told when a sign-out drops it.
    pub(crate) fn left(&self) -> Left {
        match self {
            KeyJob::Lock(_) | KeyJob::NewKey(_) => Left::Servers,
            KeyJob::Make { .. }
            | KeyJob::Put { .. }
            | KeyJob::Delete { .. }
            | KeyJob::Protect { .. }
            | KeyJob::WriteBack { .. }
            | KeyJob::Replace { .. }
            | KeyJob::TakeOldOff { .. }
            | KeyJob::FirstLogin { .. } => Left::Keys,
        }
    }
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
    FirstLogin { server: String, result: Result<(), Words> },
    Lock(Box<LockAnswer>),
    NewKey(Box<NewKeyAnswer>),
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
            let own = ws.workspace.server(&server).and_then(|server| server.key.clone());
            let (true, Some(public_line), Some(own), Some(way)) = (is_open, key.public_line, own, ToServer::to(ws, &server)) else { return };
            let services = ws.services.clone();
            work(ws, "azworkspace-busy-key-put", job_of(KeyJob::Put { key: id, public_line, server, own: Box::new(own), way: Box::new(way), services }), out);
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
            let (needed, records) = (key_files_of(ws, &[]), Records::of(&ws.services));
            work(ws, "azworkspace-busy-key-delete", job_of(KeyJob::Delete { key: id, fingerprint: key.fingerprint, kept, files, needed, records, keyring }), out);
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
            match start_replace(ws, &id) {
                Start::Job(job) => work(ws, "azworkspace-busy-rotate", *job, out),
                Start::Held(words) => ws.notice = Some(words),
                Start::AtWork | Start::NotHere => {}
            }
        }
        KeyAct::FirstLoginAsk(server) => open_sheet(ws, KeySheet::FirstLogin { server }),
        KeyAct::FirstLogin(server) => {
            ws.sheet = Sheet::None;
            if let Some(job) = first_login_job(ws, &server) {
                work(ws, "azworkspace-busy-first-login", job, out);
            }
        }
        KeyAct::Lock(act) => crate::ws_orders::reduce(ws, act, out),
        KeyAct::NewKey(act) => crate::ws_new_key::reduce(ws, act, out),
    }
}

/// How the replace of a key begins.
#[must_use]
pub(crate) enum Start {
    Job(Box<WsJob>),
    /// Why it cannot be replaced now.
    Held(Words),
    /// It is being replaced already.
    AtWork,
    /// The key went out of the list, or it is a file of a sample.
    NotHere,
}

/// The work that replaces the key `id` on every server that it opens. The key counts as being replaced from here on.
pub(crate) fn start_replace(ws: &mut Ws, id: &str) -> Start {
    if ws.ssh_ui.replacing.iter().any(|one| one == id) {
        return Start::AtWork;
    }
    // the old key stays in the list beside the new one
    if !ws.workspace.ssh.has_room() {
        return Start::Held(too_many());
    }
    let Some(key) = listed_key(ws, id) else { return Start::NotHere };
    let (spots, public_line) = match can_replace(ws, &key) {
        Ok(can) => can,
        Err(words) => return Start::Held(words),
    };
    let old = match (key.file(), kept_ref(ws, id)) {
        // a sample has no host of an ssh config to go to
        (Some(_), _) if ws.services.sample_dns.is_some() => return Start::NotHere,
        (Some(path), _) => Old::File { path: path.to_string(), public_line, others: key_files_of(ws, &spots) },
        (None, Some(key)) => Old::Kept { key, keyring: ws.services.keyring_for_jobs() },
        (None, None) => return Start::NotHere,
    };
    let ways = Box::new(Ways::to(ws, &spots));
    ws.ssh_ui.replacing.push(id.to_string());
    Start::Job(Box::new(job_of(KeyJob::Replace { key: id.to_string(), name: key.name, old: Box::new(old), spots, ways })))
}

/// Where a new key can take the place of `key`, and the public line of `key`; or why that cannot be done from here.
pub(crate) fn can_replace(ws: &Ws, key: &ListedKey) -> Result<(Vec<Spot>, String), Words> {
    if let Some(server) = has_older(ws, key) {
        return Err(Words::new("azworkspace-rotate-older-first").arg("server", server));
    }
    let spots = key.replaced_on().map_err(|why| match why {
        NotReplaced::NoServer => Words::new("azworkspace-key-replace-no-server"),
        NotReplaced::TwoPlaces => Words::new("azworkspace-key-replace-two-places"),
        NotReplaced::NotForTerminal => Words::new("azworkspace-keys-todo-no-terminal"),
        NotReplaced::OtherProgram => Words::new("azworkspace-key-other-program"),
        NotReplaced::HasNewer => Words::new("azworkspace-keys-todo-replaced"),
        NotReplaced::TooMany => Words::new("azworkspace-rotate-too-many").arg("max", MAX_SPOTS),
    })?;
    match &key.public_line {
        Some(line) => Ok((spots, line.clone())),
        None => Err(Words::new("azworkspace-key-no-public")),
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
fn has_older(ws: &Ws, key: &ListedKey) -> Option<String> {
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

/// Runs the work. `emit` gets what the servers said of themselves.
pub(crate) fn run(job: KeyJob, limits: &Limits, emit: &mut dyn FnMut(WsResult)) -> KeyAnswer {
    match job {
        KeyJob::Make { name, keyring } => {
            let result = ssh_keys::generate_in_store(store(keyring).as_ref(), &name);
            KeyAnswer::Made { name, result }
        }
        KeyJob::Put { key, public_line, server, own, way, services } => {
            let result = way.with_key(&services, &own).let_in(&public_line);
            way.tell(emit);
            KeyAnswer::Put { key, server, result }
        }
        KeyJob::Delete { key, fingerprint, kept, files, needed, records, keyring } => {
            KeyAnswer::Deleted { result: delete(fingerprint.as_deref(), kept.as_ref(), &files, &needed, &records, keyring), key }
        }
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
            ways.tell(emit);
            KeyAnswer::Replaced { key, name, result }
        }
        KeyJob::TakeOldOff { lines, stays, ways } => {
            // the records first: with the old key off its server, azproxy would have no way in
            let result = records_follow(ways.services.proxy_home.as_deref(), &lines.old, &lines.new, &stays).and_then(|()| ssh_rotate::take_old_off(&*ways, &lines.old, &lines.new, &lines.spots));
            ways.tell(emit);
            KeyAnswer::OldOff { lines: *lines, result }
        }
        KeyJob::FirstLogin { server, target, key, password, services, keyring } => KeyAnswer::FirstLogin { server, result: first_login(&target, &key, password, &services, keyring, limits) },
        KeyJob::Lock(job) => KeyAnswer::Lock(Box::new(crate::ws_orders::run(*job))),
        KeyJob::NewKey(job) => KeyAnswer::NewKey(Box::new(crate::ws_new_key::run(*job))),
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

/// Whether `reference`, as azproxy and azci write it down, is this key of the keychain.
fn is_kept_as(kept: &KeyRef, reference: &Path) -> bool {
    kept.store_name().is_some_and(|name| azproxy::sshkey::store_name(reference) == Some(name.as_str()))
}

/// Whether azproxy or azci signs in somewhere with this key of the keychain. The account `azci` of a server has a line of its own for the key, which
/// stays when root gets a new key.
pub(crate) fn others_sign_in(records: &Records, kept: &KeyRef) -> bool {
    !records.that_sign_in(&|key| is_kept_as(kept, key)).is_empty()
}

/// The key off this computer: its files first, since a file may hold another key by now, and then nothing more is deleted. A file that the
/// app signs in with stays, whatever name it has there. So does a key that azproxy or azci signs in with.
fn delete(fingerprint: Option<&str>, kept: Option<&KeyRef>, files: &[String], needed: &[KeyFile], records: &Records, keyring: Option<Arc<dyn KeyringStore>>) -> Outcome<()> {
    let signs_in: Vec<&str> = needed.iter().filter(|needed| files.iter().any(|file| needed.is(file))).map(|needed| needed.server.as_str()).collect();
    if !signs_in.is_empty() {
        return Err(Words::new("azworkspace-key-delete-signs-in").arg("servers", signs_in.join(", ")));
    }
    let of_others = records.that_sign_in(&|key| {
        let of_file = || key.to_str().is_some_and(|path| files.iter().any(|file| same_key_file(path, file)));
        kept.is_some_and(|kept| is_kept_as(kept, key)) || of_file()
    });
    if !of_others.is_empty() {
        return Err(Words::new("azworkspace-key-delete-records").arg("names", of_others.join(", ")));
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

fn first_login(target: &Target, key: &KeyRef, password: Secret, services: &Services, keyring: Option<Arc<dyn KeyringStore>>, limits: &Limits) -> Outcome<()> {
    // a sample run has no keyring, and its server takes every password
    if keyring.is_none() {
        return Ok(());
    }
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
                    crate::ws_new_key::login_stays(ws, &key, &words);
                    ws.notice = Some(words);
                    return Next { jobs: look_job(ws).into_iter().collect(), ..Next::nothing() };
                }
            };
            let before = kept_ref(ws, &key);
            ws.notice = match &done.end {
                End::AsBefore | End::Left { .. } => {
                    let words = Words::new("azworkspace-rotate-kept").arg("key", &name).arg("hosts", done.refused().join(", "));
                    crate::ws_new_key::login_stays(ws, &key, &words);
                    Some(words)
                }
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
            let words = match result {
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
            };
            ws.notice = Some(words.clone());
            crate::ws_new_key::login_moved(ws, &lines.id, &words);
            Next { jobs: look_job(ws).into_iter().collect(), ..Next::save() }
        }
        KeyAnswer::FirstLogin { server, result } => match result {
            // the key is on it: what the server is, the look says
            Ok(()) => {
                ws.notice = Some(Words::new("azworkspace-first-login-done").arg("server", name_of(ws, &server)));
                Next { jobs: crate::ws_jobs::host_check_job(ws, &server).into_iter().collect(), ..Next::nothing() }
            }
            // it stands at the server, with the way to try once more
            Err(words) => {
                if let Some(entry) = ws.workspace.server_mut(&server) {
                    entry.checks = vec![crate::ws_jobs::no_connection(words)];
                }
                Next::save()
            }
        },
        KeyAnswer::Lock(answer) => crate::ws_orders::apply(ws, *answer),
        KeyAnswer::NewKey(answer) => crate::ws_new_key::apply(ws, *answer),
    }
}

#[cfg(test)]
#[path = "ws_key_work_test.rs"]
mod ws_key_work_test;
