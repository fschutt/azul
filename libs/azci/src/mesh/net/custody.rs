//! Where the keys of this machine in its network are kept.
//!
//! `node.key` and `owner.key` hold the keys, with mode 0600, or references to entries of the keyring that the Azlin apps share
//! (`azul_storage::key_file`; items `mesh/node/<id>` and `mesh/owner/<id>`). `azci status` says where the key is and why.
//!
//! The keys go into the keyring when `azci set keys keyring` says so, or, without a word of the person, when every azci of this computer,
//! this one and its next version, finds them there without asking: on macOS, for an azci that is signed with a certificate of Apple. macOS ties an entry
//! to the program that made it, and takes any other azci for another program after each update; it would show a dialog
//! then, and the listener, which never shows one, would stop. The azci of the install script reaches no keyring on Linux and Windows.
//!
//! Whatever the setting says, nothing moves in a session over ssh and under sudo: nobody opens a keyring there, or it is the keyring of
//! another user. The listener and the followers of jobs move nothing at all; the commands of the person do.
//!
//! `azci set keys file` brings the keys back into their files.

use std::{
    collections::BTreeMap,
    path::Path,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use azlin_secrets::Zeroizing;
use azul_storage::{
    key_file::{self, KeyFileError, Kept, KeyName, NoKeyring, Peek},
    keyring::{KeyringError, KeyringStore, Protection},
    lock::HeldLock,
    secret::SecretText,
};

use super::util::{s, Home};
use crate::mesh::settings::{self, KeysIn};

/// What decides where the keys belong, read once.
pub struct Facts<'a> {
    pub get: &'a dyn Fn(&str) -> Option<String>,
    /// `azci set keys`.
    pub choice: Option<KeysIn>,
    /// The services of this user start at boot, before a login.
    pub lingers: bool,
    /// Why the keys do not go into the keyring by themselves; `None`: they do.
    pub not_by_itself: Option<&'static str>,
}

/// Why the keys of the machine at `dir` belong in files; `None`: they belong in the keyring.
pub fn file_rule(dir: &Path, facts: &Facts) -> Option<&'static str> {
    if matches!(key_file::peek(&dir.join("node.key")), Ok(Some(Peek::Reference(_)))) {
        return None;
    }
    let set = |name: &str| (facts.get)(name).is_some_and(|v| !v.is_empty());
    match facts.choice {
        Some(KeysIn::File) => Some("azci set keys file"),
        _ if set("SUDO_UID") => Some("this command runs under sudo"),
        _ if set("SSH_CONNECTION") => Some("this is a session over ssh, where nobody opens a keyring"),
        Some(KeysIn::Keyring) => None,
        None if facts.lingers => Some("this machine takes jobs before anybody logs in"),
        None => facts.not_by_itself,
    }
}

/// Whether the services of this user start at boot (`loginctl enable-linger`).
fn lingers(get: &dyn Fn(&str) -> Option<String>) -> bool {
    cfg!(target_os = "linux")
        && get("USER")
            .filter(|user| !user.is_empty() && !user.contains('/') && user != "..")
            .is_some_and(|user| Path::new("/var/lib/systemd/linger").join(user).exists())
}

/// The rule for the machine at `dir`, as this computer and the environment `get` are now.
fn rule_here(dir: &Path, get: &dyn Fn(&str) -> Option<String>) -> Option<&'static str> {
    let choice = crate::job::store_root_in(get).ok().and_then(|root| settings::load(&crate::job::Store { root }).keys);
    file_rule(dir, &Facts { get, choice, lingers: lingers(get), not_by_itself: crate::keychain::not_by_itself() })
}

/// The keyring of the machine at `dir`: `system`, or none when a rule keeps the keys in files.
pub fn keyring_for(dir: &Path, get: &dyn Fn(&str) -> Option<String>, system: Arc<dyn KeyringStore>) -> Arc<dyn KeyringStore> {
    match rule_here(dir, get) {
        Some(_) => Arc::new(NoKeyring),
        None => system,
    }
}

