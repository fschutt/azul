//! The filter on a process of this machine, and the talk with the kernel about the calls that it hands to a watch ([`crate::ways`]).

use std::{
    convert::Infallible,
    io,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::net::UnixStream,
    },
    sync::mpsc::{channel, Receiver, RecvTimeoutError},
    thread::JoinHandle,
    time::Duration,
};

use crate::{alone, compiled, last, Machine, Refused, Signals, Step, ToItself, Told, Who};

const SET_FILTER: libc::c_ulong = 1;
/// The filter stands over every thread of the process or over none (`SECCOMP_FILTER_FLAG_TSYNC`).
const ALL_THREADS: libc::c_ulong = 1;
/// Linux before 5.16 otherwise switches off a guess of the processor (Speculative Store Bypass) for every process with a filter, and PHP gets slower.
/// The filter is no wall against such guesses, and without it they were allowed too.
const KEEP_SPEED: libc::c_ulong = 4;
/// The call gives a descriptor, and who holds it answers for the refused calls (`SECCOMP_FILTER_FLAG_NEW_LISTENER`).
const LISTENER: libc::c_ulong = 8;

/// Puts `filter` over the process that calls it and all that it starts. It can never be taken off again. Makes one call of the system.
pub(crate) fn put(filter: &[Step], flags: libc::c_ulong) -> io::Result<libc::c_long> {
    let program = libc::sock_fprog { len: u16::try_from(filter.len()).map_err(|_| io::ErrorKind::InvalidInput)?, filter: filter.as_ptr().cast_mut().cast() };
    // SAFETY: the struct and the instructions behind it live until the call returns, `Step` has the layout of `sock_filter`, and the kernel copies them.
    let done = unsafe { libc::syscall(libc::SYS_seccomp, SET_FILTER, flags, &raw const program) };
    if done < 0 { Err(io::Error::last_os_error()) } else { Ok(done) }
}

/// No program that this one starts gets more rights. The kernel asks for it before a filter and before a list of Landlock.
pub(crate) fn no_new_rights() -> io::Result<()> {
    // SAFETY: plain numbers.
    let done = unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1 as libc::c_ulong, 0 as libc::c_ulong, 0 as libc::c_ulong, 0 as libc::c_ulong) };
    if done == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

/// How many threads this process has.
pub(crate) fn threads() -> io::Result<usize> {
    Ok(std::fs::read_dir("/proc/self/task")?.count())
}

pub(crate) fn here() -> io::Result<Machine> {
    Machine::here().ok_or_else(|| io::ErrorKind::Unsupported.into())
}

/// [`put`] over all threads of this process. Without it a thread that runs already, for example one of a library, keeps every call of the system.
pub(crate) fn put_on_all(filter: &[Step], flags: libc::c_ulong) -> io::Result<()> {
    match put(filter, flags | ALL_THREADS)? {
        0 => Ok(()),
        // the kernel answers with the number of a thread that has a filter which this one has not, and has changed nothing
        thread => Err(io::Error::other(format!("the thread {thread} of this process has a filter of its own"))),
    }
}

/// The filter of `who` over all threads of this process, and nobody hears of what it refuses.
///
/// # Errors
///
/// The error of the system, or `Unsupported` for a processor without a list.
pub fn install(who: Who) -> io::Result<()> {
    let flags = match who {
        Who::Job { .. } => 0,
        Who::Engine | Who::Host | Who::CiEngine(_) => KEEP_SPEED,
    };
    put_on_all(&compiled(here()?, who, Told::Nobody), flags)
}

/// Closes in this process, which has the filter of a job already, what a program that works alone has no use for ([`alone`]): other processes, and the modes,
/// attributes and times of files. The program that it becomes after this has the same filter.
///
/// # Errors
///
/// As [`install`].
pub fn install_alone() -> io::Result<()> {
    put(&alone(here()?), 0).map(|_| ())
}

/// Closes in this process, a sandbox of the server functions, what only its host needed ([`last`]), and with [`Signals::ByFilter`] the signals to others.
///
/// # Errors
///
/// As [`install`].
pub fn install_last(signals: Signals) -> io::Result<()> {
    let machine = here()?;
    if signals == Signals::ByFilter {
        // before the other one: that closes the call which puts a filter on
        put_on_all(&to_itself(machine)?.of(std::process::id()), KEEP_SPEED)?;
    }
    put_on_all(&last(machine), KEEP_SPEED)
}

fn to_itself(machine: Machine) -> io::Result<ToItself> {
    ToItself::new(machine).ok_or_else(|| io::ErrorKind::Unsupported.into())
}

