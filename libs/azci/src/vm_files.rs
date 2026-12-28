//! What goes into a virtual machine and comes out of it: the files that changed, as a stream. No folder is shared.
//!
//! Each side keeps a [`List`] of what both have. Before a step this machine sends what changed here since then, and after it the machine sends what the
//! step changed. The side that gets files writes them below the folders of its [`Place`]s and nowhere else.
//!
//! **What comes out of a machine is hostile.** Its kernel can be in the hands of the job, so the rules of the box inside count for nothing here: every
//! path is looked at again (`Place::may_come`), no link is followed on the way to a file, a new file is always a new one and never written into
//! what is there, set-id bits are dropped, and the bytes and files are counted against the limits of the job.

use std::{
    collections::BTreeMap,
    ffi::{CString, OsStr},
    fmt, fs,
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::{ffi::OsStrExt, fs::{MetadataExt, OpenOptionsExt}},
    },
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

/// The longest path and the longest link that the kernel takes.
const LONGEST: usize = 4095;
const LONGEST_NAME: usize = 255;
const DEEPEST: usize = 512;

/// A folder that both sides have, at another path each.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    pub folder: PathBuf,
    /// What the job writes there and in which parts it does not, by their paths below the folder. The longest one that fits counts.
    pub rules: Vec<(PathBuf, Way)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Way {
    /// What the job changes comes out again.
    Both,
    /// The job reads it. A change stays in the machine.
    In,
}

impl Place {
    /// Whether what a step did to `path` comes out.
    fn way(&self, path: &Path) -> Way {
        let fits = self.rules.iter().filter(|(rule, _)| path.starts_with(rule));
        // of two rules for one path the closed one counts
        fits.max_by_key(|(rule, way)| (rule.components().count(), *way == Way::In)).map_or(Way::In, |(_, way)| *way)
    }

    /// Whether something else may stand at `path` afterwards: not at a place that a rule names or that lies on the way to one.
    fn is_fixed(&self, path: &Path) -> bool {
        self.rules.iter().any(|(rule, _)| rule.starts_with(path))
    }
}

/// What a file was when both sides had the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seen {
    kind: Kind,
    mode: u32,
    size: u64,
    changed: (i64, i64),
    /// The time that no program sets. Not for a folder: it changes with each file in it.
    touched: (i64, i64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Kind {
    Folder,
    File,
    Link,
}

/// All files of the places: by the number of the place and the path below it, so that a folder comes before what is in it.
pub type List = BTreeMap<(usize, PathBuf), Seen>;

/// Why files did not get to the other side.
#[derive(Debug)]
pub enum Broken {
    /// The other side ended, or this disk is full.
    Io(io::Error),
    /// The other side sent what it may not send.
    NotAllowed { path: PathBuf, why: &'static str },
    /// It sent more than the job may have.
    TooMuch,
    /// It sent something else.
    NotKnown(&'static str),
}

impl From<io::Error> for Broken {
    fn from(e: io::Error) -> Broken {
        Broken::Io(e)
    }
}

impl fmt::Display for Broken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Broken::Io(e) => write!(f, "the files of the job: {e}"),
            Broken::NotAllowed { path, why } => write!(f, "the machine of the job sent {}, and {why}", path.display()),
            Broken::TooMuch => f.write_str("the machine of the job sent more files than the job may have"),
            Broken::NotKnown(what) => write!(f, "the machine of the job sent {what}"),
        }
    }
}

/// What one stream may bring.
#[derive(Clone, Copy, Debug)]
pub struct Most {
    pub bytes: u64,
    pub files: u64,
}

fn named(path: &Path, e: &io::Error) -> io::Error {
    io::Error::new(e.kind(), format!("{}: {e}", path.display()))
}

/// Looks at all files of the places. What is neither a folder, a file nor a link belongs to one side only.
pub fn look(places: &[Place]) -> io::Result<List> {
    let mut list = List::new();
    for (number, place) in places.iter().enumerate() {
        let mut todo = vec![PathBuf::new()];
        while let Some(below) = todo.pop() {
            let at = place.folder.join(&below);
            for entry in fs::read_dir(&at).map_err(|e| named(&at, &e))? {
                let entry = entry?;
                let meta = match entry.metadata() {
                    Ok(meta) => meta,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                    Err(e) => return Err(named(&entry.path(), &e)),
                };
                let path = below.join(entry.file_name());
                let kind = if meta.is_dir() {
                    todo.push(path.clone());
                    Kind::Folder
                } else if meta.is_file() {
                    Kind::File
                } else if meta.is_symlink() {
                    Kind::Link
                } else {
                    continue;
                };
                let times = |of: (i64, i64)| if kind == Kind::Folder { (0, 0) } else { of };
                let size = if kind == Kind::Folder { 0 } else { meta.len() };
                list.insert((number, path), Seen { kind, mode: meta.mode() & 0o777, size, changed: times((meta.mtime(), meta.mtime_nsec())), touched: times((meta.ctime(), meta.ctime_nsec())) });
            }
        }
    }
    Ok(list)
}

