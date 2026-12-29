//! Writes the files of a commit into a new folder.
//!
//! This is the step at which a hostile repository could write outside of its folder, so it does not rely on [`Tree`] having judged the names: the folder is
//! made here and opened once, every folder below it is opened from the one above it, and none is opened through a link. Example: a commit has the link
//! `a -> /home/me` and the file `a/.bashrc`. Even if both got as far as this file, `a` is made as a folder, and the link finds its name taken.
//!
//! No filter of `.gitattributes` runs, and a line gets another end only where the caller says so ([`Ends`]). Links are written last. On Windows a link is a
//! file with the target as its text, as git writes it there without the right to make links.

use std::{
    fmt, io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use gix::objs::Kind as ObjectKind;

use crate::{
    git_tree::{judged, BadName, Objects, Refused, Tree, What},
    git_wire::{plain_text, Id},
};

/// Why the files are not there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotWritten {
    /// The folder is there already.
    Taken(PathBuf),
    /// The commit has this name twice for this disk: `README` and `readme` on a Mac.
    SameName(String),
    Name { path: String, what: BadName },
    Object(Refused),
    Disk { at: PathBuf, why: String },
    TooLate(Duration),
}

impl fmt::Display for NotWritten {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotWritten::Taken(at) => write!(to, "{} is there already", at.display()),
            NotWritten::SameName(path) => write!(to, "this disk takes {:?} for another file of the commit", plain_text(path.as_bytes(), 200)),
            NotWritten::Name { path, what } => Refused::Name { path: path.clone(), what: *what }.fmt(to),
            NotWritten::Object(why) => why.fmt(to),
            NotWritten::Disk { at, why } => write!(to, "{}: {why}", at.display()),
            NotWritten::TooLate(time) => write!(to, "the files were not written in {} s", time.as_secs()),
        }
    }
}

/// The largest file that is written.
const LARGEST_FILE: u64 = 512 << 20;

/// What the content of a file becomes on this disk: `* text eol=crlf` in a `.gitattributes` gives its lines another end.
pub type Ends<'a> = dyn FnMut(&str, Vec<u8>) -> Result<Vec<u8>, String> + 'a;

/// The files as the commit has them.
pub fn as_they_are(_path: &str, content: Vec<u8>) -> Result<Vec<u8>, String> {
    Ok(content)
}

/// Writes the files of `tree` into the folder `to`, which is made here. A submodule is an empty folder. After an error the folder is gone.
pub fn write(objects: &Objects, tree: &Tree, to: &Path, time: Duration) -> Result<(), NotWritten> {
    place::make(to).map_err(|e| if e.kind() == io::ErrorKind::AlreadyExists { NotWritten::Taken(to.to_path_buf()) } else { NotWritten::Disk { at: to.to_path_buf(), why: e.to_string() } })?;
    write_into(objects, tree, to, time, Folders::AreNew, &mut as_they_are).inspect_err(|_| {
        // drop: the caller hears of the first error, and the folder was made here
        let _ = std::fs::remove_dir_all(to);
    })
}

/// Whether a folder of the way may be there already.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pass {
    /// Paths come in order, so each folder is new when it is first needed.
    Files,
    /// Folders are there from the pass before.
    LinksAndModules,
}

/// Whether the folders of the files may be there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Folders {
    /// Each one is made here, and one that is there is an error.
    AreNew,
    /// One that is there is gone into. A link to a folder is an error all the same.
    AreThere,
}

/// The same into a folder that is there. What lies in it stays, and no file is written over: a name that is taken is an error.
pub fn write_into(objects: &Objects, tree: &Tree, to: &Path, time: Duration, folders_are: Folders, ends: &mut Ends<'_>) -> Result<(), NotWritten> {
    let until = Instant::now() + time;
    let top = place::Folder::open(to).map_err(|e| NotWritten::Disk { at: to.to_path_buf(), why: e.to_string() })?;
    for pass in [Pass::Files, Pass::LinksAndModules] {
        // the folders of the last path, each open
        let mut way: Vec<(&str, place::Folder)> = Vec::new();
        for (path, what) in &tree.0 {
            let is_last = matches!(what, What::Link(_) | What::Module(_));
            if is_last != (pass == Pass::LinksAndModules) {
                continue;
            }
            if Instant::now() > until {
                return Err(NotWritten::TooLate(time));
            }
            let failed = |e: io::Error| match e.kind() {
                io::ErrorKind::AlreadyExists => NotWritten::SameName(path.clone()),
                _ => NotWritten::Disk { at: to.join(path), why: e.to_string() },
            };
            let mut parts = Vec::new();
            for part in path.split('/') {
                parts.push(judged(part.as_bytes(), cfg!(windows)).map_err(|what| NotWritten::Name { path: path.clone(), what })?);
            }
            let Some((name, folders)) = parts.split_last() else { continue };
            let same = way.iter().zip(folders).take_while(|((there, _), wanted)| there == *wanted).count();
            way.truncate(same);
            for folder in &folders[same..] {
                let above = way.last().map_or(&top, |(_, folder)| folder);
                match above.make(folder) {
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists && (pass == Pass::LinksAndModules || folders_are == Folders::AreThere) => {}
                    made => made.map_err(failed)?,
                }
                let next = above.enter(folder).map_err(failed)?;
                way.push((folder, next));
            }
            let folder = way.last().map_or(&top, |(_, folder)| folder);
            let mut content = |id: &Id| {
                let bytes = objects.read(*id, ObjectKind::Blob, LARGEST_FILE, path).map_err(NotWritten::Object)?;
                ends(path, bytes).map_err(|why| NotWritten::Disk { at: to.join(path), why })
            };
            match what {
                What::File(id) => folder.file(name, &content(id)?, place::Starts::No),
                What::Program(id) => folder.file(name, &content(id)?, place::Starts::Yes),
                What::Link(target) => folder.link(name, target),
                What::Module(_) => folder.make(name),
            }
            .map_err(failed)?;
        }
    }
    Ok(())
}

