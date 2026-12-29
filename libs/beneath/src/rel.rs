//! A path below a [`crate::Foreign`]: checked once, when it is made.
//!
//! ```
//! use azlin_beneath::{Rel, WhyNot};
//! assert_eq!(Rel::parse("reports/./june.txt").unwrap().to_string(), "reports/june.txt");
//! assert_eq!(Rel::parse("../secret").unwrap_err().why, WhyNot::Climbs);
//! assert_eq!(Rel::parse("/etc/passwd").unwrap_err().why, WhyNot::Absolute);
//! // On a Mac `.GIT` is the same folder as `.git`, and on Windows `GIT~1` can be it.
//! assert_eq!(Rel::parse("GIT~1/config").unwrap_err().why, WhyNot::Git);
//! ```

use std::{
    ffi::{OsStr, OsString},
    fmt,
};

use crate::name::{name_problem, NameProblem, System};

/// The most names in one path.
pub const MOST_NAMES: usize = 128;

/// Why a path may lead into the `.git` of a repository. The settings in it can name programs, and the next git command starts them.
///
/// A new reason is a new line here, and whoever reviews it asks: who runs git in that folder afterwards?
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WhyGit {
    /// The folder is the work folder of a job, and the repository in it belongs to the job. Only the job runs git there, behind its locks.
    RepositoryOfTheJob,
}

/// Why a text is no path below a folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WhyNot {
    /// It names no entry: empty, or only `.`.
    Empty,
    /// It begins at the top of the disk, `/etc`.
    Absolute,
    /// It leaves the folder with `..`.
    Climbs,
    /// It leads into the `.git` of a repository, in this or another spelling.
    Git,
    /// It has more than [`MOST_NAMES`] names.
    TooDeep,
    /// One name was asked for, and it holds a slash.
    NotOne,
    /// This system reads one of its names as something else.
    Name(NameProblem),
}

/// A text that is no path below a folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoRel {
    /// The text, for a message.
    pub path: String,
    pub why: WhyNot,
}

impl fmt::Display for WhyNot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            WhyNot::Empty => "it names no file or folder",
            WhyNot::Absolute => "it begins at the top of the disk and not in the folder",
            WhyNot::Climbs => "it leaves the folder (\"..\")",
            WhyNot::Git => "it leads into the .git of a repository, whose settings can name programs",
            WhyNot::TooDeep => return write!(f, "it has more than {MOST_NAMES} names"),
            WhyNot::NotOne => "it is more than one name",
            WhyNot::Name(problem) => problem.reason(),
        })
    }
}

/// One line, whatever the name holds: a line break or a colour code in it is written as `\n` or `\u{1b}`.
impl fmt::Display for NoRel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}: {}", self.path, self.why)
    }
}

impl std::error::Error for NoRel {}

/// Whether a path may lead into a `.git`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Git {
    Refused,
    Allowed,
}

/// A path below a folder: one name or more, none of them `..`, and no `.git` among them.
///
/// It is no `Path`, so it is not joined to one by accident:
///
/// ```compile_fail,E0277
/// let june = azlin_beneath::Rel::parse("june.txt").unwrap();
/// let _ = std::path::Path::new("/work/job-1").join(&june);
/// ```
///
/// ```
/// let june = azlin_beneath::Rel::parse("june.txt").unwrap();
/// let _ = std::path::Path::new("/work/job-1").join("own.txt");
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rel {
    names: Vec<OsString>,
    git: Git,
}

impl Rel {
    /// Reads a path. `.` and doubled slashes go.
    ///
    /// # Errors
    ///
    /// [`NoRel`] with the first rule that the path breaks.
    pub fn parse(path: impl AsRef<OsStr>) -> Result<Rel, NoRel> {
        read(path.as_ref(), System::here(), Git::Refused)
    }

    /// Reads a path that may lead into a `.git`, for the reason that is named.
    ///
    /// # Errors
    ///
    /// As [`Rel::parse`], without [`WhyNot::Git`].
    pub fn parse_with_git(path: impl AsRef<OsStr>, why: WhyGit) -> Result<Rel, NoRel> {
        match why {
            WhyGit::RepositoryOfTheJob => read(path.as_ref(), System::here(), Git::Allowed),
        }
    }

