//! Where a private key lives: the key store of the system, behind one seam.
//!
//! A private key the user pastes, or the one the app makes, is kept in the key store (the keyring
//! of a computer, the keystore of a phone) and nowhere else. The workspace's saved data holds only
//! the name the key has there ([`crate::ssh_keys::KeyRef::store_name`]). The key is read back into
//! memory when a connection needs it, as a [`Secret`] that is zeroed when it is dropped, and it
//! goes to the connection without touching a file (see [`crate::ssh_agent`] and the pure-Rust
//! transport of `crate::ssh_russh`, feature `russh`).
//!
//! The app binds this trait to the keyring of azul. [`MemoryKeyStore`] is the stand-in of the
//! tests and of the sample run: it keeps nothing after the process ends.

use std::{
    collections::HashMap,
    fmt,
    sync::{Mutex, PoisonError},
};

use crate::{
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

/// A place that keeps secrets by name.
pub trait KeyStore: Send + Sync {
    /// Keeps `key` under `name`; a key that is already there is replaced.
    ///
    /// # Errors
    ///
    /// `azworkspace-key-store-failed` with the name: the store refused (locked, no permission).
    fn put(&self, name: &str, key: &Secret) -> Outcome<()>;

    /// The key kept under `name`; `None` when there is none.
    ///
    /// # Errors
    ///
    /// `azworkspace-key-store-failed` with the name: the store could not be asked.
    fn get(&self, name: &str) -> Outcome<Option<Secret>>;

    /// Forgets the key under `name`. A name that is not there is not an error.
    ///
    /// # Errors
    ///
    /// `azworkspace-key-store-failed` with the name.
    fn remove(&self, name: &str) -> Outcome<()>;
}

/// The name a key has in the key store: its label and the id of its public half.
#[must_use]
pub fn store_name(label: &str, key_id: &str) -> String {
    format!("azlin-workspace-ssh-{label}-{key_id}")
}

/// The key under `name`, or the words that say it is not there.
///
/// # Errors
///
/// `azworkspace-key-store-missing` with the name when the store has no such key, or the words of
/// the store.
pub fn load(store: &dyn KeyStore, name: &str) -> Outcome<Secret> {
    store.get(name)?.ok_or_else(|| Words::new("azworkspace-key-store-missing").arg("name", name))
}

/// A key store in memory: for the tests and the sample run. Nothing is written anywhere.
#[derive(Default)]
pub struct MemoryKeyStore {
    keys: Mutex<HashMap<String, Secret>>,
}

impl MemoryKeyStore {
    /// An empty store.
    #[must_use]
    pub fn new() -> MemoryKeyStore {
        MemoryKeyStore::default()
    }

    /// The names that are kept (never the keys), sorted.
    #[must_use]
    pub fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.keys.lock().unwrap_or_else(PoisonError::into_inner).keys().cloned().collect();
        names.sort();
        names
    }
}

impl fmt::Debug for MemoryKeyStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MemoryKeyStore").field("names", &self.names()).finish()
    }
}

impl KeyStore for MemoryKeyStore {
    fn put(&self, name: &str, key: &Secret) -> Outcome<()> {
        self.keys.lock().unwrap_or_else(PoisonError::into_inner).insert(name.to_string(), key.clone());
        Ok(())
    }

    fn get(&self, name: &str) -> Outcome<Option<Secret>> {
        Ok(self.keys.lock().unwrap_or_else(PoisonError::into_inner).get(name).cloned())
    }

    fn remove(&self, name: &str) -> Outcome<()> {
        self.keys.lock().unwrap_or_else(PoisonError::into_inner).remove(name);
        Ok(())
    }
}
