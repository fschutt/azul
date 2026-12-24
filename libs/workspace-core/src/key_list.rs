//! The SSH keys as the page of the keys shows them: one line for each key, whatever it was found by.
//!
//! A key may be known from several sides: a server of the workspace signs in with it, it was moved
//! from a file into the keychain, the audit saw its file, another program holds it. [`keys`] puts
//! them together by the fingerprint and says for each its name, where it is used, where it lies,
//! when it was made and what there is to do. Pure: it reads the workspace and the report of the
//! audit, no file and no keychain.

use crate::{
    admin_model::{Server, Workspace},
    ssh_audit::{AuditReport, KeyIssue},
    ssh_keys::{is_post_quantum, openssh_takes_hybrid, KeyRef},
    ssh_rotate::{Spot, MAX_SPOTS},
    ssh_vault::{id_of, Standing},
};

/// Where a key lies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    /// In the keychain of the system, kept by AzWorkspace.
    Keychain,
    /// In this file.
    File(String),
    /// Another program of this computer holds it (a password manager, a hardware key's program).
    OtherProgram,
}

/// When a key was made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Made {
    /// Seconds since 1970.
    At(u64),
    NotKnown,
}

/// What a key is for a server of the workspace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// The app signs in with it.
    SignsIn,
    /// It opens the server, and the app signs in with another one.
    Opens,
}

/// Where a key is used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UsedOn {
    /// A server of the workspace.
    Server { id: String, name: String, role: Role },
    /// A host of the config of ssh.
    Host(String),
    /// A host of the config of ssh that is a server of the workspace, which is in the list too. A person is shown the server.
    SameServer(String),
    /// A rule of the config of ssh that is no single host (`*.example.com`, a `Match` block).
    Rule(String),
    /// ssh tries it on every host: it has one of the names ssh looks for.
    AnyHost,
}

/// Something to do about a key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Todo {
    /// The key itself, as the audit found it.
    Issue(KeyIssue),
    /// The server has a newer key, and this one still opens it.
    StillOn { server: String, name: String },
    /// The key is in the keychain, and its file still lies there.
    FileStillThere,
    /// The key is in the keychain only: a terminal cannot use it.
    NotForTerminal,
    /// A newer key took its place on the servers.
    Replaced,
}

/// Why a key cannot be replaced from here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotReplaced {
    /// No server is known that it opens.
    NoServer,
    /// It lies in more than one place: what uses the other one would be left with the old key.
    TwoPlaces,
    /// It is in the keychain, and hosts of the config of ssh want it too, where nothing can use it now.
    NotForTerminal,
    /// Another program holds it.
    OtherProgram,
    /// A newer key took its place already.
    HasNewer,
    /// More servers than one replace goes to.
    TooMany,
}

/// Why a key cannot be deleted from here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotDeleted {
    /// The app signs in to these servers with it: it would be locked out.
    SignsIn(Vec<String>),
    /// This server still has its line, and the old key goes with the button that takes it off.
    StillOn(String),
    /// Another program holds it.
    OtherProgram,
}

/// Why a key cannot be put on a server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotPut {
    /// The app has no key of its own for the server yet.
    NoSignIn,
    /// The ssh of the server does not know this type of key.
    TypeNotTaken,
}

/// One key of the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListedKey {
    /// What the page knows it by: its fingerprint, or its file when the fingerprint is not known.
    pub id: String,
    pub name: String,
    pub algorithm: String,
    /// The size of an RSA or DSA key.
    pub bits: Option<u32>,
    pub fingerprint: Option<String>,
    pub public_line: Option<String>,
    pub places: Vec<Place>,
    pub made: Made,
    pub used_on: Vec<UsedOn>,
    pub todo: Vec<Todo>,
}

impl ListedKey {
    /// The files it lies in: one most of the time, more when it was copied.
    pub fn files(&self) -> impl Iterator<Item = &str> {
        self.places.iter().filter_map(|place| match place {
            Place::File(path) => Some(path.as_str()),
            Place::Keychain | Place::OtherProgram => None,
        })
    }

    /// The first file it lies in.
    #[must_use]
    pub fn file(&self) -> Option<&str> {
        self.files().next()
    }

    /// Where it is used, each place once: what a person is shown.
    pub fn shown_on(&self) -> impl Iterator<Item = &UsedOn> {
        self.used_on.iter().filter(|used| !matches!(used, UsedOn::SameServer(_)))
    }

    /// Whether the app keeps it in the keychain.
    #[must_use]
    pub fn is_kept(&self) -> bool {
        self.places.contains(&Place::Keychain)
    }

