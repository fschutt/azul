//! The keychain seam: where a device keeps the DEVICE KEY that opens its slot of the vault file
//! without the master password, and what that takes.
//!
//! The system's keychain is Keychain on Apple systems, the Android Keystore, Credential Manager
//! on Windows and the Secret Service (libsecret) on Linux; behind Touch ID, Face ID, Windows Hello,
//! a fingerprint or the system's unlock where the system offers it ([`Protection`]). AzPasswordManager
//! reaches it through azul's keyring calls, which answer later, on the window's thread
//! (`jobs.rs`). This module holds what does not depend on that: the name of the entry, the secret's
//! text, the flows (enable, unlock, disable) over a [`Keychain`], and [`FakeKeychain`], which the
//! tests and the end-to-end runs use so that no real keychain is touched.
//!
//! The entry's secret is `azvd1.<slot id>.<base64 of the 32 byte device key>`: the slot says which
//! slot of the file the key opens. A secret that is not of this shape is no device key (the earlier
//! build kept the vault's own key there, as bare base64: [`DeviceSecret::decode_legacy`]).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fmt;

use zeroize::Zeroizing;

use crate::container::{DeviceKey, Limits};
use crate::crypto::{SecretKey, VaultError};
use crate::file::{self, FileState};
use crate::model::Vault;

/// How far the system guards an entry. Mirrors azul's `KeyringProtection`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Protection {
    /// Readable while the device is unlocked, by this app.
    DeviceUnlocked,
    /// Needs the user's check: a biometric or the device passcode.
    UserPresence,
    /// Needs a biometric; goes away when the enrolled biometrics change.
    Biometric,
}

/// Why the keychain did not do what was asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeychainError {
    /// No such entry.
    NotFound,
    /// The system refused (or the app may not).
    Denied,
    /// The user cancelled the check, or did not pass it.
    Cancelled,
    /// The entry is gone because the biometrics changed.
    Invalidated,
    /// No keychain here.
    Unavailable,
    Other(String),
}

impl fmt::Display for KeychainError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KeychainError::NotFound => f.write_str("the keychain has no key for this vault"),
            KeychainError::Denied => f.write_str("the keychain refused"),
            KeychainError::Cancelled => f.write_str("the check was cancelled"),
            KeychainError::Invalidated => {
                f.write_str("the biometrics changed, so the key on this device is gone")
            }
            KeychainError::Unavailable => f.write_str("there is no keychain on this system"),
            KeychainError::Other(why) => write!(f, "the keychain failed ({why})"),
        }
    }
}

/// A place that keeps secrets for the device.
pub trait Keychain {
    /// Keeps `secret` under `name` with `protection`.
    fn store(&self, name: &str, secret: &str, protection: Protection) -> Result<(), KeychainError>;
    /// The secret under `name`; the system's check runs first when the entry has one.
    fn load(&self, name: &str) -> Result<Zeroizing<String>, KeychainError>;
    /// Forgets `name` (an entry that is not there is not an error).
    fn delete(&self, name: &str) -> Result<(), KeychainError>;
}

/// The keychain entry of a vault's device key on this device. It keeps the name the app had when it
/// was AzKeys: the earlier build kept the vault's own key under it, so a device unlock that is
/// already on a keychain is found by it ([`DeviceSecret::decode`] tells the two apart, and the
/// next unlock replaces the old entry).
#[must_use]
pub fn device_key_name(vault_id: &str) -> String {
    format!("azkeys.vault.{vault_id}")
}

/// What the keychain holds for a device: the slot and its key.
pub struct DeviceSecret {
    pub slot_id: String,
    pub key: SecretKey,
}

impl DeviceSecret {
    /// The text the keychain keeps.
    #[must_use]
    pub fn encode(device: &DeviceKey) -> Zeroizing<String> {
        Zeroizing::new(format!("azvd1.{}.{}", device.slot_id, device.key.to_base64().as_str()))
    }

    /// The device key a keychain entry holds; `None` when it is no device secret.
    #[must_use]
    pub fn decode(text: &str) -> Option<DeviceSecret> {
        let mut parts = text.trim().splitn(3, '.');
        if parts.next()? != "azvd1" {
            return None;
        }
        let slot_id = parts.next()?.to_string();
        let key = SecretKey::from_base64(parts.next()?)?;
        (!slot_id.is_empty() && slot_id.len() <= 64).then_some(DeviceSecret { slot_id, key })
    }

    /// The vault key the earlier build kept in the keychain (bare base64 of 32 bytes): it is the data
    /// key of the upgraded file, so it opens it ([`crate::file::Unlock::DataKey`]).
    #[must_use]
    pub fn decode_legacy(text: &str) -> Option<SecretKey> {
        SecretKey::from_base64(text.trim())
    }
}

