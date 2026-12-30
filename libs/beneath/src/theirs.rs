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
//! [`crate::Root`] does the same for a folder that a person syncs. There the names come from other devices, and the policy of the names says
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
    path::{Path, PathBuf},
};

#[cfg(unix)]
use crate::root::sys;
#[cfg(windows)]
use crate::sys_windows as sys;
use crate::{
    name::{windows_name_problem, System},
    Kind, Stat,
};

/// The handle of an open folder or file.
#[cfg(unix)]
type Held = std::os::fd::OwnedFd;
#[cfg(windows)]
type Held = File;

/// Why a step was not made.
#[derive(Debug)]
pub enum Refused {
    /// The folder has no such name.
    Missing,
    /// The name is there and is something else than what was asked for: a link, a named pipe, a file where a folder was asked for.
    Another,
    /// It is a file or a folder as asked, and not the one that was there before: the program put another one in its place, or wrote to it.
    Changed,
    /// The name is taken, and the step replaces nothing.
    Taken,
    /// It is no name of one entry: empty, `.`, `..`, or with a `/` in it.
    NoName,
    /// It is the `.git` of a repository, and the path does not say why it may be ([`crate::WhyGit`]).
    Git,
    /// This system, or this disk, has no such thing: a link on a disk that keeps none.
    NotPossible,
    /// Another program has it open and lets nobody else in. Only Windows knows this.
    HeldOpen,
    /// The system refused it for another reason: the disk is full, or the service may not read it.
    Io(io::Error),
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refused::Missing => f.write_str("there is no such file or folder"),
            Refused::Another => f.write_str("it is a link, or no plain file or folder"),
            Refused::Changed => f.write_str("it is not the one that was there before"),
            Refused::Taken => f.write_str("the name is taken"),
            Refused::NoName => f.write_str("it is no name of a file"),
            Refused::Git => f.write_str("it is the .git of a repository, whose settings can name programs"),
            Refused::HeldOpen => f.write_str("another program has it open"),
            Refused::NotPossible => f.write_str("this system or this disk cannot do it"),
            Refused::Io(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for Refused {}

#[cfg(windows)]
impl From<io::Error> for Refused {
    fn from(error: io::Error) -> Refused {
        match error.kind() {
            io::ErrorKind::NotFound => Refused::Missing,
            io::ErrorKind::AlreadyExists | io::ErrorKind::DirectoryNotEmpty => Refused::Taken,
            io::ErrorKind::NotADirectory | io::ErrorKind::IsADirectory => Refused::Another,
            io::ErrorKind::InvalidFilename => Refused::NoName,
            io::ErrorKind::Unsupported => Refused::NotPossible,
            _ if crate::win::is_held_open(&error) => Refused::HeldOpen,
            _ => Refused::Io(error),
        }
    }
}

#[cfg(unix)]
impl From<io::Error> for Refused {
    fn from(error: io::Error) -> Refused {
        match error.raw_os_error() {
            Some(libc::ENOENT) => Refused::Missing,
            Some(libc::EEXIST | libc::ENOTEMPTY) => Refused::Taken,
            // What the system answers for a link that is not followed (ELOOP; ENOTDIR where a folder is asked for), for a folder that is
            // taken for a file, and for a socket that is opened.
            Some(libc::ELOOP | libc::ENOTDIR | libc::EISDIR | libc::ENXIO) => Refused::Another,
            // the same for a socket on a Mac, where the number for "cannot do it" is another one (ENOTSUP)
            #[cfg(target_vendor = "apple")]
            Some(libc::EOPNOTSUPP) => Refused::Another,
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
            Refused::Another | Refused::Changed | Refused::NoName | Refused::Git => io::ErrorKind::InvalidInput,
            Refused::HeldOpen => io::ErrorKind::ResourceBusy,
            Refused::NotPossible => io::ErrorKind::Unsupported,
        };
        io::Error::new(kind, refused.to_string())
    }
}

/// The name of one entry that can be in a folder: no separator, no zero byte, not `.` or `..`. Every step of the system goes to such a name and
/// never to a path. A path can lead through a link: on Windows a rename to `j\x` goes through the junction `j`, also from an open folder.
#[derive(Clone, Copy)]
pub(crate) struct One<'a>(&'a OsStr);

/// A [`One`] that may be made. Windows makes `NUL`, `end.` and `C:x` when it is asked in the way that the steps ask, and other programs then
/// cannot open or remove them.
#[derive(Clone, Copy)]
pub(crate) struct New<'a>(One<'a>);

