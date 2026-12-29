//! The adapter from the seam [`SecretStores`] to the shared library `azlin-secrets`.
//!
//! It holds no rule. Every refusal is the library's: [`store_error`] turns a `SecretsError` into the
//! kind of the same name, and the kinds, the scopes, the stores and the caps are copied from one
//! form to the other. What this file adds is the plumbing the library asks the app for:
//!
//! - the keyring: [`StorageKeyring`] hands the app's keyring (the system's, through azul) to the
//!   library as bytes of UTF-8 text, and turns its failures into the library's;
//! - the one handle: the library's `Secrets` changes its list of stores through `&mut self`, so it
//!   sits behind one lock inside [`LibraryStores`]. A call that waits for the network holds it, and
//!   so a second call waits: the window starts one piece of work at a time;
//! - the late start: [`LibraryStores::lazy`] opens the library at the first call, on the worker that
//!   makes it, because opening reads the list of stores from the disk. A window that never shows
//!   the stores never touches the folder or the keyring.
//!
//! The caps are asked without the lock: the window reads them while it draws, and a call that is
//! waiting for a server must not stop that.

use std::{
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
};

use azlin_secrets as lib;
use azul_storage::keyring::{KeyringError, KeyringStore};

/// The service the items of the library are under in the system keyring, as AzCI names it. The
/// app asks its keyring for this service so that both programs read each other's items.
pub use azlin_secrets::KEYRING_SERVICE;

use crate::secret_stores::{Access, Caps, Scope, ScopeKind, SecretInfo, SecretKey, SecretStores, StoreEntry, StoreError, StoreKind, Zeroizing};

/// The refusal of the library as the kind of the seam.
#[must_use]
pub fn store_error(error: lib::SecretsError) -> StoreError {
    match error {
        lib::SecretsError::NotFound => StoreError::NotFound,
        lib::SecretsError::Exists => StoreError::Exists,
        lib::SecretsError::NoKeyring => StoreError::NoKeyring,
        lib::SecretsError::KeyringDenied => StoreError::KeyringDenied,
        lib::SecretsError::AccountToken => StoreError::AccountToken,
        lib::SecretsError::TokenRejected => StoreError::TokenRejected,
        lib::SecretsError::Unreachable => StoreError::Unreachable,
        lib::SecretsError::ReadOnly => StoreError::ReadOnly,
        lib::SecretsError::Conflict { current } => StoreError::Conflict { current },
        lib::SecretsError::Older { known, shown } => StoreError::Older { known, shown },
        lib::SecretsError::Gone { known } => StoreError::Gone { known },
        lib::SecretsError::OldLetters => StoreError::OldLetters,
        lib::SecretsError::ActiveStore => StoreError::ActiveStore,
        lib::SecretsError::BuiltInStore => StoreError::BuiltInStore,
        lib::SecretsError::BadName => StoreError::BadName,
        lib::SecretsError::BadAddress => StoreError::BadAddress,
        lib::SecretsError::TooLarge { max } => StoreError::TooLarge { max },
        lib::SecretsError::TooMany { max } => StoreError::TooMany { max },
        lib::SecretsError::MissingKey(item) => StoreError::MissingKey(item),
        lib::SecretsError::Damaged => StoreError::Damaged,
        lib::SecretsError::Other(text) => StoreError::Other(text),
    }
}

fn library_kind(kind: StoreKind) -> lib::StoreKind {
    match kind {
        StoreKind::Libsql => lib::StoreKind::Libsql,
        StoreKind::Vault => lib::StoreKind::Vault,
        StoreKind::Azlin => lib::StoreKind::Azlin,
    }
}

fn seam_kind(kind: lib::StoreKind) -> StoreKind {
    match kind {
        lib::StoreKind::Libsql => StoreKind::Libsql,
        lib::StoreKind::Vault => StoreKind::Vault,
        lib::StoreKind::Azlin => StoreKind::Azlin,
    }
}

