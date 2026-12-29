//! The exit codes of `azdrive` and the failure a command ends with.
//!
//! The codes follow `sysexits.h` where one fits, and keep the meaning the mail sides gave 0, 1, 2,
//! 64 and 75. Every failure has a stable `code` (a short word for scripts and for the Workspace
//! app, which owns the words in other languages) and a plain English sentence.

use azlin_drop::DropError;
use azul_storage::{
    verbs::{OpsError, OpsErrorKind},
    DriveError,
};
use serde_json::{json, Value};

use crate::upload::{classify, Kind};

/// Done.
pub const OK: i32 = 0;
/// Failed while running.
pub const FAILED: i32 = 1;
/// A local file is missing or refused. Nothing changed.
pub const REFUSED: i32 = 2;
/// The backup is stored, or restored, and something in the folder could not be read when it was made. Or the disk of the restore took no links.
pub const INCOMPLETE: i32 = 3;
/// A dump or restore tool exited with an error. Nothing was uploaded.
pub const TOOL_FAILED: i32 = 10;
/// The drive is full, or the object is too large for it.
pub const STORAGE_FULL: i32 = 11;
/// The object is there already and the command was told to create only.
pub const EXISTS: i32 = 12;
/// Wrong arguments.
pub const USAGE: i32 = 64;
/// A checksum or an authentication tag did not match, or the stream is cut.
pub const INTEGRITY: i32 = 65;
/// The remote object is not there.
pub const NOT_FOUND: i32 = 66;
/// The target exists and no overwrite was confirmed, or something in the way is left as it is.
pub const CANNOT_CREATE: i32 = 73;
/// A read or write error on this computer.
pub const IO: i32 = 74;
/// The storage did not answer. Try later.
pub const TRY_LATER: i32 = 75;
/// The credential was refused or has expired, or root is needed.
pub const DENIED: i32 = 77;
/// No login, a bad link or key file, or a file that is too open.
pub const CONFIG: i32 = 78;

/// The table of the reference: the code, its name and what it means.
pub static TABLE: [(i32, &str, &str); 15] = [
    (OK, "ok", "done"),
    (FAILED, "failed", "failed while running"),
    (REFUSED, "refused", "a local file is missing or refused, and the command leaves everything as it is"),
    (INCOMPLETE, "incomplete", "the folder backup is stored, or restored, and some files of the folder were unreadable when it was made, or its links are missing because the disk of the restore takes files and folders only: their names are printed"),
    (TOOL_FAILED, "tool-failed", "a dump or restore tool exited with an error, and the upload is dropped"),
    (STORAGE_FULL, "storage-full", "the drive is full or the object is too large"),
    (EXISTS, "exists", "the object is there already and the command was told to create only"),
    (USAGE, "usage", "wrong arguments"),
    (INTEGRITY, "integrity", "a checksum or an authentication tag differs, or the stream is cut"),
    (NOT_FOUND, "not-found", "the remote object is missing"),
    (CANNOT_CREATE, "cannot-create", "the target exists and an overwrite waits for its confirmation, or a file in the way is left as it is"),
    (IO, "io", "a read or write error on this computer"),
    (TRY_LATER, "try-later", "the storage is silent; try again later"),
    (DENIED, "denied", "the credential was refused or has expired, or root is needed"),
    (CONFIG, "config", "the login is missing, a link or key file is bad, or a file is too open"),
];

/// The code of a failure whose sentence was printed already (a saved job ran a command that
/// said what went wrong). The exit status still counts.
pub static REPORTED: &str = "reported";

/// How a command ends when it does not work.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    /// The exit code.
    pub exit: i32,
    /// A stable word: `storage-down`, `no-recipient`, `file-too-open`, ...
    pub code: String,
    /// A plain sentence.
    pub message: String,
}

impl Failure {
    #[must_use]
    pub fn new(exit: i32, code: &str, message: impl Into<String>) -> Failure {
        Failure {
            exit,
            code: code.to_string(),
            message: message.into(),
        }
    }

    /// Wrong arguments (64).
    #[must_use]
    pub fn usage(message: impl Into<String>) -> Failure {
        Failure::new(USAGE, "usage", message)
    }

    /// A bad or missing login, key or file (78).
    #[must_use]
    pub fn config(code: &str, message: impl Into<String>) -> Failure {
        Failure::new(CONFIG, code, message)
    }

    /// A read or write error on this computer (74).
    #[must_use]
    pub fn io(what: &str, error: &std::io::Error) -> Failure {
        Failure::new(IO, "io", format!("{what}: {error}"))
    }

    /// The failure as the JSON object `--json` prints.
    #[must_use]
    pub fn to_json(&self) -> Value {
        json!({ "ok": false, "code": self.code, "exit": self.exit, "message": self.message })
    }
}

/// The sentence for a code the drive layer gave.
fn sentence_of(code: &str) -> &'static str {
    match code {
        "storage-down" => "the storage did not answer. Try again later",
        "storage-denied" => "the storage refused the credential. Check the login with azdrive whoami",
        "credentials-expired" => {
            "the credential has expired. Renew the credentials file the link names"
        }
        "clock-skew" => "the clock of this computer is not right. Set the time and try again",
        "storage-readonly" => "the drive is read-only now",
        "storage-full" => "the drive is full",
        "file-too-large" => "the drive does not take an object this large",
        "link-bad:bucket" => "the drive does not know this bucket. Check the link file",
        "link-bad:config" => "the link file does not make a working drive. Check the link file",
        _ => "the storage refused the request",
    }
}

