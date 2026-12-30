//! Puts files into a folder that somebody else may have filled, without following a link that is in it.
//!
//! A checkout can hold the link `agents -> ~/Library/LaunchAgents`, and a step can make one. A copy that uses plain paths sends `agents/new.plist` to that
//! folder of the person. Here each folder on the way is opened from the one before it (`openat` with `O_NOFOLLOW`), a missing one is made in the folder that
//! is open, and the file is written, renamed or removed in the last open folder. A link on the way ends the call with one line, also when it is put there
//! while the call runs. The calls are direct system calls through `libc`; a system without them looks at the names before each step.
//!
//! - [`place_below`] moves a file, [`copy_below`] copies a folder, a file or a link, [`stream_below`] writes a stream. What is in the place stays when it
//!   is of another kind: a folder is not replaced by a file.
//! - [`put_below`] makes the place what the source is. For a folder that must become what a job made of it: where the job replaced a link by a folder, the
//!   link goes and the folder comes.
//! - [`put_open`] does the same with a source that `step_read` holds open: what was looked at is what is copied, also while a program of the job runs.
//! - [`remove_below`] removes a file, a link or an empty folder.
//!
//! A folder of the person ([`Whose::Person`]) takes no `.git`: the settings of a repository can name programs, and the next `git status` starts them.
//! On Windows azci writes results only into a new folder that it makes itself ([`results_folder`]), because there is no link of somebody else in it.

use crate::step_read::{no_file, Stands};
use std::{
    io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

/// Whether a name in the folder of a job is one of azci's own: the home and the temporary files of the job, the values of an action, the files
/// that a step writes for the next one. They are outside of the workspace on GitHub, so no artifact, cache or page takes them.
pub fn is_ours(name: &str) -> bool {
    name == ".azci-job" || name.starts_with(".azci-github-")
}

/// The most parts of the path of an output (a longer path is refused with one line).
pub const MOST_PARTS: usize = 64;

/// Whose folder the files go to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Whose {
    /// One of azci, for example the work folder of a job. A repository in it belongs to the job.
    Azci,
    /// One of the person, for example a checkout. The `.git` of a job does not come into it.
    Person,
}

/// Whether a part of the path names the `.git` of a repository on any system. This is git's own rule: `.GIT` is the same folder on a Mac, `GIT~1` and
/// `.git.` are the same on Windows.
pub fn names_git(rel: &str) -> bool {
    use gix_validate::path::component;
    let rule = component::Options { protect_windows: false, protect_hfs: true, protect_ntfs: true };
    rel.split(['/', '\\']).any(|part| matches!(component(part.as_bytes().into(), None, rule), Err(component::Error::DotGitDir)))
}

/// What a person reads who gets the files of a job without its `.git`.
pub fn git_left_out(count: usize) -> String {
    let files = if count == 1 { "1 file of a .git was left out".to_string() } else { format!("{count} files of a .git were left out") };
    format!("{files}: the settings of a repository can name programs that the next git command starts")
}

fn is_git(shown: &str) -> String {
    format!("{shown}: this is the .git of a repository, whose settings can name programs, and no file of a job goes into it")
}

/// Why a file or a folder of the person does not make room for what a job made.
fn is_theirs(shown: &Path, there: Kind) -> String {
    let (own, of_the_job) = if there == Kind::Folder { ("folder with files in it", "no folder") } else { ("file", "a folder") };
    format!("{}: this {own} is yours, and the job made something of that name that is {of_the_job}. azci removes no work of yours: move it away and copy again", shown.display())
}

/// The error with the path in front. It keeps its kind: whoever sends files to a place asks whether the disk is full.
fn at(shown: &Path, why: io::Error) -> io::Error {
    io::Error::new(why.kind(), format!("{}: {why}", shown.display()))
}

/// The time that a copied file has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Time {
    Now,
    /// That of its source. git and cargo read a file again that has another time than before.
    OfSource,
}

/// What happens to a thing that stands in the place and is of another kind, for example a link where a folder comes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Other {
    Stays,
    Goes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Folder,
    Link,
    /// A file, or something like a pipe.
    File,
}

/// Opens the name in an open folder. No program that azci starts gets the handle.
#[cfg(target_os = "linux")]
pub(crate) fn open_in(folder: &std::fs::File, name: &std::ffi::CStr, flags: libc::c_int, mode: libc::c_uint) -> io::Result<std::fs::File> {
    use std::os::fd::{AsRawFd, FromRawFd};
    // SAFETY: an open folder and a C string that lives through the call.
    let raw = unsafe { libc::openat(folder.as_raw_fd(), name.as_ptr(), flags | libc::O_CLOEXEC, mode) };
    if raw < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `raw` is a new descriptor that nothing else owns.
    Ok(unsafe { std::fs::File::from_raw_fd(raw) })
}

/// An open folder, closed when it goes.
#[cfg(unix)]
struct Dir(libc::c_int);

#[cfg(unix)]
impl Drop for Dir {
    fn drop(&mut self) {
        // SAFETY: the handle was opened by this module and is closed once.
        unsafe { libc::close(self.0) };
    }
}

