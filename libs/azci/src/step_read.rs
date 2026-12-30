//! Reads what stands in the folder of a job through open folders, so what was looked at is what is read.
//!
//! A program of the job that still runs can put a pipe or a link in the place of a file between a look at the name and its opening: the pipe
//! holds azci for ever, the link gives it a file of this machine. Here each folder on the way is opened below the one before it and held, a
//! link is refused, an open returns at once also for a pipe, and the kind, the size and the mode are those of the open file. Of a file that grows azci
//! reads the bytes that it had when it was opened. The folder of the job itself has to be a folder too, and no link to one. The rest of azci sees `below`, `file`, `text_inside` and
//! `remove_below`; the steps of [`Folder`] are those of `libs/beneath`, on every system.

use std::{
    ffi::{OsStr, OsString},
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    time::SystemTime,
};

use azlin_beneath::theirs::{self, Refused};
use azul_crypto::hash::HashRole;

use crate::cache;

/// The most folders inside each other that are gone through. Each one is held open.
pub const MOST_DEEP: usize = 128;

/// What stands at a name, held open.
#[must_use]
pub enum Stands {
    Folder(Folder),
    File(Open),
    /// A link, and what it names.
    Link(PathBuf),
    /// A pipe, a socket or a device of this name. It is not read.
    Other(PathBuf),
    Nothing,
}

/// What is said of a pipe, a socket or a device where something else belongs.
pub fn no_file(shown: &Path) -> String {
    format!("{} is no file, no folder and no link", shown.display())
}

/// An open file with what the system says of it.
#[derive(Debug)]
pub struct Open {
    file: fs::File,
    pub size: u64,
    /// The mode without the bits that lend the rights of its owner.
    pub mode: u32,
    pub modified: Option<SystemTime>,
    shown: PathBuf,
}

impl Open {
    fn of(file: fs::File, meta: &fs::Metadata, shown: PathBuf) -> Open {
        #[cfg(unix)]
        let mode = std::os::unix::fs::PermissionsExt::mode(&meta.permissions()) & 0o777;
        #[cfg(not(unix))]
        let mode = 0o644;
        Open { file, size: meta.len(), mode, modified: meta.modified().ok(), shown }
    }

    /// The open file itself, for a copy that the system can make at once. `size` says how much of it counts.
    #[cfg(unix)]
    pub(crate) fn held(&self) -> &fs::File {
        &self.file
    }

    /// The bytes that it had when it was opened: what is written to it since is not read.
    pub fn bytes(self) -> io::Take<fs::File> {
        self.file.take(self.size)
    }

    /// What a kept result knows it by: its bytes, and whether its owner may run it. A script that lost this right fails, although its bytes are the same.
    pub fn id(self) -> Result<String, String> {
        let (may_run, shown) = (self.mode & 0o100 != 0, self.shown.clone());
        let id = cache::id_of_reader(HashRole::Content, self.bytes()).map_err(|e| crate::fsio::io_error(&shown, &e))?;
        Ok(if may_run { cache::id_of(HashRole::Content, &[b"may run:".as_slice(), id.as_bytes()]) } else { id })
    }

    /// The text of a file of at most `most` bytes.
    pub fn text(self, most: u64) -> Result<String, String> {
        crate::fsio::text_of(self.file, &self.shown.display().to_string(), most)
    }

    /// Copies it to `to`, with its mode, and takes its size out of `room`.
    pub fn copy_to(self, to: &Path, room: &mut u64) -> Result<(), String> {
        let failed = |e: io::Error| crate::fsio::io_error(to, &e);
        *room = room.checked_sub(self.size).ok_or_else(|| format!("{}: {} bytes are too big for the {room} bytes of room that are left", self.shown.display(), self.size))?;
        #[cfg(unix)]
        let mode = self.mode;
        let mut out = fs::File::create(to).map_err(failed)?;
        io::copy(&mut self.bytes(), &mut out).map_err(failed)?;
        #[cfg(unix)]
        out.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(mode)).map_err(failed)?;
        Ok(())
    }
}

/// An open folder. Its messages show a path as it is below the folder where the way began.
pub struct Folder {
    held: theirs::Folder,
    shown: PathBuf,
}

impl Folder {
    /// What stands at a name in this folder.
    pub fn at(&self, name: &OsStr) -> Result<Stands, String> {
        let mut parts = Path::new(name).components();
        if !matches!((parts.next(), parts.next()), (Some(std::path::Component::Normal(only)), None) if only == name) {
            return Err(format!("{} is no plain name", self.shown.join(name).display()));
        }
        self.look(name)
    }

    /// Removes what stands at a name, a folder with everything in it. A link goes, and what it names stays.
    pub fn remove(&self, name: &OsStr) -> Result<(), String> {
        self.remove_at(name, 0)
    }

    fn remove_at(&self, name: &OsStr, deep: usize) -> Result<(), String> {
        let shown = self.shown.join(name);
        match self.at(name)? {
            Stands::Nothing => return Ok(()),
            Stands::Folder(_) if deep >= MOST_DEEP => return Err(format!("{}: more than {MOST_DEEP} folders inside each other", shown.display())),
            Stands::Folder(folder) => {
                for inner in folder.names()? {
                    folder.remove_at(&inner, deep + 1)?;
                }
                self.unlink(name, true)
            }
            Stands::File(_) | Stands::Link(_) | Stands::Other(_) => self.unlink(name, false),
        }
        .map_err(|e| crate::fsio::io_error(&shown, &e))
    }
}

