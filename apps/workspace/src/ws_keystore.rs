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
    borrow::Cow,
    path::Path,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use azul_storage::{
    keyring::{KeyringError, KeyringStore, Protection, Remake},
    keyring_places::{account_key, entry_of},
    lock::HeldLock,
};
use azworkspace_core::{
    account::ACCOUNT_KEY_NAME,
    key_store::{load, KeyStore},
    secret_stores::Zeroizing,
    ssh::{Command, HostKey, OpenSsh, Output, Reached, SshTransport, Target},
    ssh_agent::AgentSsh,
    ssh_keys::generate,
    ssh_russh::RusshSsh,
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

use crate::ws_recovery::NEWEST;

/// The key store of a run that reads no key: the SSH that only scans host keys makes its own key and
/// asks nobody for one.
struct NoKeys;

/// The key store over a keyring that a job was given: the keyring of the device, or the one a
/// sample run keeps in memory. A job that makes a key for a server it orders keeps it here, and
/// nowhere else.
pub(crate) struct KeyringKeys {
    keyring: Arc<dyn KeyringStore>,
    /// What the keyring said when it last refused, for the sign-in.
    why: Why,
}

/// The last answer of a keyring that was no answer.
#[derive(Clone, Debug, Default)]
pub(crate) struct Why(Arc<Mutex<Option<KeyringError>>>);

impl Why {
    fn is(&self, error: &KeyringError) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(error.clone());
    }

    /// `None`: it refused nothing since it was asked last.
    pub(crate) fn take(&self) -> Option<KeyringError> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).take()
    }
}

impl KeyringKeys {
    pub(crate) fn new(keyring: Arc<dyn KeyringStore>) -> KeyringKeys {
        KeyringKeys { keyring, why: Why::default() }
    }

    /// The same; a refusal is also noted in `why`.
    pub(crate) fn noting(keyring: Arc<dyn KeyringStore>, why: Why) -> KeyringKeys {
        KeyringKeys { keyring, why }
    }

    fn failed(&self, name: &str, error: &KeyringError) -> Words {
        self.why.is(error);
        failed(name)
    }
}

fn failed(name: &str) -> Words {
    Words::new("azworkspace-key-store-failed").arg("name", name)
}

/// Whose keyring it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Owner {
    /// The entry of the key of the account.
    pub(crate) entry: String,
    /// The id of the account. `None`: nobody knows it yet, because the account is made or brought back by the work that is given the keyring.
    pub(crate) id: Option<String>,
}

impl Owner {
    /// Nobody has an account here yet: the first one will have the first entry.
    pub(crate) fn not_yet() -> Owner {
        Owner { entry: ACCOUNT_KEY_NAME.to_string(), id: None }
    }
}

/// The keyring of one account. The workspace asks for "the key of the account", "the SSH key vps1", "the access to Cloudflare", and gets the ones of
/// this account: `azlin-workspace-ssh-vps1-…` is read from `account/<id>/azlin-workspace-ssh-vps1-…`. Ben's workspace never gets Anna's key,
/// whatever its file names. What the whole computer shares keeps its name ([`azul_storage::keyring_places`]).
///
/// An earlier version kept these keys without an account. As long as such an entry lies there, it is not used, and nobody is told that there is no key:
/// the answer is [`KeyringError::NotAsked`], so that no second key is made in its place. `ws_old_keys` gives it to its account.
pub(crate) struct OfAccount {
    below: Arc<dyn KeyringStore>,
    /// The same entries, asking the person nothing: whether an entry of an earlier version is there. `None`: it does not matter.
    quiet: Option<Arc<dyn KeyringStore>>,
    owner: Owner,
    newest: String,
}

impl OfAccount {
    /// The keyring of `owner` over `below`; `quiet` has the same entries and asks the person nothing.
    pub(crate) fn new(below: Arc<dyn KeyringStore>, quiet: Arc<dyn KeyringStore>, owner: &Owner) -> Arc<dyn KeyringStore> {
        OfAccount::over(below, Some(quiet), owner)
    }

    /// The keyring in which the keys of a recovery file come back: they are the ones of the account `id`, which the file names. What an earlier version
    /// left is not in their way.
    pub(crate) fn coming_back(below: Arc<dyn KeyringStore>, id: &str) -> Arc<dyn KeyringStore> {
        OfAccount::over(below, None, &Owner { id: Some(id.to_string()), ..Owner::not_yet() })
    }

