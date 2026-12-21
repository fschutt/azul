//! Two and three devices of one account on a folder. Every device has a keyring of its own; the
//! folder is all they share.

use std::{path::Path, sync::Arc, time::Duration};

use azul_storage::{
    keyring::{KeyringStore, MemoryKeyring},
    meta::RestoreSource,
    testing::TempDir,
    Drive, DriveError, ListRequest, LocalDrive,
};

use crate::*;

mod links;
mod people;
mod spaces;

/// A computer: its keyring outlives its connections.
pub(crate) struct Computer {
    root: std::path::PathBuf,
    keyring: Arc<MemoryKeyring>,
    /// The state folder is the computer's own: not in the folder all of them share.
    state: Arc<TempDir>,
    name: &'static str,
}

impl Computer {
    pub(crate) fn new(root: &Path, name: &'static str) -> Computer {
        Computer { root: root.to_path_buf(), keyring: Arc::new(MemoryKeyring::new()), state: Arc::new(TempDir::new("space-kit-state")), name }
    }

    fn host(&self) -> Host {
        let keyring: Arc<dyn KeyringStore> = self.keyring.clone();
        let service = format!("folder:{}", self.root.display());
        Host {
            drive: Arc::new(LocalDrive::new(&self.root)),
            keyring,
            state: self.state.path().to_path_buf(),
            service: service.clone(),
            device: self.name.to_string(),
            cache: None,
            // gate:restore-none allow: a folder has no token server to ask [X-DELTA-AZDRIVE-SYNC-3]
            restore: RestoreSource::none("a test's folder has no token server to ask"),
            link_base: service,
            recheck: Duration::ZERO,
        }
    }

    pub(crate) fn connect(&self) -> Result<Service> {
        Service::connect(self.host(), self.name)
    }

    fn join(&self, code: &str) -> Result<Service> {
        Service::join(self.host(), code)
    }

    pub(crate) fn desk(&self) -> LinkDesk {
        LinkDesk::new(self.host().drive)
    }
}

pub(crate) fn folder() -> TempDir {
    TempDir::new("space-kit")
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
