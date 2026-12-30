//! What the SDK needs from the host program, in one value the caller owns: where the sync state
//! lives, the name of this device, how bytes reach the network, and a folder that stands in for
//! the service. Nothing here is global: every client and every space holds its own copy.

use std::{ffi::OsString, path::PathBuf, sync::Arc, time::Duration};

use azcloud_kit::drive::TransportFactory;
use azcloud_kit::secrets::FileSecrets;
use azul_storage::{
    footprint::{Allow, Protection},
    keyring::{KeyringError, KeyringStore, ENTRY_LOCK_WAIT},
    lock::{HeldLock, LockDir},
};

use crate::net::{HostTransport, HttpSender};

/// What whoever runs a program says about its places: where the data are and where the keys are. The host reads it once and hands
/// it in ([`Seams::host`]). This library asks the environment for nothing, so two hosts in one process can have different places.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HostSettings {
    /// The data root the Azlin apps share. `None`: `Azlin` in `os_data_dir`, else in the working folder.
    pub data: Option<PathBuf>,
    /// The folder that the system has for the data of programs.
    pub os_data_dir: Option<PathBuf>,
    /// A file for the keys of this device, for a server without a keyring. The keys are in it as they are, and only this user
    /// reads it. `None`: the keys go into the keyring of the system.
    pub key_file: Option<PathBuf>,
}

impl HostSettings {
    /// The variable that names the data root.
    pub const DATA: &'static str = azul_appkit_config::data::DATA_VAR;
    /// The variable that names the file for the keys.
    pub const KEY_FILE: &'static str = "AZLIN_KEY_FILE";

    /// The settings that `variable` has under these two names. A variable that is empty or blank counts as not set.
    /// Example: `HostSettings::of(|name| std::env::var_os(name), os_data_dir)` in the program that takes the calls.
    #[must_use]
    pub fn of(variable: impl Fn(&str) -> Option<OsString>, os_data_dir: Option<PathBuf>) -> HostSettings {
        let path = |name: &str| {
            let value = variable(name)?;
            match value.to_str().map(str::trim) {
                Some("") => None,
                Some(text) => Some(PathBuf::from(text)),
                // A name of the disk that is no text is a path like any other.
                None => Some(PathBuf::from(value)),
            }
        };
        HostSettings { data: path(HostSettings::DATA), os_data_dir, key_file: path(HostSettings::KEY_FILE) }
    }
}

/// The default wait between two passes of a started synced folder.
pub const DEFAULT_POLL_MS: u64 = 15_000;

/// The shortest wait a host may ask for. A shorter one is raised to it.
pub const MIN_POLL_MS: u64 = 20;

/// The host's side of the SDK.
#[derive(Clone)]
pub struct Seams {
    /// How a request reaches the network. `None`: this host has no network, and a drive that needs
    /// one answers an error.
    pub transports: Option<TransportFactory>,
    /// Where the keys of this device are kept: the keyring of the system. `None`: there is none, and
    /// an account cannot be opened. A server without a keyring names a file with `with_key_file`.
    pub keyring: Option<Arc<dyn KeyringStore>>,
    /// The folder the sync state of every synced folder is kept under.
    pub state_root: PathBuf,
    /// The name of this device, as the other devices see it.
    pub device: String,
    /// A folder that acts as the service: each space is a folder in it. Test builds set it, and
    /// so does `connect("folder:<path>", ..)`.
    pub service_folder: Option<PathBuf>,
    /// How long a started synced folder waits between two passes.
    pub poll: Duration,
}

impl Seams {
    /// Seams with no network, keeping the sync state under `state_root`.
    #[must_use]
    pub fn new(state_root: impl Into<PathBuf>) -> Seams {
        Seams {
            transports: None,
            keyring: None,
            state_root: state_root.into(),
            device: azcloud_kit::sync::session::device_name(),
            service_folder: None,
            poll: Duration::from_millis(DEFAULT_POLL_MS),
        }
    }