impl Folder {
    /// Opens the folder where a way begins. Its own path is azci's, so a link in it is followed.
    fn open(root: &Path) -> Result<Folder, String> {
        Folder::of(root, theirs::Folder::open(root))
    }

    /// Opens the folder of a job. A link in its place is refused, and a junction of Windows is one.
    fn of_job(root: &Path) -> Result<Folder, String> {
        Folder::of(root, theirs::Folder::open_itself(root))
    }

    fn of(root: &Path, opened: Result<theirs::Folder, Refused>) -> Result<Folder, String> {
        opened.map(|held| Folder { held, shown: PathBuf::new() }).map_err(|why| crate::fsio::io_error(root, &why.into()))
    }

    fn look(&self, name: &OsStr) -> Result<Stands, String> {
        let shown = self.shown.join(name);
        let failed = |e: io::Error| crate::fsio::io_error(&shown, &e);
        match self.held.stands(name) {
            Ok(theirs::Stands::File(file, _)) => {
                let meta = file.metadata().map_err(failed)?;
                Ok(Stands::File(Open::of(file, &meta, shown)))
            }
            Ok(theirs::Stands::Folder(held)) => Ok(Stands::Folder(Folder { held, shown })),
            Ok(theirs::Stands::Link(target)) => Ok(Stands::Link(target)),
            Ok(theirs::Stands::Other) => Ok(Stands::Other(shown)),
            Err(Refused::Missing) => Ok(Stands::Nothing),
            Err(why) => Err(failed(why.into())),
        }
    }

    /// The names in it, in their order.
    pub fn names(&self) -> Result<Vec<OsString>, String> {
        let mut names = self.held.names(usize::MAX).map_err(|why| crate::fsio::io_error(&self.shown, &why.into()))?.names;
        names.sort_unstable();
        Ok(names)
    }

    fn unlink(&self, name: &OsStr, folder: bool) -> io::Result<()> {
        let gone = if folder { self.held.remove_folder(name) } else { self.held.remove_file(name) };
        gone.map_err(io::Error::from)
    }
}

/// The parts of a path below a folder.
fn parts(rel: &str) -> Vec<&str> {
    rel.split('/').filter(|part| !part.is_empty() && *part != ".").collect()
}

/// Goes from `at` through the folders of these names: `None` when one is not there. A link among them is refused.
fn through(mut at: Folder, names: &[&str]) -> Result<Option<Folder>, String> {
    for name in names {
        at = match at.at(OsStr::new(name))? {
            Stands::Folder(folder) => folder,
            Stands::File(_) | Stands::Other(_) | Stands::Nothing => return Ok(None),
            Stands::Link(_) => return Err(format!("{} is a link", at.shown.join(name).display())),
        };
    }
    Ok(Some(at))
}

/// What stands at `rel` below `root`. A link on the way there is refused, one at its end is told.
pub fn below(root: &Path, rel: &str) -> Result<Stands, String> {
    let start = Folder::of_job(root)?;
    let names = parts(rel);
    let Some((last, before)) = names.split_last() else { return Ok(Stands::Folder(start)) };
    match through(start, before)? {
        Some(folder) => folder.at(OsStr::new(last)),
        None => Ok(Stands::Nothing),
    }
}

/// What stands at a path of azci's own, whose last name a job may have made.
pub fn at(path: &Path) -> Result<Stands, String> {
    let name = path.file_name().ok_or_else(|| format!("{} has no name", path.display()))?;
    let above = path.parent().filter(|above| !above.as_os_str().is_empty()).unwrap_or(Path::new("."));
    Folder::open(above)?.at(name)
}

/// The file at `rel` below `root`; `None` when the name is free.
pub fn file_if_there(root: &Path, rel: &str) -> Result<Option<Open>, String> {
    match below(root, rel)? {
        Stands::File(open) => Ok(Some(open)),
        Stands::Nothing => Ok(None),
        Stands::Link(_) => Err(format!("{rel} is a link")),
        Stands::Folder(_) | Stands::Other(_) => Err(format!("{rel}: not a regular file")),
    }
}

/// The file at `rel` below `root`.
pub fn file(root: &Path, rel: &str) -> Result<Open, String> {
    file_if_there(root, rel)?.ok_or_else(|| format!("{rel} is not there"))
}

/// The file at `path` below `root`, also behind a link that stays below it; `None` for everything else. The checkout of a person is read like
/// this: he may have a link to it, and links in it.
pub fn file_inside(root: &Path, path: &str) -> Option<Open> {
    let root = root.canonicalize().ok()?;
    let real = root.join(path).canonicalize().ok()?;
    file(&root, &real.strip_prefix(&root).ok()?.to_str()?.replace('\\', "/")).ok()
}

/// The text of [`file_inside`], of at most `most` bytes.
pub fn text_inside(root: &Path, path: &str, most: u64) -> Option<String> {
    file_inside(root, path)?.text(most).ok()
}

/// Removes what stands at `rel` below `root`. A link on the way there is refused.
pub fn remove_below(root: &Path, rel: &str) -> Result<(), String> {
    let names = parts(rel);
    let (last, before) = names.split_last().ok_or("the folder of the job itself stays")?;
    match through(Folder::of_job(root)?, before)? {
        Some(folder) => folder.remove(OsStr::new(last)),
        None => Ok(()),
    }
}

#[cfg(test)]
#[path = "step_read_test.rs"]
pub(crate) mod tests;