    /// The servers on which a new key can take its place.
    ///
    /// # Errors
    ///
    /// Why it cannot be replaced from here.
    pub fn replaced_on(&self) -> Result<Vec<Spot>, NotReplaced> {
        if self.todo.iter().any(|todo| matches!(todo, Todo::StillOn { .. } | Todo::Replaced)) {
            return Err(NotReplaced::HasNewer);
        }
        let is_kept = self.is_kept();
        match self.files().count() + usize::from(is_kept) {
            0 => return Err(NotReplaced::OtherProgram),
            1 => {}
            _ => return Err(NotReplaced::TwoPlaces),
        }
        let mut spots = Vec::new();
        for used in &self.used_on {
            match used {
                UsedOn::Server { id, name, .. } => spots.push(Spot::Server { id: id.clone(), name: name.clone() }),
                UsedOn::Host(_) if is_kept => return Err(NotReplaced::NotForTerminal),
                // the config may sign in as another user than the app: that login gets the new key too
                UsedOn::Host(host) | UsedOn::SameServer(host) if !is_kept => spots.push(Spot::Host(host.clone())),
                UsedOn::Host(_) | UsedOn::SameServer(_) | UsedOn::Rule(_) | UsedOn::AnyHost => {}
            }
        }
        match spots.len() {
            0 => Err(NotReplaced::NoServer),
            1..=MAX_SPOTS => Ok(spots),
            _ => Err(NotReplaced::TooMany),
        }
    }

    /// Whether it can be deleted from this computer.
    ///
    /// # Errors
    ///
    /// Why it cannot: the app would be locked out of a server, or it is not the app's to delete.
    pub fn may_be_deleted(&self) -> Result<(), NotDeleted> {
        let signs_in: Vec<String> = self.used_on.iter().filter_map(|used| if let UsedOn::Server { name, role: Role::SignsIn, .. } = used { Some(name.clone()) } else { None }).collect();
        if !signs_in.is_empty() {
            return Err(NotDeleted::SignsIn(signs_in));
        }
        if let Some(name) = self.todo.iter().find_map(|todo| if let Todo::StillOn { name, .. } = todo { Some(name.clone()) } else { None }) {
            return Err(NotDeleted::StillOn(name));
        }
        if self.is_kept() || self.file().is_some() {
            Ok(())
        } else {
            Err(NotDeleted::OtherProgram)
        }
    }

    /// Whether it opens this server of the workspace.
    #[must_use]
    pub fn opens(&self, server: &str) -> bool {
        self.used_on.iter().any(|used| matches!(used, UsedOn::Server { id, .. } if id == server))
    }
}

/// Whether the key can be put on this server with the key that the app signs in with.
///
/// # Errors
///
/// Why it cannot.
pub fn can_be_put(key: &ListedKey, server: &Server) -> Result<(), NotPut> {
    if server.key.is_none() {
        Err(NotPut::NoSignIn)
    } else if is_post_quantum(&key.algorithm) && !openssh_takes_hybrid(&server.openssh) {
        Err(NotPut::TypeNotTaken)
    } else {
        Ok(())
    }
}

/// Whether two paths name one file, as far as the text says it: the home folder is written as `~` or in full.
#[must_use]
pub fn same_file(a: &str, b: &str) -> bool {
    let ends_like = |short: &str, long: &str| short.strip_prefix('~').is_some_and(|rest| rest.starts_with(['/', '\\']) && !long.starts_with('~') && long.ends_with(rest));
    !a.is_empty() && (a == b || ends_like(a, b) || ends_like(b, a))
}

/// The last part of a path, whatever system it is of.
fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().filter(|name| !name.is_empty()).unwrap_or(path)
}

/// What a pattern of the config of ssh stands for.
fn used_by_pattern(pattern: &str) -> UsedOn {
    if pattern == "*" {
        UsedOn::AnyHost
    } else if pattern.contains(['*', '?', '!', ' ']) {
        UsedOn::Rule(pattern.to_string())
    } else {
        UsedOn::Host(pattern.to_string())
    }
}

/// The list while it is put together.
struct List<'a> {
    ws: &'a Workspace,
    keys: Vec<ListedKey>,
}

impl List<'_> {
    /// The line of this key: the one that is there, or a new one.
    fn at(&mut self, id: String, name: &str) -> &mut ListedKey {
        let found = self.keys.iter().position(|key| key.id == id);
        let index = found.unwrap_or_else(|| {
            let made = self.ws.ssh.kept_key(&id).and_then(|kept| kept.made).map_or(Made::NotKnown, Made::At);
            self.keys.push(ListedKey { id, name: name.to_string(), algorithm: String::new(), bits: None, fingerprint: None, public_line: None, places: Vec::new(), made, used_on: Vec::new(), todo: Vec::new() });
            self.keys.len() - 1
        });
        &mut self.keys[index]
    }

    /// The id of the line that has this file as its place. A file holds one key: whoever names the file means that one, also when he knows no
    /// fingerprint, or the one of a key that lay there before.
    fn id_at(&self, file: &str) -> Option<String> {
        self.keys.iter().find(|key| key.files().any(|there| same_file(there, file))).map(|key| key.id.clone())
    }

    /// The line of a key of the workspace, with its place.
    fn kept(&mut self, key: &KeyRef) -> &mut ListedKey {
        let there = if key.store_name().is_some() { None } else { self.id_at(&key.path) };
        let id = there.unwrap_or_else(|| id_of(key));
        let name = self.ws.ssh.kept_key(&id).map_or(key.label.as_str(), |kept| kept.name.text());
        let line = self.at(id, name);
        // a server that came from azproxy names a file, and nothing of the key in it
        if !key.algorithm.is_empty() {
            line.algorithm.clone_from(&key.algorithm);
        }
        if key.fingerprint.is_some() {
            line.fingerprint.clone_from(&key.fingerprint);
        }
        if key.public_line.is_some() {
            line.public_line.clone_from(&key.public_line);
        }
        let place = if key.store_name().is_some() { Place::Keychain } else { Place::File(key.path.clone()) };
        add(&mut line.places, place);
        line
    }
}