    fn over(below: Arc<dyn KeyringStore>, quiet: Option<Arc<dyn KeyringStore>>, owner: &Owner) -> Arc<dyn KeyringStore> {
        let newest = owner.entry.strip_prefix(ACCOUNT_KEY_NAME).map_or_else(|| NEWEST.to_string(), |own| format!("{NEWEST}{own}"));
        Arc::new(OfAccount { below, quiet, owner: owner.clone(), newest })
    }

    /// The entry of `key`.
    ///
    /// # Errors
    ///
    /// Each account has its own, and nobody is signed in.
    fn entry<'a>(&'a self, key: &'a str) -> Result<Cow<'a, str>, KeyringError> {
        match (key, account_key(key), &self.owner.id) {
            (ACCOUNT_KEY_NAME, _, _) => Ok(Cow::Borrowed(self.owner.entry.as_str())),
            (NEWEST, _, _) => Ok(Cow::Borrowed(self.newest.as_str())),
            (key, None, _) => Ok(Cow::Borrowed(key)),
            (key, Some(_), Some(id)) => Ok(Cow::Owned(entry_of(id, key))),
            (_, Some(_), None) => Err(KeyringError::Deferred),
        }
    }

    /// Goes on when no entry `key` of an earlier version waits for its account.
    ///
    /// # Errors
    ///
    /// [`KeyringError::NotAsked`] when one does, and what the keyring said when it does not know.
    fn none_waits(&self, key: &str) -> Result<(), KeyringError> {
        let Some(quiet) = self.quiet.as_ref().filter(|_| account_key(key).is_some()) else { return Ok(()) };
        match quiet.get(key).map(|old| old.map(Secret::from_string)) {
            Ok(None) => Ok(()),
            Ok(Some(_)) => Err(KeyringError::NotAsked),
            Err(error) => Err(error),
        }
    }
}

impl KeyringStore for OfAccount {
    fn get(&self, key: &str) -> Result<Option<String>, KeyringError> {
        let found = self.below.get(&self.entry(key)?)?;
        if found.is_none() {
            self.none_waits(key)?;
        }
        Ok(found)
    }

    fn set(&self, key: &str, secret: &str) -> Result<(), KeyringError> {
        self.below.set(&self.entry(key)?, secret)
    }

    /// Also an error when an entry of an earlier version is left: the key is not gone then.
    fn delete(&self, key: &str) -> Result<(), KeyringError> {
        self.below.delete(&self.entry(key)?)?;
        self.none_waits(key)
    }

    fn called(&self, key: &str, name: &str, reason: &str) {
        if let Ok(entry) = self.entry(key) {
            self.below.called(&entry, name, reason);
        }
    }

    fn remake(&self, key: &str, secret: &str, how: Remake) -> Result<(), KeyringError> {
        self.below.remake(&self.entry(key)?, secret, how)
    }

    fn could_be_bound(&self, key: &str) -> bool {
        self.entry(key).is_ok_and(|entry| self.below.could_be_bound(&entry))
    }

    fn protection(&self) -> Protection {
        self.below.protection()
    }

    fn hold(&self, key: &str) -> Result<HeldLock, KeyringError> {
        self.below.hold(&self.entry(key)?)
    }
}

impl KeyStore for KeyringKeys {
    fn put(&self, name: &str, key: &Secret) -> Outcome<()> {
        self.keyring.set(name, key.expose()).map_err(|error| self.failed(name, &error))
    }

    fn get(&self, name: &str) -> Outcome<Option<Secret>> {
        self.keyring.get(name).map(|found| found.map(Secret::from_string)).map_err(|error| self.failed(name, &error))
    }

    fn remove(&self, name: &str) -> Outcome<()> {
        self.keyring.delete(name).map_err(|error| self.failed(name, &error))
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

    fn start(&self, target: &Target, command: Command, input: Zeroizing<Vec<u8>>, timeout: Duration) -> Reached<Words> {
        match self.client() {
            Ok(ssh) => ssh.start(target, command, input, timeout),
            Err(words) => Reached::NotStarted(words),
        }
    }

    fn copy_file(&self, target: &Target, local: &Path, remote: &str, timeout: Duration) -> Outcome<()> {
        self.client()?.copy_file(target, local, remote, timeout)
    }
}

#[cfg(test)]
#[path = "ws_keystore_test.rs"]
mod ws_keystore_test;