    /// Seams for a host that has no choice of its own: the sync state goes to `sync` in the data root of `settings`, and the keys
    /// go into the file that `settings` name, else into `system`, the keyring of the system ([`Seams::with_system_keyring`]).
    /// No network: the host adds its HTTP client with `with_http`.
    #[must_use]
    pub fn host(settings: HostSettings, system: impl KeyringStore + 'static) -> Seams {
        let root = azul_appkit_config::data::data_root(settings.data.as_deref(), None, settings.os_data_dir);
        let seams = Seams::new(root.join("sync"));
        match settings.key_file {
            Some(file) => seams.with_key_file(file),
            None => seams.with_system_keyring(system),
        }
    }

    /// The same seams with a keyring for the keys of this device.
    #[must_use]
    pub fn with_keyring(mut self, keyring: Arc<dyn KeyringStore>) -> Seams {
        self.keyring = Some(keyring);
        self
    }

    /// The same seams with the keyring of the system. Its entries are changed under a lock in the state
    /// folder, so that two programs that share the folder take turns.
    #[must_use]
    pub fn with_system_keyring(self, system: impl KeyringStore + 'static) -> Seams {
        let locks = self.spaces_dir().join("locks");
        self.with_keyring(Arc::new(TakesTurns { system, locks }))
    }

    /// The same seams with a file for the keys of this device, which only this user reads. For a server
    /// without a keyring, when whoever runs it chose the file: the keys are in it as they are.
    #[must_use]
    pub fn with_key_file(self, file: impl Into<PathBuf>) -> Seams {
        self.with_keyring(Arc::new(FileSecrets::new(file.into()).allowing(Allow::PlainSecrets)))
    }

    /// Where the SDK keeps what is not the state of one synced folder: what this device has seen of
    /// its accounts and the sealed copies of the spaces' indexes.
    pub(crate) fn spaces_dir(&self) -> PathBuf {
        self.state_root.join(".spaces")
    }

    /// The same seams with another device name.
    #[must_use]
    pub fn with_device(mut self, device: &str) -> Seams {
        self.device = device.to_string();
        self
    }

    /// The same seams with a folder that stands in for the service.
    #[must_use]
    pub fn with_service_folder(mut self, folder: impl Into<PathBuf>) -> Seams {
        self.service_folder = Some(folder.into());
        self
    }

    /// The same seams with another wait between two passes. At least `MIN_POLL_MS`.
    #[must_use]
    pub fn with_poll(mut self, poll: Duration) -> Seams {
        self.poll = poll.max(Duration::from_millis(MIN_POLL_MS));
        self
    }

    /// The same seams with the HTTP client of the host program: a drive over a bucket sends through it.
    #[must_use]
    pub fn with_http(self, client: impl HttpSender + 'static) -> Seams {
        let client: Arc<dyn HttpSender> = Arc::new(client);
        self.with_transports(Arc::new(move || Box::new(HostTransport(Arc::clone(&client)))))
    }

    /// The same seams with a way to reach the network.
    #[must_use]
    pub fn with_transports(mut self, transports: TransportFactory) -> Seams {
        self.transports = Some(transports);
        self
    }
}

/// The keyring of the system, held by one process at a time.
struct TakesTurns<K> {
    system: K,
    locks: PathBuf,
}

impl<K: KeyringStore> KeyringStore for TakesTurns<K> {
    fn get(&self, key: &str) -> Result<Option<String>, KeyringError> {
        self.system.get(key)
    }

    fn set(&self, key: &str, secret: &str) -> Result<(), KeyringError> {
        self.system.set(key, secret)
    }

    fn delete(&self, key: &str) -> Result<(), KeyringError> {
        self.system.delete(key)
    }

    fn protection(&self) -> Protection {
        self.system.protection()
    }

    fn hold(&self, key: &str) -> Result<HeldLock, KeyringError> {
        LockDir::new(self.locks.clone())
            .lock(&format!("entry {key}"), ENTRY_LOCK_WAIT)
            .map_err(|e| KeyringError::Failed(e.to_string()))
    }
}

impl std::fmt::Debug for Seams {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Seams")
            .field("state_root", &self.state_root)
            .field("device", &self.device)
            .field("service_folder", &self.service_folder)
            .field("poll", &self.poll)
            .field("network", &self.transports.is_some())
            .field("keyring", &self.keyring.is_some())
            .finish()
    }
}
