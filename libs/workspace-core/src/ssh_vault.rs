//! What the workspace file keeps about the keys in the keyring and the agent: the keys moved out
//! of `~/.ssh` (where they were, which hosts use them, how far the move got), each key's agent
//! policy, and when a key was made here. Never a key: the keys are in the key store under their [`KeyRef::store_name`].

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{
    admin_model::Workspace,
    ssh_agent_policy::KeyPolicy,
    ssh_keys::KeyRef,
    ssh_move::Progress,
};

/// Moved keys kept at most.
pub const MAX_MOVED: usize = 64;

/// Keys whose day is kept at most; past it the oldest is forgotten.
pub const MAX_MADE: usize = 512;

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
    /// When a key was made here, by its fingerprint, in seconds since 1970.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub made: BTreeMap<String, u64>,
}

impl SshVault {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.moved.is_empty() && self.policies.is_empty() && !self.agent_at_login && self.made.is_empty()
    }

    /// Keeps when `key` was made here. A key without a fingerprint has no day.
    pub fn note_made(&mut self, key: &KeyRef, at: u64) {
        let Some(fingerprint) = &key.fingerprint else { return };
        self.made.insert(fingerprint.clone(), at);
        while self.made.len() > MAX_MADE {
            let Some(oldest) = self.made.iter().min_by_key(|(_, at)| **at).map(|(fingerprint, _)| fingerprint.clone()) else { return };
            self.made.remove(&oldest);
        }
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