impl std::ops::Deref for One<'_> {
    type Target = OsStr;

    fn deref(&self) -> &OsStr {
        self.0
    }
}

impl<'a> std::ops::Deref for New<'a> {
    type Target = One<'a>;

    fn deref(&self) -> &One<'a> {
        &self.0
    }
}

fn one<N: AsRef<OsStr> + ?Sized>(name: &N) -> Result<One<'_>, Refused> {
    let name = name.as_ref();
    let bytes = name.as_encoded_bytes();
    // on Windows a backslash leads further down, and a colon to another content of the file
    let ends = |byte: &u8| matches!(byte, b'/' | 0) || (System::here() == System::Windows && matches!(byte, b'\\' | b':'));
    if bytes.is_empty() || bytes == b"." || bytes == b".." || bytes.iter().any(ends) {
        return Err(Refused::NoName);
    }
    Ok(One(name))
}

fn new<N: AsRef<OsStr> + ?Sized>(name: &N) -> Result<New<'_>, Refused> {
    let one = one(name)?;
    if System::here() == System::Windows && windows_name_problem(&one.to_string_lossy()).is_some() {
        return Err(Refused::NoName);
    }
    Ok(New(one))
}

/// An open folder.
#[derive(Debug)]
pub struct Folder {
    fd: Held,
}

#[path = "clear.rs"]
mod clear;
pub(crate) use clear::take_away;
pub use clear::Cleared;

/// What stands at a name ([`Folder::stands`]). A file and a folder are open, so they are what is read next, whatever gets the name meanwhile.
#[derive(Debug)]
pub enum Stands {
    File(File, Stat),
    Folder(Folder),
    /// A link, with what it names. It was not followed.
    Link(PathBuf),
    /// A named pipe, a socket, a device, or a file that Windows keeps in another way.
    Other,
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

    /// As [`Folder::open`], but a link in the place of the folder itself is refused, for a folder that the program could take away and replace.
    ///
    /// # Errors
    ///
    /// [`Refused::Another`] for a link.
    pub fn open_itself(path: &Path) -> Result<Folder, Refused> {
        Ok(Folder { fd: sys::open_dir_itself(path)? })
    }

    /// The folder `name` in this one.
    ///
    /// # Errors
    ///
    /// [`Refused::Another`] for a link or a file.
    pub fn folder(&self, name: impl AsRef<OsStr>) -> Result<Folder, Refused> {
        Ok(Folder { fd: sys::openat_dir(&self.fd, &one(&name)?)? })
    }