#[cfg(unix)]
impl Dir {
    /// Opens the folder `name` in this one. A link is an error.
    fn open(&self, name: &std::ffi::CStr) -> io::Result<Dir> {
        // SAFETY: `self.0` is an open folder and `name` a C string that lives through the call.
        let raw = unsafe { libc::openat(self.0, name.as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC) };
        if raw < 0 { Err(io::Error::last_os_error()) } else { Ok(Dir(raw)) }
    }

    /// The same, and a folder that is missing is made.
    fn open_or_make(&self, name: &std::ffi::CStr) -> io::Result<Dir> {
        match self.open(name) {
            Err(why) if why.kind() == io::ErrorKind::NotFound => {
                // SAFETY: as above.
                let made = unsafe { libc::mkdirat(self.0, name.as_ptr(), 0o777) };
                let why = io::Error::last_os_error();
                // another copy into the same folder can be first
                if made < 0 && why.kind() != io::ErrorKind::AlreadyExists { Err(why) } else { self.open(name) }
            }
            opened => opened,
        }
    }

    /// What the system says of `name` in this folder. A link is a link, wherever it leads.
    fn look(&self, name: &std::ffi::CStr) -> io::Result<Option<libc::stat>> {
        // SAFETY: a plain struct of numbers, for which zeros are a value.
        let mut found: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: an open folder, a C string and a struct that live through the call.
        if unsafe { libc::fstatat(self.0, name.as_ptr(), &raw mut found, libc::AT_SYMLINK_NOFOLLOW) } < 0 {
            let why = io::Error::last_os_error();
            return if why.kind() == io::ErrorKind::NotFound { Ok(None) } else { Err(why) };
        }
        Ok(Some(found))
    }

    fn kind(&self, name: &std::ffi::CStr) -> io::Result<Option<Kind>> {
        Ok(self.look(name)?.map(|found| match found.st_mode & libc::S_IFMT {
            libc::S_IFDIR => Kind::Folder,
            libc::S_IFLNK => Kind::Link,
            _ => Kind::File,
        }))
    }

    /// Whether the open folder `inner` is the `.git` of this one, by whatever name it was opened: a disk can have a second name for it that no rule about
    /// names knows. The number of the disk and the number of the folder on it are compared.
    fn has_as_git(&self, inner: &Dir) -> io::Result<bool> {
        let Some(git) = self.look(c".git")? else { return Ok(false) };
        // SAFETY: a plain struct of numbers, for which zeros are a value.
        let mut opened: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: an open folder and a struct that lives through the call.
        if unsafe { libc::fstat(inner.0, &raw mut opened) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok((git.st_dev, git.st_ino) == (opened.st_dev, opened.st_ino))
    }

    /// Opens or makes the folder `name` on the way to a file. `shown` is its path for a message.
    fn step(&self, name: &std::ffi::CStr, missing: Missing, whose: Whose, shown: &Path) -> io::Result<Option<Dir>> {
        let next = if missing == Missing::Made { self.open_or_make(name) } else { self.open(name) };
        let next = match next {
            Ok(next) => next,
            Err(why) if missing == Missing::Ends && why.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(why) => return Err(blocked(shown, why)),
        };
        if whose == Whose::Person && self.has_as_git(&next).map_err(|e| at(shown, e))? {
            return Err(io::Error::other(is_git(&shown.display().to_string())));
        }
        Ok(Some(next))
    }

    /// Removes `name` from this folder: a link itself, a folder only when it is empty.
    fn unlink(&self, name: &std::ffi::CStr, kind: Kind) -> io::Result<()> {
        let flag = if kind == Kind::Folder { libc::AT_REMOVEDIR } else { 0 };
        // SAFETY: an open folder and a C string that lives through the call.
        if unsafe { libc::unlinkat(self.0, name.as_ptr(), flag) } < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
    }

    /// The names in this folder. One that could not be read is missing here, and the folder is then not empty when it is removed.
    fn names(&self) -> io::Result<Vec<std::ffi::CString>> {
        // SAFETY: the copy of the handle belongs to the stream, which closes it. An entry is read before the next call.
        unsafe {
            let copy = libc::fcntl(self.0, libc::F_DUPFD_CLOEXEC, 0);
            if copy < 0 {
                return Err(io::Error::last_os_error());
            }
            let stream = libc::fdopendir(copy);
            if stream.is_null() {
                let why = io::Error::last_os_error();
                libc::close(copy);
                return Err(why);
            }
            let mut names = Vec::new();
            loop {
                let entry = libc::readdir(stream);
                if entry.is_null() {
                    break;
                }
                let name = std::ffi::CStr::from_ptr((&raw const (*entry).d_name).cast::<libc::c_char>()).to_owned();
                if !matches!(name.as_bytes(), b"." | b"..") {
                    names.push(name);
                }
            }
            libc::closedir(stream);
            Ok(names)
        }
    }

    /// Removes `name` with all that is in it, `depth` folders below the place where it began.
    fn clear(&self, name: &std::ffi::CStr, kind: Kind, depth: usize) -> io::Result<()> {
        if kind == Kind::Folder {
            if depth > MOST_PARTS {
                return Err(io::Error::other(format!("more than {MOST_PARTS} folders in each other")));
            }
            let inner = self.open(name)?;
            for name in inner.names()? {
                if let Some(kind) = inner.kind(&name)? {
                    inner.clear(&name, kind, depth + 1)?;
                }
            }
        }
        self.unlink(name, kind)
    }
}

/// The last folder of a path, open, and the name in it.
#[cfg(unix)]
struct Way {
    held: Dir,
    last: std::ffi::CString,
    /// The path as a message shows it.
    shown: PathBuf,
}

/// Whether the folders on the way are made when they are missing.
#[cfg(unix)]
#[derive(Clone, Copy, PartialEq, Eq)]
enum Missing {
    Made,
    /// The way ends there.
    Ends,
}

/// Why a folder of the way did not open.
#[cfg(unix)]
fn blocked(shown: &Path, why: io::Error) -> io::Error {
    match why.raw_os_error() {
        Some(libc::ELOOP | libc::ENOTDIR) => io::Error::other(format!("{}: a symbolic link or a file is where a folder belongs, and azci writes into real folders only", shown.display())),
        _ => at(shown, why),
    }
}

/// Opens the folders of `rel` below `root` one by one, up to the last name. `None`: a folder is missing, and it was not to be made.
#[cfg(unix)]
fn walk(root: &Path, rel: &str, missing: Missing, whose: Whose) -> io::Result<Option<Way>> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    use std::path::Component;

