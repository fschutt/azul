//! Where a client's spaces live. A backend gives a drive for the name of a space. The folder
//! backend keeps each space as a folder, for tests, for a fake service and for programs that
//! work offline.

use std::{fs, path::PathBuf, sync::Arc};

use azul_css::AzString;
use azul_storage::{Drive, LocalDrive};

use crate::{
    types::{StorageAccountInfo, SyncError, SyncErrorKind},
    limits,
};

/// The most bytes of a space's name.
const SPACE_NAME_BYTES_MAX: usize = 255;

/// What a client asks of the service behind it.
pub(crate) trait Backend: Send + Sync {
    /// The drive of the space `name`. With `create`, a space that does not exist is made.
    fn space(&self, name: &str, create: bool) -> Result<Arc<dyn Drive>, SyncError>;

    /// The names of the spaces.
    fn spaces(&self) -> Result<Vec<String>, SyncError>;

    /// What the account says of itself.
    fn info(&self) -> Result<StorageAccountInfo, SyncError>;

    /// A code that lets another device join this account.
    fn invite(&self) -> Result<String, SyncError> {
        Err(SyncError::unsupported("inviting a device"))
    }

    /// Locks the account down.
    fn lockdown(&self) -> Result<(), SyncError> {
        Err(SyncError::unsupported("locking the account down"))
    }

    /// Cancels a lockdown with the recovery code.
    fn lockdown_cancel(&self, _recovery_code: &str) -> Result<(), SyncError> {
        Err(SyncError::unsupported("cancelling a lockdown"))
    }
}

/// The name of a space: one word, no slash, no dot name, within the cap.
pub(crate) fn check_space_name(name: &str) -> Result<(), SyncError> {
    limits::text("the name of a space", name, SPACE_NAME_BYTES_MAX)?;
    if name.is_empty() || name.contains('/') || name.contains('\\') || name == "." || name == ".." {
        return Err(SyncError::new(
            SyncErrorKind::InvalidName,
            format!("\"{name}\" is not the name of a space: a space has a one-word name"),
        ));
    }
    azul_storage::key::check_key(name).map_err(SyncError::from)
}

/// Each space is a folder under `root`.
pub(crate) struct FolderBackend {
    root: PathBuf,
}

impl FolderBackend {
    pub(crate) fn new(root: PathBuf) -> FolderBackend {
        FolderBackend { root }
    }
}

impl Backend for FolderBackend {
    fn space(&self, name: &str, create: bool) -> Result<Arc<dyn Drive>, SyncError> {
        check_space_name(name)?;
        let folder = self.root.join(name);
        if !folder.is_dir() {
            if !create {
                return Err(SyncError::new(
                    SyncErrorKind::NotFound,
                    format!("there is no space \"{name}\""),
                ));
            }
            fs::create_dir_all(&folder)?;
        }
        Ok(Arc::new(LocalDrive::new(folder)))
    }

    fn spaces(&self) -> Result<Vec<String>, SyncError> {
        let mut names = Vec::new();
        let read = match fs::read_dir(&self.root) {
            Ok(read) => read,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(names),
            Err(e) => return Err(e.into()),
        };
        for entry in read {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                if let Some(name) = entry.file_name().to_str() {
                    if check_space_name(name).is_ok() {
                        names.push(name.to_string());
                    }
                }
            }
            limits::count("the list of spaces", names.len(), limits::PATHS_MAX)?;
        }
        names.sort();
        Ok(names)
    }

    fn info(&self) -> Result<StorageAccountInfo, SyncError> {
        Ok(StorageAccountInfo {
            drive_id: AzString::from(self.root.display().to_string()),
            name: AzString::from(
                self.root.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
            ),
            tier: AzString::from("folder".to_string()),
            bytes_used: 0,
            bytes_quota: 0,
            member: AzString::from("owner".to_string()),
            locked_down: false,
        })
    }
}
