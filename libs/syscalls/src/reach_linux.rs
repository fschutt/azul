//! Gives the list of [`crate::reach`] to the kernel, for the process that calls it.

use std::{
    fs::File,
    io,
    os::{
        fd::{AsRawFd, FromRawFd, IntoRawFd, OwnedFd, RawFd},
        unix::fs::OpenOptionsExt,
    },
    path::{Path, PathBuf},
};

use crate::{
    linux::no_new_rights,
    reach::{length, of_a_file, plan, Missing, Plan, Reach, Rule},
};

/// `struct landlock_ruleset_attr`, `struct landlock_path_beneath_attr` and `struct landlock_net_port_attr`.
#[repr(C)]
struct Handled {
    files: u64,
    ports: u64,
    outside: u64,
}
#[repr(C, packed)]
struct Beneath {
    allowed: u64,
    parent: RawFd,
}
#[repr(C)]
struct Port {
    allowed: u64,
    port: u64,
}

const VERSION: u32 = 1;
const BELOW: u32 = 1;
const PORT: u32 = 2;

/// Which step failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// The kernel was asked for its version. `ENOSYS`: it is built without Landlock. `EOPNOTSUPP`: it is switched off at the start of the machine.
    Version,
    NoNewRights,
    /// The list, before a rule is in it.
    List,
    /// A rule for a port.
    Port(u16),
    /// The list over this process.
    Close,
}

/// Why the lock is not closed. The program must not go on.
#[derive(Debug)]
pub enum NotClosed {
    /// The process has this many threads. The lock holds for the thread that closes it and for those that it starts, so the others would stay outside.
    Threads(usize),
    /// The kernel has this version, and the caller asked for a later one.
    TooOld {
        version: u32,
        wanted: u32,
    },
    /// A folder or file of the list.
    Place(PathBuf, io::Error),
    System(Step, io::Error),
    /// The kernel took the list, and a folder that is not on it opened all the same.
    StillOpen,
}

impl std::fmt::Display for NotClosed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NotClosed::Threads(many) => write!(f, "Landlock has to be closed before there are threads, and there are {many}"),
            NotClosed::TooOld { version, wanted } => write!(f, "the kernel has version {version} of Landlock, and {wanted} is needed"),
            NotClosed::Place(path, why) => write!(f, "Landlock, {}: {why}", path.display()),
            NotClosed::System(Step::Version, why) => write!(f, "the kernel has no Landlock: {why}"),
            NotClosed::System(Step::NoNewRights, why) => write!(f, "PR_SET_NO_NEW_PRIVS: {why}"),
            NotClosed::System(Step::List, why) => write!(f, "the list for Landlock: {why}"),
            NotClosed::System(Step::Port(port), why) => write!(f, "Landlock, port {port}: {why}"),
            NotClosed::System(Step::Close, why) => write!(f, "closing Landlock: {why}"),
            NotClosed::StillOpen => f.write_str("the kernel took the list for Landlock and does not follow it"),
        }
    }
}

impl std::error::Error for NotClosed {}

/// The version of Landlock that this kernel has.
///
/// # Errors
///
/// `ENOSYS`: the kernel is built without it. `EOPNOTSUPP`: it is switched off at the start of the machine.
pub fn version() -> io::Result<u32> {
    // SAFETY: without a struct and with this flag the call only gives a number back.
    let version = unsafe { libc::syscall(libc::SYS_landlock_create_ruleset, std::ptr::null::<Handled>(), 0usize, VERSION) };
    u32::try_from(version).map_err(|_| io::Error::last_os_error())
}