    let mut names = Vec::new();
    for part in Path::new(rel).components() {
        let Component::Normal(name) = part else {
            return Err(io::Error::other(format!("{rel}: the path of an output holds a part that is no plain name")));
        };
        names.push(CString::new(name.as_bytes()).map_err(|_| io::Error::other(format!("{rel}: the path of an output holds a zero byte")))?);
    }
    if names.len() > MOST_PARTS {
        return Err(io::Error::other(format!("{rel}: the path of an output has more than {MOST_PARTS} parts")));
    }
    let Some(last) = names.pop() else {
        return Err(io::Error::other(format!("{rel}: the path of an output is empty")));
    };
    if whose == Whose::Person && names_git(rel) {
        return Err(io::Error::other(is_git(rel)));
    }
    let start = CString::new(root.as_os_str().as_bytes()).map_err(|_| io::Error::other(format!("{}: the path holds a zero byte", root.display())))?;
    // SAFETY: `start` is a C string that lives through the call.
    let raw = unsafe { libc::open(start.as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC) };
    if raw < 0 {
        return Err(at(root, io::Error::last_os_error()));
    }
    let mut held = Dir(raw);
    let mut shown = root.to_path_buf();
    for name in &names {
        shown.push(std::ffi::OsStr::from_bytes(name.as_bytes()));
        let Some(next) = held.step(name, missing, whose, &shown)? else { return Ok(None) };
        held = next;
    }
    shown.push(std::ffi::OsStr::from_bytes(last.as_bytes()));
    Ok(Some(Way { held, last, shown }))
}

/// The same with the folders on the way made.
#[cfg(unix)]
fn way_to(root: &Path, rel: &str, whose: Whose) -> io::Result<Way> {
    walk(root, rel, Missing::Made, whose)?.ok_or_else(|| io::Error::other(format!("{}: a folder on the way is gone again", root.join(rel).display())))
}

#[cfg(unix)]
impl Way {
    fn failed(&self, why: io::Error) -> io::Error {
        at(&self.shown, why)
    }

    /// Makes room for a thing of the kind `coming`: what is of another kind goes. A file or a link that a file replaces stays until then, so that a reader
    /// always finds one of the two. In a folder of the person only a link or an empty folder goes: files in a folder can be work that git does not know.
    fn make_room(&self, coming: Kind, whose: Whose) -> io::Result<()> {
        let there = self.held.kind(&self.last).map_err(|e| self.failed(e))?;
        let Some(there) = there.filter(|there| (*there == Kind::Folder) != (coming == Kind::Folder)) else { return Ok(()) };
        match (whose, there) {
            (Whose::Azci, _) => self.held.clear(&self.last, there, 0).map_err(|e| self.failed(e)),
            (Whose::Person, Kind::File) => Err(io::Error::other(is_theirs(&self.shown, there))),
            // the system removes a folder only when it is empty
            (Whose::Person, Kind::Folder | Kind::Link) => self.held.unlink(&self.last, there).map_err(|why| match why.kind() {
                io::ErrorKind::DirectoryNotEmpty => io::Error::other(is_theirs(&self.shown, there)),
                _ => self.failed(why),
            }),
        }
    }