/// Where the key of this machine is, for `azci status`: the word (`keyring` or `file`) and the sentence. The
/// keyring is not asked. `None` when there is no key yet.
pub fn state(home: &Home) -> Option<(&'static str, String)> {
    match key_file::peek(&home.key_file()) {
        Ok(None) => None,
        Ok(Some(Peek::Reference(_))) => Some(("keyring", "in the keyring of this computer".to_string())),
        Ok(Some(Peek::Key)) => {
            let why = match rule_here(&home.dir, &|name| std::env::var(name).ok()) {
                Some(why) => why,
                None if crate::keychain::HAS_KEYRING => "the commands that need it move it into the keyring",
                None => "this build of azci reaches no keyring",
            };
            Some(("file", format!("in a file that every program of this user can read ({}): {why}", home.key_file().display())))
        }
        Err(why) => Some(("unreadable", why.to_string())),
    }
}

/// The key at `path`; a key file moves into the keyring when `home` says so.
pub fn load(home: &Home, path: &Path, check: key_file::Check<'_>) -> Result<Option<SecretText>, String> {
    let read = if home.moves_keys() { key_file::load } else { key_file::load_in_place };
    let Some(loaded) = read(home.keyring(), path, check).map_err(s)? else { return Ok(None) };
    if loaded.moved {
        eprintln!("AzCI: the key of {} is in the keyring of this computer now; the file holds a reference to it", path.display());
    }
    Ok(Some(loaded.text))
}

/// Keeps a new key. `Ok(false)`: another process made one at `path` in the meantime, and that one stands.
pub fn create(home: &Home, path: &Path, text: &SecretText, check: key_file::Check<'_>) -> Result<bool, String> {
    if !home.makes_keys() {
        return Err(format!("{}: azci makes the keys of this machine, no other program does", path.display()));
    }
    match key_file::create(home.keyring(), path, text, check) {
        Ok(Kept::Keyring | Kept::File(_)) => Ok(true),
        Err(KeyFileError::Exists { .. }) => Ok(false),
        Err(why) => Err(why.to_string()),
    }
}

/// Puts the key that `path` refers to back into the file. `Ok(false)`: it is there, or there is none.
pub fn restore(home: &Home, path: &Path, check: key_file::Check<'_>) -> Result<bool, String> {
    key_file::restore(home.keyring(), path, check).map_err(s)
}

/// The name of the key `id` of the kind `kind` (`node`, `owner`).
pub fn name(kind: &str, id: String) -> KeyName {
    KeyName { item: format!("mesh/{kind}/{id}"), id }
}

/// How long an entry that was read is known without asking the system again. It is shorter than the wait of a move
/// (`key_file::CONFIRM_AFTER`), so that a move is always confirmed by the system and not from here.
const KNOWN_FOR: Duration = Duration::from_secs(20);

/// A keyring that asks the system for an entry once in [`KNOWN_FOR`]: one command of azci reads the key of the machine in several
/// places, and a person who allows a read once is not asked again for the same one.
pub struct Once {
    inner: Arc<dyn KeyringStore>,
    read: Mutex<BTreeMap<String, (Instant, Zeroizing<String>)>>,
}

impl Once {
    pub fn new(inner: Arc<dyn KeyringStore>) -> Once {
        Once { inner, read: Mutex::new(BTreeMap::new()) }
    }

    fn read(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, (Instant, Zeroizing<String>)>> {
        self.read.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl KeyringStore for Once {
    fn get(&self, key: &str) -> Result<Option<String>, KeyringError> {
        if let Some((at, text)) = self.read().get(key) {
            if at.elapsed() < KNOWN_FOR {
                return Ok(Some(text.to_string()));
            }
        }
        let found = self.inner.get(key)?;
        if let Some(text) = &found {
            self.read().insert(key.to_string(), (Instant::now(), Zeroizing::new(text.clone())));
        }
        Ok(found)
    }

    fn set(&self, key: &str, secret: &str) -> Result<(), KeyringError> {
        self.read().remove(key);
        self.inner.set(key, secret)
    }

    fn delete(&self, key: &str) -> Result<(), KeyringError> {
        self.read().remove(key);
        self.inner.delete(key)
    }

    fn protection(&self) -> Protection {
        self.inner.protection()
    }

    fn hold(&self, key: &str) -> Result<HeldLock, KeyringError> {
        self.inner.hold(key)
    }
}

#[cfg(test)]
#[path = "custody_test.rs"]
mod tests;
