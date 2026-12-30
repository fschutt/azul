//! The name of a file or folder in a shared folder: one table for whoever writes a name and for whoever reads one.
//!
//! An example. Somebody shares a folder with the file `.GIT/hooks/pre-commit`. On a Mac `.GIT` is the real `.git` of the repository beside it, and
//! the next commit starts the file. So `.GIT` never becomes a [`SharedName`]. A device cannot write it into the list of files, and a device that
//! finds it there, because another program wrote it, gets a [`BadName`]: it takes all the other files, puts this one on no disk, and shows it.
//!
//! What only Windows cannot hold, such as `a:b` or `CON`, is an honest name on a Mac and stays in the list. [`SharedName::on`] says whether a disk
//! can have it.
//!
//! Two names that one disk takes for one, such as `Report` and `report`, are in no table here: the disk is asked ([`crate::Ways`]).

use std::fmt;

use crate::name::{name_problem, reads_as, NameProblem, System};

/// The folder of our own programs in a synced folder.
const OURS: &str = "azlin";

/// The repository of git.
const GIT: &str = "git";

/// A name that may stand in the list of files of a shared folder. Whoever writes to a disk takes this type and the system, and no text.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SharedName(String);

/// What a name in a list of files is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NameRead {
    Good(SharedName),
    /// The entry with this name counts all the same, and so do all other files in it. This one is put on no disk, opened by nobody, and not taken
    /// for a deleted one. The person sees it in the list and can give it another name or take it out.
    Bad(BadName),
}

/// A name that no device puts on a disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BadName {
    /// The name for a person, on one line, with a mark in the place of each sign that cannot be seen or that begins a new line.
    pub shown: String,
    pub why: WhyNever,
}

/// Why a name is never shared.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WhyNever {
    /// Its bytes are no text (UTF-8).
    NoText,
    /// A row of the table that counts on every system: empty, `.`, `..`, a slash or a backslash, a control character, longer than 255 bytes.
    Name(NameProblem),
    /// A slash: it is more than one name.
    Slash,
    /// Some disk reads it as the folder `.azlin` of our own programs.
    OurFolder,
    /// Some disk reads it as `.git`, and it is not `.git`.
    LooksLikeGit,
    /// It holds a sign that turns the direction of the text: `invoice<U+202E>fdp.exe` is shown as `invoiceexe.pdf`.
    TurnsTheText,
}

/// What a name means to the sync.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Meaning {
    /// A file or a folder like any other.
    Ordinary,
    /// Exactly `.git`. Of what lies below it only the parts are shared that start no program, never the settings and the hooks. Which ones these
    /// are the sync of repositories says.
    Repository,
}

impl SharedName {
    /// Takes a name into the list of files.
    ///
    /// # Errors
    ///
    /// The first row of the table that the name breaks. The file stays where it is, and the app says why it is not shared.
    pub fn new(name: &str) -> Result<SharedName, WhyNever> {
        if name.contains('/') {
            return Err(WhyNever::Slash);
        }
        if let Some(problem) = name_problem(name, NameProblem::refused_for_sync) {
            return Err(WhyNever::Name(problem));
        }
        if reads_as(name, OURS) {
            return Err(WhyNever::OurFolder);
        }
        if reads_as(name, GIT) && name != ".git" {
            return Err(WhyNever::LooksLikeGit);
        }
        if name.chars().any(turns_the_text) {
            return Err(WhyNever::TurnsTheText);
        }
        Ok(SharedName(name.to_string()))
    }

    /// Reads a name from a list that another device wrote. It is never repaired.
    #[must_use]
    pub fn read(bytes: &[u8]) -> NameRead {
        let read = match std::str::from_utf8(bytes) {
            Ok(name) => SharedName::new(name),
            Err(_) => Err(WhyNever::NoText),
        };
        match read {
            Ok(name) => NameRead::Good(name),
            Err(why) => NameRead::Bad(BadName {
                shown: with_marks(&String::from_utf8_lossy(bytes)),
                why,
            }),
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    #[must_use]
    pub fn meaning(&self) -> Meaning {
        if self.0 == ".git" {
            Meaning::Repository
        } else {
            Meaning::Ordinary
        }
    }

    /// The name on a disk of `system`.
    ///
    /// # Errors
    ///
    /// The reason why this system cannot hold it. The file stays in the list of the folder there, with this reason beside it.
    pub fn on(&self, system: System) -> Result<&str, NameProblem> {
        match name_problem(&self.0, |problem| problem.refused_on(system)) {
            None => Ok(&self.0),
            Some(problem) => Err(problem),
        }
    }

    /// The name for a person, on one line. A sign that cannot be seen is written as `<U+200D>`, and one that begins a new line as `<U+2028>`.
    #[must_use]
    pub fn shown(&self) -> String {
        with_marks(&self.0)
    }
}

impl fmt::Debug for SharedName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SharedName({:?})", self.shown())
    }
}

impl fmt::Display for WhyNever {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            WhyNever::NoText => "it is no text",
            WhyNever::Name(problem) => problem.reason(),
            WhyNever::Slash => "it has a slash in it",
            WhyNever::OurFolder => "it is the folder in which our programs keep their own files",
            WhyNever::LooksLikeGit => {
                "some disks take it for .git, whose settings can start programs"
            }
            WhyNever::TurnsTheText => "it has a sign that shows the letters in another order",
        })
    }
}

impl std::error::Error for WhyNever {}

/// The signs that show the text after them in another direction, and those that end this. The marks U+200E and U+200F are not among them: they
/// turn nothing, and honest names in Hebrew, Arabic and Persian have them.
fn turns_the_text(c: char) -> bool {
    matches!(u32::from(c), 0x202A..=0x202E | 0x2066..=0x2069)
}

/// A character that shows nothing, or that begins a new line: "invoice.pdf", and below it "signed by the bank".
#[must_use]
pub fn is_invisible(c: char) -> bool {
    matches!(u32::from(c),
        0x00AD | 0x034F | 0x061C | 0x115F | 0x1160 | 0x17B4 | 0x17B5 | 0x180B..=0x180F | 0x200B..=0x200F | 0x2028..=0x202E
        | 0x2060..=0x206F | 0x3164 | 0xFE00..=0xFE0F | 0xFEFF | 0xFFA0 | 0xE0000..=0xE0FFF)
}

/// The two signs of Unicode that begin a new line or a new paragraph. To `char::is_control` they are no control characters, and a list on a screen
/// shows a second row for them: `a.pdf<U+2028>Shared by Anna.txt` would look like a file with a line of ours below it.
fn begins_a_line(c: char) -> bool {
    matches!(c, '\u{2028}' | '\u{2029}')
}

/// The text with a mark for each sign that a person cannot see, or that would begin a new line.
fn with_marks(text: &str) -> String {
    text.chars()
        .fold(String::with_capacity(text.len()), |mut out, c| {
            if is_invisible(c) || begins_a_line(c) || c.is_control() {
                out.push_str(&format!("<U+{:04X}>", u32::from(c)));
            } else {
                out.push(c);
            }
            out
        })
}

#[cfg(test)]
#[path = "shared_test.rs"]
mod shared_test;