/// The filter for a process that is about to be started, made ready before the fork.
#[derive(Debug)]
pub struct Ready {
    told: Vec<Step>,
    alone: Vec<Step>,
    signals: Option<ToItself>,
    tell: UnixStream,
}

/// The end of the way on which the new process sends its listener.
#[derive(Debug)]
pub struct Ear(UnixStream);

/// Makes the filter of `who` ready for a process that this one starts, and the way on which the listener comes back. An engine gets the second filter for
/// [`Signals::ByFilter`]. A host does not: it ends its sandboxes with `kill`, and each of them gets that filter by [`install_last`].
///
/// # Errors
///
/// As [`install`].
pub fn ready(who: Who, signals: Signals) -> io::Result<(Ready, Ear)> {
    ready_by(who, signals, |machine, told| compiled(machine, who, told))
}

/// [`ready`] with the filter that `list` makes.
pub(crate) fn ready_by(who: Who, signals: Signals, list: impl Fn(Machine, Told) -> Vec<Step>) -> io::Result<(Ready, Ear)> {
    let machine = here()?;
    let signals = match (who, signals) {
        (Who::Engine | Who::CiEngine(_), Signals::ByFilter) => Some(to_itself(machine)?),
        // the box of a job has a list of processes of its own
        (Who::Engine | Who::CiEngine(_), Signals::ByLandlock) | (Who::Host | Who::Job { .. }, _) => None,
    };
    let (tell, ear) = UnixStream::pair()?;
    ear.set_nonblocking(true)?;
    Ok((Ready { told: list(machine, Told::ToTheWatch), alone: list(machine, Told::Nobody), signals, tell }, Ear(ear)))
}

#[repr(C)]
union Room {
    _aligned: libc::cmsghdr,
    bytes: [u8; 64],
}

impl Ready {
    /// Puts the filter on this thread, for good, after `PR_SET_NO_NEW_PRIVS`. Runs between fork and exec: it only calls the system, and
    /// what it calls after the filter stands is open in every list.
    ///
    /// # Errors
    ///
    /// The error of the system.
    pub fn enter(&self) -> io::Result<()> {
        if let Some(signals) = &self.signals {
            put(&signals.of(std::process::id()), KEEP_SPEED)?;
        }
        match put(&self.told, KEEP_SPEED | LISTENER) {
            Ok(listener) => {
                let listener = RawFd::try_from(listener).map_err(|_| io::Error::from_raw_os_error(libc::EBADF))?;
                let sent = send(self.tell.as_raw_fd(), listener);
                // SAFETY: the descriptor was made by the call above, and nobody else has it.
                unsafe { libc::close(listener) };
                sent
            }
            // A process above this one is watched already, and the kernel allows one watch: the same walls, and nobody counts.
            Err(error) if error.raw_os_error() == Some(libc::EBUSY) => put(&self.alone, KEEP_SPEED).map(|_| ()),
            Err(error) => Err(error),
        }
    }
}

/// Sends one descriptor. Allocates nothing.
fn send(way: RawFd, what: RawFd) -> io::Result<()> {
    let mut byte = [0u8; 1];
    let mut piece = libc::iovec { iov_base: byte.as_mut_ptr().cast(), iov_len: 1 };
    let mut room = Room { bytes: [0; 64] };
    // SAFETY: `room` is aligned for a header and larger than one with a descriptor; all that the message points to lives until the call returns.
    unsafe {
        let mut message: libc::msghdr = std::mem::zeroed();
        message.msg_iov = &raw mut piece;
        message.msg_iovlen = 1;
        message.msg_control = (&raw mut room).cast();
        message.msg_controllen = libc::CMSG_SPACE(4) as _;
        let head = libc::CMSG_FIRSTHDR(&raw const message);
        (*head).cmsg_level = libc::SOL_SOCKET;
        (*head).cmsg_type = libc::SCM_RIGHTS;
        (*head).cmsg_len = libc::CMSG_LEN(4) as _;
        libc::CMSG_DATA(head).cast::<RawFd>().write_unaligned(what);
        if libc::sendmsg(way, &raw const message, libc::MSG_NOSIGNAL) < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
    }
}

