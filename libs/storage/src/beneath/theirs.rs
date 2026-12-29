//! The folder of a program that is not trusted, for a service that may reach more files than that program.
//!
//! Example: a website may write its folder `uploads`. The service that runs all websites of a server reads a picture there for a visitor, or
//! adds up how many bytes the folder holds. While it does, the website takes the folder `uploads/2026` away and puts a link of that name
//! there, to the folder of another website. A service that asks for the path `uploads/2026/a.png`, sees that it lies in `uploads`, and then
//! opens the path, now opens the file of the other website.
//!
//! So a [`Folder`] is opened once, and each step goes from the open folder to one name in it. A name that is a link is not followed; the step
//! says [`Refused::Another`]. Nobody can change what an open folder is, so there is no second look and no moment between two looks. A file is
//! opened without waiting: a website can make a named pipe with the name of a picture, and opening one waits until somebody writes to it.
//!
//! [`super::Root`] does the same for a folder that a person syncs. There the names come from other devices, and the policy of the names says
//! which folder may be made. Here the names on the disk are the ones of the program:
//!
//! - A name can be any bytes, not only text.
//! - A folder can hold millions of names; the caller says how many are read ([`Folder::names`]).
//! - A disk that is mounted inside is entered: only the administrator can mount one.

use std::{
    ffi::{OsStr, OsString},
    fmt,
    fs::File,
    io,
    os::{fd::OwnedFd, unix::ffi::OsStrExt},
    path::{Path, PathBuf},
};

use super::{sys, Kind, Stat};

