//! `chmod`, `fchmod`, `fchmodat` and `utimensat` of an engine: the process may not make them, it asks here.
//!
//! No version of Landlock looks at the rights and times of files. So a program could do `chmod 000` on every file that belongs to its user, also on one
//! that it cannot open. The kernel gives these calls to the watch, which makes them itself: it copies the path once out of the process, opens it once, looks
//! where it really is, and changes the file behind that handle. Another thread of the process that writes a new path behind the back of the watch
//! changes nothing, and the call of the process itself never goes on.
//!
//! The rest that changes attributes (owners, `setxattr`, `utime`, the flags of `ioctl`) is in no list of an engine.
//!
//! A file outside of the folders ends with `EACCES`, as Landlock answers when it is opened. Nobody hears of it: a guest may try that with a folder that it can
//! only read, and it stays inside of the engine with that.

use std::{
    ffi::CString,
    io,
    os::fd::{AsRawFd, OwnedFd, RawFd},
    path::PathBuf,
};

use crate::{
    linux::{done, handle_of, new, read_of, still_waits, word, Asked, Said},
    Refused, FOREIGN_RIGHTS,
};

/// The folders and files that a program may write. Each is held open, so it is the same one when somebody gives it another name.
#[derive(Debug)]
pub struct Places(Vec<OwnedFd>);

impl Places {
    /// `open`: handles of the places, `O_PATH` is enough. A folder counts with all that is below it.
    #[must_use]
    pub fn of(open: Vec<OwnedFd>) -> Places {
        Places(open)
    }