/// The bytes and the number of what differs between two lists.
pub fn differs(before: &List, now: &List) -> (u64, u64) {
    let gone = before.keys().filter(|path| !now.contains_key(*path)).count() as u64;
    now.iter().filter(|(path, seen)| before.get(*path) != Some(seen)).fold((0, gone), |(bytes, files), (_, seen)| (bytes + seen.size, files + 1))
}

/// Which changes go over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Send {
    /// Into the machine: all of them.
    All,
    /// Out of it: what the job may write.
    Written,
}

const END: u8 = 0;
const FOLDER: u8 = 1;
const FILE: u8 = 2;
const LINK: u8 = 3;
const GONE: u8 = 4;

/// Sends what is another thing in `now` than in `before`: first what is gone, the inner ones first, and then the rest.
pub fn send(to: &mut dyn Write, places: &[Place], before: &List, now: &List, which: Send) -> io::Result<()> {
    let goes = |(number, path): &(usize, PathBuf)| which == Send::All || places.get(*number).is_some_and(|place| place.way(path) == Way::Both && !place.is_fixed(path));
    // a thing of another kind goes before the new one comes
    let gone = before.iter().rev().filter(|(at, seen)| now.get(*at).is_none_or(|new| new.kind != seen.kind));
    for (at, _) in gone.filter(|(at, _)| goes(at)) {
        name(to, GONE, at)?;
    }
    for (at, seen) in now.iter().filter(|(at, seen)| before.get(*at) != Some(seen) && goes(at)) {
        let path = places[at.0].folder.join(&at.1);
        match seen.kind {
            Kind::Folder => {
                name(to, FOLDER, at)?;
                to.write_all(&seen.mode.to_le_bytes())?;
            }
            Kind::Link => {
                let target = fs::read_link(&path).map_err(|e| named(&path, &e))?;
                name(to, LINK, at)?;
                text(to, target.as_os_str().as_bytes())?;
            }
            Kind::File => {
                let file = fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(&path).map_err(|e| named(&path, &e))?;
                name(to, FILE, at)?;
                to.write_all(&seen.mode.to_le_bytes())?;
                to.write_all(&seen.changed.0.to_le_bytes())?;
                to.write_all(&(seen.changed.1 as u32).to_le_bytes())?;
                to.write_all(&seen.size.to_le_bytes())?;
                // one that shrinks now is filled up: its times have changed, so the next look finds it again
                let sent = io::copy(&mut file.take(seen.size), to)?;
                io::copy(&mut io::repeat(0).take(seen.size - sent), to)?;
            }
        }
    }
    to.write_all(&[END])
}

fn name(to: &mut dyn Write, kind: u8, at: &(usize, PathBuf)) -> io::Result<()> {
    to.write_all(&[kind])?;
    to.write_all(&(at.0 as u32).to_le_bytes())?;
    text(to, at.1.as_os_str().as_bytes())
}

fn text(to: &mut dyn Write, bytes: &[u8]) -> io::Result<()> {
    let length = u16::try_from(bytes.len()).ok().filter(|length| usize::from(*length) <= LONGEST).ok_or_else(|| io::Error::other("a path is too long"))?;
    to.write_all(&length.to_le_bytes())?;
    to.write_all(bytes)
}

/// Who writes what comes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// This machine: only what the job may write, and as this user.
    Host,
    /// The first program of the machine: all of it, for the user of the box.
    Guest { owner: u32 },
}