/// Why a step was not made.
#[derive(Debug)]
pub enum Refused {
    /// The folder has no such name.
    Missing,
    /// The name is there and is something else than what was asked for: a link, a named pipe, a file where a folder was asked for.
    Another,
    /// The name is taken, and the step replaces nothing.
    Taken,
    /// It is no name of one entry: empty, `.`, `..`, or with a `/` in it.
    NoName,
    /// The system refused it for another reason: the disk is full, or the service may not read it.
    Io(io::Error),
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refused::Missing => f.write_str("there is no such file or folder"),
            Refused::Another => f.write_str("it is a link, or no plain file or folder"),
            Refused::Taken => f.write_str("the name is taken"),
            Refused::NoName => f.write_str("it is no name of a file"),
            Refused::Io(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for Refused {}

impl From<io::Error> for Refused {
    fn from(error: io::Error) -> Refused {
        match error.raw_os_error() {
            Some(libc::ENOENT) => Refused::Missing,
            Some(libc::EEXIST | libc::ENOTEMPTY) => Refused::Taken,
            // What the system answers for a link that is not followed (ELOOP; ENOTDIR where a folder is asked for), for a folder that is
            // taken for a file, and for a socket that is opened.
            Some(libc::ELOOP | libc::ENOTDIR | libc::EISDIR | libc::ENXIO) => Refused::Another,
            _ => Refused::Io(error),
        }
    }
}

impl From<Refused> for io::Error {
    fn from(refused: Refused) -> io::Error {
        let kind = match refused {
            Refused::Io(error) => return error,
            Refused::Missing => io::ErrorKind::NotFound,
            Refused::Taken => io::ErrorKind::AlreadyExists,
            Refused::Another | Refused::NoName => io::ErrorKind::InvalidInput,
        };
        io::Error::new(kind, refused.to_string())
    }
}

/// `name` when it is the name of one entry.
fn one(name: &OsStr) -> Result<&OsStr, Refused> {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes == b"." || bytes == b".." || bytes.contains(&b'/') || bytes.contains(&0) {
        return Err(Refused::NoName);
    }
    Ok(name)
}

/// An open folder.
#[derive(Debug)]
pub struct Folder {
    fd: OwnedFd,
}

/// The names in a folder.
#[derive(Debug, PartialEq, Eq)]
pub struct Names {
    pub names: Vec<OsString>,
    /// Whether these are all of them; `false` when the folder has more than were asked for.
    pub all: bool,
}

impl Folder {
    /// Opens the folder at `path`. The path is the one of the service, and a link in it is followed: the administrator may have moved the
    /// folder to a larger disk. No part of the path may be a name that the program can change.
    ///
    /// # Errors
    ///
    /// [`Refused`].
    pub fn open(path: &Path) -> Result<Folder, Refused> {
        Ok(Folder { fd: sys::open_dir_path(path)? })
    }

    /// The folder `name` in this one.
    ///
    /// # Errors
    ///
    /// [`Refused::Another`] for a link or a file.
    pub fn folder(&self, name: impl AsRef<OsStr>) -> Result<Folder, Refused> {
        Ok(Folder { fd: sys::openat_dir(&self.fd, one(name.as_ref())?)? })
    }

    /// The folder `name` in this one, which is made when it is missing, with `mode`.
    ///
    /// # Errors
    ///
    /// [`Refused::Another`] for a link or a file.
    pub fn folder_made(&self, name: impl AsRef<OsStr>, mode: u32) -> Result<Folder, Refused> {
        let name = name.as_ref();
        match self.folder(name) {
            Err(Refused::Missing) => match sys::mkdirat(&self.fd, name, mode).map_err(Refused::from) {
                // Somebody else made something of that name at the same moment; it is looked at like any other.
                Ok(()) | Err(Refused::Taken) => self.folder(name),
                Err(refused) => Err(refused),
            },
            found => found,
        }
    }

    /// The folder that `names` lead to, one after the other; this one for no name at all.
    ///
    /// # Errors
    ///
    /// As [`Folder::folder`].
    pub fn below<N: AsRef<OsStr>>(&self, names: impl IntoIterator<Item = N>) -> Result<Folder, Refused> {
        names.into_iter().try_fold(self.again()?, |at, name| at.folder(name))
    }

    /// As [`Folder::below`]; a folder that is missing is made, with `mode`.
    ///
    /// # Errors
    ///
    /// As [`Folder::folder_made`].
    pub fn below_made<N: AsRef<OsStr>>(&self, names: impl IntoIterator<Item = N>, mode: u32) -> Result<Folder, Refused> {
        names.into_iter().try_fold(self.again()?, |at, name| at.folder_made(name, mode))
    }

    fn again(&self) -> Result<Folder, Refused> {
        Ok(Folder { fd: self.fd.try_clone()? })
    }

    /// What `name` is. A link is a link, whatever it leads to.
    ///
    /// # Errors
    ///
    /// [`Refused::Missing`], or the error of the system.
    pub fn look(&self, name: impl AsRef<OsStr>) -> Result<Stat, Refused> {
        Ok(sys::fstatat(&self.fd, one(name.as_ref())?)?)
    }

    /// Opens the plain file `name` for reading. What is said of it is said of the open file.
    ///
    /// # Errors
    ///
    /// [`Refused::Another`] for a link, a folder, a named pipe.
    pub fn read(&self, name: impl AsRef<OsStr>) -> Result<(File, Stat), Refused> {
        let fd = sys::open_read(&self.fd, one(name.as_ref())?)?;
        let stat = sys::fstat(&fd)?;
        if stat.kind != Kind::File {
            return Err(Refused::Another);
        }
        sys::clear_nonblock(&fd)?;
        Ok((File::from(fd), stat))
    }

    /// Makes the file `name`, which is not there yet, for writing.
    ///
    /// # Errors
    ///
    /// [`Refused::Taken`] for a name that is there, whatever it is.
    pub fn new_file(&self, name: impl AsRef<OsStr>, mode: u32) -> Result<File, Refused> {
        Ok(File::from(sys::create_new(&self.fd, one(name.as_ref())?, mode)?))
    }

    /// Makes the link `name`, which is not there yet, to `target`.
    ///
    /// # Errors
    ///
    /// [`Refused::Taken`] for a name that is there.
    pub fn new_link(&self, target: &Path, name: impl AsRef<OsStr>) -> Result<(), Refused> {
        Ok(sys::symlinkat(target.as_os_str(), &self.fd, one(name.as_ref())?)?)
    }

    /// Gives the entry `name` the name `to` in the folder `other`, and replaces a file of that name.
    ///
    /// # Errors
    ///
    /// [`Refused::Io`] of the kind `CrossesDevices` for a folder on another disk.
    pub fn rename(&self, name: impl AsRef<OsStr>, other: &Folder, to: impl AsRef<OsStr>) -> Result<(), Refused> {
        Ok(sys::renameat(&self.fd, one(name.as_ref())?, &other.fd, one(to.as_ref())?)?)
    }

    /// Takes the file or the link `name` away; what a link leads to stays.
    ///
    /// # Errors
    ///
    /// [`Refused::Missing`], or the error of the system, as for a folder.
    pub fn remove_file(&self, name: impl AsRef<OsStr>) -> Result<(), Refused> {
        Ok(sys::unlinkat(&self.fd, one(name.as_ref())?, false)?)
    }

    /// Takes the folder `name` away, which is empty.
    ///
    /// # Errors
    ///
    /// [`Refused::Taken`] for a folder with something in it, [`Refused::Another`] for a file or a link.
    pub fn remove_folder(&self, name: impl AsRef<OsStr>) -> Result<(), Refused> {
        Ok(sys::unlinkat(&self.fd, one(name.as_ref())?, true)?)
    }

    /// The names in the folder, `most` at the most.
    ///
    /// # Errors
    ///
    /// The error of the system.
    pub fn names(&self, most: usize) -> Result<Names, Refused> {
        // The copy of a handle shares the place in the folder with it, and two walks would take each other's names.
        let own = sys::openat_dir(&self.fd, OsStr::new("."))?;
        let (names, all) = sys::list_up_to(&own, most)?;
        Ok(Names { names, all })
    }

    /// Goes through everything below this folder, `most` entries at the most.
    ///
    /// # Errors
    ///
    /// The error of the system for this folder; what is wrong further down is a [`Step`] of the walk.
    pub fn walk(&self, most: usize) -> Result<Walk, Refused> {
        let mut walk = Walk { open: Vec::new(), left: most, next: None };
        walk.enter(self.again()?, PathBuf::new())?;
        Ok(walk)
    }
}

/// How deep a walk goes: that many folders are open at once.
pub const DEEPEST: usize = 128;

/// A folder that a walk is in.
#[derive(Debug)]
struct Level {
    folder: Folder,
    path: PathBuf,
    names: std::vec::IntoIter<OsString>,
    all: bool,
}

/// A walk through a folder ([`Folder::walk`]). Each folder on the way is opened from the open one that holds it.
#[derive(Debug)]
pub struct Walk {
    open: Vec<Level>,
    /// How many entries may still come.
    left: usize,
    /// The folder of the last step: the walk goes into it next.
    next: Option<(OsString, PathBuf)>,
}

/// An entry that a walk came to.
#[derive(Debug)]
pub struct Entry<'a> {
    /// The folder that holds it.
    pub folder: &'a Folder,
    pub name: OsString,
    /// Its path from the folder where the walk began.
    pub path: PathBuf,
    pub stat: Stat,
}

/// What a walk says next. An entry that is gone by the time it is looked at is passed by.
#[derive(Debug)]
pub enum Step<'a> {
    Entry(Entry<'a>),
    /// This entry cannot be looked at, or this folder cannot be read. The walk goes on beside it.
    Unreadable(PathBuf, io::Error),
    /// This folder is left out: it lies deeper than [`DEEPEST`].
    TooDeep(PathBuf),
    /// There are more entries than the caller asked for. The walk ends here.
    TooMany,
}

impl Walk {
    fn enter(&mut self, folder: Folder, path: PathBuf) -> Result<(), Refused> {
        let Names { names, all } = folder.names(self.left)?;
        self.open.push(Level { folder, path, names: names.into_iter(), all });
        Ok(())
    }