    fn link(&self, target: &Path) -> io::Result<()> {
        use std::os::unix::ffi::OsStrExt;
        let target = std::ffi::CString::new(target.as_os_str().as_bytes()).map_err(|_| io::Error::other(format!("{}: the target of the link holds a zero byte", self.shown.display())))?;
        // a file or a link of that name goes; a folder stays, and then the link is not made
        if let Err(why) = self.held.unlink(&self.last, Kind::Link) {
            if self.held.kind(&self.last).map_err(|e| self.failed(e))?.is_some() {
                return Err(self.failed(why));
            }
        }
        // SAFETY: C strings that live through the call, and an open folder.
        if unsafe { libc::symlinkat(target.as_ptr(), self.held.0, self.last.as_ptr()) } < 0 { Err(self.failed(io::Error::last_os_error())) } else { Ok(()) }
    }

    /// Makes the file under a name of its own with `fill`, and renames it into the place: a reader never sees half of it. A link in the place is replaced.
    fn file(&self, mut fill: impl FnMut(&Dir, &std::ffi::CStr) -> io::Result<()>) -> io::Result<()> {
        let mut tries = 0;
        loop {
            let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
            let part = std::ffi::CString::new(format!(".azci-copy-{}-{nanos}", std::process::id())).expect("a name without a zero byte");
            tries += 1;
            match fill(&self.held, &part) {
                // two copies into one folder began in the same moment: the name belongs to the other one
                Err(why) if why.kind() == io::ErrorKind::AlreadyExists && tries < 100 => continue,
                Err(why) if why.kind() == io::ErrorKind::AlreadyExists => return Err(self.failed(why)),
                filled => {
                    // SAFETY: two C strings that live through the call, and an open folder.
                    let done = filled.and_then(|()| if unsafe { libc::renameat(self.held.0, part.as_ptr(), self.held.0, self.last.as_ptr()) } < 0 { Err(io::Error::last_os_error()) } else { Ok(()) });
                    return done.map_err(|why| {
                        // drop: the first error is the one that is told
                        let _ = self.held.unlink(&part, Kind::File);
                        self.failed(why)
                    });
                }
            }
        }
    }
}

/// Writes a new file `part` in the open folder.
#[cfg(unix)]
fn write_new<R: io::Read + ?Sized>(held: &Dir, part: &std::ffi::CStr, input: &mut R, mode: u32, time: Option<std::time::SystemTime>) -> io::Result<()> {
    use std::os::{fd::{FromRawFd, OwnedFd}, unix::fs::PermissionsExt};
    // SAFETY: an open folder and a C string; O_EXCL and O_NOFOLLOW keep the name from being a link that was there.
    let raw = unsafe { libc::openat(held.0, part.as_ptr(), libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC, 0o600) };
    if raw < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `raw` is a new descriptor that nothing else owns.
    let mut out = std::fs::File::from(unsafe { OwnedFd::from_raw_fd(raw) });
    io::copy(input, &mut out)?;
    if let Some(time) = time {
        // drop: git and cargo read a file with another time once more, and that is all
        let _ = out.set_times(std::fs::FileTimes::new().set_modified(time));
    }
    out.set_permissions(std::fs::Permissions::from_mode(mode))
}

/// Copies the first `size` bytes of an open file as the new file `part` in the open folder: a file that grows while it is read has an end. On a disk of macOS both share their blocks until one of them changes, so a big work
/// folder is copied at once.
#[cfg(unix)]
fn copy_new(held: &Dir, part: &std::ffi::CStr, mut source: &std::fs::File, size: u64, mode: u32, time: Option<std::time::SystemTime>) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        use std::os::fd::AsRawFd;
        // SAFETY: an open file, an open folder and a C string that lives through the call.
        if unsafe { libc::fclonefileat(source.as_raw_fd(), held.0, part.as_ptr(), 0) } == 0 {
            // SAFETY: the same folder and name; the file is the new one from the line above.
            let marked = unsafe {
                libc::fchmodat(held.0, part.as_ptr(), mode as libc::mode_t, libc::AT_SYMLINK_NOFOLLOW) == 0
                    && (time.is_some() || libc::utimensat(held.0, part.as_ptr(), std::ptr::null(), libc::AT_SYMLINK_NOFOLLOW) == 0)
            };
            return if marked { Ok(()) } else { Err(io::Error::last_os_error()) };
        }
        // a disk that shares no blocks made no file: the bytes are copied. A name that is taken is an error there as well.
    }
    io::Seek::rewind(&mut source)?;
    write_new(held, part, &mut io::Read::take(source, size), mode, time)
}

