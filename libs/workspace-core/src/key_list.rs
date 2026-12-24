//! The SSH keys as the page of the keys shows them: one line for each key, whatever it was found by.
//!
//! A key may be known from several sides: a server of the workspace signs in with it, it was moved
//! from a file into the keychain, the audit saw its file, another program holds it. [`keys`] puts
//! them together by the fingerprint and says for each its name, where it is used, where it lies,
//! when it was made and what there is to do. Pure: it reads the workspace and the report of the
//! audit, no file and no keychain.

use crate::{
    admin_model::Workspace,
    ssh_audit::{AuditReport, KeyIssue},
    ssh_keys::KeyRef,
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

/// Where a key is used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UsedOn {
    /// A server of the workspace.
    Server { id: String, name: String },
    /// A host of the config of ssh.
    Host(String),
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
    /// The file it lies in, when it does.
    #[must_use]
    pub fn file(&self) -> Option<&str> {
        self.places.iter().find_map(|place| match place {
            Place::File(path) => Some(path.as_str()),
            Place::Keychain | Place::OtherProgram => None,
        })
    }

    /// The hosts of the config of ssh on which this key file can be replaced with the person's own ssh. `None` when it is no file, when no
    /// host is named, and when a server of the workspace signs in with it: the file is changed at the end, and that server would be left
    /// with a key that nobody has.
    #[must_use]
    pub fn replaced_on(&self) -> Option<Vec<String>> {
        self.file()?;
        let mut hosts = Vec::new();
        for used in &self.used_on {
            match used {
                UsedOn::Host(host) => hosts.push(host.clone()),
                UsedOn::Server { .. } => return None,
                UsedOn::Rule(_) | UsedOn::AnyHost => {}
            }
        }
        (!hosts.is_empty()).then_some(hosts)
    }

    /// Whether this server of the workspace signs in with it.
    #[must_use]
    pub fn opens(&self, server: &str) -> bool {
        self.used_on.iter().any(|used| matches!(used, UsedOn::Server { id, .. } if id == server))
    }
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
            let made = self.ws.ssh.made.get(&id).map_or(Made::NotKnown, |at| Made::At(*at));
            self.keys.push(ListedKey { id, name: name.to_string(), algorithm: String::new(), bits: None, fingerprint: None, public_line: None, places: Vec::new(), made, used_on: Vec::new(), todo: Vec::new() });
            self.keys.len() - 1
        });
        &mut self.keys[index]
    }

    /// The line of a key of the workspace, with its place.
    fn kept(&mut self, key: &KeyRef) -> &mut ListedKey {
        let id = key.fingerprint.clone().unwrap_or_else(|| if key.path.is_empty() { key.label.clone() } else { key.path.clone() });
        let line = self.at(id, &key.label);
        line.algorithm.clone_from(&key.algorithm);
        line.fingerprint.clone_from(&key.fingerprint);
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
        let used = UsedOn::Server { id: server.id.clone(), name: server.name.clone() };
        if let Some(key) = &server.key {
            add(&mut list.kept(key).used_on, used.clone());
        }
        if let Some(old) = &server.classical_key {
            let line = list.kept(old);
            add(&mut line.used_on, used);
            add(&mut line.todo, Todo::StillOn { server: server.id.clone(), name: server.name.clone() });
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
        let line = list.at(seen.fingerprint.clone().unwrap_or_else(|| seen.path.clone()), name);
        if line.algorithm.is_empty() {
            line.algorithm.clone_from(&seen.algorithm);
        }
        line.bits = line.bits.or(seen.bits);
        line.fingerprint.clone_from(&seen.fingerprint);
        if line.public_line.is_none() {
            line.public_line.clone_from(&seen.public_line);
        }
        if seen.path.is_empty() {
            add(&mut line.places, Place::OtherProgram);
        } else {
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
        // a server of the workspace that the config of ssh names too is one place, not two
        let servers: Vec<&crate::admin_model::Server> = key.used_on.iter().filter_map(|used| if let UsedOn::Server { id, .. } = used { ws.server(id) } else { None }).collect();
        key.used_on.retain(|used| match used {
            UsedOn::Host(host) => !servers.iter().any(|server| server.name.eq_ignore_ascii_case(host) || server.host.eq_ignore_ascii_case(host)),
            UsedOn::Server { .. } | UsedOn::Rule(_) | UsedOn::AnyHost => true,
        });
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
