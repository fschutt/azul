//! What a project lies on: the drive of its group, and a folder of this computer.
//!
//! Both are traits, so that the simulated test can put a drive that fails, a disk that is full and a computer that was copied in their place.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Why something was not done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trouble {
    /// The drive was not reached, or its answer did not arrive. What was sent may have been done.
    NotReached(String),
    /// This account cannot do that on the drive.
    NoRight(String),
    /// The drive is full.
    DriveFull(String),
    /// A line of the log cannot be read yet, and what stands behind it depends on it. The next look tries again.
    NotYet(String),
    /// The drive says something else.
    Drive(String),
    /// The folder of this computer.
    Shelf(ShelfTrouble),
}

/// Why a file of this computer was not read or written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShelfTrouble {
    /// The disk is full.
    Full,
    /// The system does not allow it.
    NoRight,
    /// Something else.
    Other(String),
}

impl fmt::Display for ShelfTrouble {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ShelfTrouble::Full => f.write_str("the disk of this computer is full"),
            ShelfTrouble::NoRight => f.write_str("the system does not allow writing to the folder of AzTasks"),
            ShelfTrouble::Other(why) => write!(f, "a file of this computer: {why}"),
        }
    }
}

impl fmt::Display for Trouble {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Trouble::NotReached(why) => write!(f, "the drive was not reached: {why}"),
            Trouble::NoRight(why) => write!(f, "this account cannot do that on the drive: {why}"),
            Trouble::DriveFull(why) => write!(f, "the drive is full: {why}"),
            Trouble::NotYet(why) => write!(f, "a line of the project cannot be read yet: {why}"),
            Trouble::Drive(why) => write!(f, "the drive: {why}"),
            Trouble::Shelf(why) => why.fmt(f),
        }
    }
}

impl std::error::Error for ShelfTrouble {}
impl std::error::Error for Trouble {}

impl From<ShelfTrouble> for Trouble {
    fn from(why: ShelfTrouble) -> Trouble {
        Trouble::Shelf(why)
    }
}

/// The version of a file on the drive, as the drive names it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Etag(pub String);

/// When a file is written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum When {
    /// Only if there is none.
    New,
    /// Only if it is still this version.
    Still(Etag),
}

/// How the writing of a file ended.
#[must_use]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Put {
    /// It is there, as this version.
    Done(Etag),
    /// Nothing was written: somebody else was first.
    Theirs,
}

/// How the writing of a line ended.
#[must_use]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Noted {
    /// It is in the log.
    Done,
    /// It may be in the log, now or in a moment: the drive did not say.
    Unsure(Trouble),
    /// Nothing was written: somebody else was first.
    Theirs,
    /// Nothing was written.
    Not(Trouble),
}

/// A line of a log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    /// Its number. The numbers go up and can leave some out.
    pub number: u64,
    /// The text.
    pub text: String,
    /// The mark of its place: another log has another one there.
    pub mark: String,
}

/// Some lines of a log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    /// The lines, in order.
    pub lines: Vec<Line>,
    /// Where to go on. `None`: that was the end.
    pub next: Option<u64>,
}

/// What this account can do on the drive of the group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Right {
    /// Look at everything.
    Read,
    /// Change it too.
    Write,
}

/// The drive of a group.
pub trait Ground: Send + Sync {
    /// What this account can do.
    fn right(&self) -> Right;

    /// The files whose names begin with `below`, with their versions.
    ///
    /// # Errors
    ///
    /// The list could not be read to its end.
    fn list(&self, below: &str) -> Result<Vec<(String, Etag)>, Trouble>;

    /// A file and its version. `None`: there is none.
    ///
    /// # Errors
    ///
    /// The drive did not say.
    fn read(&self, name: &str) -> Result<Option<(Vec<u8>, Etag)>, Trouble>;

    /// Writes a file.
    ///
    /// # Errors
    ///
    /// The file may have been written or not.
    fn write(&self, name: &str, bytes: &[u8], when: &When) -> Result<Put, Trouble>;

    /// Adds a line to a log.
    fn note(&self, log: &str, text: &str) -> Noted;

    /// The lines of a log from the number `from` on.
    ///
    /// # Errors
    ///
    /// The drive did not say.
    fn lines(&self, log: &str, from: u64) -> Result<Page, Trouble>;
}

/// How well a file has to be kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Care {
    /// Nobody else has what is in it: when the call answers, the file is on the disk, and after a power cut there is the old one or the new one.
    OnlyCopy,
    /// The drive has it too. A power cut may cost it.
    OnTheDrive,
}

/// What is in a file that must not come back from the past.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Own {
    /// There is no file.
    Nothing,
    /// The one that was written here last.
    Ours(Vec<u8>),
    /// One that came from somewhere else, or from an earlier time.
    Foreign(Vec<u8>),
}

/// What is to be in a file, from what is in it.
pub type Changing<'a> = dyn FnMut(Option<Vec<u8>>) -> Result<(Vec<u8>, Care), ShelfTrouble> + 'a;
/// The same for a file that must not come back from the past. It is kept as [`Care::OnlyCopy`].
pub type ChangingOwn<'a> = dyn FnMut(Own) -> Result<Vec<u8>, ShelfTrouble> + 'a;

/// The folder of this computer that keeps a copy of the projects.
pub trait Shelf: Send + Sync {
    /// A file. `None`: there is none.
    ///
    /// # Errors
    ///
    /// It is there and cannot be read.
    fn load(&self, name: &str) -> Result<Option<Vec<u8>>, ShelfTrouble>;

    /// Changes a file as a whole: `change` gets what is in it (`None`: there is no file) and answers what is to be in it. No other process
    /// changes the file in between.
    ///
    /// # Errors
    ///
    /// The old file is still there, or `change` said so.
    fn change(&self, name: &str, change: &mut Changing<'_>) -> Result<(), ShelfTrouble>;

    /// As [`Shelf::change`], for a file that must not come back from the past: `change` is told when the file is not the one that was written
    /// here last, because the folder was copied or restored from a backup.
    ///
    /// # Errors
    ///
    /// As [`Shelf::change`].
    fn change_own(&self, name: &str, change: &mut ChangingOwn<'_>) -> Result<(), ShelfTrouble>;

    /// Takes a file away, if `can_go` says so of what is in it. No other process changes it in between.
    ///
    /// # Errors
    ///
    /// It is still there.
    fn forget(&self, name: &str, can_go: &mut dyn FnMut(&[u8]) -> bool) -> Result<(), ShelfTrouble>;

    /// The names of the files that begin with `below`.
    ///
    /// # Errors
    ///
    /// The folder cannot be read.
    fn names(&self, below: &str) -> Result<Vec<String>, ShelfTrouble>;
}