    /// The next step; `None` at the end.
    pub fn step(&mut self) -> Option<Step<'_>> {
        if let Some((name, path)) = self.next.take() {
            if self.open.len() >= DEEPEST {
                return Some(Step::TooDeep(path));
            }
            match self.open.last()?.folder.folder(&name).and_then(|folder| self.enter(folder, path.clone())) {
                // The program took it away since it was named, or put something else there.
                Ok(()) | Err(Refused::Missing | Refused::Another) => {}
                Err(refused) => return Some(Step::Unreadable(path, refused.into())),
            }
        }
        loop {
            let level = self.open.last_mut()?;
            let Some(name) = level.names.next() else {
                if !level.all {
                    self.open.clear();
                    return Some(Step::TooMany);
                }
                self.open.pop();
                continue;
            };
            if self.left == 0 {
                self.open.clear();
                return Some(Step::TooMany);
            }
            self.left -= 1;
            let path = level.path.join(&name);
            let stat = match level.folder.look(&name) {
                Ok(stat) => stat,
                Err(Refused::Missing) => continue,
                Err(refused) => return Some(Step::Unreadable(path, refused.into())),
            };
            if stat.kind == Kind::Dir {
                self.next = Some((name.clone(), path.clone()));
            }
            let folder = &self.open.last()?.folder;
            return Some(Step::Entry(Entry { folder, name, path, stat }));
        }
    }
}