impl Ear {
    /// The listener of the process, once it was started: it was sent before its program began. `None` when it sent none (it has no watch).
    ///
    /// # Errors
    ///
    /// The error of the system.
    pub fn listener(self) -> io::Result<Option<OwnedFd>> {
        let mut byte = [0u8; 1];
        let mut piece = libc::iovec { iov_base: byte.as_mut_ptr().cast(), iov_len: 1 };
        let mut room = Room { bytes: [0; 64] };
        // SAFETY: as in `send`; a descriptor that came is new in this process and belongs to the caller alone.
        unsafe {
            let mut message: libc::msghdr = std::mem::zeroed();
            message.msg_iov = &raw mut piece;
            message.msg_iovlen = 1;
            message.msg_control = (&raw mut room).cast();
            message.msg_controllen = libc::CMSG_SPACE(4) as _;
            if libc::recvmsg(self.0.as_raw_fd(), &raw mut message, libc::MSG_CMSG_CLOEXEC) < 0 {
                let error = io::Error::last_os_error();
                return if error.kind() == io::ErrorKind::WouldBlock { Ok(None) } else { Err(error) };
            }
            let head = libc::CMSG_FIRSTHDR(&raw const message);
            if head.is_null() || (*head).cmsg_level != libc::SOL_SOCKET || (*head).cmsg_type != libc::SCM_RIGHTS {
                return Ok(None);
            }
            Ok(Some(OwnedFd::from_raw_fd(libc::CMSG_DATA(head).cast::<RawFd>().read_unaligned())))
        }
    }
}

/// `struct seccomp_notif`.
#[repr(C)]
#[derive(Default)]
pub(crate) struct Asked {
    pub id: u64,
    pub pid: u32,
    flags: u32,
    pub number: i32,
    way: u32,
    at: u64,
    pub arguments: [u64; 6],
}

/// `struct seccomp_notif_resp`.
#[repr(C)]
struct Answered {
    pub id: u64,
    pub value: i64,
    pub error: i32,
    pub flags: u32,
}

const RECEIVE: libc::c_ulong = 0xC050_2100;
const ANSWER: libc::c_ulong = 0xC018_2101;
/// The thread of a watch waits and counts.
const STACK: usize = 128 * 1024;

/// How long the end of a watch is waited for.
const LAST_ANSWER: Duration = Duration::from_secs(2);

/// The watch over one process. It ends with this value, or with the last process that has the filter.
#[derive(Debug)]
pub struct Watching {
    stop: Option<UnixStream>,
    thread: Option<JoinHandle<()>>,
    /// Closed when the thread has ended.
    ended: Receiver<Infallible>,
}

impl Watching {
    /// Runs `work` on a thread of its own. The stream that it gets can be read when the watch is over.
    pub(crate) fn begin(name: &str, work: impl FnOnce(&UnixStream) + Send + 'static) -> io::Result<Watching> {
        let (stop, stopped) = UnixStream::pair()?;
        let (runs, ended) = channel();
        let thread = std::thread::Builder::new().name(name.to_string()).stack_size(STACK).spawn(move || {
            let _runs = runs;
            work(&stopped);
        })?;
        Ok(Watching { stop: Some(stop), thread: Some(thread), ended })
    }
}

