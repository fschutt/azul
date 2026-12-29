//! The verbs of a drive: put, get, list, remove and head, one function each.
//!
//! The command line `azdrive` and the Sync SDK call these functions and nothing else for the
//! storage verbs. Each one blocks, takes a [`Drive`] and plain arguments, and returns an owned
//! report that serialises to JSON. A verb never prints, never exits and keeps no state of its
//! own. A call that can run long takes a [`Control`]: a stop flag and a progress callback.
//!
//! The errors are [`OpsError`]: a stable kind (`as_str` is the word a script reads), a message
//! that says what to do, and the service's status, code and retry hint when there is one.
//!
//! Sizes that come from outside are capped, and the cap is named in the error: a listing stops at
//! `max_entries`, a read into memory at [`GET_BYTES_MAX`], a key at [`KEY_BYTES_MAX`].
//!
//! The sealed streams, the retention plan and the verify verb live in the files next to these
//! (`stream`, `retention`, `verify`). They use the same error and control types.

use std::{
    fmt,
    io,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Mutex, PoisonError,
    },
};

use serde::Serialize;

use crate::{
    ctl::{Ctl, Stopped},
    DriveError, ObjectInfo,
};

pub mod get;
pub mod head;
pub mod list;
pub mod put;
pub mod remove;
pub mod retention;
#[cfg(feature = "sealed-stream")]
pub mod stream;
#[cfg(feature = "sealed-stream")]
pub mod verify;

pub use get::{get_bytes, get_file, GetOptions, GetReport};
pub use head::head;
pub use list::{list, Listing};
pub use put::{put_bytes, put_file, PutOptions, PutReport};
pub use remove::{remove, Failure, RemoveReport};

/// The longest key a verb accepts, in bytes: S3's own limit.
pub const KEY_BYTES_MAX: usize = 1024;

/// The most a read into memory takes: 256 MiB. A bigger object is read with [`get_file`].
pub const GET_BYTES_MAX: u64 = 256 << 20;

/// The size of one piece of a download to a file.
pub(crate) const PIECE: u64 = 8 << 20;

/// What went wrong, as a kind a program can branch on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OpsErrorKind {
    /// The call was wrong: a bad key, a folder where a file was meant, a missing argument.
    Usage,
    /// The service or the network failed for now. Try again later.
    TryLater,
    /// The login or the drive's key does not allow this.
    Denied,
    /// The object, the folder or the local file does not exist.
    NotFound,
    /// Someone else changed it, or it exists and the call said not to replace it.
    Conflict,
    /// The drive or the disk has no room left.
    StorageFull,
    /// This drive does not do that.
    Unsupported,
    /// The disk failed.
    Io,
    /// The call was told to stop.
    Cancelled,
    /// What came back is not what was stored.
    Integrity,
    /// A size or a count is over its cap.
    Limit,
    /// None of the above.
    Other,
}

impl OpsErrorKind {
    /// Every kind, in the order of the table above.
    pub const ALL: [OpsErrorKind; 12] = [
        OpsErrorKind::Usage,
        OpsErrorKind::TryLater,
        OpsErrorKind::Denied,
        OpsErrorKind::NotFound,
        OpsErrorKind::Conflict,
        OpsErrorKind::StorageFull,
        OpsErrorKind::Unsupported,
        OpsErrorKind::Io,
        OpsErrorKind::Cancelled,
        OpsErrorKind::Integrity,
        OpsErrorKind::Limit,
        OpsErrorKind::Other,
    ];

    /// The stable word: `usage`, `try_later`, `denied`, `not_found`, `conflict`, `storage_full`,
    /// `unsupported`, `io`, `cancelled`, `integrity`, `limit`, `other`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            OpsErrorKind::Usage => "usage",
            OpsErrorKind::TryLater => "try_later",
            OpsErrorKind::Denied => "denied",
            OpsErrorKind::NotFound => "not_found",
            OpsErrorKind::Conflict => "conflict",
            OpsErrorKind::StorageFull => "storage_full",
            OpsErrorKind::Unsupported => "unsupported",
            OpsErrorKind::Io => "io",
            OpsErrorKind::Cancelled => "cancelled",
            OpsErrorKind::Integrity => "integrity",
            OpsErrorKind::Limit => "limit",
            OpsErrorKind::Other => "other",
        }
    }
}