fn seam_access(access: lib::Access) -> Access {
    match access {
        lib::Access::ReadOnly => Access::ReadOnly,
        lib::Access::ReadWrite => Access::ReadWrite,
    }
}

/// The scope of the library: the kind and what it names.
#[must_use]
pub fn library_scope(scope: &Scope) -> lib::Scope {
    let target = scope.target.clone();
    match scope.kind {
        ScopeKind::Org => lib::Scope::Org,
        ScopeKind::Repo => lib::Scope::Repo(target),
        ScopeKind::Env => lib::Scope::Env(target),
        ScopeKind::Runner => lib::Scope::Runner(target),
    }
}

/// The scope of the seam, in the letters that the store has. `Scope::of` would show an old `Alice/Shop` as `alice/shop`, and it could not be deleted.
#[must_use]
pub fn seam_scope(scope: &lib::Scope) -> Scope {
    let kind = match scope {
        lib::Scope::Org => ScopeKind::Org,
        lib::Scope::Repo(_) => ScopeKind::Repo,
        lib::Scope::Env(_) => ScopeKind::Env,
        lib::Scope::Runner(_) => ScopeKind::Runner,
    };
    Scope { kind, target: scope.target().to_string() }
}

fn seam_caps(caps: lib::Caps) -> Caps {
    Caps { stores: caps.stores, secrets: caps.secrets, name_chars: caps.name_chars, value_bytes: caps.value_bytes, target_chars: caps.target_chars }
}

fn seam_entry(entry: lib::StoreEntry) -> StoreEntry {
    StoreEntry { name: entry.name, kind: seam_kind(entry.kind), address: entry.address, keyring_id: entry.keyring_id }
}

fn seam_info(info: lib::SecretInfo) -> SecretInfo {
    SecretInfo { name: info.name, scope: seam_scope(&info.scope), version: info.version, created_at: info.created_at }
}

/// The failure of the app's keyring as the library's.
fn keyring_error(error: KeyringError) -> lib::KeyringError {
    match error {
        KeyringError::Deferred => lib::KeyringError::Deferred,
        KeyringError::Denied | KeyringError::NotAsked | KeyringError::Closed | KeyringError::WrongPassword | KeyringError::LockedOut => lib::KeyringError::Denied,
        KeyringError::Unavailable => lib::KeyringError::Unavailable,
        KeyringError::Failed(why) => lib::KeyringError::Failed(why),
    }
}

/// The keyring of the app, as the library asks for it: items of UTF-8 text under their names.
pub struct StorageKeyring {
    inner: Arc<dyn KeyringStore>,
}

impl StorageKeyring {
    /// The library's view of `inner`.
    #[must_use]
    pub fn new(inner: Arc<dyn KeyringStore>) -> StorageKeyring {
        StorageKeyring { inner }
    }
}

impl lib::Keyring for StorageKeyring {
    fn put(&self, id: &str, value: &[u8]) -> Result<(), lib::KeyringError> {
        let text = std::str::from_utf8(value).map_err(|_| lib::KeyringError::Failed("an item of the keyring is text".to_string()))?;
        self.inner.set(id, text).map_err(keyring_error)
    }

    fn get(&self, id: &str) -> Result<Option<Zeroizing<Vec<u8>>>, lib::KeyringError> {
        let found = self.inner.get(id).map_err(keyring_error)?;
        Ok(found.map(|text| Zeroizing::new(text.into_bytes())))
    }

    fn remove(&self, id: &str) -> Result<(), lib::KeyringError> {
        self.inner.delete(id).map_err(keyring_error)
    }
}

/// The library, not yet opened or open.
enum Handle {
    /// The folder of the list of stores and the keyring to open it with.
    Closed { root: PathBuf, keyring: Arc<dyn KeyringStore> },
    Open(lib::Secrets),
}

/// The stores of the library, behind the seam. One handle, one lock.
pub struct LibraryStores {
    caps: Caps,
    handle: Mutex<Handle>,
}