/// Moves the file `from` to `rel` below the folder `root`, making the folders of `rel` that are missing. Where `rel` names a link, the
/// link is replaced and not followed. A folder moves with all that is in it, but only on the same disk: to another one it is an error, and `from` stays whole.
#[cfg(unix)]
pub fn place_below(root: &Path, rel: &str, from: &Path, whose: Whose) -> Result<(), String> {
    use std::os::unix::ffi::OsStrExt;
    let way = way_to(root, rel, whose).map_err(|e| e.to_string())?;
    let source = std::ffi::CString::new(from.as_os_str().as_bytes()).map_err(|_| format!("{}: the path holds a zero byte", from.display()))?;
    // SAFETY: both names are C strings that live through the call, and `held.0` is an open folder.
    if unsafe { libc::renameat(libc::AT_FDCWD, source.as_ptr(), way.held.0, way.last.as_ptr()) } == 0 {
        return Ok(());
    }
    match io::Error::last_os_error() {
        // another disk, or Landlock before Linux 5.19, which has no right for a move into another folder: the file is copied and the source goes
        why if why.kind() == io::ErrorKind::CrossesDevices => {
            copied(root, rel, from, whose, Other::Stays, Time::OfSource).map_err(|e| e.to_string())?;
            std::fs::remove_file(from).map_err(|e| at(from, e).to_string())
        }
        why => Err(way.failed(why).to_string()),
    }
}

/// Copies the entry `from` (a folder without what is in it, a file or a link, not followed) to `rel` below the folder `root`. A folder does not take the
/// place of a link, and a file not that of a folder.
pub fn copy_below(root: &Path, rel: &str, from: &Path, whose: Whose) -> Result<(), String> {
    copy_below_io(root, rel, from, whose).map_err(|e| e.to_string())
}

/// The same with an error that keeps its kind, for example that the disk is full.
pub fn copy_below_io(root: &Path, rel: &str, from: &Path, whose: Whose) -> io::Result<()> {
    copied(root, rel, from, whose, Other::Stays, Time::Now)
}

/// Makes `rel` below the folder `root` what `from` is: a folder without what is in it, a file or a link. What is there and is of another kind goes first,
/// a folder with all that is in it. A link on the way to `rel` is refused as in [`copy_below`]. In a folder of the person a file, and a folder that is not
/// empty, stay instead: `src/notes.txt` can be there although git does not know it, and the job made a file `src`.
pub fn put_below(root: &Path, rel: &str, from: &Path, whose: Whose, time: Time) -> Result<(), String> {
    copied(root, rel, from, whose, Other::Goes, time).map_err(|e| e.to_string())
}

/// Makes the folder `rel` below the folder `root`, and those on the way to it.
#[cfg(unix)]
pub fn make_below(root: &Path, rel: &str, whose: Whose) -> Result<(), String> {
    way_to(root, rel, whose).and_then(|way| way.held.step(&way.last, Missing::Made, whose, &way.shown)).map(|_| ()).map_err(|e| e.to_string())
}

#[cfg(unix)]
fn copied(root: &Path, rel: &str, from: &Path, whose: Whose, other: Other, time: Time) -> io::Result<()> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let unread = |e: io::Error| at(from, e);
    let meta = std::fs::symlink_metadata(from).map_err(unread)?;
    let way = way_to(root, rel, whose)?;
    let kind = if meta.is_dir() { Kind::Folder } else if meta.file_type().is_symlink() { Kind::Link } else { Kind::File };
    if other == Other::Goes {
        way.make_room(kind, whose)?;
    }
    match kind {
        Kind::Folder => way.held.step(&way.last, Missing::Made, whose, &way.shown).map(|_| ()),
        Kind::Link => way.link(&std::fs::read_link(from).map_err(unread)?),
        Kind::File => {
            // a link that came in the meantime is not followed, and a pipe does not hold azci
            let source = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(from).map_err(unread)?;
            let meta = source.metadata().map_err(unread)?;
            if !meta.is_file() {
                return Err(io::Error::other(format!("{} is no file, no folder and no link", from.display())));
            }
            let modified = if time == Time::OfSource { meta.modified().ok() } else { None };
            way.file(|held, part| copy_new(held, part, &source, meta.len(), meta.permissions().mode() & 0o777, modified))
        }
    }
}

/// [`put_below`] for what `step_read` holds open. A pipe, a socket or a device is refused.
pub(crate) fn put_open(root: &Path, rel: &str, what: Stands, whose: Whose, time: Time) -> Result<(), String> {
    put_held(root, rel, what, whose, Other::Goes, time)
}

/// The same, and `other` says what becomes of a thing of another kind in the place.
#[cfg(unix)]
pub(crate) fn put_held(root: &Path, rel: &str, what: Stands, whose: Whose, other: Other, time: Time) -> Result<(), String> {
    let told = |e: io::Error| e.to_string();
    let place = |kind| {
        let way = way_to(root, rel, whose).map_err(told)?;
        if other == Other::Goes {
            way.make_room(kind, whose).map_err(told)?;
        }
        Ok::<Way, String>(way)
    };
    match what {
        Stands::Folder(_) => {
            let way = place(Kind::Folder)?;
            way.held.step(&way.last, Missing::Made, whose, &way.shown).map(|_| ()).map_err(told)
        }
        Stands::Link(target) => place(Kind::Link)?.link(&target).map_err(told),
        Stands::File(open) => {
            let modified = if time == Time::OfSource { open.modified } else { None };
            place(Kind::File)?.file(|held, part| copy_new(held, part, open.held(), open.size, open.mode, modified)).map_err(told)
        }
        Stands::Other(shown) => Err(no_file(&shown)),
        Stands::Nothing => Err("it is not there".to_string()),
    }
}