/// Turns device unlock on for the open vault on this device: a new slot in the file (returned, for
/// the caller to write) and its key in the keychain. Nothing is returned when the keychain refuses.
pub fn enable_device_unlock(
    keychain: &dyn Keychain,
    disk: &[u8],
    state: &FileState,
    label: &str,
    protection: Protection,
    now: u64,
    limits: &Limits,
) -> Result<(Vec<u8>, FileState), VaultError> {
    let (bytes, next, device) = file::add_device(disk, state, label, now, limits)?;
    keychain
        .store(
            &device_key_name(&state.id),
            &DeviceSecret::encode(&device),
            protection,
        )
        .map_err(|e| VaultError::Corrupt(e.to_string()))?;
    Ok((bytes, next))
}

/// Opens the vault file `disk` with this device's key from the keychain.
pub fn unlock_with_device(
    keychain: &dyn Keychain,
    disk: &[u8],
    vault_id: &str,
    limits: &Limits,
) -> Result<(FileState, Vault), VaultError> {
    let secret = keychain
        .load(&device_key_name(vault_id))
        .map_err(|e| match e {
            KeychainError::NotFound | KeychainError::Invalidated => VaultError::WrongKey,
            other => VaultError::Corrupt(other.to_string()),
        })?;
    let device = DeviceSecret::decode(&secret).ok_or(VaultError::WrongKey)?;
    file::unlock(disk, file::Unlock::Device(&device.key), limits)
}

/// Turns device unlock off: the slot this device's key opens leaves the file (returned) and the key
/// leaves the keychain. A keychain that has no key is no error; the slot named by `slot_id`, if
/// the caller knows it, is removed either way.
pub fn disable_device_unlock(
    keychain: &dyn Keychain,
    disk: &[u8],
    state: &FileState,
    slot_id: Option<&str>,
    limits: &Limits,
) -> Result<(Vec<u8>, FileState), VaultError> {
    let name = device_key_name(&state.id);
    let slot = match slot_id {
        Some(id) => Some(id.to_string()),
        None => keychain
            .load(&name)
            .ok()
            .and_then(|s| DeviceSecret::decode(&s))
            .map(|d| d.slot_id),
    };
    let out = match slot {
        Some(id) => file::remove_device(disk, state, &id, limits)?,
        None => (disk.to_vec(), state.clone()),
    };
    keychain
        .delete(&name)
        .map_err(|e| VaultError::Corrupt(e.to_string()))?;
    Ok(out)
}

/// A keychain in memory, for tests and the end-to-end runs: the entries live in this value and
/// nowhere else. It can play the system's check: [`FakeKeychain::set_user_present`] says whether
/// the user passes it, and [`FakeKeychain::fail_next`] makes the next call fail.
#[derive(Default)]
pub struct FakeKeychain {
    entries: RefCell<BTreeMap<String, (String, Protection)>>,
    present: RefCell<bool>,
    fail: RefCell<Option<KeychainError>>,
    loads: RefCell<u32>,
}

impl FakeKeychain {
    /// An empty keychain whose user passes every check.
    #[must_use]
    pub fn new() -> FakeKeychain {
        FakeKeychain {
            present: RefCell::new(true),
            ..FakeKeychain::default()
        }
    }

    /// Whether the user passes the check of a protected entry (Touch ID matches, the passcode is
    /// typed). A user who does not pass answers [`KeychainError::Cancelled`].
    pub fn set_user_present(&self, present: bool) {
        *self.present.borrow_mut() = present;
    }

    /// The next call fails with `error`.
    pub fn fail_next(&self, error: KeychainError) {
        *self.fail.borrow_mut() = Some(error);
    }

    /// The biometrics changed: every entry that needs a biometric is gone.
    pub fn invalidate_biometric_entries(&self) {
        self.entries
            .borrow_mut()
            .retain(|_, (_, p)| *p != Protection::Biometric);
    }

    /// How many entries it holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.borrow().len()
    }

    /// Whether it holds no entry.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.borrow().is_empty()
    }

    /// How many reads were made (a read of a protected entry is one check of the user).
    #[must_use]
    pub fn loads(&self) -> u32 {
        *self.loads.borrow()
    }

    fn failing(&self) -> Result<(), KeychainError> {
        match self.fail.borrow_mut().take() {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
}

impl Keychain for FakeKeychain {
    fn store(&self, name: &str, secret: &str, protection: Protection) -> Result<(), KeychainError> {
        self.failing()?;
        self.entries
            .borrow_mut()
            .insert(name.to_string(), (secret.to_string(), protection));
        Ok(())
    }

    fn load(&self, name: &str) -> Result<Zeroizing<String>, KeychainError> {
        self.failing()?;
        *self.loads.borrow_mut() += 1;
        let entries = self.entries.borrow();
        let (secret, protection) = entries.get(name).ok_or(KeychainError::NotFound)?;
        if *protection != Protection::DeviceUnlocked && !*self.present.borrow() {
            return Err(KeychainError::Cancelled);
        }
        Ok(Zeroizing::new(secret.clone()))
    }

    fn delete(&self, name: &str) -> Result<(), KeychainError> {
        self.failing()?;
        self.entries.borrow_mut().remove(name);
        Ok(())
    }
}