    /// This path and one more name, with the same answer about `.git`.
    ///
    /// # Errors
    ///
    /// As [`Rel::parse`]; a name with a slash in it is not split.
    pub fn and(&self, name: impl AsRef<OsStr>) -> Result<Rel, NoRel> {
        let more = read(name.as_ref(), System::here(), self.git)?;
        let refuse = |why| NoRel { path: format!("{self}/{}", name.as_ref().to_string_lossy()), why };
        if more.names.len() != 1 {
            return Err(refuse(WhyNot::NotOne));
        }
        if self.names.len() == MOST_NAMES {
            return Err(refuse(WhyNot::TooDeep));
        }
        let mut names = self.names.clone();
        names.extend(more.names);
        Ok(Rel { names, git: self.git })
    }

    /// The names, from the folder on.
    pub fn names(&self) -> impl ExactSizeIterator<Item = &OsStr> {
        self.names.iter().map(OsString::as_os_str)
    }

    /// The last name.
    #[must_use]
    pub fn last(&self) -> &OsStr {
        self.names.last().expect("a path has a name")
    }

    /// The names of the folders on the way to the last name.
    pub(crate) fn folders(&self) -> &[OsString] {
        &self.names[..self.names.len() - 1]
    }

    pub(crate) fn git(&self) -> Git {
        self.git
    }
}

/// For a message, and for a record that is read again with [`Rel::parse`]. A name that is no text is shown with `U+FFFD`.
impl fmt::Display for Rel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (at, name) in self.names.iter().enumerate() {
            if at > 0 {
                f.write_str("/")?;
            }
            f.write_str(&name.to_string_lossy())?;
        }
        Ok(())
    }
}

pub(crate) fn read(path: &OsStr, system: System, git: Git) -> Result<Rel, NoRel> {
    let refuse = |why| Err(NoRel { path: path.to_string_lossy().into_owned(), why });
    let mut names = Vec::new();
    for (at, part) in split(path, system).into_iter().enumerate() {
        let shown = part.to_string_lossy();
        if shown.is_empty() && at == 0 && !path.is_empty() {
            return refuse(WhyNot::Absolute);
        }
        if shown.is_empty() || shown == "." {
            continue;
        }
        if shown == ".." {
            return refuse(WhyNot::Climbs);
        }
        // a backslash and a colon are ordinary letters of a name on Linux and on a Mac
        let counts = |problem: NameProblem| match problem {
            NameProblem::Nul => true,
            NameProblem::Backslash => system == System::Windows,
            other => other.refused_on(system),
        };
        if let Some(problem) = name_problem(&shown, counts) {
            return refuse(WhyNot::Name(problem));
        }
        if git == Git::Refused && is_git(&shown) {
            return refuse(WhyNot::Git);
        }
        if names.len() == MOST_NAMES {
            return refuse(WhyNot::TooDeep);
        }
        names.push(part);
    }
    if names.is_empty() {
        return refuse(WhyNot::Empty);
    }
    Ok(Rel { names, git })
}

#[cfg(unix)]
fn split(path: &OsStr, system: System) -> Vec<OsString> {
    use std::os::unix::ffi::OsStrExt;
    let between = |byte: &u8| *byte == b'/' || (system == System::Windows && *byte == b'\\');
    path.as_bytes().split(between).map(|part| OsStr::from_bytes(part).to_os_string()).collect()
}

#[cfg(windows)]
fn split(path: &OsStr, system: System) -> Vec<OsString> {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    let wide: Vec<u16> = path.encode_wide().collect();
    let between = |unit: &u16| *unit == u16::from(b'/') || (system == System::Windows && *unit == u16::from(b'\\'));
    wide.split(between).map(OsString::from_wide).collect()
}

/// Whether some disk reads `name` as `.git`. The rules are those of git itself (`is_hfs_dotgit`, `is_ntfs_dotgit`): upper and lower case, code
/// points that a Mac does not see, a stream of Windows behind a colon, dots and spaces at the end, and the short name `GIT~1`.
///
/// A disk can know one more name for the folder. For that the open folder is compared as well, see [`crate::Foreign`].
pub(crate) fn is_git(name: &str) -> bool {
    let unseen = |c: char| matches!(u32::from(c), 0x200c..=0x200f | 0x202a..=0x202e | 0x206a..=0x206f | 0xfeff);
    let seen: String = name.chars().take_while(|c| *c != ':').filter(|c| !unseen(*c)).collect();
    let seen = seen.trim_end_matches(['.', ' ']).to_lowercase();
    seen == ".git" || seen.strip_prefix("git~").is_some_and(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))
}

#[cfg(test)]
#[path = "rel_test.rs"]
mod rel_test;
