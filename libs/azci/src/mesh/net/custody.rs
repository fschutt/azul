//! Where the keys of this machine in its network are kept.
//!
//! With a keyring, `node.key` and `owner.key` hold references and the keys are entries of the keyring that the Azlin apps share
//! (`azul_storage::key_file`; items `mesh/node/<id>` and `mesh/owner/<id>`). A key file of an earlier version moves there with the
//! commands that need the key.
//!
//! The rule is by system, because every azci of a computer has to find the key that another one moved:
//!
//! - macOS: every build of azci reaches the login keychain, so the keys go there.
//! - Linux and Windows: the azci of the install script has no keyring yet, so the keys stay in files with mode 0600, unless
//!   `AZCI_KEYS=keyring` says that every azci of this computer has one.
//! - No system: a machine that serves before a login (`loginctl enable-linger`), a key that is made or used first in a session over
//!   ssh, and `AZCI_KEYS=file`. Nobody is there to open a keyring.
//!
//! `azci status` says where the key is and why. A key that is in the keyring already stays there: no rule brings it back into a file.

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

/// Why the keys of the machine at `dir` belong in files, when a rule of this program says so. `os` is the system
/// (`std::env::consts::OS`).
pub fn file_rule(dir: &Path, os: &str, get: &dyn Fn(&str) -> Option<String>, lingers: bool) -> Option<&'static str> {
    if matches!(key_file::peek(&dir.join("node.key")), Ok(Some(Peek::Reference(_)))) {
        return None;
    }
    match get("AZCI_KEYS").as_deref() {
        Some("file") => return Some("AZCI_KEYS=file"),
        Some("keyring") => return None,
        _ => {}
    }
    if lingers {
        Some("this machine takes jobs before anybody logs in")
    } else if get("SSH_CONNECTION").is_some_and(|v| !v.is_empty()) {
        Some("this is a session over ssh, where nobody opens a keyring")
    } else if os != "macos" {
        Some("the azci of the install script has no keyring on this system (AZCI_KEYS=keyring moves the key)")
    } else {
        None
    }
}

/// Whether the services of this user start at boot (`loginctl enable-linger`).
fn lingers(get: &dyn Fn(&str) -> Option<String>) -> bool {
    cfg!(target_os = "linux")
        && get("USER")
            .filter(|user| !user.is_empty() && !user.contains('/') && user != "..")
            .is_some_and(|user| Path::new("/var/lib/systemd/linger").join(user).exists())
}

/// The keyring of the machine at `dir`: `system`, or none when a rule keeps the keys in files.
pub fn keyring_for(dir: &Path, get: &dyn Fn(&str) -> Option<String>, system: Arc<dyn KeyringStore>) -> Arc<dyn KeyringStore> {
    match file_rule(dir, std::env::consts::OS, get, lingers(get)) {
        Some(_) => Arc::new(NoKeyring),
        None => system,
    }
}

/// Where the key of this machine is, for `azci status`: the word (`keyring` or `file`) and the sentence. The
/// keyring is not asked. `None` when there is no key yet.
pub fn state(home: &Home) -> Option<(&'static str, String)> {
    let get = |name: &str| std::env::var(name).ok();
    match key_file::peek(&home.key_file()) {
        Ok(None) => None,
        Ok(Some(Peek::Reference(_))) => Some(("keyring", "in the keyring of this computer".to_string())),
        Ok(Some(Peek::Key)) => {
            let why = match file_rule(&home.dir, std::env::consts::OS, &get, lingers(&get)) {
                Some(why) => why,
                None if crate::keychain::HAS_KEYRING => "the commands that need it move it into the keyring",
                None => "this build of azci has no keyring",
            };
            Some(("file", format!("in a file that every program of this user can read ({}): {why}", home.key_file().display())))
        }
        Err(why) => Some(("unreadable", why.to_string())),
    }
}

/// The key at `path`; a key file of an earlier version moves into the keyring.
pub fn load(home: &Home, path: &Path, check: key_file::Check<'_>) -> Result<Option<SecretText>, String> {
    let read = if home.in_place() { key_file::load_in_place } else { key_file::load };
    let Some(loaded) = read(home.keyring(), path, check).map_err(s)? else { return Ok(None) };
    if loaded.moved {
        eprintln!("AzCI: the key of {} is in the keyring of this computer now; the file holds a reference to it", path.display());
    }
    Ok(Some(loaded.text))
}

/// Keeps a new key. `Ok(false)`: another process made one at `path` in the meantime, and that one stands.
pub fn create(home: &Home, path: &Path, text: &SecretText, check: key_file::Check<'_>) -> Result<bool, String> {
    if home.in_place() {
        return Err(format!("{}: azci makes the keys of this machine, no other program does", path.display()));
    }
    match key_file::create(home.keyring(), path, text, check) {
        Ok(Kept::Keyring | Kept::File(_)) => Ok(true),
        Err(KeyFileError::Exists { .. }) => Ok(false),
        Err(why) => Err(why.to_string()),
    }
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
