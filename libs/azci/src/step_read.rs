//! Reads what stands in the folder of a job through open folders, so what was looked at is what is read.
//!
//! A program of the job that still runs can put a pipe or a link in the place of a file between a look at the name and its opening: the pipe
//! holds azci for ever, the link gives it a file of this machine. Here each folder on the way is opened below the one before it and held, a
//! link is refused, an open returns at once also for a pipe, and the kind, the size and the mode are those of the open file. Of a file that grows azci
//! reads the bytes that it had when it was opened. The folder of the job itself has to be a folder too, and no link to one. The rest of azci sees `below`, `file`, `text_inside` and
//! `remove_below`; what opens and lists is in [`Folder`], once for each kind of system. The one for a system without `openat` looks at the names.

use std::{
    ffi::{OsStr, OsString},
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    time::SystemTime,
};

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
    #[cfg(unix)]
    held: fs::File,
    #[cfg(not(unix))]
    path: PathBuf,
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

#[cfg(unix)]
impl Folder {
    /// Opens the folder where a way begins. Its own path is azci's, so a link in it is followed.
    fn open(root: &Path) -> Result<Folder, String> {
        Folder::open_with(root, 0)
    }

    /// Opens the folder of a job. A link in its place is refused.
    fn of_job(root: &Path) -> Result<Folder, String> {
        Folder::open_with(root, libc::O_NOFOLLOW)
    }

    fn open_with(root: &Path, more: libc::c_int) -> Result<Folder, String> {
        use std::os::unix::fs::OpenOptionsExt;
        let held = fs::OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY | more).open(root).map_err(|e| crate::fsio::io_error(root, &e))?;
        Ok(Folder { held, shown: PathBuf::new() })
    }

    fn look(&self, name: &OsStr) -> Result<Stands, String> {
        use std::os::unix::ffi::OsStrExt;
        let shown = self.shown.join(name);
        let failed = |e: io::Error| crate::fsio::io_error(&shown, &e);
        let called = std::ffi::CString::new(name.as_bytes()).map_err(|_| format!("{}: a zero byte in the name", shown.display()))?;
        let file = match crate::step_place::open_in(&self.held, &called, libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY, 0) {
            Ok(file) => file,
            Err(e) => {
                return match e.raw_os_error() {
                    Some(libc::ELOOP | libc::EMLINK) => self.leads(&called).map(Stands::Link).map_err(failed),
                    Some(libc::ENOENT) => Ok(Stands::Nothing),
                    // a socket
                    Some(libc::ENXIO | libc::EOPNOTSUPP) => Ok(Stands::Other(shown)),
                    _ => Err(failed(e)),
                }
            }
        };
        let meta = file.metadata().map_err(failed)?;
        if meta.is_dir() {
            Ok(Stands::Folder(Folder { held: file, shown }))
        } else if meta.is_file() {
            Ok(Stands::File(Open::of(file, &meta, shown)))
        } else {
            Ok(Stands::Other(shown))
        }
    }

    /// What the link of this name names.
    fn leads(&self, name: &std::ffi::CStr) -> io::Result<PathBuf> {
        use std::os::{fd::AsRawFd, unix::ffi::OsStringExt};
        let mut target = vec![0u8; libc::PATH_MAX as usize];
        // SAFETY: an open folder, a C string, and room for as many bytes as the call is told.
        let read = unsafe { libc::readlinkat(self.held.as_raw_fd(), name.as_ptr(), target.as_mut_ptr().cast(), target.len()) };
        target.truncate(usize::try_from(read).map_err(|_| io::Error::last_os_error())?);
        Ok(PathBuf::from(OsString::from_vec(target)))
    }

    /// The names in it, in their order.
    pub fn names(&self) -> Result<Vec<OsString>, String> {
        use std::os::{fd::IntoRawFd, unix::ffi::OsStrExt};
        let failed = |e: io::Error| crate::fsio::io_error(&self.shown, &e);
        // the listing has a place of its own in the folder, so it is opened once more
        let again = crate::step_place::open_in(&self.held, c".", libc::O_RDONLY | libc::O_DIRECTORY, 0).map_err(failed)?;
        let raw = again.into_raw_fd();
        // SAFETY: `raw` is an open folder that nothing else owns; the stream owns it from here on.
        let stream = unsafe { libc::fdopendir(raw) };
        if stream.is_null() {
            let why = io::Error::last_os_error();
            // SAFETY: the stream was not made, so the folder is still this function's.
            unsafe { libc::close(raw) };
            return Err(failed(why));
        }
        let mut names = Vec::new();
        let end = loop {
            set_no_error();
            // SAFETY: an open stream that only this function reads.
            let entry = unsafe { libc::readdir(stream) };
            if entry.is_null() {
                break io::Error::last_os_error();
            }
            // SAFETY: the name of an entry is a C string that stands until the next call.
            let name = OsStr::from_bytes(unsafe { std::ffi::CStr::from_ptr((*entry).d_name.as_ptr()) }.to_bytes());
            if name != "." && name != ".." {
                names.push(name.to_os_string());
            }
        };
        // SAFETY: the stream is closed once, and its folder with it.
        unsafe { libc::closedir(stream) };
        if end.raw_os_error().is_some_and(|code| code != 0) {
            return Err(failed(end));
        }
        names.sort_unstable();
        Ok(names)
    }

    fn unlink(&self, name: &OsStr, folder: bool) -> io::Result<()> {
        use std::os::{fd::AsRawFd, unix::ffi::OsStrExt};
        let name = std::ffi::CString::new(name.as_bytes())?;
        // SAFETY: an open folder and a C string that lives through the call.
        let gone = unsafe { libc::unlinkat(self.held.as_raw_fd(), name.as_ptr(), if folder { libc::AT_REMOVEDIR } else { 0 }) };
        if gone < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
    }
}