/// Takes what [`send`] sends. How many files came.
pub fn receive(from: &mut dyn Read, places: &[Place], side: Side, most: Most) -> Result<u64, Broken> {
    let roots = places.iter().map(|place| root(&place.folder).map_err(|e| named(&place.folder, &e))).collect::<io::Result<Vec<OwnedFd>>>()?;
    let (mut bytes, mut files) = (0u64, 0u64);
    loop {
        let [kind] = read::<1>(from)?;
        if kind == END {
            return Ok(files);
        }
        let number = u32::from_le_bytes(read(from)?) as usize;
        let path = PathBuf::from(OsStr::from_bytes(&read_text(from)?));
        let (Some(place), Some(top)) = (places.get(number), roots.get(number)) else { return Err(Broken::NotKnown("a folder that is not one of the job")) };
        may_come(place, &path, side)?;
        files += 1;
        if files > most.files {
            return Err(Broken::TooMuch);
        }
        let (folder, last) = above(top, &path)?;
        match kind {
            GONE => remove(&folder, &last)?,
            FOLDER => {
                let mode = u32::from_le_bytes(read(from)?) & 0o777;
                make_folder(&folder, &last, mode, side)?;
            }
            LINK => {
                let target = read_text(from)?;
                let target = CString::new(target).map_err(|_| Broken::NotKnown("a link with a zero byte"))?;
                remove(&folder, &last)?;
                // SAFETY: both texts end with a zero and live until the call returns.
                done(unsafe { libc::symlinkat(target.as_ptr(), folder.as_raw_fd(), last.as_ptr()) }).map_err(|e| named(&path, &e))?;
                give(&folder, &last, side)?;
            }
            FILE => {
                let mode = u32::from_le_bytes(read(from)?) & 0o777;
                let (seconds, nanos) = (i64::from_le_bytes(read(from)?), u32::from_le_bytes(read(from)?));
                let size = u64::from_le_bytes(read(from)?);
                bytes = bytes.saturating_add(size);
                if bytes > most.bytes {
                    return Err(Broken::TooMuch);
                }
                remove(&folder, &last)?;
                let mut file = new_file(&folder, &last).map_err(|e| named(&path, &e))?;
                if io::copy(&mut from.take(size), &mut file).map_err(|e| named(&path, &e))? != size {
                    return Err(io::Error::from(io::ErrorKind::UnexpectedEof).into());
                }
                give(&folder, &last, side)?;
                finish(&file, mode, seconds, nanos).map_err(|e| named(&path, &e))?;
            }
            _ => return Err(Broken::NotKnown("something that is no file")),
        }
    }
}

/// Whether what comes may stand at `path`.
fn may_come(place: &Place, path: &Path, side: Side) -> Result<(), Broken> {
    let refused = |why| Err(Broken::NotAllowed { path: path.to_path_buf(), why });
    let bytes = path.as_os_str().as_bytes();
    let mut parts = bytes.split(|byte| *byte == b'/');
    let count = parts.clone().count();
    if bytes.is_empty() || bytes.contains(&0) || count > DEEPEST || parts.any(|part| part.is_empty() || part == b"." || part == b".." || part.len() > LONGEST_NAME) {
        return refused("that is no path below a folder");
    }
    match side {
        Side::Guest { .. } => Ok(()),
        Side::Host if place.way(path) == Way::In => refused("the job may only read there"),
        Side::Host if place.is_fixed(path) => refused("another thing of the job has its place there"),
        Side::Host => Ok(()),
    }
}

fn read<const N: usize>(from: &mut dyn Read) -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    from.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn read_text(from: &mut dyn Read) -> Result<Vec<u8>, Broken> {
    let length = usize::from(u16::from_le_bytes(read(from)?));
    if length > LONGEST {
        return Err(Broken::NotKnown("a path that is too long"));
    }
    let mut bytes = vec![0; length];
    from.read_exact(&mut bytes)?;
    Ok(bytes)
}

// ---------------------------------------------------------------------------------------------------------------
// writing without following a link

fn done(answer: libc::c_int) -> io::Result<libc::c_int> {
    if answer < 0 { Err(io::Error::last_os_error()) } else { Ok(answer) }
}

const FOLDER_FLAGS: libc::c_int = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;

fn root(folder: &Path) -> io::Result<OwnedFd> {
    let name = CString::new(folder.as_os_str().as_bytes())?;
    // SAFETY: the name lives until the call returns, and the handle that it gives is owned once.
    unsafe { Ok(OwnedFd::from_raw_fd(done(libc::open(name.as_ptr(), FOLDER_FLAGS))?)) }
}

