use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use zeroize::Zeroizing;

use crate::SecretsError;

/// The keyring service the items of azci and AzWorkspace are under.
pub const KEYRING_SERVICE: &str = "io.azlin.ci";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyringError {
    /// There is no keyring here.
    Unavailable,
    /// The item was not handed over: refused, or the user would have to be asked and this
    /// keyring must not ask.
    Denied,
    /// The gate of the app's keyring is closed: the system was not asked. Nothing the person
    /// did needs the keyring so far, so no prompt was shown and no item was read. Not a refusal
    /// of the system: ask again after the person's first action.
    Deferred,
    Failed(String),
}

/// The system keyring, which the app provides. `id` is a name under [`KEYRING_SERVICE`].
///
/// The bytes are always UTF-8 text, so a keyring that stores strings stores them as they
/// are; azci and AzWorkspace then read each other's items. An item is stored so that it
/// can be read without a user check while the device is unlocked (azul:
/// `KeyringProtection::DeviceUnlocked`), so that a job can run unattended.
pub trait Keyring: Send + Sync {
    fn put(&self, id: &str, value: &[u8]) -> Result<(), KeyringError>;
    /// `Ok(None)`: there is no such item.
    fn get(&self, id: &str) -> Result<Option<Zeroizing<Vec<u8>>>, KeyringError>;
    /// Removing an item that is not there is fine.
    fn remove(&self, id: &str) -> Result<(), KeyringError>;
}

/// A keyring in memory, for tests.
#[derive(Default)]
pub struct MemoryKeyring {
    items: Mutex<BTreeMap<String, Vec<u8>>>,
}

impl MemoryKeyring {
    /// The names of the items.
    pub fn ids(&self) -> Vec<String> {
        self.locked().keys().cloned().collect()
    }

    fn locked(&self) -> MutexGuard<'_, BTreeMap<String, Vec<u8>>> {
        self.items.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Keyring for MemoryKeyring {
    fn put(&self, id: &str, value: &[u8]) -> Result<(), KeyringError> {
        self.locked().insert(id.to_string(), value.to_vec());
        Ok(())
    }

    fn get(&self, id: &str) -> Result<Option<Zeroizing<Vec<u8>>>, KeyringError> {
        Ok(self.locked().get(id).cloned().map(Zeroizing::new))
    }

    fn remove(&self, id: &str) -> Result<(), KeyringError> {
        self.locked().remove(id);
        Ok(())
    }
}

/// So that a test can keep a handle on the keyring it gave away.
impl<K: Keyring + ?Sized> Keyring for Arc<K> {
    fn put(&self, id: &str, value: &[u8]) -> Result<(), KeyringError> {
        (**self).put(id, value)
    }

    fn get(&self, id: &str) -> Result<Option<Zeroizing<Vec<u8>>>, KeyringError> {
        (**self).get(id)
    }

    fn remove(&self, id: &str) -> Result<(), KeyringError> {
        (**self).remove(id)
    }
}

impl From<KeyringError> for SecretsError {
    fn from(error: KeyringError) -> SecretsError {
        match error {
            KeyringError::Unavailable => SecretsError::NoKeyring,
            KeyringError::Denied => SecretsError::KeyringDenied,
            KeyringError::Deferred => SecretsError::Other(String::from(
                "the keyring is not opened yet: nothing the person did needs it so far",
            )),
            KeyringError::Failed(why) => SecretsError::Other(why),
        }
    }
}

#[cfg(test)]
#[path = "keyring_test.rs"]
mod tests;
