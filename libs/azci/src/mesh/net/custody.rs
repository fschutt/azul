//! Where the keys of this machine in its network are kept.
//!
//! On a computer with a keyring, `node.key` and `owner.key` hold a reference and the keys are one entry of
//! the keyring that the Azlin apps share (`azul_storage::key_file`; item `mesh/keys/<id of the machine>`). A
//! key file of an earlier version moves there with the first command that needs the key.
//!
//! These machines keep the keys as files with mode 0600, and `azci status` says so, because no person is
//! there to open a keyring:
//!
//! - a build without the window, and a system without a keyring;
//! - a machine whose services start at boot, before a login (`loginctl enable-linger`);
//! - a first key made in a session over ssh;
//! - `AZCI_KEYS=file`.
//!
//! A key that is in the keyring already stays there: these rules never bring it back into a file.

use std::{
    collections::BTreeMap,
    path::Path,
    sync::{Arc, Mutex, PoisonError},
};

use azul_storage::{
    key_file::{self, KeyFileError, Kept, KeyName, NoKeyring, Peek},
    keyring::{KeyringError, KeyringStore, Protection},
    lock::HeldLock,
    secret::SecretText,
};
use azlin_secrets::Zeroizing;

use super::util::{s, Home};

/// Why the keys of the machine at `dir` belong in files, when a rule of this program says so.
pub fn file_rule(dir: &Path, get: &dyn Fn(&str) -> Option<String>, lingers: bool) -> Option<&'static str> {
    if matches!(key_file::peek(&dir.join("node.key")), Ok(Some(Peek::Reference(_)))) {
        return None;
    }
    let set = |name: &str| get(name).is_some_and(|v| !v.is_empty());
    if get("AZCI_KEYS").as_deref() == Some("file") {
        Some("AZCI_KEYS=file")
    } else if lingers {
        Some("this machine takes jobs before anybody logs in")
    } else if set("SSH_CONNECTION") {
        Some("the key is used over ssh, where nobody opens a keyring")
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
    match file_rule(dir, get, lingers(get)) {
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
            let why = match file_rule(&home.dir, &get, lingers(&get)) {
                Some(why) => why,
                None if cfg!(feature = "gui") => "it moves into the keyring with the next command that needs it",
                None => "this build of azci has no keyring",
            };
            Some(("file", format!("in a file that every program of this user can read ({}): {why}", home.key_file().display())))
        }
        Err(why) => Some(("unreadable", why.to_string())),
    }
}

/// The key at `path`; a key file of an earlier version moves into the keyring first.
pub fn load(home: &Home, path: &Path, check: key_file::Check<'_>) -> Result<Option<SecretText>, String> {
    let Some(loaded) = key_file::load(home.keyring(), path, check).map_err(s)? else { return Ok(None) };
    if loaded.moved {
        eprintln!("AzCI: the key of {} moved into the keyring of this computer; the file holds a reference to it", path.display());
    }
    Ok(Some(loaded.text))
}

/// Keeps a new key. `Ok(false)`: another process made one at `path` in the meantime, and that one stands.
pub fn create(home: &Home, path: &Path, text: &SecretText, check: key_file::Check<'_>) -> Result<bool, String> {
    match key_file::create(home.keyring(), path, text, check) {
        Ok(Kept::Keyring | Kept::File(_)) => Ok(true),
        Err(KeyFileError::Exists { .. }) => Ok(false),
        Err(why) => Err(why.to_string()),
    }
}

/// The name of a key of the machine `machine` (its id on the network).
pub fn name(machine: &str, part: &str, id: String) -> KeyName {
    KeyName { item: format!("mesh/keys/{machine}"), part: part.to_string(), id }
}

/// A keyring that asks the system for an entry once: one command of azci reads the key of the machine in several
/// places, and a person who allows a read once is not asked again for the same one.
pub struct Once {
    inner: Arc<dyn KeyringStore>,
    read: Mutex<BTreeMap<String, Zeroizing<String>>>,
}

impl Once {
    pub fn new(inner: Arc<dyn KeyringStore>) -> Once {
        Once { inner, read: Mutex::new(BTreeMap::new()) }
    }

    fn read(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, Zeroizing<String>>> {
        self.read.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl KeyringStore for Once {
    fn get(&self, key: &str) -> Result<Option<String>, KeyringError> {
        if let Some(text) = self.read().get(key) {
            return Ok(Some(text.to_string()));
        }
        let found = self.inner.get(key)?;
        if let Some(text) = &found {
            self.read().insert(key.to_string(), Zeroizing::new(text.clone()));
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