/// The error of every verb.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct OpsError {
    /// What a program branches on.
    pub kind: OpsErrorKind,
    /// A sentence for a person.
    pub message: String,
    /// The HTTP status of the service's answer, when there was one.
    pub status: Option<u16>,
    /// The service's error code, when there was one.
    pub code: Option<String>,
    /// Seconds the service asked to wait before the next try, when it did.
    pub retry_after: Option<u64>,
}

impl OpsError {
    /// An error of `kind` with `message` and nothing from a service.
    #[must_use]
    pub fn new(kind: OpsErrorKind, message: impl Into<String>) -> OpsError {
        OpsError {
            kind,
            message: message.into(),
            status: None,
            code: None,
            retry_after: None,
        }
    }

    /// A wrong call.
    #[must_use]
    pub fn usage(message: impl Into<String>) -> OpsError {
        OpsError::new(OpsErrorKind::Usage, message)
    }

    /// A size or a count over its cap. The message names the cap.
    #[must_use]
    pub fn limit(message: impl Into<String>) -> OpsError {
        OpsError::new(OpsErrorKind::Limit, message)
    }
}

impl fmt::Display for OpsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for OpsError {}

impl From<DriveError> for OpsError {
    fn from(error: DriveError) -> OpsError {
        let message = error.to_string();
        let (kind, status, code, retry_after) = match &error {
            DriveError::InvalidKey { .. }
            | DriveError::InvalidRange { .. }
            | DriveError::InvalidConfig(_) => (OpsErrorKind::Usage, None, None, None),
            DriveError::NotFound { .. } => (OpsErrorKind::NotFound, None, None, None),
            DriveError::Denied { .. } | DriveError::Locked { .. } | DriveError::KeyRefused { .. } => {
                (OpsErrorKind::Denied, None, None, None)
            }
            DriveError::Service(service) => {
                let kind = match service.status {
                    401 | 403 => OpsErrorKind::Denied,
                    404 => OpsErrorKind::NotFound,
                    409 | 412 => OpsErrorKind::Conflict,
                    507 => OpsErrorKind::StorageFull,
                    400 | 416 => OpsErrorKind::Usage,
                    408 | 425 | 429 | 500..=599 => OpsErrorKind::TryLater,
                    _ => OpsErrorKind::Other,
                };
                let kind = if matches!(service.code.as_str(), "QuotaExceeded" | "StorageFull") {
                    OpsErrorKind::StorageFull
                } else {
                    kind
                };
                (kind, Some(service.status), Some(service.code.clone()), service.retry_after)
            }
            DriveError::Transport(_) | DriveError::NotArrived { .. } => {
                (OpsErrorKind::TryLater, None, None, None)
            }
            DriveError::Io(_) => (OpsErrorKind::Io, None, None, None),
            DriveError::Protocol(_) => (OpsErrorKind::Other, None, None, None),
            DriveError::Unsupported(_) => (OpsErrorKind::Unsupported, None, None, None),
            DriveError::Conflict { .. } => (OpsErrorKind::Conflict, None, None, None),
            DriveError::Corrupt { .. } => (OpsErrorKind::Integrity, None, None, None),
            DriveError::Cancelled => (OpsErrorKind::Cancelled, None, None, None),
        };
        OpsError { kind, message, status, code, retry_after }
    }
}

impl From<io::Error> for OpsError {
    fn from(error: io::Error) -> OpsError {
        let kind = if Stopped::is(&error) {
            OpsErrorKind::Cancelled
        } else {
            match error.kind() {
                io::ErrorKind::NotFound => OpsErrorKind::NotFound,
                io::ErrorKind::PermissionDenied => OpsErrorKind::Denied,
                io::ErrorKind::AlreadyExists => OpsErrorKind::Conflict,
                io::ErrorKind::StorageFull => OpsErrorKind::StorageFull,
                io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted => {
                    OpsErrorKind::TryLater
                }
                io::ErrorKind::InvalidInput | io::ErrorKind::InvalidData => OpsErrorKind::Usage,
                _ => OpsErrorKind::Io,
            }
        };
        OpsError::new(kind, error.to_string())
    }
}

