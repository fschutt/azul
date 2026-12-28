//! The keys that a space had before its newest one.
//!
//! They lie in one file, `o/<epoch>-<key>.box`, sealed under the newest key. A drive can lose this file, and in a synced folder it can arrive later than
//! the entry that names the newest key. The files of the space are read without it, because their keys are sealed anew at each change. The lines of a log
//! are not: each stays under the key of its day.
//!
//! The first key has one more use. The folder of a log or a document is named by it, so that the drive does not learn the name. Example: the log "web"
//! lies in `l/3f…/`, a keyed hash of "web" under key 1. So the entry of a key change carries the first key along ([`crate::chain::FirstKey`]), and a
//! space whose file is lost still finds its logs and documents.

use azul_storage::crypto::DriveKey;

/// Which of the older keys this device has found.
#[derive(Clone)]
pub(crate) enum Older {
    /// All of them, the newest first. The list of a space that still has its first key is empty.
    All(Vec<DriveKey>),
    /// The file `file` is missing. The first key came with the entry of the last key change.
    OnlyFirst { file: String, first: DriveKey },
    /// The file `file` is missing, and the last key change was written by a version of this library that did not note the first key.
    Gone { file: String },
}

impl Older {
    /// The keys right before the newest one, the newest first, as far as they are known without a gap.
    pub(crate) fn known(&self) -> &[DriveKey] {
        match self {
            Older::All(keys) => keys,
            Older::OnlyFirst { .. } | Older::Gone { .. } => &[],
        }
    }

    /// The file that has to come back.
    pub(crate) fn missing_file(&self) -> Option<&str> {
        match self {
            Older::All(_) => None,
            Older::OnlyFirst { file, .. } | Older::Gone { file } => Some(file),
        }
    }

    /// The key that was the newest one `back` changes ago, counted from 1; `first` says that this was the first key of the space.
    pub(crate) fn key(&self, back: usize, first: bool) -> Option<&DriveKey> {
        match self {
            Older::All(keys) => keys.get(back.checked_sub(1)?),
            Older::OnlyFirst { first: key, .. } => first.then_some(key),
            Older::Gone { .. } => None,
        }
    }
}