impl Drop for Watching {
    fn drop(&mut self) {
        // the other end of it wakes the thread
        drop(self.stop.take());
        match self.ended.recv_timeout(LAST_ANSWER) {
            Ok(never) => match never {},
            Err(RecvTimeoutError::Disconnected) => {
                if let Some(thread) = self.thread.take() {
                    // drop: a panic in what counts was said by the thread, and the watch is over all the same
                    let _ = thread.join();
                }
            }
            // The thread holds the last copy of a socket that waits at its end until the other side has read everything (`SO_LINGER`). It ends when the other
            // side reads or goes away, and the caller goes on now.
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

/// `struct seccomp_notif` is answered only while its call waits (`SECCOMP_IOCTL_NOTIF_ID_VALID`).
const STILL_WAITS: libc::c_ulong = 0x4008_2102;

/// Fails when nobody waits for the answer any more: the number of a thread can be somebody else's by then.
fn still_waits(listener: &OwnedFd, id: u64) -> io::Result<()> {
    // SAFETY: the kernel reads one number.
    if unsafe { libc::syscall(libc::SYS_ioctl, listener.as_raw_fd(), STILL_WAITS, &raw const id) } == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

/// A copy of the socket that is the first argument of the call. What was read of the process before this counts only when this comes back well.
pub(crate) fn socket_of(asked: &Asked, listener: &OwnedFd, process: &OwnedFd) -> io::Result<OwnedFd> {
    let socket = i32::try_from(asked.arguments[0] & 0xFFFF_FFFF).map_err(|_| io::Error::from_raw_os_error(libc::EBADF))?;
    // SAFETY: plain numbers.
    let socket = new(unsafe { libc::syscall(libc::SYS_pidfd_getfd, process.as_raw_fd(), socket, 0u32) })?;
    still_waits(listener, asked.id)?;
    Ok(socket)
}

/// The descriptor that a call has just made.
fn new(made: libc::c_long) -> io::Result<OwnedFd> {
    if made < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: it is new and nobody else's.
    Ok(unsafe { OwnedFd::from_raw_fd(RawFd::try_from(made).map_err(|_| io::Error::from_raw_os_error(libc::EBADF))?) })
}

/// A handle on the process with this number.
pub(crate) fn handle(process: u32) -> io::Result<OwnedFd> {
    // SAFETY: plain numbers.
    new(unsafe { libc::syscall(libc::SYS_pidfd_open, process, 0u32) })
}

/// A number that the kernel keeps about a socket: `libc::c_int` for most of them, `u64` for `SO_COOKIE`.
pub(crate) fn option<Number: Copy + Default>(socket: &OwnedFd, level: libc::c_int, name: libc::c_int) -> io::Result<Number> {
    let mut value = Number::default();
    let mut length = libc::socklen_t::try_from(size_of::<Number>()).map_err(|_| io::ErrorKind::InvalidInput)?;
    // SAFETY: the kernel writes at most `length` bytes into `value`, and both kinds of number take every value.
    let done = unsafe { libc::getsockopt(socket.as_raw_fd(), level, name, (&raw mut value).cast(), &raw mut length) };
    if done == 0 { Ok(value) } else { Err(io::Error::last_os_error()) }
}

/// Copies one file of the process, as the watch does for each `connect`, `bind` and `listen`, so that a machine that forbids it says so when the app starts.
pub(crate) fn tried(process: &OwnedFd) -> io::Result<()> {
    // SAFETY: plain numbers.
    match new(unsafe { libc::syscall(libc::SYS_pidfd_getfd, process.as_raw_fd(), 0, 0u32) }) {
        Ok(_) => Ok(()),
        Err(why) => match why.raw_os_error() {
            // it has no file 0, or it has ended already
            Some(libc::EBADF | libc::ESRCH) => Ok(()),
            _ => Err(io::Error::new(
                why.kind(),
                format!("this machine does not let a program take a copy of a socket of the programs that it started (pidfd_getfd: {why}). It needs kernel.yama.ptrace_scope 0 or 1, and in a container the right CAP_SYS_PTRACE"),
            )),
        },
    }
}

/// Why a call did not happen.
pub(crate) enum Said {
    /// It was allowed, and the system said no.
    System(io::Error),
    Refused(Refused),
}

impl From<io::Error> for Said {
    fn from(why: io::Error) -> Said {
        Said::System(why)
    }
}

/// Gives the process its answer, after a refusal was said to `heard`.
pub(crate) fn answer(listener: &OwnedFd, id: u64, said: Result<(), Said>, heard: &mut impl FnMut(Refused)) {
    let error = match said {
        Ok(()) => 0,
        Err(Said::System(why)) => why.raw_os_error().unwrap_or(libc::EACCES),
        Err(Said::Refused(refused)) => {
            heard(refused);
            refused.error()
        }
    };
    let answer = Answered { id, value: 0, error: -error, flags: 0 };
    // SAFETY: the kernel reads one struct of this size. The process may have ended while it waited: then nobody takes the answer.
    unsafe { libc::syscall(libc::SYS_ioctl, listener.as_raw_fd(), ANSWER, &raw const answer) };
}

impl Asked {
    pub(crate) fn refused(&self, machine: Machine) -> Refused {
        Refused::of(u32::try_from(self.number).unwrap_or(u32::MAX), &self.arguments, machine)
    }
}

/// Waits for the next call that the kernel gives to the watch. `None`: the watch is over.
pub(crate) fn receive(listener: &OwnedFd, stopped: &UnixStream) -> Option<Asked> {
    loop {
        let mut list = [listener.as_raw_fd(), stopped.as_raw_fd()].map(|fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 });
        // SAFETY: poll(2) reads and writes the two entries of `list`.
        if unsafe { libc::poll(list.as_mut_ptr(), 2, -1) } < 0 {
            if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return None;
        }
        if list[1].revents != 0 || list[0].revents & libc::POLLIN == 0 {
            return None;
        }
        let mut asked = Asked::default();
        // SAFETY: the kernel writes one struct of this size, which has to be zero before.
        if unsafe { libc::syscall(libc::SYS_ioctl, listener.as_raw_fd(), RECEIVE, &raw mut asked) } != 0 {
            match io::Error::last_os_error().raw_os_error() {
                // the process ended or got a signal before it was asked
                Some(libc::ENOENT | libc::EINTR) => continue,
                _ => return None,
            }
        }
        return Some(asked);
    }
}

#[cfg(test)]
#[path = "linux_test.rs"]
mod tests;
