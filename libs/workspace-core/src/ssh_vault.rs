//! What the workspace file keeps about the keys in the keyring and the agent: every key that the app
//! put into the keyring with the name the person gave it, the servers a key was put on, the keys moved
//! out of `~/.ssh` (where they were, which hosts use them, how far the move got) and each key's agent
//! policy. Never a key: the keys are in the key store under their [`KeyRef::store_name`].

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{
    admin_model::Workspace,
    ssh_agent_policy::KeyPolicy,
    ssh_keys::KeyRef,
    ssh_move::Progress,
};

/// Moved keys kept at most.
pub const MAX_MOVED: usize = 64;

/// Keys of the keyring in the list at most. One more is not made.
pub const MAX_KEPT: usize = 256;

/// Whether a key of the keyring is the one to use.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Standing {
    InUse,
    /// A newer key took its place on the servers.
    Replaced,
}

/// What a key is known by in every list here: its fingerprint, or its file or its label when the fingerprint is not known.
#[must_use]
pub fn id_of(key: &KeyRef) -> String {
    key.fingerprint.clone().unwrap_or_else(|| if key.path.is_empty() { key.label.clone() } else { key.path.clone() })
}

/// What a key is called in the list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Name {
    /// The person typed it, or it is the name of his file or of his server.
    Fixed(String),
    /// Nobody named the key yet: the first [`Name::Fixed`] takes the place of this one.
    ForNow(String),
}

impl Name {
    #[must_use]
    pub fn text(&self) -> &str {
        match self {
            Name::Fixed(name) | Name::ForNow(name) => name,
        }
    }
}

/// What became of a key that was to go into the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Listed {
    New,
    /// It was there before.
    Known,
    /// The list has [`MAX_KEPT`] keys.
    NoRoom,
}

/// A key that the app put into the keyring.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeptKey {
    pub key: KeyRef,
    pub name: Name,
    /// When it was made here, in seconds since 1970. `None`: it was made somewhere else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub made: Option<u64>,
    pub standing: Standing,
}

/// A key moved from a file into the key store.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MovedKey {
    pub key: KeyRef,
    /// The file it was in (`~/.ssh/id_ed25519`).
    pub file: String,
    /// The host names of the ssh config that use it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hosts: Vec<String>,
    /// Seconds since 1970.
    pub moved_at: u64,
    #[serde(default)]
    pub progress: Progress,
}

/// The SSH part of the workspace file.
#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SshVault {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub moved: Vec<MovedKey>,
    /// The agent policy of a key, by its fingerprint. A key without one has the default.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub policies: BTreeMap<String, KeyPolicy>,
    /// The agent starts when the person logs in (a login item), not only with the window.
    #[serde(default)]
    pub agent_at_login: bool,
    /// Every key that the app put into the keyring.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kept: Vec<KeptKey>,
    /// The servers of the workspace that a key was put on by a press on its page, by its [`id_of`].
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub put_on: BTreeMap<String, BTreeSet<String>>,
}

impl SshVault {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.moved.is_empty() && self.policies.is_empty() && !self.agent_at_login && self.kept.is_empty() && self.put_on.is_empty()
    }

    /// Whether one more key has a place in the list.
    #[must_use]
    pub fn has_room(&self) -> bool {
        self.kept.len() < MAX_KEPT
    }

    /// Adds a key of the keyring to the list. One that is there keeps its day, and its name when that is a [`Name::Fixed`], and is in use
    /// again.
    #[must_use]
    pub fn keep(&mut self, key: &KeyRef, name: Name, made: Option<u64>) -> Listed {
        let id = id_of(key);
        let name = if name.text().trim().is_empty() { Name::ForNow(key.label.clone()) } else { name };
        if let Some(there) = self.kept.iter_mut().find(|kept| id_of(&kept.key) == id) {
            there.key.clone_from(key);
            there.standing = Standing::InUse;
            if let (Name::ForNow(_), Name::Fixed(_)) = (&there.name, &name) {
                there.name = name;
            }
            return Listed::Known;
        }
        if !self.has_room() {
            return Listed::NoRoom;
        }
        self.kept.push(KeptKey { key: key.clone(), name, made, standing: Standing::InUse });
        Listed::New
    }

    /// The key of the list with this id.
    #[must_use]
    pub fn kept_key(&self, id: &str) -> Option<&KeptKey> {
        self.kept.iter().find(|kept| id_of(&kept.key) == id)
    }

    /// A newer key took the place of this one on its servers. The old one stays in the keyring and in the list.
    pub fn note_replaced(&mut self, id: &str) {
        if let Some(kept) = self.kept.iter_mut().find(|kept| id_of(&kept.key) == id) {
            kept.standing = Standing::Replaced;
        }
    }

    /// The key opens this server now.
    pub fn note_put(&mut self, id: &str, server: &str) {
        self.put_on.entry(id.to_string()).or_default().insert(server.to_string());
    }

    /// The server gave up the line of the key.
    pub fn note_off(&mut self, id: &str, server: &str) {
        if let Some(servers) = self.put_on.get_mut(id) {
            servers.remove(server);
            if servers.is_empty() {
                self.put_on.remove(id);
            }
        }
    }

    /// The key is gone from this computer: nothing is known of it any more.
    pub fn forget(&mut self, id: &str) {
        self.kept.retain(|kept| id_of(&kept.key) != id);
        self.moved.retain(|moved| id_of(&moved.key) != id);
        self.policies.remove(id);
        self.put_on.remove(id);
    }

    /// The server is no longer in the workspace.
    pub fn forget_server(&mut self, server: &str) {
        for servers in self.put_on.values_mut() {
            servers.remove(server);
        }
        self.put_on.retain(|_, servers| !servers.is_empty());
    }

    /// Adds a moved key, or replaces the one of the same fingerprint. Past [`MAX_MOVED`] the key is
    /// refused (`false`).
    pub fn put_moved(&mut self, moved: MovedKey) -> bool {
        if let Some(old) = self.moved.iter_mut().find(|m| m.key.fingerprint == moved.key.fingerprint) {
            *old = moved;
            return true;
        }
        if self.moved.len() >= MAX_MOVED {
            return false;
        }
        self.moved.push(moved);
        true
    }
}

/// The keys the agent offers: the moved keys, then the keys of the servers the app keeps in the
/// store (each server's key and an old classical one), once per fingerprint, each with its policy.
/// A server key without a policy of its own may sign in to that server's pinned host key only.
#[must_use]
pub fn agent_keys(ws: &Workspace) -> Vec<(KeyRef, KeyPolicy)> {
    let mut out: Vec<(KeyRef, KeyPolicy)> = Vec::new();
    let policy_of = |key: &KeyRef, fallback: KeyPolicy| key.fingerprint.as_ref().and_then(|fp| ws.ssh.policies.get(fp)).cloned().unwrap_or(fallback);
    let mut push = |key: &KeyRef, fallback: KeyPolicy| {
        if key.store_name().is_none() || out.iter().any(|(k, _)| k.fingerprint == key.fingerprint) {
            return;
        }
        let policy = policy_of(key, fallback);
        out.push((key.clone(), policy));
    };
    for moved in ws.ssh.moved.iter().filter(|m| m.progress.kept) {
        push(&moved.key, KeyPolicy::default());
    }
    for server in &ws.servers {
        let fallback = KeyPolicy { hosts: server.host_key.iter().cloned().collect(), ..KeyPolicy::default() };
        for key in server.key.iter().chain(server.classical_key.iter()) {
            push(key, fallback.clone());
        }
    }
    out
}

#[cfg(test)]
#[path = "ssh_vault_test.rs"]
mod ssh_vault_test;
