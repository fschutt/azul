//! The filter on a process of this machine, and the watch that hears of what it refuses.

use std::{
    io,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::net::UnixStream,
    },
    thread::JoinHandle,
};

use crate::{compiled, last, Machine, Refused, Step, Told, Who};

const SET_FILTER: libc::c_ulong = 1;
/// Linux before 5.16 otherwise switches off a guess of the processor (Speculative Store Bypass) for every process with a filter, and PHP gets slower.
/// The filter is no wall against such guesses, and without it they were allowed too.
const KEEP_SPEED: libc::c_ulong = 4;
/// The call gives a descriptor, and who holds it answers for the refused calls (`SECCOMP_FILTER_FLAG_NEW_LISTENER`).
const LISTENER: libc::c_ulong = 8;

/// Puts `filter` over the process that calls it and all that it starts. It can never be taken off again. Makes one call of the system.
fn put(filter: &[Step], flags: libc::c_ulong) -> io::Result<libc::c_long> {
    let program = libc::sock_fprog { len: u16::try_from(filter.len()).map_err(|_| io::ErrorKind::InvalidInput)?, filter: filter.as_ptr().cast_mut().cast() };
    // SAFETY: the struct and the instructions behind it live until the call returns, `Step` has the layout of `sock_filter`, and the kernel copies them.
    let done = unsafe { libc::syscall(libc::SYS_seccomp, SET_FILTER, flags, &raw const program) };
    if done < 0 { Err(io::Error::last_os_error()) } else { Ok(done) }
}

pub(crate) fn here() -> io::Result<Machine> {
    Machine::here().ok_or_else(|| io::ErrorKind::Unsupported.into())
}

/// The filter of `who` over this process, and nobody hears of what it refuses.
///
/// # Errors
///
/// The error of the system, or `Unsupported` for a processor without a list.
pub fn install(who: Who) -> io::Result<()> {
    let flags = match who {
        Who::Job { .. } => 0,
        Who::Engine | Who::Host | Who::CiEngine(_) => KEEP_SPEED,
    };
    put(&compiled(here()?, who, Told::Nobody), flags).map(|_| ())
}

/// Closes in this process, a sandbox of the server functions, what only its host needed ([`last`]).
///
/// # Errors
///
/// As [`install`].
pub fn install_last() -> io::Result<()> {
    put(&last(here()?), KEEP_SPEED).map(|_| ())
}

/// The filter for a process that is about to be started, made ready before the fork.
#[derive(Debug)]
pub struct Ready {
    told: Vec<Step>,
    alone: Vec<Step>,
    tell: UnixStream,
}

/// The end of the way on which the new process sends its listener.
#[derive(Debug)]
pub struct Ear(UnixStream);

/// Makes the filter of `who` ready for a process that this one starts, and the way on which the listener comes back.
///
/// # Errors
///
/// As [`install`].
pub fn ready(who: Who) -> io::Result<(Ready, Ear)> {
    let machine = here()?;
    let (tell, ear) = UnixStream::pair()?;
    ear.set_nonblocking(true)?;
    Ok((Ready { told: compiled(machine, who, Told::ToTheWatch), alone: compiled(machine, who, Told::Nobody), tell }, Ear(ear)))
}

#[repr(C)]
union Room {
    _aligned: libc::cmsghdr,
    bytes: [u8; 64],
}

impl Ready {
    /// Puts the filter on this thread, for good, after `PR_SET_NO_NEW_PRIVS`. Runs between fork and exec: it calls the system and nothing else, and
    /// what it calls after the filter stands is open in every list.
    ///
    /// # Errors
    ///
    /// The error of the system.
    pub fn enter(&self) -> io::Result<()> {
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
pub(crate) struct Answered {
    pub id: u64,
    pub value: i64,
    pub error: i32,
    pub flags: u32,
}

pub(crate) const RECEIVE: libc::c_ulong = 0xC050_2100;
pub(crate) const ANSWER: libc::c_ulong = 0xC018_2101;
/// After so many calls of one process nobody listens any longer, and the kernel refuses by itself: a guest that asks in a loop costs the server nothing.
pub const MOST: u32 = 1000;
/// The thread of a watch waits and counts.
pub(crate) const STACK: usize = 128 * 1024;

/// The watch over one process. It ends with this value, or with the last process that has the filter.
#[derive(Debug)]
pub struct Watching {
    pub(crate) stop: Option<UnixStream>,
    pub(crate) thread: Option<JoinHandle<()>>,
}

impl Drop for Watching {
    fn drop(&mut self) {
        // the other end of it wakes the thread
        drop(self.stop.take());
        if let Some(thread) = self.thread.take() {
            // drop: a panic in what counts was said by the thread, and the watch is over all the same
            let _ = thread.join();
        }
    }
}

/// Answers the refused calls of the process with this listener, and says each to `heard` before the process goes on.
///
/// # Errors
///
/// The error of the system when there is no thread for it. The process is refused all the same: nobody has its listener then.
pub fn watch(listener: OwnedFd, mut heard: impl FnMut(Refused) + Send + 'static) -> io::Result<Watching> {
    let machine = here()?;
    let (stop, stopped) = UnixStream::pair()?;
    let thread = std::thread::Builder::new().name("refused-calls".to_string()).stack_size(STACK).spawn(move || {
        for _ in 0..MOST {
            let Some(refused) = next(&listener, &stopped, machine, &mut heard) else { return };
            // The process may have ended while it waited: then nobody takes the answer.
            let answer = Answered { id: refused.0, value: 0, error: -refused.1.error(), flags: 0 };
            // SAFETY: the kernel reads one struct of this size.
            unsafe { libc::syscall(libc::SYS_ioctl, listener.as_raw_fd(), ANSWER, &raw const answer) };
        }
    })?;
    Ok(Watching { stop: Some(stop), thread: Some(thread) })
}

/// Waits for the next refused call. `None`: the watch is over.
fn next(listener: &OwnedFd, stopped: &UnixStream, machine: Machine, heard: &mut impl FnMut(Refused)) -> Option<(u64, Refused)> {
    let asked = receive(listener, stopped)?;
    let refused = asked.refused(machine);
    heard(refused);
    Some((asked.id, refused))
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
