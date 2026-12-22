//! The key store of the system as the core's `KeyStore`: the keyring of the device, and the SSH of a
//! server whose key is kept there.
//!
//! The core names a seam ([`azworkspace_core::key_store::KeyStore`]) and the app binds it here to the
//! keyring of its services ([`crate::ws::Services::keyring`], made once behind the keyring's gate: nothing
//! here builds a keyring). A value goes in and comes out as
//! a [`Secret`], which is wiped when it is dropped. A refusal of the keyring is words that name the
//! entry and never its value.
//!
//! [`StoreSsh`] reads the key of a server from the store when a call needs it and hands it to a
//! transport that keeps it in memory: the computer's own OpenSSH through a private `ssh-agent`, or the
//! pure-Rust client where there is no `ssh` or no agent (the phones, Windows). No file holds the key,
//! not even a temporary one.

use std::{
    path::Path,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use azul_storage::{
    keyring::{KeyringError, KeyringStore, Protection, Remake},
    keyring_places::ELSEWHERE,
    lock::HeldLock,
};
use azworkspace_core::{
    account::ACCOUNT_KEY_NAME,
    key_store::{load, KeyStore},
    ssh::{HostKey, OpenSsh, Output, SshTransport, Target},
    ssh_agent::AgentSsh,
    ssh_keys::generate,
    ssh_russh::RusshSsh,
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

/// The key store of a run that reads no key: the SSH that only scans host keys makes its own key and
/// asks nobody for one.
struct NoKeys;

/// The key store over a keyring that a job was given: the keyring of the device, or the one a
/// sample run keeps in memory. A job that makes a key for a server it orders keeps it here, and
/// nowhere else.
pub(crate) struct KeyringKeys {
    keyring: Arc<dyn KeyringStore>,
}

impl KeyringKeys {
    pub(crate) fn new(keyring: Arc<dyn KeyringStore>) -> KeyringKeys {
        KeyringKeys { keyring }
    }
}

fn failed(name: &str) -> Words {
    Words::new("azworkspace-key-store-failed").arg("name", name)
}

/// The entry of the keyring that holds the key of the account that is chosen. A computer may know more than one account; the
/// workspace asks for "the key of the account" and gets the one of this entry.
#[derive(Clone, Debug)]
pub(crate) struct ChosenEntry(Arc<Mutex<String>>);

impl Default for ChosenEntry {
    fn default() -> ChosenEntry {
        ChosenEntry(Arc::new(Mutex::new(ACCOUNT_KEY_NAME.to_string())))
    }
}

impl ChosenEntry {
    pub(crate) fn get(&self) -> String {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub(crate) fn set(&self, entry: &str) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = entry.to_string();
    }
}

/// A keyring in which the key of the account is the one of the chosen account.
pub(crate) struct OfAccount {
    below: Arc<dyn KeyringStore>,
    chosen: ChosenEntry,
}

impl OfAccount {
    pub(crate) fn new(below: Arc<dyn KeyringStore>, chosen: ChosenEntry) -> Arc<dyn KeyringStore> {
        Arc::new(OfAccount { below, chosen })
    }

    fn entry<'a>(&self, key: &'a str) -> std::borrow::Cow<'a, str> {
        if key == ACCOUNT_KEY_NAME { self.chosen.get().into() } else { key.into() }
    }
}

impl KeyringStore for OfAccount {
    fn get(&self, key: &str) -> Result<Option<String>, KeyringError> {
        self.below.get(&self.entry(key))
    }

    fn set(&self, key: &str, secret: &str) -> Result<(), KeyringError> {
        self.below.set(&self.entry(key), secret)
    }

    fn delete(&self, key: &str) -> Result<(), KeyringError> {
        self.below.delete(&self.entry(key))
    }

    fn called(&self, key: &str, name: &str, reason: &str) {
        self.below.called(&self.entry(key), name, reason);
    }

    fn remake(&self, key: &str, secret: &str, how: Remake) -> Result<(), KeyringError> {
        self.below.remake(&self.entry(key), secret, how)
    }

    fn could_be_bound(&self, key: &str) -> bool {
        self.below.could_be_bound(&self.entry(key))
    }

    fn look(&self, key: &str) -> Result<Option<String>, KeyringError> {
        self.below.look(&self.entry(key))
    }

    fn protection(&self) -> Protection {
        self.below.protection()
    }

    fn hold(&self, key: &str) -> Result<HeldLock, KeyringError> {
        self.below.hold(&self.entry(key))
    }
}

impl KeyStore for KeyringKeys {
    fn put(&self, name: &str, key: &Secret) -> Outcome<()> {
        self.keyring.set(name, key.expose()).map_err(|_| failed(name))
    }

    fn get(&self, name: &str) -> Outcome<Option<Secret>> {
        self.keyring.get(name).map(|found| found.map(Secret::from_string)).map_err(|error| match error {
            KeyringError::Failed(why) if why == ELSEWHERE => Words::new("azworkspace-login-elsewhere"),
            _ => failed(name),
        })
    }

