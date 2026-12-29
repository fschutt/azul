//! A folder that is open, and what lies below it. Each step begins at the open folder and follows no link. Example: a shared drive has `design/.git/refs`
//! as a link to `/home/ada/.ssh`. [`Folder::folder`] says "it is a link" and does not open it.
//!
//! What is read has a limit, and a pipe or a device is an error: opening a pipe keeps the reader waiting until somebody writes into it.

use std::{
    ffi::OsString,
    fmt,
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
};

/// What lies at a name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Is {
    File { size: u64 },
    Folder,
    Link,
    /// A pipe, a socket or a device.
    Other,
}

/// Why something was not read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fault {
    Missing(PathBuf),
    /// A link lies there, and links are not followed.
    Link(PathBuf),
    /// It is no file, or no folder.
    OtherKind { at: PathBuf, wanted: &'static str },
    TooLarge { at: PathBuf, most: u64 },
    TooMany { at: PathBuf, most: usize },
    Disk { at: PathBuf, why: String },
}

impl fmt::Display for Fault {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Fault::Missing(at) => write!(to, "{} is not there", at.display()),
            Fault::Link(at) => write!(to, "{} is a link, and links in a repository are not followed", at.display()),
            Fault::OtherKind { at, wanted } => write!(to, "{} is not a {wanted}", at.display()),
            Fault::TooLarge { at, most } => write!(to, "{} is larger than {most} bytes", at.display()),
            Fault::TooMany { at, most } => write!(to, "{} has more than {most} entries", at.display()),
            Fault::Disk { at, why } => write!(to, "{}: {why}", at.display()),
        }
    }
}

impl std::error::Error for Fault {}

/// An open folder.
#[derive(Debug)]
pub struct Folder {
    handle: sys::Handle,
    path: PathBuf,
}

impl Folder {
    /// Opens the folder that the person named. Links on the way to it are followed: `/tmp` is one on a Mac.
    pub fn open(path: &Path) -> Result<Folder, Fault> {
        match sys::top(path) {
            Ok(handle) => Ok(Folder { handle, path: path.to_path_buf() }),
            Err(e) if is_missing(&e) => Err(Fault::Missing(path.to_path_buf())),
            Err(e) => Err(Fault::Disk { at: path.to_path_buf(), why: e.to_string() }),
        }
    }

    /// Where it was when it was opened.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// What lies at a name in this folder. `None`: it has no such name.
    pub fn is(&self, name: &str) -> Result<Option<Is>, Fault> {
        let at = self.way(name)?;
        sys::is(&self.handle, name).map_err(|e| Fault::Disk { at, why: e.to_string() })
    }

    /// Opens a folder in this one.
    pub fn folder(&self, name: &str) -> Result<Folder, Fault> {
        let path = self.way(name)?;
        match sys::folder(&self.handle, name) {
            Ok(handle) => Ok(Folder { handle, path }),
            Err(e) => Err(self.why(name, &e, "folder")),
        }
    }

    /// Opens a file in this folder for reading.
    pub fn file(&self, name: &str) -> Result<File, Fault> {
        let at = self.way(name)?;
        let file = sys::file(&self.handle, name).map_err(|e| self.why(name, &e, "file"))?;
        let meta = file.metadata().map_err(|e| Fault::Disk { at: at.clone(), why: e.to_string() })?;
        if meta.is_symlink() {
            return Err(Fault::Link(at));
        }
        if meta.is_file() { Ok(file) } else { Err(Fault::OtherKind { at, wanted: "file" }) }
    }

    /// The bytes of a file that has at most `most` of them.
    pub fn bytes(&self, name: &str, most: u64) -> Result<Vec<u8>, Fault> {
        let at = self.path.join(name);
        let mut found = Vec::new();
        // one byte more: a file can grow while it is read
        self.file(name)?.take(most.saturating_add(1)).read_to_end(&mut found).map_err(|e| Fault::Disk { at: at.clone(), why: e.to_string() })?;
        if found.len() as u64 > most { Err(Fault::TooLarge { at, most }) } else { Ok(found) }
    }

    /// The same as text; a byte that is no text becomes a sign for that. `None`: there is no such file.
    pub fn text(&self, name: &str, most: u64) -> Result<Option<String>, Fault> {
        match self.bytes(name, most) {
            Ok(bytes) => Ok(Some(String::from_utf8_lossy(&bytes).into_owned())),
            Err(Fault::Missing(_)) => Ok(None),
            Err(why) => Err(why),
        }
    }

    /// The names in this folder, in no order. More than `most` are an error.
    pub fn names(&self, most: usize) -> Result<Vec<OsString>, Fault> {
        let found = sys::names(&self.handle, most.saturating_add(1)).map_err(|e| Fault::Disk { at: self.path.clone(), why: e.to_string() })?;
        if found.len() > most { Err(Fault::TooMany { at: self.path.clone(), most }) } else { Ok(found) }
    }

    /// The way to a name in this folder. A name with a slash, or `..`, is no name of something in it.
    fn way(&self, name: &str) -> Result<PathBuf, Fault> {
        let is_one = !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\0']) && !(cfg!(windows) && name.contains(['\\', ':']));
        if is_one { Ok(self.path.join(name)) } else { Err(Fault::OtherKind { at: self.path.clone(), wanted: "folder with a name like this one" }) }
    }

