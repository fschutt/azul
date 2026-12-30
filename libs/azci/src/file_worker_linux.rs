//! The lock of the process that handles files on Linux: azci makes the rules for the files (Landlock) before the start, and the process puts them on itself
//! together with a list of system calls (`azlin_syscalls::worker`).
//!
//! azci needs no root for it. The rules are made from open folders: a link that somebody puts at one of the names in between gets no rule.

use std::{
    ffi::{CString, OsString},
    fs::File,
    io,
    os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
    path::Path,
    process::Command,
};

use azlin_syscalls::{worker, Signals};

use super::{start, May, Place};
use crate::{
    engine_lock::{
        system::{self as rules, LIST, READ, WRITE},
        Lock,
    },
    step_place::open_in,
};

/// What the process tries to open once its lock is closed.
pub static OUTSIDE: &str = "/";

/// The rules for one process.
pub struct Held {
    rules: OwnedFd,
    version: u32,
}

/// Makes the rules of `places`.
pub fn ready(lock: Lock, places: &[Place<'_>]) -> Result<Held, String> {
    let version = match lock {
        Lock::Linux { landlock } => landlock,
        Lock::Mac | Lock::Off | Lock::NotBuilt => return Err("this is no lock of Linux".to_string()),
    };
    let held = rules::begun(version).map_err(|e| format!("the lock of the process for the files: {e}"))?;
    for place in places {
        let failed = |e: io::Error| format!("the lock of the process for the files: {}", crate::fsio::io_error(place.folder, &e));
        let root = rules::opened(place.folder).map_err(failed)?;
        let wanted = match place.may {
            May::Read => READ,
            May::Write => WRITE,
        };
        let Some(only) = &place.only else {
            rules::allow(&held, version, &root, wanted).map_err(failed)?;
            continue;
        };
        for (names, wanted) in [(&only.open, wanted), (&only.listed, LIST)] {
            for name in names {
                if let Some(entry) = below(&root, Path::new(name)).map_err(failed)? {
                    rules::allow(&held, version, &entry, wanted).map_err(failed)?;
                }
            }
        }
    }
    Ok(Held { rules: held, version })
}

/// The entry `name` below an open folder, `None` when it is not there or a link stands on the way or in its place. The copy reads a link without a right.
fn below(root: &File, name: &Path) -> io::Result<Option<File>> {
    use std::os::unix::ffi::OsStrExt;
    let mut at = root.try_clone()?;
    for part in name.components() {
        let std::path::Component::Normal(part) = part else { return Ok(None) };
        at = match open_in(&at, &CString::new(part.as_bytes())?, libc::O_PATH | libc::O_NOFOLLOW, 0) {
            Ok(next) => next,
            Err(why) if matches!(why.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => return Ok(None),
            Err(why) => return Err(why),
        };
        if at.metadata()?.file_type().is_symlink() {
            return Ok(None);
        }
    }
    Ok(Some(at))
}

impl Held {
    pub fn rules(&self) -> Option<(RawFd, u32)> {
        Some((self.rules.as_raw_fd(), self.version))
    }

    /// This very program, also when an update has put another one in its place.
    pub fn command(&self, words: &[OsString]) -> Result<Command, String> {
        let mut command = Command::new("/proc/self/exe");
        start::words_of(&mut command, words);
        Ok(command)
    }
}

/// Runs between fork and exec: everything but input, output and errors is closed in the new program.
pub fn close_the_rest() -> io::Result<()> {
    rules::close_the_rest(3)
}

/// The process closes the lock on itself.
pub fn shut(rules: Option<(RawFd, u32)>) -> io::Result<()> {
    let (rules, version) = rules.ok_or_else(|| io::Error::other("no rules came along"))?;
    // SAFETY: azci left this file open for this process, and nothing else here has it.
    let rules = unsafe { OwnedFd::from_raw_fd(rules) };
    // SAFETY: plain numbers.
    unsafe {
        if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1 as libc::c_ulong, 0 as libc::c_ulong, 0 as libc::c_ulong, 0 as libc::c_ulong) != 0 {
            return Err(io::Error::last_os_error());
        }
        if libc::syscall(libc::SYS_landlock_restrict_self, rules.as_raw_fd(), 0u32) != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    drop(rules);
    worker::shut(Signals::of_landlock(version))
}