    fn remove(&self, name: &str) -> Outcome<()> {
        self.keyring.delete(name).map_err(|_| failed(name))
    }
}

impl KeyStore for NoKeys {
    fn put(&self, name: &str, _key: &Secret) -> Outcome<()> {
        Err(failed(name))
    }

    fn get(&self, name: &str) -> Outcome<Option<Secret>> {
        Err(failed(name))
    }

    fn remove(&self, name: &str) -> Outcome<()> {
        Err(failed(name))
    }
}

/// Which key a [`StoreSsh`] uses.
enum Source {
    /// The key kept under this name.
    Stored(String),
    /// A key made for the one call and kept nowhere: reading a host key needs no key of the user's, and
    /// the pure-Rust client wants one to be made.
    Throwaway,
}

/// The SSH of one server whose key is in the key store. The key is read at the first call, handed to
/// a transport that holds it in memory, and the text of it is dropped (and wiped) at once. The
/// transport lives as long as this value: a job holds one, and the agent of OpenSSH stops with it.
pub(crate) struct StoreSsh {
    keys: Arc<dyn KeyStore>,
    source: Source,
    client: Mutex<Option<Arc<dyn SshTransport>>>,
}

impl StoreSsh {
    /// The SSH of the key `name` of `keyring`, the keyring of the services that made the job.
    pub(crate) fn device(keyring: Arc<dyn KeyringStore>, name: String) -> StoreSsh {
        StoreSsh::over(Arc::new(KeyringKeys::new(keyring)), name)
    }

    /// The SSH of the key `name` of `keys`.
    pub(crate) fn over(keys: Arc<dyn KeyStore>, name: String) -> StoreSsh {
        StoreSsh { keys, source: Source::Stored(name), client: Mutex::new(None) }
    }

    /// The SSH that only reads host keys, for a computer that has no `ssh-keyscan` (a phone): the
    /// pure-Rust client with a key made for it. It signs in nowhere.
    pub(crate) fn scanner() -> StoreSsh {
        StoreSsh { keys: Arc::new(NoKeys), source: Source::Throwaway, client: Mutex::new(None) }
    }

    /// Reads the key now, so that later calls need the store no more.
    ///
    /// # Errors
    ///
    /// As a call would give: the key is not in the store, the store refuses, no transport takes the key.
    pub(crate) fn ready(&self) -> Outcome<()> {
        self.client().map(|_| ())
    }

    /// The transport of this key: made at the first call, the same one after it.
    ///
    /// # Errors
    ///
    /// The key is not in the store (`azworkspace-key-store-missing`), the store refuses
    /// (`azworkspace-key-store-failed`), or no transport takes the key (`azworkspace-ssh-key-unusable`).
    fn client(&self) -> Outcome<Arc<dyn SshTransport>> {
        let mut slot = self.client.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(client) = slot.as_ref() {
            return Ok(Arc::clone(client));
        }
        let (secret, signs_in) = match &self.source {
            Source::Stored(name) => (load(self.keys.as_ref(), name)?, true),
            Source::Throwaway => (Secret::from_string(generate("azlin-workspace-scan")?.private_pem), false),
        };
        let client = transport_for(&secret, signs_in)?;
        *slot = Some(Arc::clone(&client));
        Ok(client)
    }
}

/// The transport that holds `key` in memory. A computer with an `ssh-agent` uses its own OpenSSH
/// (it reads every kind of key). A phone, or a computer with no agent, uses the pure-Rust client (it
/// reads Ed25519 keys); so does a computer on which OpenSSH or its agent is not usable. `signs_in` is
/// false for a made-up key: it only reads host keys.
fn transport_for(key: &Secret, signs_in: bool) -> Outcome<Arc<dyn SshTransport>> {
    let now = azul_appkit::update::unix_now();
    if signs_in && !cfg!(any(target_os = "android", target_os = "ios")) {
        // no `ssh`, no `ssh-agent` or an OpenSSH without the strong key exchange: the pure-Rust client
        if let Ok(agent) = AgentSsh::new(OpenSsh::default(), None, now, key) {
            return Ok(Arc::new(agent));
        }
    }
    Ok(Arc::new(RusshSsh::new(key, None, now)?))
}

impl SshTransport for StoreSsh {
    fn scan_host_key(&self, host: &str, port: u16) -> Outcome<HostKey> {
        self.client()?.scan_host_key(host, port)
    }

    fn run(&self, target: &Target, script: &str, timeout: Duration) -> Outcome<Output> {
        self.client()?.run(target, script, timeout)
    }

    fn copy_file(&self, target: &Target, local: &Path, remote: &str, timeout: Duration) -> Outcome<()> {
        self.client()?.copy_file(target, local, remote, timeout)
    }
}

#[cfg(test)]
#[path = "ws_keystore_test.rs"]
mod ws_keystore_test;
