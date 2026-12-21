//! Drafts that went out while an Azlin account's drive could not be reached: their copies in the drive
//! are deleted by the next Send/Receive, before it reads the folders. Without this the copy came back
//! into Drafts, ready to be sent a second time.
//!
//! The keys wait in `gone.json` of the account's mail folder, and a key leaves it only when the drive
//! answered that the object is gone.

use azul_storage::{Drive, DriveError};

use crate::{
    azlin_sync::drive_error,
    store::MailStore,
    sync::SyncError,
};

const FILE: &str = "gone.json";
/// The most keys kept: a list that grows past this is of a drive that never answers.
const MAX_KEYS: usize = 1000;

fn read(store: &MailStore) -> std::io::Result<Vec<String>> {
    match store.get(FILE) {
        // A damaged list must not stop every Send/Receive: the drafts it named come back, that is all.
        Ok(bytes) => Ok(serde_json::from_slice(&bytes).unwrap_or_else(|e| {
            eprintln!("[azmail] {FILE} is damaged and taken for empty: {e}");
            Vec::new()
        })),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

fn write(store: &MailStore, keys: &[String]) -> std::io::Result<()> {
    if keys.is_empty() {
        return store.delete(FILE);
    }
    store.put(FILE, &serde_json::to_vec(keys)?)
}

/// The object `key` is to go with the next Send/Receive.
///
/// # Errors
///
/// The list cannot be read or written.
pub(crate) fn note(store: &MailStore, key: &str) -> std::io::Result<()> {
    let mut keys = read(store)?;
    if keys.iter().any(|known| known == key) {
        return Ok(());
    }
    if keys.len() >= MAX_KEYS {
        keys.remove(0);
    }
    keys.push(key.to_string());
    write(store, &keys)
}

/// Deletes what waits. What could not be deleted waits on.
///
/// # Errors
///
/// The drive did not answer, or the list cannot be read or written.
pub(crate) fn settle(store: &MailStore, drive: &dyn Drive) -> Result<(), SyncError> {
    settle_with(store, &mut |key| drive.delete(key))
}

fn settle_with(store: &MailStore, delete: &mut dyn FnMut(&str) -> Result<(), DriveError>) -> Result<(), SyncError> {
    let storage = |e: std::io::Error| SyncError::Storage(e.to_string());
    let mut keys = read(store).map_err(storage)?;
    while let Some(key) = keys.first() {
        match delete(key) {
            Ok(()) | Err(DriveError::NotFound { .. }) => {}
            Err(e) => return Err(drive_error(e)),
        }
        keys.remove(0);
        write(store, &keys).map_err(storage)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "azlin_gone_test.rs"]
mod azlin_gone_test;
