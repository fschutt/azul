//! Two and three devices of one account on a folder. Every device has a keyring of its own; the
//! folder is all they share.

use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use azul_storage::{
    keyring::{KeyringStore, MemoryKeyring},
    meta::RestoreSource,
    testing::TempDir,
    Drive, DriveError, ListRequest, Precondition,
};

use crate::*;

pub(crate) mod apart;
mod codes;
mod damage;
mod leaving;
mod lines;
mod links;
mod moment;
mod newer;
mod old_account;
mod people;
mod ranks;
mod refused;
mod removal;
mod review;
mod second;
mod spaces;
mod stops;
mod storm;
mod third;

/// A computer: its keyring outlives its connections.
pub(crate) struct Computer {
    root: std::path::PathBuf,
    /// The name of the service. It stays the same when a test copies the folder.
    service: String,
    keyring: Arc<MemoryKeyring>,
    /// The state folder is the computer's own: not in the folder all of them share.
    state: Arc<TempDir>,
    name: &'static str,
    /// Whether it keeps a copy of the indexes between runs.
    caches: bool,
}

impl Computer {
    pub(crate) fn new(root: &Path, name: &'static str) -> Computer {
        Computer {
            root: root.to_path_buf(),
            service: format!("folder:{}", root.display()),
            keyring: Arc::new(MemoryKeyring::new()),
            state: Arc::new(TempDir::new("space-kit-state")),
            name,
            caches: false,
        }
    }

    fn with_cache(root: &Path, name: &'static str) -> Computer {
        Computer { caches: true, ..Computer::new(root, name) }
    }

    /// This computer as it is now, at a copy of the service in `root`.
    pub(crate) fn at_copy(&self, root: &Path) -> Computer {
        let copy = Computer { service: self.service.clone(), caches: self.caches, ..Computer::new(root, self.name) };
        let entry = crate::service::entry_of(&self.service);
        if let Some(keys) = self.keyring.get(&entry).unwrap() {
            copy.keyring.set(&entry, &keys).unwrap();
        }
        copy_tree(self.state.path(), copy.state.path());
        copy
    }

    fn host(&self) -> Host {
        let keyring: Arc<dyn KeyringStore> = self.keyring.clone();
        let service = self.service.clone();
        Host {
            drive: Arc::new(ServiceFolder::new(&self.root)),
            keyring,
            state: self.state.path().to_path_buf(),
            service: service.clone(),
            device: self.name.to_string(),
            cache: self.caches.then(|| self.state.path().join("index")),
            // gate:restore-none allow: a folder has no token server to ask [X-DELTA-AZDRIVE-SYNC-3]
            restore: RestoreSource::none("a test's folder has no token server to ask"),
            link_base: service,
            recheck: Duration::ZERO,
        }
    }

    pub(crate) fn connect(&self) -> Result<Service> {
        Service::connect(self.host(), self.name)
    }

    pub(crate) fn join(&self, code: &str) -> Result<Service> {
        Service::join(self.host(), code)
    }

    pub(crate) fn desk(&self) -> LinkDesk {
        LinkDesk::new(self.host().drive)
    }
}

pub(crate) fn folder() -> TempDir {
    TempDir::new("space-kit")
}

pub(crate) fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// The files below `from` come to lie in `to`. Where both have one, that of `from` counts, or the one that is there.
pub(crate) fn come_together(from: &Path, to: &Path, is_from_first: bool) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let (path, target) = entry.map(|entry| (entry.path(), to.join(entry.file_name()))).unwrap();
        if path.is_dir() {
            come_together(&path, &target, is_from_first);
        } else if is_from_first || !target.exists() {
            std::fs::copy(path, target).unwrap();
        }
    }
}

type Then = Arc<Mutex<Option<Box<dyn FnOnce() + Send>>>>;

/// A folder where something happens right before one write: after everything was looked at, and before it is
/// written. `at` says which one.
struct Meanwhile {
    below: ServiceFolder,
    at: fn(&str, &Precondition) -> bool,
    then: Then,
}

impl azul_storage::DriveDelegate for Meanwhile {
    fn below(&self) -> &dyn Drive {
        &self.below
    }
    fn put_if(&self, key: &str, bytes: &[u8], condition: &Precondition) -> Result<Option<String>> {
        if (self.at)(key, condition) {
            let then = self.then.lock().unwrap().take();
            if let Some(then) = then {
                then();
            }
        }
        self.below().put_if(key, bytes, condition)
    }
}

azul_storage::delegate_drive!(Meanwhile);

fn meanwhile(root: &Path, at: fn(&str, &Precondition) -> bool) -> (Arc<Meanwhile>, Then) {
    let then = Then::default();
    (Arc::new(Meanwhile { below: ServiceFolder::new(root), at, then: Arc::clone(&then) }), then)
}

fn denied<T: std::fmt::Debug>(result: Result<T>) -> String {
    match result {
        Err(DriveError::Denied { message }) => message,
        other => panic!("not refused: {other:?}"),
    }
}

fn names(drive: &dyn Drive) -> Vec<String> {
    drive.list(&ListRequest::recursive("").refreshed()).unwrap().objects.into_iter().map(|o| o.key).filter(|k| !k.ends_with('/')).collect()
}

/// Whether any file below `root` holds `needle`.
fn anywhere(root: &Path, needle: &[u8]) -> bool {
    std::fs::read_dir(root).unwrap().any(|entry| {
        let path = entry.unwrap().path();
        if path.is_dir() {
            anywhere(&path, needle)
        } else {
            path.to_string_lossy().as_bytes().windows(needle.len()).any(|w| w == needle)
                || std::fs::read(&path).unwrap().windows(needle.len()).any(|w| w == needle)
        }
    })
}
