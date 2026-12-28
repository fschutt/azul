//! The keys that a space had before its newest one.
//!
//! They lie in one file, `o/<epoch>-<key>.box`, sealed under the newest key. A drive can lose this file, and it can arrive later than the entry that
//! names the newest key. A program cannot tell the two apart: the file is missing now, and may be there at the next look.
//!
//! The files of the space are read without it, because their keys are sealed anew at each key change. Two things need the older keys. Each line of a log
//! stays under the key of its day. And the folder of a log or a document is named by the first key, so that the drive does not learn the name: the
//! document "plan" lies in `d/3f…/`, a keyed hash of "plan". Whoever took the newest key for the first one would look into another folder. There "plan" is
//! empty, and what is typed goes into a second "plan".

use azul_storage::{crypto::DriveKey, DriveError};

use crate::util::corrupt;

/// Which of the older keys this device has found.
#[derive(Clone)]
pub(crate) enum Older {
    /// All of them, the newest first. The list of a space that still has its first key is empty.
    All(Vec<DriveKey>),
    /// The file `file` with these keys is missing.
    NotArrived { file: String },
}

impl Older {
    /// The keys that this device has found, the newest first.
    pub(crate) fn known(&self) -> &[DriveKey] {
        match self {
            Older::All(keys) => keys,
            Older::NotArrived { .. } => &[],
        }
    }

    /// The file that has to come.
    pub(crate) fn missing_file(&self) -> Option<&str> {
        match self {
            Older::All(_) => None,
            Older::NotArrived { file } => Some(file),
        }
    }
}

/// What a caller hears who needs a key from `file`. It is no refusal: the same call can work a moment later.
pub(crate) fn not_arrived(file: &str) -> DriveError {
    corrupt(file, "the older keys of this space have not arrived yet: they are in this file, and its logs and documents are found with the first of them")
}
