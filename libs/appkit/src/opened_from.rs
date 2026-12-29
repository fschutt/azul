//! Which file of this computer a document in the data folder was opened from.
//!
//! The data folder is synced, and what lies in it can come from somebody else: another device, another member of a team, a folder that
//! was copied in. So a document there cannot say which file of this computer it belongs to. It could name any file of the person: a save
//! would write over that file, and "Don't Save" would copy it into the folder that the others read.
//!
//! The app keeps the word about it here instead, for this computer alone, in the data root's own bookkeeping folder
//! (`<data root>/.azlin/opened-from/<key of the document>`). No drive lists or syncs that folder, and no key leads into it. An app writes
//! here only what the person picked or named on this computer.

use std::path::{Path, PathBuf};

use azul_storage::{durable, names::BOOKKEEPING, Drive, DriveError};
use serde::{de::DeserializeOwned, Serialize};

/// What this computer knows of a document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kept<T> {
    /// The document was not opened from a file here.
    Nothing,
    /// What the app wrote.
    This(T),
    /// There is a word about it, and it cannot be read. This says why.
    Unreadable(String),
}

/// Reads what was kept about the document `key`.
#[must_use]
pub fn read<T: DeserializeOwned>(drive: &dyn Drive, key: &str) -> Kept<T> {
    let Some(path) = place(drive, key) else {
        return Kept::Nothing;
    };
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Kept::Nothing,
        Err(e) => return Kept::Unreadable(format!("{}: {e}", path.display())),
    };
    match serde_json::from_slice(&bytes) {
        Ok(what) => Kept::This(what),
        Err(e) => Kept::Unreadable(format!("{}: {e}", path.display())),
    }
}

/// Keeps `what` about the document `key`.
///
/// # Errors
/// The data folder is not on this computer, or the file cannot be written. What was kept before stays then.
pub fn write<T: Serialize>(drive: &dyn Drive, key: &str, what: &T) -> Result<(), DriveError> {
    let path = place(drive, key).ok_or_else(|| DriveError::Unsupported(format!("{key}: the data folder is not on this computer")))?;
    let bytes = serde_json::to_vec_pretty(what).map_err(|e| DriveError::Protocol(format!("{key}: {e}")))?;
    durable::replace(&path, &bytes, durable::Mode::Private).map_err(|e| DriveError::Io(format!("{}: {e}", path.display())))
}

/// The file about the document `key`. The drive checks the key; a drive that is not a folder of this computer has no place.
fn place(drive: &dyn Drive, key: &str) -> Option<PathBuf> {
    let document = drive.local_path(key)?;
    let root = document.ancestors().nth(key.split('/').count())?;
    let below = |folder: &Path| key.split('/').fold(folder.to_path_buf(), |path, name| path.join(name));
    (below(root) == document).then(|| below(&root.join(BOOKKEEPING).join("opened-from")))
}

#[cfg(test)]
#[path = "opened_from_test.rs"]
mod opened_from_test;
