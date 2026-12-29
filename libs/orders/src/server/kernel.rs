//! What the program asks of the kernel for itself. The only file of this crate with `unsafe` in it.

#![allow(unsafe_code)]

use std::{fs::File, io, os::fd::AsRawFd as _, time::Duration};

use azlin_known::{Read, Why};
use serde::{Deserialize, Serialize};

/// A moment, in milliseconds since the machine was started. It goes on while the machine sleeps, and nobody can set it, as they can the clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Moment(pub u64);

/// What root may do beyond its own files. An order names what it needs, and the process loses the rest before the order begins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Right {
    /// Files of other users: read, write, give away.
    Files,
    /// Become another user.
    ChangeUser,
    /// The firewall and the addresses of the machine.
    Network,
    /// End processes of other users.
    Signals,
    /// See which process has a port open. sshd keeps its own processes closed also for root without it.
    LookIntoOthers,
    /// Start the machine again.
    Restart,
    /// End a RAID, and have the kernel read a partition table again. The kernel has no small right for that: this one covers much more.
    Disks,
}

impl Right {
    /// The numbers of the kernel (`linux/capability.h`).
    fn numbers(self) -> &'static [u32] {
        match self {
            Right::Files => &[0, 1, 2, 3, 4],
            Right::ChangeUser => &[6, 7],
            Right::Network => &[12, 13],
            Right::Signals => &[5],
            Right::LookIntoOthers => &[2, 19],
            Right::Restart => &[22],
            Right::Disks => &[21],
        }
    }
}

/// These rights as the kernel counts them: one bit for each.
pub(crate) fn mask(rights: &[Right]) -> u64 {
    rights.iter().flat_map(|right| right.numbers()).fold(0_u64, |mask, number| mask | 1_u64 << number)
}

/// The user that this process acts as. 0 is root.
#[must_use]
pub fn user() -> u32 {
    // SAFETY: the call reads one number of this process and always succeeds.
    unsafe { libc::geteuid() }
}

fn checked(answer: libc::c_int) -> io::Result<()> {
    if answer == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

/// New files are for this user alone. When the program crashes it writes no copy of its memory to the disk, and a program that it starts gets no more
/// rights than it has itself.
///
/// # Errors
///
/// The kernel refused one of them.
pub fn harden() -> io::Result<()> {
    let none = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY: plain numbers, and one struct that lives until the call returns.
    unsafe {
        libc::umask(0o077);
        checked(libc::setrlimit(libc::RLIMIT_CORE, &raw const none))?;
        #[cfg(target_os = "linux")]
        {
            checked(libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0))?;
            checked(libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0))?;
        }
    }
    Ok(())
}

/// How many bytes still fit on the disk that `file` is on.
///
/// [`Read::NotThere`] when its file system has no size, as one in memory without a limit.
pub(crate) fn room(file: &File) -> Read<u64> {
    // SAFETY: a struct of plain numbers, for which zeros are a value. The call fills it and does not keep it.
    let (done, about) = unsafe {
        let mut about: libc::statvfs = std::mem::zeroed();
        (libc::fstatvfs(file.as_raw_fd(), &raw mut about), about)
    };
    if done != 0 {
        return Read::NotKnown(Why::Failed(io::Error::last_os_error().kind()));
    }
    // these numbers have 32 bits on a Mac and 64 on Linux
    #[allow(clippy::unnecessary_cast)]
    let (all, free, unit) = (about.f_blocks as u64, about.f_bavail as u64, about.f_frsize as u64);
    if all == 0 { Read::NotThere } else { Read::Known(free.saturating_mul(unit)) }
}

/// How long the program may still run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Limit {
    /// Then the kernel ends it, and its lock is free again. For the time in which it waits for the other side.
    After(Duration),
    /// An order that has begun is not cut off by a clock.
    Off,
}

pub fn limit(limit: Limit) {
    let seconds = match limit {
        Limit::After(time) => libc::c_uint::try_from(time.as_secs()).unwrap_or(libc::c_uint::MAX).max(1),
        Limit::Off => 0,
    };
    // SAFETY: plain numbers. The signal gets its first meaning back, because a program inherits which signals are ignored.
    unsafe {
        libc::signal(libc::SIGALRM, libc::SIG_DFL);
        libc::alarm(seconds);
    }
}

/// Keeps these rights and gives up all others, for this process and for every program that it starts.
///
/// # Errors
///
/// The kernel refused it. The process may have lost a part of them.
#[cfg(target_os = "linux")]
pub fn keep_only(rights: &[Right]) -> io::Result<()> {
    let keep = mask(rights);
    let word = |shift: u32| u32::try_from((keep >> shift) & u64::from(u32::MAX)).unwrap_or(0);
    let head = [0x2008_0522_u32, 0];
    // for each half of the numbers: what works now, what may be switched on, what a started program inherits
    let sets = [word(0), word(0), 0, word(32), word(32), 0];
    // SAFETY: plain numbers; the two structs of `capset` have the layout of version 3 and live until it returns.
    unsafe {
        for number in (0..64_u32).filter(|number| keep & (1_u64 << *number) == 0) {
            if libc::prctl(libc::PR_CAPBSET_DROP, libc::c_ulong::from(number), 0, 0, 0) != 0 {
                let error = io::Error::last_os_error();
                // the kernel knows no right with this number, and none after it
                if error.raw_os_error() == Some(libc::EINVAL) && number > 30 {
                    break;
                }
                return Err(error);
            }
        }
        checked(libc::prctl(libc::PR_CAP_AMBIENT, libc::PR_CAP_AMBIENT_CLEAR_ALL, 0, 0, 0))?;
        if libc::syscall(libc::SYS_capset, head.as_ptr(), sets.as_ptr()) != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// # Errors
///
/// Always: only Linux has rights that can be given up one by one.
#[cfg(not(target_os = "linux"))]
pub fn keep_only(rights: &[Right]) -> io::Result<()> {
    let wanted = mask(rights);
    Err(io::Error::new(io::ErrorKind::Unsupported, format!("only Linux can keep the rights {wanted:#x} and give up the others")))
}

#[cfg(target_os = "linux")]
pub fn now() -> Read<Moment> {
    let mut time = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: the call writes one struct that lives until it returns.
    if unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &raw mut time) } != 0 {
        return Read::NotKnown(Why::Failed(io::Error::last_os_error().kind()));
    }
    match (u64::try_from(time.tv_sec), u64::try_from(time.tv_nsec)) {
        (Ok(seconds), Ok(nanos)) => Read::Known(Moment(seconds * 1000 + nanos / 1_000_000)),
        (Err(_), _) | (_, Err(_)) => Read::NotKnown(Why::Unreadable),
    }
}

#[cfg(not(target_os = "linux"))]
pub fn now() -> Read<Moment> {
    Read::NotKnown(Why::Failed(io::ErrorKind::Unsupported))
}

/// The moment that `/proc` writes as this number of clock ticks.
pub(crate) fn of_ticks(ticks: u64) -> Read<Moment> {
    // SAFETY: the call reads one number of the system.
    match u64::try_from(unsafe { libc::sysconf(libc::_SC_CLK_TCK) }) {
        Ok(0) | Err(_) => Read::NotKnown(Why::Unreadable),
        Ok(second) => Read::Known(Moment(ticks.saturating_mul(1000) / second)),
    }
}