/// Writes what `input` gives to the file `rel` below a folder of azci through open folders. A link in the place of the file is replaced.
#[cfg(unix)]
pub fn stream_below(root: &Path, rel: &str, input: &mut dyn io::Read, mode: u32) -> Result<(), String> {
    // a name that is taken is an error before the first byte is read, so another name gets all of them
    way_to(root, rel, Whose::Azci).and_then(|way| way.file(|held, part| write_new(held, part, &mut *input, mode, None))).map_err(|e| e.to_string())
}

/// Removes `rel` below a folder of azci: a file, a link itself, or an empty folder. A folder that still holds something stays, and a path that is not
/// there is fine. A link on the way is refused: what it leads to belongs to somebody else.
#[cfg(unix)]
pub fn remove_below(root: &Path, rel: &str) -> Result<(), String> {
    let Some(way) = walk(root, rel, Missing::Ends, Whose::Azci).map_err(|e| e.to_string())? else { return Ok(()) };
    let Some(kind) = way.held.kind(&way.last).map_err(|e| way.failed(e).to_string())? else { return Ok(()) };
    match way.held.unlink(&way.last, kind) {
        Err(why) if !matches!(why.kind(), io::ErrorKind::NotFound | io::ErrorKind::DirectoryNotEmpty) => Err(way.failed(why).to_string()),
        _ => Ok(()),
    }
}

/// Moves the file `from` to `rel` below the folder `root` (a platform without `openat`: the folders are checked by name).
#[cfg(not(unix))]
pub fn place_below(root: &Path, rel: &str, from: &Path, whose: Whose) -> Result<(), String> {
    real_way(root, rel, whose)?;
    let target = root.join(rel);
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    std::fs::rename(from, &target).map_err(|e| format!("{}: {e}", target.display()))
}

/// The checks before a step of the calls below: real folders on the way, and no `.git` in a folder of the person.
#[cfg(not(unix))]
fn real_way(root: &Path, rel: &str, whose: Whose) -> Result<(), String> {
    if whose == Whose::Person && names_git(rel) {
        return Err(is_git(rel));
    }
    crate::cache_step::real_folders_below(root, rel)
}

/// What a path is on a system without `openat`. A junction of Windows is a link as well.
#[cfg(not(unix))]
fn kind_at(path: &Path) -> Result<Option<Kind>, String> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => Ok(Some(Kind::Link)),
        Ok(meta) => Ok(Some(if meta.is_dir() { Kind::Folder } else { Kind::File })),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// Removes a link and not what it leads to: Windows has links to files and links to folders.
#[cfg(not(unix))]
fn remove_link(path: &Path) -> Result<(), String> {
    std::fs::remove_file(path).or_else(|_| std::fs::remove_dir(path)).map_err(|e| format!("{}: {e}", path.display()))
}

/// Makes room at `rel` for a thing of the kind `coming`, and gives its path.
#[cfg(not(unix))]
fn ready(root: &Path, rel: &str, coming: Kind, whose: Whose, other: Other) -> io::Result<PathBuf> {
    let told = |why: String| io::Error::other(why);
    real_way(root, rel, whose).map_err(told)?;
    let target = root.join(rel);
    let failed = |e: io::Error| at(&target, e);
    match (kind_at(&target).map_err(told)?, other) {
        // a file in the place of a link is a new file, never one written through it
        (Some(Kind::Link), Other::Goes) => remove_link(&target).map_err(told)?,
        (Some(Kind::Link), Other::Stays) if coming != Kind::Folder => remove_link(&target).map_err(told)?,
        (Some(Kind::Link), Other::Stays) => return Err(told(format!("{}: a symbolic link is where a folder belongs", target.display()))),
        (Some(there @ Kind::Folder), Other::Goes) if coming != Kind::Folder => match whose {
            Whose::Azci => std::fs::remove_dir_all(&target).map_err(failed)?,
            Whose::Person => std::fs::remove_dir(&target).map_err(|e| if e.kind() == io::ErrorKind::DirectoryNotEmpty { told(is_theirs(&target, there)) } else { failed(e) })?,
        },
        (Some(there @ Kind::File), Other::Goes) if coming == Kind::Folder => match whose {
            Whose::Azci => std::fs::remove_file(&target).map_err(failed)?,
            Whose::Person => return Err(told(is_theirs(&target, there))),
        },
        _ => {}
    }
    if let Some(parent) = target.parent().filter(|_| coming == Kind::File) {
        std::fs::create_dir_all(parent).map_err(failed)?;
    }
    Ok(target)
}

/// Gives the copy of a file the time of its source.
#[cfg(not(unix))]
fn of_source(target: &Path, modified: Option<std::time::SystemTime>) {
    if let Some(modified) = modified {
        // drop: git and cargo read a file with another time once more, and that is all
        let _ = std::fs::File::options().write(true).open(target).and_then(|file| file.set_times(std::fs::FileTimes::new().set_modified(modified)));
    }
}

#[cfg(not(unix))]
fn link_not_copied(rel: &str) -> String {
    format!("{rel}: a link is not copied on this system")
}