/// `readdir` says an error and the end in the same way, but for the number of the error.
#[cfg(unix)]
fn set_no_error() {
    // SAFETY: the number of the last error belongs to this thread.
    unsafe {
        #[cfg(any(target_os = "linux", target_os = "emscripten"))]
        let number = libc::__errno_location();
        #[cfg(target_os = "android")]
        let number = libc::__errno();
        #[cfg(any(target_vendor = "apple", target_os = "freebsd"))]
        let number = libc::__error();
        *number = 0;
    }
}

#[cfg(not(unix))]
impl Folder {
    fn open(root: &Path) -> Result<Folder, String> {
        Ok(Folder { path: root.to_path_buf(), shown: PathBuf::new() })
    }

    fn of_job(root: &Path) -> Result<Folder, String> {
        // a junction of Windows counts as a link here
        if fs::symlink_metadata(root).map_err(|e| crate::fsio::io_error(root, &e))?.file_type().is_symlink() {
            return Err(format!("{} is a link", root.display()));
        }
        Folder::open(root)
    }

    fn look(&self, name: &OsStr) -> Result<Stands, String> {
        let (path, shown) = (self.path.join(name), self.shown.join(name));
        let failed = |e: io::Error| crate::fsio::io_error(&shown, &e);
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Stands::Nothing),
            Err(e) => return Err(failed(e)),
        };
        if meta.file_type().is_symlink() {
            return fs::read_link(&path).map(Stands::Link).map_err(failed);
        }
        if meta.is_dir() {
            return Ok(Stands::Folder(Folder { path, shown }));
        }
        if !meta.is_file() {
            return Ok(Stands::Other(shown));
        }
        let file = fs::File::open(&path).map_err(failed)?;
        let meta = file.metadata().map_err(failed)?;
        Ok(Stands::File(Open::of(file, &meta, shown)))
    }

    pub fn names(&self) -> Result<Vec<OsString>, String> {
        let failed = |e: io::Error| crate::fsio::io_error(&self.shown, &e);
        let mut names = fs::read_dir(&self.path).map_err(failed)?.map(|entry| entry.map(|entry| entry.file_name())).collect::<io::Result<Vec<_>>>().map_err(failed)?;
        names.sort_unstable();
        Ok(names)
    }

    fn unlink(&self, name: &OsStr, folder: bool) -> io::Result<()> {
        let path = self.path.join(name);
        if folder { fs::remove_dir(path) } else { fs::remove_file(path) }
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