/// A drive error as a failure of the command `what` (for example `put`).
#[must_use]
pub fn from_drive(error: &DriveError, what: &str) -> Failure {
    match error {
        DriveError::NotFound { key } => {
            return Failure::new(NOT_FOUND, "not-found", format!("{what}: {key} is not on the drive"));
        }
        DriveError::Conflict { key } => {
            return Failure::new(EXISTS, "exists", format!("{what}: {key} is there already"));
        }
        DriveError::Cancelled => {
            return Failure::new(FAILED, "cancelled", format!("{what}: stopped"));
        }
        DriveError::Corrupt { key, reason } => {
            return Failure::new(INTEGRITY, "integrity", format!("{what}: {key} is damaged: {reason}"));
        }
        DriveError::Io(message) => {
            return Failure::new(IO, "io", format!("{what}: {message}"));
        }
        DriveError::InvalidKey { key, reason } => {
            return Failure::new(USAGE, "bad-name", format!("{what}: \"{key}\" is not a valid name: {reason}"));
        }
        DriveError::InvalidRange { key } => {
            return Failure::new(INTEGRITY, "integrity", format!("{what}: {key} is shorter than expected"));
        }
        DriveError::Denied { .. }
        | DriveError::Locked { .. }
        | DriveError::KeyRefused { .. }
        | DriveError::Service(_)
        | DriveError::Transport(_)
        | DriveError::NotArrived { .. }
        | DriveError::Protocol(_)
        | DriveError::Unsupported(_)
        | DriveError::InvalidConfig(_) => {}
    }
    let found = classify(error);
    let exit = match (found.kind, found.code.as_str()) {
        (_, code) if code.starts_with("link-bad:") => CONFIG,
        (Kind::Down, _) => TRY_LATER,
        (Kind::Denied, _) => DENIED,
        (Kind::Full, _) => STORAGE_FULL,
        (Kind::File, "file-too-large") => STORAGE_FULL,
        (Kind::File, "spool-read") => IO,
        (Kind::File, _) => FAILED,
    };
    let code = if found.code == "spool-read" {
        "io".to_string()
    } else {
        found.code.clone()
    };
    Failure {
        exit,
        message: format!("{what}: {} (code {code})", sentence_of(&found.code)),
        code,
    }
}

/// A sealing error as a failure of the command `what`.
#[must_use]
pub fn from_drop(error: &DropError, what: &str) -> Failure {
    let code = error.code();
    match error {
        DropError::WrongKey => Failure::new(
            CONFIG,
            "wrong-key",
            format!("{what}: the secret key does not open this object. It is sealed to another key"),
        ),
        DropError::Entropy => Failure::new(
            FAILED,
            "entropy",
            format!("{what}: the random source of this computer did not answer"),
        ),
        DropError::UnknownSuite(_) | DropError::Refused(_) => Failure::new(
            INTEGRITY,
            &code,
            format!("{what}: this object uses a sealing suite this version does not open (code {code})"),
        ),
        DropError::BadPublicKey | DropError::BadSecretKey | DropError::NonContributory => Failure::new(
            CONFIG,
            &code,
            format!("{what}: the key is not usable (code {code})"),
        ),
        DropError::Truncated => Failure::new(
            INTEGRITY,
            "truncated",
            format!("{what}: the sealed stream ends too early. It is cut or incomplete"),
        ),
        _ => Failure::new(
            INTEGRITY,
            &code,
            format!("{what}: the sealed data did not check out (code {code})"),
        ),
    }
}

/// A verb's error as a failure of the command `what`. The message of the verb is kept; the code
/// and the exit status come from its kind.
#[must_use]
pub fn from_ops(error: &OpsError, what: &str) -> Failure {
    let (exit, code) = match error.kind {
        OpsErrorKind::Usage => (USAGE, "usage"),
        OpsErrorKind::TryLater => (TRY_LATER, "storage-down"),
        OpsErrorKind::Denied => (DENIED, "denied"),
        OpsErrorKind::NotFound => (NOT_FOUND, "not-found"),
        OpsErrorKind::Conflict => (EXISTS, "exists"),
        OpsErrorKind::StorageFull => (STORAGE_FULL, "storage-full"),
        OpsErrorKind::Limit => (STORAGE_FULL, "limit"),
        OpsErrorKind::Unsupported => (FAILED, "unsupported"),
        OpsErrorKind::Io => (IO, "io"),
        OpsErrorKind::Cancelled => (FAILED, "cancelled"),
        OpsErrorKind::Integrity => (INTEGRITY, "integrity"),
        OpsErrorKind::Other => (FAILED, "failed"),
    };
    let own = format!("{what}:");
    let message = if error.message.starts_with(&own) {
        error.message.clone()
    } else {
        format!("{what}: {}", error.message)
    };
    Failure::new(exit, code, message)
}