#[cfg(not(unix))]
fn copied(root: &Path, rel: &str, from: &Path, whose: Whose, other: Other, time: Time) -> io::Result<()> {
    let told = |why: String| io::Error::other(why);
    let kind = kind_at(from).map_err(told)?.ok_or_else(|| told(format!("{}: not there", from.display())))?;
    let target = ready(root, rel, kind, whose, other)?;
    let failed = |e: io::Error| at(&target, e);
    match kind {
        Kind::Folder => std::fs::create_dir_all(&target).map_err(failed),
        Kind::Link => Err(told(link_not_copied(rel))),
        Kind::File => {
            std::fs::copy(from, &target).map_err(failed)?;
            if time == Time::OfSource {
                of_source(&target, std::fs::metadata(from).and_then(|meta| meta.modified()).ok());
            }
            Ok(())
        }
    }
}

/// The one behind [`put_open`]. A link, a pipe, a socket or a device is refused.
#[cfg(not(unix))]
pub(crate) fn put_held(root: &Path, rel: &str, what: Stands, whose: Whose, other: Other, time: Time) -> Result<(), String> {
    let place = |kind| ready(root, rel, kind, whose, other).map_err(|e| e.to_string());
    match what {
        Stands::Folder(_) => {
            let target = place(Kind::Folder)?;
            std::fs::create_dir_all(&target).map_err(|e| at(&target, e).to_string())
        }
        Stands::Link(_) => Err(link_not_copied(rel)),
        Stands::File(open) => {
            let (target, modified) = (place(Kind::File)?, open.modified);
            let mut room = u64::MAX;
            open.copy_to(&target, &mut room)?;
            if time == Time::OfSource {
                of_source(&target, modified);
            }
            Ok(())
        }
        Stands::Other(shown) => Err(no_file(&shown)),
        Stands::Nothing => Err("it is not there".to_string()),
    }
}

/// Makes the folder `rel` below the folder `root` (a platform without `openat`: the folders are checked by name).
#[cfg(not(unix))]
pub fn make_below(root: &Path, rel: &str, whose: Whose) -> Result<(), String> {
    real_way(root, rel, whose)?;
    let target = root.join(rel);
    if kind_at(&target)? == Some(Kind::Link) {
        return Err(format!("{}: a symbolic link is where a folder belongs", target.display()));
    }
    std::fs::create_dir_all(&target).map_err(|e| format!("{}: {e}", target.display()))
}

/// Removes `rel` below the folder `root` (a platform without `openat`: the folders are checked by name).
#[cfg(not(unix))]
pub fn remove_below(root: &Path, rel: &str) -> Result<(), String> {
    crate::cache_step::real_folders_below(root, rel)?;
    let target = root.join(rel);
    let gone = match kind_at(&target)? {
        None => return Ok(()),
        Some(Kind::Link) => return remove_link(&target),
        Some(Kind::Folder) => std::fs::remove_dir(&target),
        Some(Kind::File) => std::fs::remove_file(&target),
    };
    match gone {
        Err(why) if !matches!(why.kind(), io::ErrorKind::NotFound | io::ErrorKind::DirectoryNotEmpty) => Err(format!("{}: {why}", target.display())),
        _ => Ok(()),
    }
}

/// Writes what `input` gives to the file `rel` below the folder `root` (a platform without `openat`: the folders are checked by name).
#[cfg(not(unix))]
pub fn stream_below(root: &Path, rel: &str, input: &mut dyn io::Read, _mode: u32) -> Result<(), String> {
    crate::cache_step::real_folders_below(root, rel)?;
    let target = root.join(rel);
    let failed = |e: io::Error| format!("{}: {e}", target.display());
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(failed)?;
    }
    // a step can have left a link of this name, and the file would be written where it leads
    if kind_at(&target)? == Some(Kind::Link) {
        remove_link(&target)?;
    }
    let mut out = std::fs::File::create(&target).map_err(failed)?;
    io::copy(input, &mut out).map(|_| ()).map_err(failed)
}

/// `path` below `folder` as one plain path: `.` and doubled slashes go. For the calls above, which take plain names only.
pub fn joined(folder: &str, path: &str) -> String {
    folder.split('/').chain(path.split('/')).filter(|part| !part.is_empty() && *part != ".").collect::<Vec<_>>().join("/")
}

/// The first link on the way from `root` to `rel` (the path itself or a folder before it), when there is one. A step can leave a link
/// that names any place of this machine. For a message before anything is done: what is read there is read through `step_read`.
pub fn link_on_the_way(root: &Path, rel: &str) -> Option<PathBuf> {
    let mut at = root.to_path_buf();
    for part in rel.split('/').filter(|p| !p.is_empty() && *p != ".") {
        at.push(part);
        if std::fs::symlink_metadata(&at).is_ok_and(|meta| meta.file_type().is_symlink()) {
            return Some(at);
        }
    }
    None
}

