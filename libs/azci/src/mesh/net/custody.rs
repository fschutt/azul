//! Where the keys of this machine in its network are kept.
//!
//! `node.key` and `owner.key` hold the keys, with mode 0600, or references to entries of the keyring that the Azlin apps share
//! (`azul_storage::key_file`; items `mesh/node/<id>` and `mesh/owner/<id>`). `azci status` says where the key is and why.
//!
//! The keys go into the keyring by themselves where every azci of the computer, this one and its next version, finds them there without a
//! question: on macOS (`login_keychain.rs`). On Linux and Windows the azci of the install script reaches no keyring yet, so the keys go there
//! only when `azci set keys keyring` says that every azci of this computer does.
//!
//! No key goes into a keyring in a session over ssh and under sudo: nobody opens a keyring there, or it is the keyring of another user. The
//! listener and the followers of jobs move nothing at all; the commands of the person do. A keyring that is locked or refuses leaves the key
//! in its file, and a line says so.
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
    key_file::{self, KeyFileError, Kept, KeyName, NoKeyring, Peek, Reason},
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

/// Why keys go into files; `None`: they go into the keyring. It says where a key goes, not where one is: a key that is in the keyring
/// is read there under every rule.
pub fn file_rule(facts: &Facts) -> Option<&'static str> {
    let set = |name: &str| (facts.get)(name).is_some_and(|v| !v.is_empty());
    match facts.choice {
        Some(KeysIn::File) => Some("the setting keys of azci says so"),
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

/// The rule as this computer and the environment `get` are now.
pub fn rule_here(get: &dyn Fn(&str) -> Option<String>) -> Option<&'static str> {
    let choice = crate::job::store_root_in(get).ok().and_then(|root| settings::keys_choice(&crate::job::Store { root }));
    file_rule(&Facts { get, choice, lingers: lingers(get), not_by_itself: crate::keychain::not_by_itself() })
}

/// Whether a key of the machine at `dir` is in the keyring.
pub fn has_reference(dir: &Path) -> bool {
    let keys = crate::landlock::machine_keys_beside(&dir.join("node.key"));
    keys.is_ok_and(|keys| keys.iter().any(|path| matches!(key_file::peek(path), Ok(Some(Peek::Reference(_))))))
}

/// Whether the key of an owner may be made in the session `get` is the environment of. It says who is a member, so it belongs on the computer of a
/// person. On a server, somebody who breaks in could use it to add machines of their own to the network.
pub fn owner_key_belongs_here(get: &dyn Fn(&str) -> Option<String>) -> Result<(), String> {
    if get("SSH_CONNECTION").is_some_and(|value| !value.is_empty()) {
        return Err(format!(
            "the owner key of a network decides which machines are members, and this is a session over ssh, so probably on a server. Make the network on your own computer, and let this machine join it (azci install --ssh there, or azci join NAME here). {OWNER_KEY_HERE} makes it here all the same"
        ));
    }
    Ok(())
}

/// The word of a person who wants it on a machine that is reached over ssh.
pub const OWNER_KEY_HERE: &str = "--owner-key-here";

/// Where the key of this machine is, for `azci status`: the word (`keyring` or `file`) and the sentence. The
/// keyring is not asked. `None` when there is no key yet.
pub fn state(home: &Home) -> Option<(&'static str, String)> {
    state_at(&home.key_file())
}

/// [`state`] of the owner key; `None` on a machine without one.
pub fn owner_state(home: &Home) -> Option<(&'static str, String)> {
    state_at(&home.owner_key_file())
}

fn state_at(path: &Path) -> Option<(&'static str, String)> {
    match key_file::peek(path) {
        Ok(None) => None,
        Ok(Some(Peek::Reference(_))) => Some(("keyring", "in the keyring of this computer".to_string())),
        Ok(Some(Peek::Key)) => {
            let why = match rule_here(&|name| std::env::var(name).ok()) {
                Some(why) => why,
                None if crate::keychain::HAS_KEYRING => "the commands that need it move it into the keyring",
                None => "this build of azci reaches no keyring",
            };
            Some(("file", format!("in a file that every program of this user can read ({}): {why}", path.display())))
        }
        Err(why) => Some(("unreadable", why.to_string())),
    }
}

/// The key at `path`; a key file moves into the keyring when `home` says so.
pub fn load(home: &Home, path: &Path, check: key_file::Check<'_>) -> Result<Option<SecretText>, String> {
    let read = if home.moves_keys() { key_file::load } else { key_file::load_in_place };
    let loaded = read(home.keyring(), path, check).map_err(|why| match why {
        // over ssh, for example: the way out is one command at the desk
        KeyFileError::Keyring { why: Reason::Refused, .. } => format!("{why}; `azci set keys file` in a session at this computer puts it back into its file"),
        why => why.to_string(),
    })?;
    let Some(loaded) = loaded else { return Ok(None) };
    if let (true, Kept::File(why @ (Reason::Refused | Reason::Failed(_)))) = (home.moves_keys(), &loaded.kept) {
        eprintln!("{}", stays_in_file(path, why));
    }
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
    let ring: &dyn KeyringStore = if home.stores_keys() { home.keyring() } else { &NoKeyring };
    match key_file::create(ring, path, text, check) {
        Ok(Kept::Keyring | Kept::File(_)) => Ok(true),
        Err(KeyFileError::Exists { .. }) => Ok(false),
        // the keyring is locked or refuses: the machine gets its key all the same
        Err(KeyFileError::Keyring { why, .. }) => {
            eprintln!("{}", stays_in_file(path, &why));
            match key_file::create(&NoKeyring, path, text, check) {
                Ok(_) => Ok(true),
                Err(KeyFileError::Exists { .. }) => Ok(false),
                Err(why) => Err(why.to_string()),
            }
        }
        Err(why) => Err(why.to_string()),
    }
}

/// The one line for a key that belongs into the keyring and is in its file.
fn stays_in_file(path: &Path, why: &Reason) -> String {
    format!("AzCI: {} holds the key itself, for this user alone (mode 0600), and not a reference to the keyring: {why}", path.display())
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