    /// The folder `name` in this one, which is made when it is missing, with `mode`.
    ///
    /// # Errors
    ///
    /// [`Refused::Another`] for a link or a file.
    pub fn folder_made(&self, name: impl AsRef<OsStr>, mode: u32) -> Result<Folder, Refused> {
        let name = name.as_ref();
        match self.folder(name) {
            Err(Refused::Missing) => match sys::make_dir(&self.fd, &new(name)?, mode).map_err(Refused::from) {
                Ok(fd) => Ok(Folder { fd }),
                // Somebody else made something of that name at the same moment; it is looked at like any other.
                Err(Refused::Taken) => self.folder(name),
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

    /// The same open folder a second time.
    pub(crate) fn again(&self) -> Result<Folder, Refused> {
        Ok(Folder { fd: self.fd.try_clone()? })
    }

    #[cfg(unix)]
    pub(crate) fn handle(&self) -> std::os::fd::BorrowedFd<'_> {
        std::os::fd::AsFd::as_fd(&self.fd)
    }

    #[cfg(unix)]
    pub(crate) fn set_rights(&self, mode: u32) -> Result<(), Refused> {
        Ok(sys::chmod(&self.fd, mode)?)
    }

    /// What this open folder is.
    pub(crate) fn itself(&self) -> Result<Stat, Refused> {
        Ok(sys::fstat(&self.fd)?)
    }

    /// What the link `name` leads to, as it is written in it.
    pub(crate) fn link_text(&self, name: &OsStr) -> Result<OsString, Refused> {
        Ok(sys::readlinkat(&self.fd, &one(name)?)?)
    }

    /// What `name` is. A link is a link, whatever it leads to.
    ///
    /// # Errors
    ///
    /// [`Refused::Missing`], or the error of the system.
    pub fn look(&self, name: impl AsRef<OsStr>) -> Result<Stat, Refused> {
        Ok(sys::fstatat(&self.fd, &one(&name)?)?)
    }

    /// Opens the plain file `name` for reading. What is said of it is said of the open file.
    ///
    /// # Errors
    ///
    /// [`Refused::Another`] for a link, a folder, a named pipe.
    pub fn read(&self, name: impl AsRef<OsStr>) -> Result<(File, Stat), Refused> {
        let fd = sys::open_read(&self.fd, &one(&name)?)?;
        let stat = sys::fstat(&fd)?;
        if stat.kind != Kind::File {
            return Err(Refused::Another);
        }
        sys::clear_nonblock(&fd)?;
        Ok((File::from(fd), stat))
    }

    /// Opens what stands at `name`, for a caller who does not know what it is. One step opens it, and what was opened says what it is: there is no
    /// look at the name first.
    ///
    /// # Errors
    ///
    /// [`Refused::Missing`], or the error of the system.
    pub fn stands(&self, name: impl AsRef<OsStr>) -> Result<Stands, Refused> {
        let name = name.as_ref();
        let fd = match sys::open_read(&self.fd, &one(name)?).map_err(Refused::from) {
            Ok(fd) => fd,
            // Unix opens neither a link nor a socket
            Err(Refused::Another) => return self.link_or_other(name),
            Err(refused) => return Err(refused),
        };
        let stat = sys::fstat(&fd)?;
        match stat.kind {
            Kind::File => {
                sys::clear_nonblock(&fd)?;
                Ok(Stands::File(File::from(fd), stat))
            }
            Kind::Dir => Ok(Stands::Folder(Folder { fd })),
            // Windows opens the link itself
            Kind::Link => self.link_or_other(name),
            Kind::Fifo | Kind::Socket | Kind::Device | Kind::Other => Ok(Stands::Other),
        }
    }

    fn link_or_other(&self, name: &OsStr) -> Result<Stands, Refused> {
        match self.link_text(name) {
            Ok(target) => Ok(Stands::Link(target.into())),
            Err(Refused::Missing) => Err(Refused::Missing),
            // a socket, or what the program has put there since
            Err(_) => Ok(Stands::Other),
        }
    }

    /// Makes the file `name`, which is not there yet, for writing.
    ///
    /// # Errors
    ///
    /// [`Refused::Taken`] for a name that is there, whatever it is.
    pub fn new_file(&self, name: impl AsRef<OsStr>, mode: u32) -> Result<File, Refused> {
        Ok(File::from(sys::create_new(&self.fd, &new(&name)?, mode)?))
    }

    /// Makes the file `name`, which is not there yet, with what the open file `from` holds. Both share their bytes on the disk until one of the two
    /// changes, so a folder of 10 GB is copied in seconds. Only the disk of a Mac (APFS) does this here.
    ///
    /// # Errors
    ///
    /// The error of the system where it cannot be done, for example for a file on another disk. The caller then copies the bytes.
    pub(crate) fn cloned(&self, from: &File, name: impl AsRef<OsStr>) -> Result<(File, Stat), Refused> {
        let name = name.as_ref();
        sys::clone_file(from, &self.fd, &new(name)?)?;
        let made = self.read(name);
        if made.is_err() {
            // drop: the error of the first step is the one that the caller gets
            let _ = self.remove_file(name);
        }
        made
    }

    /// Makes the link `name`, which is not there yet, to `target`.
    ///
    /// # Errors
    ///
    /// [`Refused::Taken`] for a name that is there.
    pub fn new_link(&self, target: &Path, name: impl AsRef<OsStr>) -> Result<(), Refused> {
        Ok(sys::symlinkat(target.as_os_str(), &self.fd, &new(&name)?)?)
    }

    /// Gives the entry `name` the name `to` in the folder `other`, and replaces a file of that name.
    ///
    /// # Errors
    ///
    /// [`Refused::Io`] of the kind `CrossesDevices` for a folder on another disk.
    pub fn rename(&self, name: impl AsRef<OsStr>, other: &Folder, to: impl AsRef<OsStr>) -> Result<(), Refused> {
        Ok(sys::renameat(&self.fd, &one(&name)?, &other.fd, &new(&to)?)?)
    }

    /// As [`Folder::rename`], but a name that is taken stays.
    ///
    /// # Errors
    ///
    /// [`Refused::Taken`] for a name that is there.
    pub fn rename_to_free(&self, name: impl AsRef<OsStr>, other: &Folder, to: impl AsRef<OsStr>) -> Result<(), Refused> {
        Ok(sys::renameat_noreplace(&self.fd, &one(&name)?, &other.fd, &new(&to)?)?)
    }

    /// Takes the file or the link `name` away; what a link leads to stays.
    ///
    /// # Errors
    ///
    /// [`Refused::Missing`], or the error of the system, as for a folder.
    pub fn remove_file(&self, name: impl AsRef<OsStr>) -> Result<(), Refused> {
        Ok(sys::unlinkat(&self.fd, &one(&name)?, false)?)
    }

    /// Takes the folder `name` away, which is empty.
    ///
    /// # Errors
    ///
    /// [`Refused::Taken`] for a folder with something in it, [`Refused::Another`] for a file or a link.
    pub fn remove_folder(&self, name: impl AsRef<OsStr>) -> Result<(), Refused> {
        Ok(sys::unlinkat(&self.fd, &one(&name)?, true)?)
    }

    /// The names in the folder, `most` at the most.
    ///
    /// # Errors
    ///
    /// The error of the system.
    pub fn names(&self, most: usize) -> Result<Names, Refused> {
        let mut list = self.list()?;
        let names = list.by_ref().take(most).collect::<io::Result<Vec<_>>>()?;
        Ok(Names { names, all: list.next().transpose()?.is_none() })
    }

    /// The names in the folder, one after the other.
    fn list(&self) -> Result<sys::List, Refused> {
        // The copy of a handle shares the place in the folder with it, and two walks would take each other's names.
        Ok(sys::List::over(sys::open_again(&self.fd)?)?)
    }

    /// Goes through everything below this folder, `most` entries at the most.
    ///
    /// The names of a folder are read while the walk goes on. A program that changes the folder meanwhile can so be named twice, or be passed by
    /// in what it changed.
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

/// How deep a walk goes: that many folders are open at once, each with a second handle for its names.
pub const DEEPEST: usize = 128;

/// A folder that a walk is in.
#[derive(Debug)]
struct Level {
    folder: Folder,
    path: PathBuf,
    names: sys::List,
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
        let names = folder.list()?;
        self.open.push(Level { folder, path, names });
        Ok(())
    }

    /// The walk does not go into the folder of the last step.
    pub fn pass_by(&mut self) {
        self.next = None;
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
            let name = match level.names.next() {
                Some(Ok(name)) => name,
                // the rest of this folder is not read
                Some(Err(error)) => return self.open.pop().map(|level| Step::Unreadable(level.path, error)),
                None => {
                    self.open.pop();
                    continue;
                }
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

#[cfg(all(test, unix))]
#[path = "theirs_test.rs"]
mod theirs_test;
