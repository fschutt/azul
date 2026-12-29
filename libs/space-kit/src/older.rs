//! The keys that a space had before its newest one.
//!
//! They lie in one file, `o/<epoch>-<key>.box`, sealed under the newest key. A drive can lose this file, and it can arrive later than the entry that
//! names the newest key. A program cannot tell the two apart: the file is missing now, and may be there at the next look.
//!
//! The files of the space are read without it, because their keys are sealed anew at each key change. Two things need the older keys. Each line of a log
//! stays under the key of its day. And the folder of a log or a document is named by a key that is derived from the first one ([`crate::names`]). Whoever
//! took the newest key for the first one would look into another folder. There the document "plan" is empty, and what is typed goes into a second "plan".

use azul_storage::{crypto::DriveKey, DriveError};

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

    /// The key of `epoch`, in a space whose newest epoch and key are `newest` and `key`.
    pub(crate) fn key_of<'a>(&'a self, (newest, key): (u32, &'a DriveKey), epoch: u32) -> KeyOf<'a> {
        if epoch == 0 {
            return KeyOf::Unknown;
        }
        match (newest.checked_sub(epoch), self) {
            (None, Older::All(_) | Older::NotArrived { .. }) => KeyOf::Unknown,
            (Some(0), Older::All(_) | Older::NotArrived { .. }) => KeyOf::Is(key),
            (Some(back), Older::All(keys)) => keys.get(back as usize - 1).map_or(KeyOf::Unknown, KeyOf::Is),
            (Some(_), Older::NotArrived { file }) => KeyOf::NotArrived { file },
        }
    }
}

/// The key of one epoch, for something that was sealed then.
pub(crate) enum KeyOf<'a> {
    Is(&'a DriveKey),
    /// It is in the file `file`, which is still on its way.
    NotArrived { file: &'a str },
    /// The space has no key with this number, or none yet.
    Unknown,
}

/// What a caller hears who needs a key from `file`. The same call works when the file is there.
pub(crate) fn not_arrived(file: &str) -> DriveError {
    DriveError::NotArrived { key: file.to_string(), what: "the older keys of this space" }
}
