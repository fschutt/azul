//! Why an update is refused. Each reason has a name ([`Why::key`]) that azlin-appkit's catalogs turn into a sentence; the detail is
//! for a log and is never the whole of what a person reads.

use std::fmt;

/// The reasons. One sentence each: `kit-update-refused-<key>` in libs/appkit/resources/{en,de}.ftl.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Why {
    /// The build holds no root key.
    NoKey,
    /// What the source sent is no list, or a line of it is not in form.
    Unreadable,
    /// The list is written in a form this version does not know yet.
    Newer,
    /// No signature of a key that this build believes.
    Unsigned,
    /// A key that was replaced.
    RetiredKey,
    /// The statement about the key, or the list, has run out.
    RanOut,
    /// Dated in the future: this computer's clock is wrong, or theirs.
    Clock,
    /// Older than what this computer has seen.
    Older,
    /// The list of another channel.
    WrongChannel,
    /// The app has no release for this system.
    NoBuild,
    /// The file is not the one the list names.
    Damaged,
    /// The package holds something that no package of ours holds.
    BadPackage,
    /// The source cannot be reached.
    Offline,
    /// The record of earlier updates cannot be read or written.
    Record,
    /// Another update of this app runs.
    Busy,
    /// A file of the installed version is in use.
    InUse,
    /// The install folder cannot be written to.
    NotWritable,
    /// The disk is full.
    DiskFull,
    /// The kept version is not the one that was installed.
    Changed,
    /// There is no version to go back to.
    NoPrevious,
}

impl Why {
    /// Every reason, for the test that each has its sentences.
    pub const ALL: [Why; 20] = [
        Why::NoKey,
        Why::Unreadable,
        Why::Newer,
        Why::Unsigned,
        Why::RetiredKey,
        Why::RanOut,
        Why::Clock,
        Why::Older,
        Why::WrongChannel,
        Why::NoBuild,
        Why::Damaged,
        Why::BadPackage,
        Why::Offline,
        Why::Record,
        Why::Busy,
        Why::InUse,
        Why::NotWritable,
        Why::DiskFull,
        Why::Changed,
        Why::NoPrevious,
    ];

    /// The last part of the message key.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Why::NoKey => "no-key",
            Why::Unreadable => "unreadable",
            Why::Newer => "newer",
            Why::Unsigned => "unsigned",
            Why::RetiredKey => "retired-key",
            Why::RanOut => "ran-out",
            Why::Clock => "clock",
            Why::Older => "older",
            Why::WrongChannel => "wrong-channel",
            Why::NoBuild => "no-build",
            Why::Damaged => "damaged",
            Why::BadPackage => "bad-package",
            Why::Offline => "offline",
            Why::Record => "record",
            Why::Busy => "busy",
            Why::InUse => "in-use",
            Why::NotWritable => "not-writable",
            Why::DiskFull => "disk-full",
            Why::Changed => "changed",
            Why::NoPrevious => "no-previous",
        }
    }
}

/// A refusal: the reason, and what exactly was wrong for the log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub why: Why,
    pub detail: String,
}

impl Refusal {
    #[must_use]
    pub fn new(why: Why, detail: impl Into<String>) -> Refusal {
        Refusal {
            why,
            detail: detail.into(),
        }
    }

    /// The refusal of a step that failed on the disk: a full disk, a folder that is not the user's and a file in use each have a
    /// reason of their own, every other error is `otherwise`.
    #[must_use]
    pub fn disk(what: &std::path::Path, e: &std::io::Error, otherwise: Why) -> Refusal {
        use std::io::ErrorKind;
        let why = match e.kind() {
            ErrorKind::StorageFull | ErrorKind::QuotaExceeded => Why::DiskFull,
            ErrorKind::ExecutableFileBusy | ErrorKind::ResourceBusy => Why::InUse,
            // ERROR_SHARING_VIOLATION, ERROR_LOCK_VIOLATION: another program has the file open
            _ if cfg!(windows) && matches!(e.raw_os_error(), Some(32 | 33)) => Why::InUse,
            ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => Why::NotWritable,
            _ => otherwise,
        };
        Refusal::new(why, format!("{}: {e}", what.display()))
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.why.key(), self.detail)
    }
}

impl std::error::Error for Refusal {}

/// `Err(Refusal)` in one word.
pub(crate) fn refuse<T>(why: Why, detail: impl Into<String>) -> Result<T, Refusal> {
    Err(Refusal::new(why, detail))
}
