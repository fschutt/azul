//! What the program asks of the kernel for itself. The only file of this crate with `unsafe` in it.

#![allow(unsafe_code)]

use std::{
    ffi::CString,
    fs::File,
    io,
    net::Ipv4Addr,
    os::fd::AsRawFd as _,
    ptr, thread,
    time::Duration,
};

use azlin_known::{Read, Why};
use serde::{Deserialize, Serialize};

use super::{processes::Signal, Account};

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

/// How the system says that a name is there and has no address of this kind. The crate `libc` does not have this number for every system.
#[cfg(target_os = "linux")]
const NO_ADDRESS: libc::c_int = -5;
#[cfg(not(target_os = "linux"))]
const NO_ADDRESS: libc::c_int = 7;

/// The IPv4 addresses of a name, asked as every program of the system asks.
///
/// [`Read::NotThere`]: the DNS says that there is none. The standard library has one error for that and for a DNS that did not answer.
///
/// The name is taken as a whole one. Otherwise the system would also try it with its own domain behind it.
pub fn addresses_of(name: &str) -> Read<Vec<Ipv4Addr>> {
    let Ok(name) = CString::new(format!("{}.", name.trim_end_matches('.'))) else { return Read::NotKnown(Why::Unreadable) };
    let mut addresses = Vec::new();
    // SAFETY: `wanted` is a struct of numbers and pointers, for which zeros are a value, and it lives until the call returns. The list belongs to this
    // function until it gives it back. Each entry of the kind AF_INET has a `sockaddr_in`, which is copied, whatever its place in the memory.
    let answer = unsafe {
        let mut wanted: libc::addrinfo = std::mem::zeroed();
        wanted.ai_family = libc::AF_INET;
        // without it each address comes once for every kind of connection
        wanted.ai_socktype = libc::SOCK_STREAM;
        let mut found: *mut libc::addrinfo = ptr::null_mut();
        let answer = libc::getaddrinfo(name.as_ptr(), ptr::null(), &raw const wanted, &raw mut found);
        if answer == 0 {
            let mut at = found;
            while let Some(one) = at.as_ref() {
                if one.ai_family == libc::AF_INET && !one.ai_addr.is_null() {
                    let place = ptr::read_unaligned(one.ai_addr.cast::<libc::sockaddr_in>());
                    addresses.push(Ipv4Addr::from(u32::from_be(place.sin_addr.s_addr)));
                }
                at = one.ai_next;
            }
            libc::freeaddrinfo(found);
        }
        answer
    };
    match answer {
        0 => Read::Known(addresses),
        libc::EAI_NONAME | NO_ADDRESS => Read::NotThere,
        _ => Read::NotKnown(Why::NoAnswer),
    }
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

/// Does `work` with the rights of another account. A file that a program of that account cannot open does not open for `work` either.
///
/// Root follows a link wherever it leads, so root must not open a file in a folder in which somebody else can write. As the owner of the folder it can:
/// a link in it leads only to what the owner can open anyway.
///
/// The kernel counts these rights for each thread, so `work` has a thread of its own, and no other thread changes. It is not in the additional groups of
/// the account.
///
/// Not known when the kernel refused it. `work` was not begun then. That is also the answer for root itself, because a caller that names root by mistake
/// would follow such links as root.
pub fn as_account<T: Send>(account: Account, work: impl FnOnce() -> T + Send) -> Read<T> {
    if account.user == 0 {
        return Read::NotKnown(Why::Refused);
    }
    let changed = move || -> io::Result<T> {
        // a test runs as one user, and has files of that user only
        if account.user != user() {
            become_account(account)?;
        }
        Ok(work())
    };
    thread::scope(|scope| match thread::Builder::new().spawn_scoped(scope, changed) {
        Ok(thread) => match thread.join() {
            Ok(Ok(done)) => Read::Known(done),
            Ok(Err(error)) => failed(&error),
            Err(panic) => std::panic::resume_unwind(panic),
        },
        Err(error) => failed(&error),
    })
}

fn failed<T>(error: &io::Error) -> Read<T> {
    match error.kind() {
        io::ErrorKind::PermissionDenied => Read::NotKnown(Why::Refused),
        kind => Read::NotKnown(Why::Failed(kind)),
    }
}

/// This thread acts as `account` until it ends. When its user is no longer root, the kernel takes the rights from it that open the files of others.
#[cfg(target_os = "linux")]
fn become_account(account: Account) -> io::Result<()> {
    // the functions of libc with these names change all threads of a process, the calls of the kernel only this one
    let (group, user, stays) = (libc::c_long::from(account.group), libc::c_long::from(account.user), libc::c_long::from(-1_i32));
    // SAFETY: plain numbers. The empty list of groups is not read.
    unsafe {
        done(libc::syscall(libc::SYS_setgroups, 0_usize, std::ptr::null::<libc::gid_t>()))?;
        done(libc::syscall(libc::SYS_setresgid, stays, group, stays))?;
        done(libc::syscall(libc::SYS_setresuid, stays, user, stays))?;
        if libc::syscall(libc::SYS_geteuid) == user && libc::syscall(libc::SYS_getegid) == group { Ok(()) } else { Err(io::ErrorKind::PermissionDenied.into()) }
    }
}

/// # Errors
///
/// Always: only Linux counts the user for each thread.
#[cfg(not(target_os = "linux"))]
fn become_account(account: Account) -> io::Result<()> {
    Err(io::Error::new(io::ErrorKind::Unsupported, format!("only Linux can do something as user {} on one thread", account.user)))
}

#[cfg(target_os = "linux")]
fn done(answer: libc::c_long) -> io::Result<()> {
    if answer == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

/// A process that this program holds on to. While it does, a signal reaches this process or nobody, also when the process ends and its number goes to
/// another one.
#[cfg(target_os = "linux")]
pub(crate) struct Held(std::os::fd::OwnedFd);

/// [`Read::NotThere`] when there is no process with this number.
#[cfg(target_os = "linux")]
pub(crate) fn hold(number: u32) -> Read<Held> {
    use std::os::fd::FromRawFd as _;
    // SAFETY: plain numbers. The kernel gives a new handle, which belongs to nobody else.
    let handle = unsafe { libc::syscall(libc::SYS_pidfd_open, libc::c_long::from(number), 0) };
    match i32::try_from(handle) {
        // SAFETY: as above
        Ok(handle) if handle >= 0 => Read::Known(Held(unsafe { std::os::fd::OwnedFd::from_raw_fd(handle) })),
        Ok(_) | Err(_) => gone_or_failed(),
    }
}

#[cfg(target_os = "linux")]
impl Held {
    pub(crate) fn signal(&self, signal: Signal) -> Read<()> {
        let signal = match signal {
            Signal::End => libc::SIGTERM,
            Signal::Kill => libc::SIGKILL,
        };
        // SAFETY: a handle that is open, plain numbers, and no more about the signal.
        match unsafe { libc::syscall(libc::SYS_pidfd_send_signal, self.0.as_raw_fd(), signal, std::ptr::null::<libc::siginfo_t>(), 0) } {
            0 => Read::Known(()),
            _ => gone_or_failed(),
        }
    }
}

#[cfg(target_os = "linux")]
fn gone_or_failed<T>() -> Read<T> {
    let error = io::Error::last_os_error();
    if error.raw_os_error() == Some(libc::ESRCH) { Read::NotThere } else { failed(&error) }
}

#[cfg(not(target_os = "linux"))]
pub(crate) struct Held(std::convert::Infallible);

#[cfg(not(target_os = "linux"))]
pub(crate) fn hold(_number: u32) -> Read<Held> {
    Read::NotKnown(Why::Failed(io::ErrorKind::Unsupported))
}

#[cfg(not(target_os = "linux"))]
impl Held {
    pub(crate) fn signal(&self, _signal: Signal) -> Read<()> {
        match self.0 {}
    }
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
pub fn of_ticks(ticks: u64) -> Read<Moment> {
    // SAFETY: the call reads one number of the system.
    match u64::try_from(unsafe { libc::sysconf(libc::_SC_CLK_TCK) }) {
        Ok(0) | Err(_) => Read::NotKnown(Why::Unreadable),
        Ok(second) => Read::Known(Moment(ticks.saturating_mul(1000) / second)),
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "kernel_test.rs"]
mod kernel_test;