fn add<T: PartialEq>(list: &mut Vec<T>, one: T) {
    if !list.contains(&one) {
        list.push(one);
    }
}

/// Every key once, by its name.
#[must_use]
pub fn keys(ws: &Workspace, report: Option<&AuditReport>) -> Vec<ListedKey> {
    let mut list = List { ws, keys: Vec::new() };
    for server in &ws.servers {
        let used = |role| UsedOn::Server { id: server.id.clone(), name: server.name.clone(), role };
        if let Some(key) = &server.key {
            add(&mut list.kept(key).used_on, used(Role::SignsIn));
        }
        if let Some(old) = &server.classical_key {
            let line = list.kept(old);
            add(&mut line.used_on, used(Role::Opens));
            add(&mut line.todo, Todo::StillOn { server: server.id.clone(), name: server.name.clone() });
        }
    }
    for kept in &ws.ssh.kept {
        let line = list.kept(&kept.key);
        match kept.standing {
            Standing::InUse => {}
            Standing::Replaced => add(&mut line.todo, Todo::Replaced),
        }
    }
    for moved in ws.ssh.moved.iter().filter(|moved| moved.progress.kept) {
        let line = list.kept(&moved.key);
        for host in &moved.hosts {
            add(&mut line.used_on, used_by_pattern(host));
        }
        add(&mut line.todo, if moved.progress.deleted { Todo::NotForTerminal } else { Todo::FileStillThere });
    }
    for seen in report.map(|report| report.keys.as_slice()).unwrap_or_default() {
        let name = match (file_name(&seen.path), seen.comment.as_str()) {
            ("", "") => seen.algorithm.as_str(),
            ("", comment) => comment,
            (file, _) => file,
        };
        let there = list.id_at(&seen.path);
        let is_its_file = there.is_some();
        let line = list.at(there.or_else(|| seen.fingerprint.clone()).unwrap_or_else(|| seen.path.clone()), name);
        // the file itself says what lies in it now
        if line.algorithm.is_empty() || (is_its_file && seen.fingerprint.is_some()) {
            line.algorithm.clone_from(&seen.algorithm);
        }
        line.bits = line.bits.or(seen.bits);
        if seen.fingerprint.is_some() {
            line.fingerprint.clone_from(&seen.fingerprint);
        }
        if line.public_line.is_none() || (is_its_file && seen.public_line.is_some()) {
            line.public_line.clone_from(&seen.public_line);
        }
        if seen.path.is_empty() {
            add(&mut line.places, Place::OtherProgram);
        } else if !line.files().any(|there| same_file(there, &seen.path)) {
            add(&mut line.places, Place::File(seen.path.clone()));
        }
        if line.made == Made::NotKnown && seen.modified > 0 {
            line.made = Made::At(seen.modified);
        }
        for pattern in &seen.hosts {
            add(&mut line.used_on, used_by_pattern(pattern));
        }
        for issue in &seen.issues {
            add(&mut line.todo, Todo::Issue(*issue));
        }
    }
    let mut keys = list.keys;
    for key in &mut keys {
        for server in ws.ssh.put_on.get(&key.id).into_iter().flatten().filter_map(|id| ws.server(id)) {
            if !key.opens(&server.id) {
                key.used_on.insert(0, UsedOn::Server { id: server.id.clone(), name: server.name.clone(), role: Role::Opens });
            }
        }
        // a server of the workspace that the config of ssh names too is one place, not two
        let servers: Vec<&Server> = key.used_on.iter().filter_map(|used| if let UsedOn::Server { id, .. } = used { ws.server(id) } else { None }).collect();
        for used in &mut key.used_on {
            if let UsedOn::Host(host) = used {
                if servers.iter().any(|server| server.name.eq_ignore_ascii_case(host) || server.host.eq_ignore_ascii_case(host)) {
                    *used = UsedOn::SameServer(std::mem::take(host));
                }
            }
        }
        // the keychain has it, so the file is what is left of the move: that says it, not the file's own faults
        if key.todo.contains(&Todo::FileStillThere) {
            key.todo.retain(|todo| *todo != Todo::Issue(KeyIssue::NoPassword));
            // somebody took the file away by hand
            if report.is_some() && key.file().is_none() {
                key.todo.retain(|todo| *todo != Todo::FileStillThere);
                key.todo.push(Todo::NotForTerminal);
            }
        }
    }
    keys.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then_with(|| a.id.cmp(&b.id)));
    keys
}

#[cfg(test)]
#[path = "key_list_test.rs"]
mod key_list_test;