    /// Whether the file behind `there` lies in one of them. The kernel says where it is now, without the links that led there.
    fn hold(&self, there: &OwnedFd) -> io::Result<bool> {
        let path = where_it_is(there)?;
        for place in &self.0 {
            if path.starts_with(where_it_is(place)?) {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// The name of a handle in this process.
fn own_name(handle: &OwnedFd) -> String {
    format!("/proc/self/fd/{}", handle.as_raw_fd())
}

fn where_it_is(handle: &OwnedFd) -> io::Result<PathBuf> {
    std::fs::read_link(own_name(handle))
}

/// The calls that this watch makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Call {
    Chmod,
    Fchmod,
    Fchmodat,
    Utimensat,
}

impl Call {
    pub(crate) fn of(name: &str) -> Option<Call> {
        match name {
            "chmod" => Some(Call::Chmod),
            "fchmod" => Some(Call::Fchmod),
            "fchmodat" => Some(Call::Fchmodat),
            "utimensat" => Some(Call::Utimensat),
            _ => None,
        }
    }
}

/// The file that a call is about, as the process wrote it.
enum File {
    /// The path at this address, from the folder of this handle (`AT_FDCWD`: the current one).
    At { folder: RawFd, path: u64, last: Last },
    Open(RawFd),
}

/// What a link at the end of a path stands for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Last {
    Followed,
    Itself,
}

enum Change {
    Rights(libc::mode_t),
    /// `None`: the time of now.
    Times(Option<[libc::timespec; 2]>),
}

/// The longest path that a kernel takes, with the byte that ends it (`PATH_MAX`).
const LONGEST: usize = 4096;
/// The part of a path that is read at once: most are shorter.
const PIECE: usize = 256;

fn error(number: i32) -> io::Error {
    io::Error::from_raw_os_error(number)
}

fn number(asked: &Asked, at: usize) -> RawFd {
    RawFd::from_ne_bytes(word(asked, at).to_ne_bytes())
}

/// Makes the change that a process asked for, when the file is one that it may write.
pub(crate) fn changed(call: Call, asked: &Asked, listener: &OwnedFd, places: &Places) -> Result<(), Said> {
    let rights = |at: usize| match word(asked, at) & 0o7777 {
        foreign if foreign & FOREIGN_RIGHTS != 0 => Err(Said::Refused(Refused::Rights)),
        plain => Ok(Change::Rights(plain)),
    };
    let (file, change) = match call {
        Call::Chmod => (File::At { folder: libc::AT_FDCWD, path: asked.arguments[0], last: Last::Followed }, rights(1)?),
        Call::Fchmod => (File::Open(number(asked, 0)), rights(1)?),
        Call::Fchmodat => (File::At { folder: number(asked, 0), path: asked.arguments[1], last: Last::Followed }, rights(2)?),
        Call::Utimensat => (of_times(asked)?, Change::Times(times(asked)?)),
    };
    match file {
        File::Open(number) => {
            // this looks last whether the call still waits: what was read before it belongs to this process
            let copy = handle_of(asked, listener, number)?;
            if !is_open_for_writing(&copy)? && !places.hold(&copy)? {
                return Err(error(libc::EACCES).into());
            }
            Ok(on_the_handle(&copy, &change)?)
        }
        File::At { folder, path, last } => {
            let path = path_of(asked, path)?;
            let from = if path.as_bytes().starts_with(b"/") { None } else { Some(folder_of(asked, listener, folder)?) };
            still_waits(listener, asked.id)?;
            let there = opened(from.as_ref(), &path, last)?;
            if !places.hold(&there)? {
                return Err(error(libc::EACCES).into());
            }
            Ok(by_the_name(&there, &change)?)
        }
    }
}

/// The file of a `utimensat`: without a path, or with an empty one and the flag for it, it is the handle itself.
fn of_times(asked: &Asked) -> io::Result<File> {
    let (folder, path) = (number(asked, 0), asked.arguments[1]);
    let flags = number(asked, 3);
    if flags & !(libc::AT_SYMLINK_NOFOLLOW | libc::AT_EMPTY_PATH) != 0 {
        return Err(error(libc::EINVAL));
    }
    if path == 0 {
        return match (folder, flags) {
            (libc::AT_FDCWD, _) => Err(error(libc::EFAULT)),
            (_, 0) => Ok(File::Open(folder)),
            (_, _) => Err(error(libc::EINVAL)),
        };
    }
    if flags & libc::AT_EMPTY_PATH != 0 && folder != libc::AT_FDCWD && path_of(asked, path)?.is_empty() {
        return Ok(File::Open(folder));
    }
    Ok(File::At { folder, path, last: if flags & libc::AT_SYMLINK_NOFOLLOW == 0 { Last::Followed } else { Last::Itself } })
}

fn times(asked: &Asked) -> io::Result<Option<[libc::timespec; 2]>> {
    if asked.arguments[2] == 0 {
        return Ok(None);
    }
    let mut bytes = [0u8; size_of::<[libc::timespec; 2]>()];
    if read_of(asked, asked.arguments[2], &mut bytes)? != bytes.len() {
        return Err(error(libc::EFAULT));
    }
    // SAFETY: the struct holds numbers only, so every value of its bytes is one of it, and both have the same length.
    Ok(Some(unsafe { std::mem::transmute::<[u8; size_of::<[libc::timespec; 2]>()], [libc::timespec; 2]>(bytes) }))
}

/// Copies the path at `from` out of the process.
fn path_of(asked: &Asked, from: u64) -> io::Result<CString> {
    let mut path = Vec::with_capacity(PIECE);
    let mut piece = [0u8; PIECE];
    while path.len() < LONGEST {
        let at = from.checked_add(u64::try_from(path.len()).unwrap_or(u64::MAX)).ok_or(error(libc::EFAULT))?;
        // a path may end right before memory that is not there: no piece goes over the border of a page
        let to_the_border = PIECE - usize::try_from(at % PIECE as u64).unwrap_or(0);
        let read = read_of(asked, at, &mut piece[..to_the_border])?;
        if read == 0 {
            return Err(error(libc::EFAULT));
        }
        if let Some(end) = piece[..read].iter().position(|byte| *byte == 0) {
            path.extend_from_slice(&piece[..end]);
            return CString::new(path).map_err(io::Error::from);
        }
        path.extend_from_slice(&piece[..read]);
    }
    Err(error(libc::ENAMETOOLONG))
}

/// The folder that a path begins at: the handle that the process named, or its current folder.
fn folder_of(asked: &Asked, listener: &OwnedFd, folder: RawFd) -> io::Result<OwnedFd> {
    if folder != libc::AT_FDCWD {
        return handle_of(asked, listener, folder);
    }
    let name = CString::new(format!("/proc/{}/cwd", asked.pid))?;
    // SAFETY: the name lives until the call returns.
    new(libc::c_long::from(unsafe { libc::open(name.as_ptr(), libc::O_PATH | libc::O_DIRECTORY | libc::O_CLOEXEC) }))
}

/// Opens the file without any right on it. A link in the path is followed, and where it leads is looked at after this. The links of `/proc` are not: they
/// would lead to what this process has open.
fn opened(from: Option<&OwnedFd>, path: &CString, last: Last) -> io::Result<OwnedFd> {
    let flags = libc::O_PATH | libc::O_CLOEXEC | if last == Last::Itself { libc::O_NOFOLLOW } else { 0 };
    // SAFETY: the struct holds numbers only, all zero is a value of it.
    let mut how: libc::open_how = unsafe { std::mem::zeroed() };
    (how.flags, how.resolve) = (u64::from(flags.unsigned_abs()), libc::RESOLVE_NO_MAGICLINKS);
    let from = from.map_or(libc::AT_FDCWD, AsRawFd::as_raw_fd);
    // SAFETY: the path and the struct live until the call returns, and the length is that of the struct.
    new(unsafe { libc::syscall(libc::SYS_openat2, from, path.as_ptr(), &raw const how, size_of::<libc::open_how>()) })
}

/// A handle that is open for writing has passed Landlock when it was opened, or the caller gave it to the program.
fn is_open_for_writing(handle: &OwnedFd) -> io::Result<bool> {
    // SAFETY: plain numbers.
    let flags = unsafe { libc::fcntl(handle.as_raw_fd(), libc::F_GETFL) };
    done(flags)?;
    Ok(flags & libc::O_PATH == 0 && flags & libc::O_ACCMODE != libc::O_RDONLY)
}

fn pointer(times: Option<&[libc::timespec; 2]>) -> *const libc::timespec {
    times.map_or(std::ptr::null(), |times| times.as_ptr())
}

fn on_the_handle(handle: &OwnedFd, change: &Change) -> io::Result<()> {
    // SAFETY: plain numbers, and two times that live until the call returns, or none.
    done(unsafe {
        match change {
            Change::Rights(rights) => libc::fchmod(handle.as_raw_fd(), *rights),
            Change::Times(times) => libc::futimens(handle.as_raw_fd(), pointer(times.as_ref())),
        }
    })
}

/// The same for a handle that was opened without any right: the kernel takes its name in `/proc` for the file itself, also when that is a link.
fn by_the_name(handle: &OwnedFd, change: &Change) -> io::Result<()> {
    let name = CString::new(own_name(handle))?;
    // SAFETY: as above; the name lives until the call returns.
    done(unsafe {
        match change {
            Change::Rights(rights) => libc::chmod(name.as_ptr(), *rights),
            Change::Times(times) => libc::utimensat(libc::AT_FDCWD, name.as_ptr(), pointer(times.as_ref()), 0),
        }
    })
}

#[cfg(test)]
#[path = "attributes_test.rs"]
mod tests;