    /// The systems say "is a link" with different numbers, so the name is looked at once more.
    fn why(&self, name: &str, e: &io::Error, wanted: &'static str) -> Fault {
        let at = self.path.join(name);
        match sys::is(&self.handle, name) {
            Ok(None) => Fault::Missing(at),
            Ok(Some(Is::Link)) => Fault::Link(at),
            Ok(Some(Is::File { .. })) if wanted == "folder" => Fault::OtherKind { at, wanted },
            Ok(Some(Is::Folder)) if wanted == "file" => Fault::OtherKind { at, wanted },
            Ok(Some(Is::Other)) => Fault::OtherKind { at, wanted },
            Ok(Some(_)) | Err(_) => Fault::Disk { at, why: e.to_string() },
        }
    }
}

fn is_missing(e: &io::Error) -> bool {
    matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory)
}

#[cfg(unix)]
mod sys {
    use std::{ffi::OsString, fs::File, io, os::unix::ffi::OsStringExt, path::Path};

    use rustix::{
        fd::OwnedFd,
        fs::{openat, statat, AtFlags, Dir, FileType, Mode, OFlags, RawMode, CWD},
        io::Errno,
    };

    use super::Is;

    pub type Handle = OwnedFd;

    pub fn top(path: &Path) -> io::Result<Handle> {
        Ok(openat(CWD, path, OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC, Mode::empty())?)
    }

    pub fn folder(at: &Handle, name: &str) -> io::Result<Handle> {
        Ok(openat(at, name, OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC, Mode::empty())?)
    }

    pub fn file(at: &Handle, name: &str) -> io::Result<File> {
        // without waiting: a pipe opens at once and is refused by its kind
        Ok(File::from(openat(at, name, OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC, Mode::empty())?))
    }

    pub fn is(at: &Handle, name: &str) -> io::Result<Option<Is>> {
        let stat = match statat(at, name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(stat) => stat,
            Err(Errno::NOENT | Errno::NOTDIR) => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        Ok(Some(match FileType::from_raw_mode(stat.st_mode as RawMode) {
            FileType::RegularFile => Is::File { size: u64::try_from(stat.st_size).unwrap_or(0) },
            FileType::Directory => Is::Folder,
            FileType::Symlink => Is::Link,
            _ => Is::Other,
        }))
    }

    pub fn names(at: &Handle, most: usize) -> io::Result<Vec<OsString>> {
        let mut found = Vec::new();
        for entry in Dir::read_from(at)? {
            let name = entry?.file_name().to_bytes().to_vec();
            if name != b"." && name != b".." {
                found.push(OsString::from_vec(name));
            }
            if found.len() >= most {
                break;
            }
        }
        Ok(found)
    }
}

/// The standard library has no call on Windows that opens a name below an open folder. So each name is looked at before it is opened, and a file is opened as
/// what it is: a link that took its place in between is seen and refused.
#[cfg(not(unix))]
mod sys {
    use std::{
        ffi::OsString,
        fs::{self, File, OpenOptions},
        io,
        path::{Path, PathBuf},
    };

    use super::Is;

    #[derive(Debug)]
    pub struct Handle(PathBuf);

    fn folder_at(path: PathBuf, meta: io::Result<fs::Metadata>) -> io::Result<Handle> {
        if meta?.is_dir() { Ok(Handle(path)) } else { Err(io::Error::from(io::ErrorKind::NotADirectory)) }
    }

    pub fn top(path: &Path) -> io::Result<Handle> {
        folder_at(path.to_path_buf(), fs::metadata(path))
    }

    pub fn folder(at: &Handle, name: &str) -> io::Result<Handle> {
        let path = at.0.join(name);
        // that of a link, also of a junction, is no folder
        let meta = fs::symlink_metadata(&path);
        folder_at(path, meta)
    }

    pub fn file(at: &Handle, name: &str) -> io::Result<File> {
        let path = at.0.join(name);
        if !fs::symlink_metadata(&path)?.is_file() {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        }
        let mut how = OpenOptions::new();
        how.read(true);
        #[cfg(windows)]
        {
            /// `FILE_FLAG_OPEN_REPARSE_POINT`: opens a link itself and not what it leads to.
            const THE_LINK_ITSELF: u32 = 0x0020_0000;
            std::os::windows::fs::OpenOptionsExt::custom_flags(&mut how, THE_LINK_ITSELF);
        }
        how.open(path)
    }

    pub fn is(at: &Handle, name: &str) -> io::Result<Option<Is>> {
        let meta = match fs::symlink_metadata(at.0.join(name)) {
            Ok(meta) => meta,
            Err(e) if super::is_missing(&e) => return Ok(None),
            Err(e) => return Err(e),
        };
        let kind = meta.file_type();
        Ok(Some(if kind.is_symlink() {
            Is::Link
        } else if kind.is_dir() {
            Is::Folder
        } else if kind.is_file() {
            Is::File { size: meta.len() }
        } else {
            Is::Other
        }))
    }

    pub fn names(at: &Handle, most: usize) -> io::Result<Vec<OsString>> {
        fs::read_dir(&at.0)?.take(most).map(|entry| entry.map(|entry| entry.file_name())).collect()
    }
}

#[cfg(test)]
#[path = "read_test.rs"]
mod tests;
