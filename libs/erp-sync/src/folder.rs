//! The synced folder, as the change log sees it (design sections 7.3 and 14.6).
//!
//! The log needs three things of a folder: write a file whole, list the files under a prefix, read
//! a file. The app gives it `azlin-storage`; a test gives it [`MemFolder`]. The keys are the paths
//! under the data root:
//!
//! ```text
//! erp/changes/<device-id>/<seq:012>.json
//! ```
//!
//! lane L4: owns this file. It adds the checkpoint and device keys next to the change keys.

use std::collections::BTreeMap;

use crate::error::SyncError;
use crate::hlc::valid_device_id;

/// The folder of all change files, under the data root.
pub const CHANGES_ROOT: &str = "erp/changes/";

/// The synced folder: files are written whole, never changed.
pub trait ChangeFolder {
    /// Writes `bytes` under `key`: a temp file and a rename, so a reader sees all of the file or
    /// none of it. A key that is there is replaced.
    ///
    /// # Errors
    ///
    /// [`SyncError::Folder`] with what the folder said.
    fn put(&mut self, key: &str, bytes: &[u8]) -> Result<(), SyncError>;

    /// The keys that start with `prefix`, in order.
    ///
    /// # Errors
    ///
    /// [`SyncError::Folder`] with what the folder said.
    fn list(&self, prefix: &str) -> Result<Vec<String>, SyncError>;

    /// The bytes under `key`.
    ///
    /// # Errors
    ///
    /// [`SyncError::Folder`] when the key is not there or cannot be read.
    fn get(&self, key: &str) -> Result<Vec<u8>, SyncError>;
}

/// A folder in memory, for tests of the log.
#[derive(Clone, Debug, Default)]
pub struct MemFolder {
    files: BTreeMap<String, Vec<u8>>,
}

impl MemFolder {
    /// An empty folder.
    #[must_use]
    pub fn new() -> MemFolder {
        MemFolder::default()
    }

    /// How many files are in it.
    #[must_use]
    pub fn len(&self) -> usize {
        self.files.len()
    }

    /// Whether it holds no file.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }
}

impl ChangeFolder for MemFolder {
    fn put(&mut self, key: &str, bytes: &[u8]) -> Result<(), SyncError> {
        self.files.insert(key.to_string(), bytes.to_vec());
        Ok(())
    }

    fn list(&self, prefix: &str) -> Result<Vec<String>, SyncError> {
        Ok(self.files.keys().filter(|key| key.starts_with(prefix)).cloned().collect())
    }

    fn get(&self, key: &str) -> Result<Vec<u8>, SyncError> {
        self.files.get(key).cloned().ok_or_else(|| SyncError::Folder(format!("`{key}` is not in the folder")))
    }
}

/// The prefix of the change files of one device: `erp/changes/<device>/`.
///
/// # Errors
///
/// [`SyncError::Format`] when `device` is not a device id (it becomes a folder name).
pub fn changes_prefix(device: &str) -> Result<String, SyncError> {
    if !valid_device_id(device) {
        return Err(SyncError::Format(format!("`{device}` is not a device id: 1 to 64 letters, digits, - or _")));
    }
    Ok(format!("{CHANGES_ROOT}{device}/"))
}

/// The key of change file `seq` of `device`: `erp/changes/<device>/<seq:012>.json`.
///
/// # Errors
///
/// [`SyncError::Format`] when `device` is not a device id, or `seq` is 0 (the files start at 1).
pub fn change_key(device: &str, seq: u64) -> Result<String, SyncError> {
    if seq == 0 {
        return Err(SyncError::Format("the numbers of change files start at 1".to_string()));
    }
    Ok(format!("{}{seq:012}.json", changes_prefix(device)?))
}

/// The device and the number of a key [`change_key`] wrote; `None` for any other key.
#[must_use]
pub fn parse_change_key(key: &str) -> Option<(String, u64)> {
    let rest = key.strip_prefix(CHANGES_ROOT)?;
    let (device, name) = rest.split_once('/')?;
    if !valid_device_id(device) {
        return None;
    }
    let digits = name.strip_suffix(".json")?;
    if digits.len() != 12 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let seq: u64 = digits.parse().ok()?;
    (seq > 0).then(|| (device.to_string(), seq))
}

#[cfg(test)]
#[path = "folder_test.rs"]
mod folder_test;