#[cfg(unix)]
mod place {
    use std::{
        ffi::CString,
        fs::File,
        io::{self, Write},
        os::{
            fd::{AsRawFd, FromRawFd, OwnedFd},
            unix::ffi::OsStrExt,
        },
        path::Path,
    };

    /// Whether a file can be started.
    #[derive(Clone, Copy)]
    pub enum Starts {
        Yes,
        No,
    }

    /// An open folder. What is done below it is done in this folder, also when its name leads elsewhere by now.
    pub struct Folder(OwnedFd);

    fn text(bytes: &[u8]) -> io::Result<CString> {
        CString::new(bytes).map_err(|_| io::ErrorKind::InvalidInput.into())
    }

    fn done(result: libc::c_int) -> io::Result<libc::c_int> {
        if result < 0 { Err(io::Error::last_os_error()) } else { Ok(result) }
    }

    const FOLDER: libc::c_int = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;

    pub fn make(folder: &Path) -> io::Result<()> {
        std::fs::create_dir(folder)
    }

    impl Folder {
        pub fn open(folder: &Path) -> io::Result<Folder> {
            let name = text(folder.as_os_str().as_bytes())?;
            // SAFETY: `name` is a C string that lives through the call, and the new handle belongs to nobody else.
            done(unsafe { libc::open(name.as_ptr(), FOLDER) }).map(|raw| Folder(unsafe { OwnedFd::from_raw_fd(raw) }))
        }

        pub fn make(&self, name: &str) -> io::Result<()> {
            let name = text(name.as_bytes())?;
            // SAFETY: an open folder and a C string that lives through the call.
            done(unsafe { libc::mkdirat(self.0.as_raw_fd(), name.as_ptr(), 0o777) }).map(|_| ())
        }

        /// Opens a folder in this one. A link is an error.
        pub fn enter(&self, name: &str) -> io::Result<Folder> {
            let name = text(name.as_bytes())?;
            // SAFETY: as in `make`, and the new handle belongs to nobody else.
            done(unsafe { libc::openat(self.0.as_raw_fd(), name.as_ptr(), FOLDER) }).map(|raw| Folder(unsafe { OwnedFd::from_raw_fd(raw) }))
        }

        /// Makes a new file. A name that is taken is an error, also by a link.
        pub fn file(&self, name: &str, content: &[u8], starts: Starts) -> io::Result<()> {
            let name = text(name.as_bytes())?;
            let mode: libc::c_uint = match starts {
                Starts::Yes => 0o777,
                Starts::No => 0o666,
            };
            let how = libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC;
            // SAFETY: as in `enter`.
            let raw = done(unsafe { libc::openat(self.0.as_raw_fd(), name.as_ptr(), how, mode) })?;
            File::from(unsafe { OwnedFd::from_raw_fd(raw) }).write_all(content)
        }

        pub fn link(&self, name: &str, target: &str) -> io::Result<()> {
            let (name, target) = (text(name.as_bytes())?, text(target.as_bytes())?);
            // SAFETY: an open folder and two C strings that live through the call.
            done(unsafe { libc::symlinkat(target.as_ptr(), self.0.as_raw_fd(), name.as_ptr()) }).map(|_| ())
        }
    }
}

/// Windows has no call that begins at an open folder in the standard library: each folder is looked at before something is made in it. The top one is new and
/// belongs to azci, so nobody else writes there meanwhile.
#[cfg(not(unix))]
mod place {
    use std::{
        fs, io,
        io::Write,
        path::{Path, PathBuf},
    };

    /// Whether a file can be started: on Windows its name says so.
    #[derive(Clone, Copy)]
    pub enum Starts {
        Yes,
        No,
    }

    pub struct Folder(PathBuf);

    pub fn make(folder: &Path) -> io::Result<()> {
        fs::create_dir(folder)
    }

    impl Folder {
        pub fn open(folder: &Path) -> io::Result<Folder> {
            let whole = std::path::absolute(folder)?;
            Folder(whole).looked_at()
        }

        /// A junction is no folder here: `is_dir` is false for each kind of link.
        fn looked_at(self) -> io::Result<Folder> {
            if fs::symlink_metadata(&self.0)?.is_dir() { Ok(self) } else { Err(io::ErrorKind::NotADirectory.into()) }
        }

        pub fn make(&self, name: &str) -> io::Result<()> {
            fs::create_dir(self.0.join(name))
        }

        pub fn enter(&self, name: &str) -> io::Result<Folder> {
            Folder(self.0.join(name)).looked_at()
        }

        pub fn file(&self, name: &str, content: &[u8], _starts: Starts) -> io::Result<()> {
            fs::OpenOptions::new().write(true).create_new(true).open(self.0.join(name))?.write_all(content)
        }

        pub fn link(&self, name: &str, target: &str) -> io::Result<()> {
            self.file(name, target.as_bytes(), Starts::No)
        }
    }
}

#[cfg(test)]
#[path = "git_files_test.rs"]
mod tests;