/// The callback of [`Control::on_progress`]: `(done, total)`.
type ProgressCallback<'a> = Box<dyn FnMut(u64, Option<u64>) + Send + 'a>;

/// A stop flag, a progress callback and the total the progress is of. Nothing in it is required:
/// [`Control::none`] never stops a verb and reports nothing.
pub struct Control<'a> {
    cancel: Option<&'a AtomicBool>,
    progress: Option<Mutex<ProgressCallback<'a>>>,
    total: AtomicU64,
}

impl<'a> Control<'a> {
    /// No stop flag, no progress.
    #[must_use]
    pub fn none() -> Control<'a> {
        Control { cancel: None, progress: None, total: AtomicU64::new(0) }
    }

    /// A verb stops at its next step when `flag` is set.
    #[must_use]
    pub fn with_cancel(mut self, flag: &'a AtomicBool) -> Control<'a> {
        self.cancel = Some(flag);
        self
    }

    /// `callback(done, total)` is called as bytes move. `total` is `None` while it is unknown.
    /// The callback runs on the thread that moves the bytes and must be quick.
    #[must_use]
    pub fn on_progress(mut self, callback: impl FnMut(u64, Option<u64>) + Send + 'a) -> Control<'a> {
        self.progress = Some(Mutex::new(Box::new(callback)));
        self
    }

    /// Says how many bytes the call will move. A verb calls it when it knows.
    pub fn set_total(&self, total: u64) {
        self.total.store(total, Ordering::Relaxed);
    }

    /// The total a verb set, if it set one.
    #[must_use]
    pub fn total(&self) -> Option<u64> {
        match self.total.load(Ordering::Relaxed) {
            0 => None,
            total => Some(total),
        }
    }

    /// Whether the stop flag is set.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_some_and(|flag| flag.load(Ordering::SeqCst))
    }

    /// The error a verb returns when it found the stop flag set.
    pub(crate) fn stopped(&self) -> Result<(), OpsError> {
        if self.is_cancelled() {
            Err(OpsError::new(OpsErrorKind::Cancelled, "stopped on request"))
        } else {
            Ok(())
        }
    }
}

impl Ctl for Control<'_> {
    fn bytes(&self, done: u64) {
        if let Some(progress) = &self.progress {
            let mut callback = progress.lock().unwrap_or_else(PoisonError::into_inner);
            (callback)(done, self.total());
        }
    }

    fn cancelled(&self) -> bool {
        self.is_cancelled()
    }
}

/// One entry of a listing, or the answer of a head.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Entry {
    /// The full path, `mail/inbox/0001.eml`. A folder ends with `/`.
    pub path: String,
    /// Bytes. 0 for a folder.
    pub size: u64,
    /// Last change, seconds since 1970, when the drive knows.
    pub modified: Option<u64>,
    /// The drive's version tag of the object, when it has one.
    pub etag: Option<String>,
    /// Whether this is a folder.
    pub is_folder: bool,
}

impl Entry {
    pub(crate) fn of_object(info: ObjectInfo) -> Entry {
        Entry { path: info.key, size: info.size, modified: info.modified, etag: info.etag, is_folder: false }
    }

    pub(crate) fn of_folder(path: String) -> Entry {
        Entry { path, size: 0, modified: None, etag: None, is_folder: true }
    }
}

/// Checks a key a link is made for, as the verbs check theirs.
///
/// # Errors
///
/// `Usage` for a key a drive refuses, `Limit` for one over [`KEY_BYTES_MAX`].
pub fn check_key_for_link(key: &str) -> Result<(), OpsError> {
    check_key(key)
}

/// Checks a key the verbs take: its shape, and its length against [`KEY_BYTES_MAX`].
pub(crate) fn check_key(key: &str) -> Result<(), OpsError> {
    if key.len() > KEY_BYTES_MAX {
        return Err(OpsError::limit(format!(
            "the name is {} bytes long; a drive takes at most {KEY_BYTES_MAX}",
            key.len()
        )));
    }
    crate::key::check_key(key.strip_suffix('/').unwrap_or(key)).map_err(OpsError::from)
}

impl OpsError {
    /// The same error with the local path named in its message.
    #[must_use]
    pub(crate) fn with_path(mut self, path: &std::path::Path) -> OpsError {
        self.message = format!("{}: {}", path.display(), self.message);
        self
    }
}
