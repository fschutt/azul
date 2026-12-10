//! The key store of the system as the core's `KeyStore`: the keyring of the device, and the SSH of a
//! server whose key is kept there.
//!
//! The core names a seam ([`azworkspace_core::key_store::KeyStore`]) and the app binds it here to
//! `azlin_keyring`, the one place the Azlin apps' keyring is built. A value goes in and comes out as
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

use azul_storage::keyring::{Asking, KeyringStore};
use azul_storage_azul::azul_keyring::azlin_keyring;
use azworkspace_core::{
    key_store::{load, KeyStore},
    ssh::{HostKey, OpenSsh, Output, SshTransport, Target},
    ssh_agent::AgentSsh,
    ssh_keys::generate,
    ssh_russh::RusshSsh,
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

/// The keyring of this device. `Asking::User` may show the system's unlock dialog, `Asking::Never`
/// answers a refusal where it would have had to.
pub(crate) struct DeviceKeys {
    asking: Asking,
}

impl DeviceKeys {
    pub(crate) fn new(asking: Asking) -> DeviceKeys {
        DeviceKeys { asking }
    }
}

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

impl KeyStore for KeyringKeys {
    fn put(&self, name: &str, key: &Secret) -> Outcome<()> {
        self.keyring.set(name, key.expose()).map_err(|_| failed(name))
    }

    fn get(&self, name: &str) -> Outcome<Option<Secret>> {
        self.keyring.get(name).map(|found| found.map(Secret::from_string)).map_err(|_| failed(name))
    }

    fn remove(&self, name: &str) -> Outcome<()> {
        self.keyring.delete(name).map_err(|_| failed(name))
    }
}

impl KeyStore for DeviceKeys {
    fn put(&self, name: &str, key: &Secret) -> Outcome<()> {
        azlin_keyring(self.asking).set(name, key.expose()).map_err(|_| failed(name))
    }

    fn get(&self, name: &str) -> Outcome<Option<Secret>> {
        azlin_keyring(self.asking).get(name).map(|found| found.map(Secret::from_string)).map_err(|_| failed(name))
    }

    fn remove(&self, name: &str) -> Outcome<()> {
        azlin_keyring(self.asking).delete(name).map_err(|_| failed(name))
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
    /// The SSH of the key `name` of the keyring of this device.
    pub(crate) fn device(name: String) -> StoreSsh {
        StoreSsh::over(Arc::new(DeviceKeys::new(Asking::User)), name)
    }

    /// The SSH of the key `name` of `keys`.
    pub(crate) fn over(keys: Arc<dyn KeyStore>, name: String) -> StoreSsh {
        StoreSsh { keys, source: Source::Stored(name), client: Mutex::new(None) }
    }

    /// The SSH that only reads host keys, for a computer that has no `ssh-keyscan` (a phone): the
    /// pure-Rust client with a key made for it. It signs in nowhere.
    pub(crate) fn scanner() -> StoreSsh {
        StoreSsh { keys: Arc::new(DeviceKeys::new(Asking::Never)), source: Source::Throwaway, client: Mutex::new(None) }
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