/// Refuses a folder for results that is reached through a link of the project. The person writes `--out dist`, and `dist` can be a link that came with the
/// checkout. A folder that is not below `here`, the current one, is taken as it was written.
fn named_folder(here: &Path, dir: &Path) -> Result<(), String> {
    let Some(below) = (if dir.is_absolute() { dir.strip_prefix(here).ok() } else { Some(dir) }) else { return Ok(()) };
    let mut at = here.to_path_buf();
    for part in below.components() {
        at.push(part);
        if std::fs::symlink_metadata(&at).is_ok_and(|meta| meta.file_type().is_symlink()) {
            return Err(format!("{}: {} is a link, and the files would go to where it leads", dir.display(), at.display()));
        }
    }
    Ok(())
}

/// The same before a job begins that will write its results there. On Windows the folder has to be a new one ([`results_folder`]).
pub fn named_results(dir: &Path) -> Result<(), String> {
    if cfg!(not(unix)) && std::fs::symlink_metadata(dir).is_ok() {
        return Err(not_new(dir));
    }
    named_here(dir)
}

/// [`named_folder`] for the current folder.
pub fn named_here(dir: &Path) -> Result<(), String> {
    named_folder(&current()?, dir)
}

fn not_new(dir: &Path) -> String {
    format!("{} is there already: on Windows azci writes results only into a new folder that it makes itself, so name one that is not there", dir.display())
}

/// Makes the folder that results are written to. One of the person has to be new on Windows, where azci checks for links by name: another program could put a
/// link into a folder that was there before.
pub fn results_folder(dir: &Path, whose: Whose) -> Result<(), String> {
    let failed = |e: io::Error| format!("{}: {e}", dir.display());
    if cfg!(unix) || whose == Whose::Azci {
        return std::fs::create_dir_all(dir).map_err(failed);
    }
    if let Some(parent) = dir.parent() {
        std::fs::create_dir_all(parent).map_err(failed)?;
    }
    std::fs::create_dir(dir).map_err(|e| if e.kind() == io::ErrorKind::AlreadyExists { not_new(dir) } else { failed(e) })
}

/// The folder and the name of a file that the person named. `here` is the current folder: a link in it that leads to the folder of the file is refused as in
/// [`named_folder`].
fn named_file<'a>(here: &Path, to: &'a Path) -> Result<(&'a Path, &'a str), String> {
    let name = to.file_name().and_then(|name| name.to_str()).ok_or_else(|| format!("{}: this names no file", to.display()))?;
    let folder = to.parent().filter(|folder| !folder.as_os_str().is_empty()).unwrap_or(Path::new("."));
    named_folder(here, folder)?;
    Ok((folder, name))
}

fn current() -> Result<PathBuf, String> {
    std::env::current_dir().map_err(|e| format!("the current folder: {e}"))
}

/// Copies a file to a path that the person named. A link at that path is replaced by the file: it can have come with the checkout.
pub fn copy_to(from: &Path, to: &Path) -> Result<(), String> {
    let (folder, name) = named_file(&current()?, to)?;
    copy_below(folder, name, from, Whose::Person)
}

/// Writes a text to a path that the person named, in the way of [`copy_to`].
pub fn write_to(to: &Path, text: &str) -> Result<(), String> {
    let (folder, name) = named_file(&current()?, to)?;
    stream_below(folder, name, &mut text.as_bytes(), mode_of_the_person())
}

/// Refuses a link in the place of a file of azci itself. `azci.json -> ../../.zshrc` can have come with the checkout: azci neither reads the file it leads to nor
/// puts a file in the place of the link, and the error names both.
pub fn no_link(at: &Path) -> Result<(), String> {
    match std::fs::symlink_metadata(at) {
        Ok(meta) if meta.file_type().is_symlink() => {
            let to = std::fs::read_link(at).map_or_else(|_| "another place".to_string(), |to| crate::textfmt::one_line(&to.display().to_string(), 200));
            Err(format!("{} is a link to {to}: azci takes only a file here, so remove the link", at.display()))
        }
        _ => Ok(()),
    }
}

/// Writes a file of azci itself into a checkout, such as `regress/baseline.toml`. A link at its name or in the folder in front of it is an error.
pub fn write_own(to: &Path, text: &str) -> Result<(), String> {
    no_link(to)?;
    write_to(to, text)
}

/// [`write_own`] for a file that must not be there yet, such as the first `azci.json`: the system makes the file or refuses, and it follows no link.
pub fn write_first(to: &Path, text: &str) -> Result<(), String> {
    named_file(&current()?, to)?;
    no_link(to)?;
    let failed = |e: io::Error| format!("{}: {e}", to.display());
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(to).map_err(failed)?;
    io::Write::write_all(&mut file, text.as_bytes()).map_err(failed)
}

/// The rights of a new file in a folder of the person, by the umask that azci was started with.
pub fn mode_of_the_person() -> u32 {
    0o666 & !crate::private::user_umask(std::env::var(crate::private::UMASK_VARIABLE).ok().as_deref(), 0o077)
}

#[cfg(test)]
#[path = "step_place_test.rs"]
mod tests;