/// The folder that `path` lies in, open, and its last name. Each part is opened from the one before, and a link among them is an error.
fn above(root: &OwnedFd, path: &Path) -> Result<(OwnedFd, CString), Broken> {
    let mut parts: Vec<CString> = path.components().map(|part| CString::new(part.as_os_str().as_bytes())).collect::<Result<_, _>>().map_err(|_| Broken::NotKnown("a path with a zero byte"))?;
    let last = parts.pop().ok_or(Broken::NotKnown("an empty path"))?;
    let mut at = root.try_clone()?;
    for part in parts {
        // SAFETY: the name lives until the call returns, and the handle that it gives is owned once.
        at = unsafe { OwnedFd::from_raw_fd(done(libc::openat(at.as_raw_fd(), part.as_ptr(), FOLDER_FLAGS)).map_err(|e| named(path, &e))?) };
    }
    Ok((at, last))
}

/// Takes away what stands there, a folder with all that is in it. Nothing there is fine.
fn remove(folder: &OwnedFd, name: &CString) -> io::Result<()> {
    // SAFETY: the name lives until each call returns.
    let unlink = |flags| done(unsafe { libc::unlinkat(folder.as_raw_fd(), name.as_ptr(), flags) }).map(drop);
    match unlink(0) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) if matches!(e.raw_os_error(), Some(libc::EISDIR | libc::EPERM)) => match unlink(libc::AT_REMOVEDIR) {
            Err(e) if e.raw_os_error() == Some(libc::ENOTEMPTY) => {
                // what the other side did not name, because it is on this side only
                // SAFETY: the name lives until the call returns, and the handle that it gives is owned once.
                let inside = unsafe { OwnedFd::from_raw_fd(done(libc::openat(folder.as_raw_fd(), name.as_ptr(), FOLDER_FLAGS))?) };
                for entry in fs::read_dir(by_handle(&inside))? {
                    remove(&inside, &CString::new(entry?.file_name().as_bytes())?)?;
                }
                unlink(libc::AT_REMOVEDIR)
            }
            other => other,
        },
        other => other,
    }
}

fn by_handle(folder: &OwnedFd) -> PathBuf {
    let base = if cfg!(target_os = "linux") { "/proc/self/fd" } else { "/dev/fd" };
    Path::new(base).join(folder.as_raw_fd().to_string())
}

fn make_folder(folder: &OwnedFd, name: &CString, mode: u32, side: Side) -> io::Result<()> {
    // SAFETY: the name lives until each call returns, and the handle that the second one gives is owned once.
    unsafe {
        match done(libc::mkdirat(folder.as_raw_fd(), name.as_ptr(), 0o700)) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
            Ok(_) | Err(_) => {}
        }
        // a link or a file in its place is an error here
        let made = OwnedFd::from_raw_fd(done(libc::openat(folder.as_raw_fd(), name.as_ptr(), FOLDER_FLAGS))?);
        // this side has to be able to write into it: the next files come below it
        done(libc::fchmod(made.as_raw_fd(), (mode | 0o700) as libc::mode_t))?;
    }
    give(folder, name, side)
}

fn new_file(folder: &OwnedFd, name: &CString) -> io::Result<fs::File> {
    let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    // SAFETY: the name lives until the call returns, and the handle that it gives is owned once.
    unsafe { Ok(fs::File::from_raw_fd(done(libc::openat(folder.as_raw_fd(), name.as_ptr(), flags, 0o600 as libc::c_uint))?)) }
}

/// In the machine the files belong to the user of the box.
fn give(folder: &OwnedFd, name: &CString, side: Side) -> io::Result<()> {
    match side {
        Side::Host => Ok(()),
        // SAFETY: the name lives until the call returns. A link itself gets the owner, not what it names.
        Side::Guest { owner } => done(unsafe { libc::fchownat(folder.as_raw_fd(), name.as_ptr(), owner, owner, libc::AT_SYMLINK_NOFOLLOW) }).map(drop),
    }
}

/// The mode and the time of a file that is written: cargo and make compare the times.
fn finish(file: &fs::File, mode: u32, seconds: i64, nanos: u32) -> io::Result<()> {
    let nanos = nanos.min(999_999_999);
    let time = libc::timespec { tv_sec: seconds as _, tv_nsec: nanos as _ };
    // SAFETY: the two times live until the call returns.
    unsafe {
        done(libc::fchmod(file.as_raw_fd(), mode as libc::mode_t))?;
        done(libc::futimens(file.as_raw_fd(), [time, time].as_ptr())).map(drop)
    }
}

#[cfg(test)]
#[path = "vm_files_test.rs"]
mod tests;