impl LibraryStores {
    /// The stores of the folder `root` (`~/.azlin/ci`) with `keyring`, opened at the first call.
    #[must_use]
    pub fn lazy(root: PathBuf, keyring: Arc<dyn KeyringStore>) -> LibraryStores {
        LibraryStores { caps: seam_caps(lib::Caps::default()), handle: Mutex::new(Handle::Closed { root, keyring }) }
    }

    /// The stores of a library that is open already.
    #[must_use]
    pub fn open(secrets: lib::Secrets) -> LibraryStores {
        LibraryStores { caps: seam_caps(secrets.caps), handle: Mutex::new(Handle::Open(secrets)) }
    }

    /// Runs `call` on the library, which is opened first when it is not yet, and gives its refusal as
    /// the kind of the seam.
    fn with<T>(&self, call: impl FnOnce(&mut lib::Secrets) -> lib::Result<T>) -> Result<T, StoreError> {
        let mut handle = self.handle.lock().unwrap_or_else(PoisonError::into_inner);
        let opened = match &*handle {
            Handle::Closed { root, keyring } => Some(lib::Secrets::open(root, Box::new(StorageKeyring::new(keyring.clone())))),
            Handle::Open(_) => None,
        };
        if let Some(opened) = opened {
            *handle = Handle::Open(opened.map_err(store_error)?);
        }
        match &mut *handle {
            Handle::Open(secrets) => call(secrets).map_err(store_error),
            Handle::Closed { .. } => Err(StoreError::Other("the secrets library is not open".to_string())),
        }
    }
}

impl SecretStores for LibraryStores {
    fn caps(&self) -> Caps {
        self.caps
    }

    fn keyring_status(&self) -> Result<(), StoreError> {
        self.with(|secrets| secrets.keyring_status())
    }

    fn stores(&self) -> Result<Vec<StoreEntry>, StoreError> {
        self.with(|secrets| Ok(secrets.stores().into_iter().map(seam_entry).collect()))
    }

    fn active(&self) -> Result<String, StoreError> {
        self.with(|secrets| Ok(secrets.active()))
    }

    fn switch(&self, name: &str) -> Result<(), StoreError> {
        self.with(|secrets| secrets.switch(name))
    }

    fn connect(&self, name: &str, kind: StoreKind, address: &str, token: Option<Zeroizing<String>>) -> Result<Access, StoreError> {
        self.with(|secrets| secrets.connect(name, library_kind(kind), address, token)).map(seam_access)
    }

    fn check_store(&self, name: &str) -> Result<Access, StoreError> {
        self.with(|secrets| secrets.check_store(name)).map(seam_access)
    }

    fn delete_store(&self, name: &str) -> Result<(), StoreError> {
        self.with(|secrets| secrets.delete_store(name))
    }

    fn list(&self, store: &str) -> Result<Vec<SecretInfo>, StoreError> {
        self.with(|secrets| secrets.list(store)).map(|found| found.into_iter().map(seam_info).collect())
    }

    fn put(&self, key: &SecretKey, value: &str) -> Result<u64, StoreError> {
        self.with(|secrets| secrets.put(&key.store, &library_scope(&key.scope), &key.name, value))
    }

    fn rotate(&self, key: &SecretKey) -> Result<u64, StoreError> {
        self.with(|secrets| secrets.rotate(&key.store, &library_scope(&key.scope), &key.name))
    }

    fn get(&self, key: &SecretKey) -> Result<(u64, Zeroizing<String>), StoreError> {
        self.with(|secrets| secrets.get(&key.store, &library_scope(&key.scope), &key.name))
    }

    fn edit(&self, key: &SecretKey, expected: u64, value: &str) -> Result<u64, StoreError> {
        self.with(|secrets| secrets.edit(&key.store, &library_scope(&key.scope), &key.name, expected, value))
    }

    fn delete_secret(&self, key: &SecretKey) -> Result<u64, StoreError> {
        self.with(|secrets| secrets.delete_secret(&key.store, &library_scope(&key.scope), &key.name))
    }
}

#[cfg(test)]
#[path = "secret_stores_library_test.rs"]
mod secret_stores_library_test;
