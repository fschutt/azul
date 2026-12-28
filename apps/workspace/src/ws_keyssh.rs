//! The way to the servers for the libraries of azproxy and azci in this process: one transport that takes each key from where
//! it is. A key the app keeps (`store:NAME`) is read from the keyring when a call runs, a key file goes to the ssh of this
//! computer. Both offer post-quantum key exchanges only: a server that has none is refused with words that say so, as the
//! command lines refuse it.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use azul_storage::keyring::KeyringStore;
use azworkspace_core::{
    ssh::{HostKey, KeyKind, Offers, OpenSsh, Output, PolicySsh, SshTransport, Target},
    words::{Outcome, Words},
};

use crate::ws_keystore::StoreSsh;

/// The transport of the window's own calls to servers.
#[derive(Clone)]
pub(crate) struct KeySsh {
    /// The keyring of the keys the app keeps; none in a run without one.
    keyring: Option<Arc<dyn KeyringStore>>,
    /// The keys that one piece of work holds, by their names ([`KeySsh::holding`]).
    held: BTreeMap<String, Arc<StoreSsh>>,
    /// Where a key file goes, when not to the ssh of this computer with the policy of the app ([`KeySsh::with_files`]).
    files: Option<Arc<dyn SshTransport>>,
}

impl KeySsh {
    pub(crate) fn new(keyring: Option<Arc<dyn KeyringStore>>) -> KeySsh {
        KeySsh { keyring, held: BTreeMap::new(), files: None }
    }

    /// The same, with `files` for the servers whose key is a file.
    pub(crate) fn with_files(self, files: Arc<dyn SshTransport>) -> KeySsh {
        KeySsh { files: Some(files), ..self }
    }

    /// The same for one piece of work that must reach its end: the kept keys among `keys` are read now and stay in memory as long as
    /// this value lives, whatever becomes of the keyring.
    ///
    /// # Errors
    ///
    /// A key that the keyring does not give. Nothing was asked of a server then.
    pub(crate) fn holding(&self, keys: &[PathBuf]) -> Outcome<KeySsh> {
        let mut held = BTreeMap::new();
        for name in keys.iter().filter_map(|key| azproxy::sshkey::store_name(key)) {
            let Some(keyring) = &self.keyring else { return Err(Words::new("azworkspace-connect-no-keychain")) };
            if !held.contains_key(name) {
                let ssh = StoreSsh::device(keyring.clone(), name.to_string());
                ssh.ready()?;
                held.insert(name.to_string(), Arc::new(ssh));
            }
        }
        Ok(KeySsh { keyring: self.keyring.clone(), held, files: self.files.clone() })
    }

    /// The transport for one target.
    fn of(&self, target: &Target) -> Outcome<Arc<dyn SshTransport>> {
        let kept = azproxy::sshkey::store_name(&target.key_path);
        if let Some(ssh) = kept.and_then(|name| self.held.get(name)) {
            return Ok(ssh.clone());
        }
        if let (None, Some(files)) = (kept, &self.files) {
            return Ok(files.clone());
        }
        match (kept, &self.keyring) {
            (Some(name), Some(keyring)) => Ok(Arc::new(StoreSsh::device(keyring.clone(), name.to_string()))),
            (Some(_), None) => Err(Words::new("azworkspace-connect-no-keychain")),
            (None, _) => Ok(Arc::new(PolicySsh::new(OpenSsh::default(), None, azul_appkit::update::unix_now())?)),
        }
    }
}

impl SshTransport for KeySsh {
    fn scan_host_key(&self, host: &str, port: u16) -> Outcome<HostKey> {
        // a phone has no `ssh-keyscan`: it reads a host key with the pure-Rust client
        if cfg!(any(target_os = "android", target_os = "ios")) {
            StoreSsh::scanner().scan_host_key(host, port)
        } else {
            OpenSsh::default().scan_host_key(host, port)
        }
    }

    fn scan_host_keys(&self, host: &str, port: u16) -> Outcome<Vec<HostKey>> {
        if cfg!(any(target_os = "android", target_os = "ios")) {
            StoreSsh::scanner().scan_host_key(host, port).map(|key| vec![key])
        } else {
            OpenSsh::default().scan_host_keys(host, port)
        }
    }

    fn scan_host_keys_of(&self, host: &str, port: u16, kinds: &[KeyKind]) -> Outcome<Vec<HostKey>> {
        if cfg!(any(target_os = "android", target_os = "ios")) {
            self.scan_host_keys(host, port)
        } else {
            OpenSsh::default().scan_host_keys_of(host, port, kinds)
        }
    }

    fn run(&self, target: &Target, script: &str, timeout: Duration) -> Outcome<Output> {
        self.of(target)?.run(target, script, timeout)
    }

    fn copy_file(&self, target: &Target, local: &Path, remote: &str, timeout: Duration) -> Outcome<()> {
        self.of(target)?.copy_file(target, local, remote, timeout)
    }

    /// Asks the server which ways to sign in it offers. This happens before signing in and works without a key, so the pure-Rust client always
    /// does it, even when the `ssh` program of the computer is used for everything else.
    fn offers(&self, target: &Target) -> Outcome<Offers> {
        StoreSsh::scanner().offers(target)
    }
}

#[cfg(test)]
#[path = "ws_keyssh_test.rs"]
mod ws_keyssh_test;