/// Closes for this process, and for good, every file and port that `reach` does not name. Call it in the first lines of `main`, while the process has one thread,
/// and before [`crate::node::shut`]: the filter closes the calls that this needs. Answers the version of Landlock that stands. `wanted` is the smallest one that
/// will do: [`crate::reach::WITH_UDP`] when the rules for UDP have to hold.
///
/// # Errors
///
/// [`NotClosed`]. The process has to end then.
pub fn close(reach: &Reach, wanted: u32) -> Result<u32, NotClosed> {
    let at = |step: Step| move |why: io::Error| NotClosed::System(step, why);
    let version = version().map_err(at(Step::Version))?;
    if version < wanted {
        return Err(NotClosed::TooOld { version, wanted });
    }
    match crate::linux::threads().map_err(|why| NotClosed::Place(PathBuf::from("/proc/self/task"), why))? {
        1 => {}
        many => return Err(NotClosed::Threads(many)),
    }
    let list = made(&plan(reach, version), version)?;
    no_new_rights().map_err(at(Step::NoNewRights))?;
    // SAFETY: the handle lives until the call returns.
    if unsafe { libc::syscall(libc::SYS_landlock_restrict_self, list.as_raw_fd(), 0u32) } != 0 {
        return Err(NotClosed::System(Step::Close, io::Error::last_os_error()));
    }
    // a try, and not only the word of the kernel: no list of ours has the root of the machine
    match std::fs::read_dir("/") {
        Err(why) if why.raw_os_error() == Some(libc::EACCES) => Ok(version),
        Ok(_) | Err(_) => Err(NotClosed::StillOpen),
    }
}

fn made(plan: &Plan, version: u32) -> Result<OwnedFd, NotClosed> {
    let handled = Handled { files: plan.files, ports: plan.ports, outside: plan.outside };
    // SAFETY: the call reads `length` bytes of `handled`, which is never more than it has, and its layout is the one of linux/landlock.h.
    let list = unsafe { libc::syscall(libc::SYS_landlock_create_ruleset, &raw const handled, length(version), 0u32) };
    let list = match RawFd::try_from(list) {
        // SAFETY: the call made the handle, and nobody else has it.
        Ok(list @ 0..) => unsafe { OwnedFd::from_raw_fd(list) },
        Ok(_) | Err(_) => return Err(NotClosed::System(Step::List, io::Error::last_os_error())),
    };
    for rule in &plan.rules {
        match rule {
            Rule::Below { path, rights, missing } => {
                let not = |why: io::Error| NotClosed::Place(path.clone(), why);
                let place = match (opened(path), missing) {
                    (Ok(place), _) => place,
                    (Err(why), Missing::IsPassedOver) if why.kind() == io::ErrorKind::NotFound => continue,
                    (Err(why), Missing::IsPassedOver | Missing::IsAFault) => return Err(not(why)),
                };
                let is_folder = place.metadata().map_err(not)?.is_dir();
                let rule = Beneath { allowed: if is_folder { *rights } else { of_a_file(*rights) }, parent: place.as_raw_fd() };
                // SAFETY: the call reads one rule, which lives until it returns, as does the handle in it.
                if unsafe { libc::syscall(libc::SYS_landlock_add_rule, list.as_raw_fd(), BELOW, &raw const rule, 0u32) } != 0 {
                    return Err(not(io::Error::last_os_error()));
                }
                // The handle stays open for the life of the program. The kernel ties the rule to the inode, and /proc makes a new inode for a file that it
                // forgot when memory ran short: /proc/meminfo would then be closed, just when a program asks how much is left. An open handle keeps it.
                let _ = place.into_raw_fd();
            }
            Rule::Port { port, rights } => {
                let rule = Port { allowed: *rights, port: u64::from(*port) };
                // SAFETY: as above.
                if unsafe { libc::syscall(libc::SYS_landlock_add_rule, list.as_raw_fd(), PORT, &raw const rule, 0u32) } != 0 {
                    return Err(NotClosed::System(Step::Port(*port), io::Error::last_os_error()));
                }
            }
        }
    }
    Ok(list)
}

/// The place for a rule. `O_PATH` opens it without reading it: a device is not touched, and a pipe does not wait.
fn opened(path: &Path) -> io::Result<File> {
    std::fs::OpenOptions::new().read(true).custom_flags(libc::O_PATH | libc::O_CLOEXEC).open(path)
}

#[cfg(all(test, any(target_arch = "x86_64", target_arch = "aarch64")))]
#[path = "reach_linux_test.rs"]
mod tests;
