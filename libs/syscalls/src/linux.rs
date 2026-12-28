//! The filter on a process of this machine, and the watch that hears of what it refuses.

use std::{
    io,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::net::UnixStream,
    },
    thread::JoinHandle,
};

use crate::{
    attributes::{self, Places},
    compiled, last, name_of, Machine, Refused, Step, Told, Who,
};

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
struct Answered {
    pub id: u64,
    pub value: i64,
    pub error: i32,
    pub flags: u32,
}

const RECEIVE: libc::c_ulong = 0xC050_2100;
const ANSWER: libc::c_ulong = 0xC018_2101;
/// After so many refusals of one process nobody listens any longer, and the kernel refuses by itself. A call that was made for it, and one that the system said
/// no to, does not count.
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

/// `struct seccomp_notif` is answered only while its call waits (`SECCOMP_IOCTL_NOTIF_ID_VALID`).
const STILL_WAITS: libc::c_ulong = 0x4008_2102;

/// Fails when nobody waits for the answer any more: the number of a thread can be somebody else's by then.
pub(crate) fn still_waits(listener: &OwnedFd, id: u64) -> io::Result<()> {
    // SAFETY: the kernel reads one number.
    if unsafe { libc::syscall(libc::SYS_ioctl, listener.as_raw_fd(), STILL_WAITS, &raw const id) } == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

/// The low half of an argument.
pub(crate) fn word(asked: &Asked, at: usize) -> u32 {
    u32::try_from(asked.arguments[at] & 0xFFFF_FFFF).unwrap_or(u32::MAX)
}

pub(crate) fn done(answer: libc::c_int) -> io::Result<()> {
    if answer < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

/// Copies memory of the process, from the address `from` on. How much there was; the end of what is there can come earlier than that of `into`.
pub(crate) fn read_of(asked: &Asked, from: u64, into: &mut [u8]) -> io::Result<usize> {
    let to = libc::iovec { iov_base: into.as_mut_ptr().cast(), iov_len: into.len() };
    let from = libc::iovec { iov_base: from as *mut libc::c_void, iov_len: into.len() };
    let pid = i32::try_from(asked.pid).map_err(|_| io::Error::from_raw_os_error(libc::ESRCH))?;
    // SAFETY: the kernel writes at most the length of `into` there; the other address is one of the other process.
    let read = unsafe { libc::process_vm_readv(pid, &raw const to, 1, &raw const from, 1, 0) };
    usize::try_from(read).map_err(|_| io::Error::last_os_error())
}

/// A copy of what the process that asks has open under this number. What was read of it before this counts only when this comes back well.
pub(crate) fn handle_of(asked: &Asked, listener: &OwnedFd, number: RawFd) -> io::Result<OwnedFd> {
    copy_of(asked, listener, &handle(process_of(asked.pid)?)?, number)
}

/// A copy of the socket that is the first argument of the call, as [`handle_of`].
pub(crate) fn socket_of(asked: &Asked, listener: &OwnedFd, process: &OwnedFd) -> io::Result<OwnedFd> {
    copy_of(asked, listener, process, RawFd::from_ne_bytes(word(asked, 0).to_ne_bytes()))
}

fn copy_of(asked: &Asked, listener: &OwnedFd, process: &OwnedFd, number: RawFd) -> io::Result<OwnedFd> {
    // SAFETY: plain numbers.
    let copy = new(unsafe { libc::syscall(libc::SYS_pidfd_getfd, process.as_raw_fd(), number, 0u32) })?;
    still_waits(listener, asked.id)?;
    Ok(copy)
}

/// The descriptor that a call has just made.
pub(crate) fn new(made: libc::c_long) -> io::Result<OwnedFd> {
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

/// On which sockets an engine may listen, besides those of this machine that it could bind.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Listens {
    /// On one that has a port: the rules of Landlock have looked at it when it was bound.
    OnItsPort,
    /// On none of the internet.
    Nowhere,
}

/// What became of a `listen`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Listened {
    Done,
    Refused,
}

/// Makes the `listen` that a process asked for, on a copy of its socket.
///
/// A socket at rest that has a port was given it by `bind`, and keeps it: the kernel takes the port of a failed `connect` away again. So whatever another
/// thread does with the socket meanwhile, this never opens a port of the system's choice.
pub(crate) fn listened(socket: &OwnedFd, waiting: u64, listens: Listens) -> io::Result<Listened> {
    /// `TCP_CLOSE` and `TCP_LISTEN`, the first byte of `struct tcp_info`.
    const AT_REST: [u8; 2] = [7, 10];
    if option(socket, libc::SOL_SOCKET, libc::SO_DOMAIN)? != libc::AF_UNIX {
        let has_a_port = || Ok::<bool, io::Error>(AT_REST.contains(&option(socket, libc::IPPROTO_TCP, libc::TCP_INFO)?.to_ne_bytes()[0]) && port(socket)? != 0);
        if listens == Listens::Nowhere || !has_a_port()? {
            return Ok(Listened::Refused);
        }
    }
    let waiting = libc::c_int::try_from(waiting & 0xFFFF_FFFF).unwrap_or(libc::c_int::MAX);
    // SAFETY: plain numbers.
    if unsafe { libc::listen(socket.as_raw_fd(), waiting) } == 0 { Ok(Listened::Done) } else { Err(io::Error::last_os_error()) }
}

/// The first four bytes of a setting of a socket.
fn option(socket: &OwnedFd, level: libc::c_int, name: libc::c_int) -> io::Result<libc::c_int> {
    let mut value: libc::c_int = 0;
    let mut length = libc::socklen_t::try_from(size_of::<libc::c_int>()).unwrap_or(4);
    // SAFETY: the kernel writes at most `length` bytes into `value`.
    let done = unsafe { libc::getsockopt(socket.as_raw_fd(), level, name, (&raw mut value).cast(), &raw mut length) };
    if done == 0 { Ok(value) } else { Err(io::Error::last_os_error()) }
}

/// The port that a socket of the internet has on this machine; 0 for none.
fn port(socket: &OwnedFd) -> io::Result<u16> {
    // SAFETY: the struct holds numbers only, all zero is a value of it.
    let mut address: libc::sockaddr_in6 = unsafe { std::mem::zeroed() };
    let mut length = libc::socklen_t::try_from(size_of::<libc::sockaddr_in6>()).unwrap_or(28);
    // SAFETY: the kernel writes at most `length` bytes into `address`. The port stands at the same place for IPv4.
    let done = unsafe { libc::getsockname(socket.as_raw_fd(), (&raw mut address).cast(), &raw mut length) };
    if done == 0 { Ok(u16::from_be(address.sin6_port)) } else { Err(io::Error::last_os_error()) }
}

/// The number of the process that a thread belongs to.
fn process_of(thread: u32) -> io::Result<u32> {
    let status = std::fs::read_to_string(format!("/proc/{thread}/status"))?;
    status.lines().find_map(|line| line.strip_prefix("Tgid:")?.trim().parse().ok()).ok_or_else(|| io::ErrorKind::InvalidData.into())
}

/// What the watch of an engine says to a call: `listen` is made here when the socket has a port, a change of rights and times when the program may write the
/// file, and everything else is refused.
fn judged(asked: &Asked, listener: &OwnedFd, places: &Places, machine: Machine) -> Result<(), Said> {
    let name = u32::try_from(asked.number).ok().and_then(|number| name_of(number, machine)).unwrap_or_default();
    if let Some(call) = attributes::Call::of(name) {
        return attributes::changed(call, asked, listener, places);
    }
    if name != "listen" {
        return Err(Said::Refused(asked.refused(machine)));
    }
    let socket = handle_of(asked, listener, RawFd::from_ne_bytes(word(asked, 0).to_ne_bytes()))?;
    match listened(&socket, asked.arguments[1], Listens::OnItsPort)? {
        Listened::Done => Ok(()),
        Listened::Refused => Err(Said::Refused(Refused::Address)),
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

/// Answers the calls of the process with this listener. A `listen` on a socket that has a port is made for it, and so are changes of the rights and times of
/// files in `places`. Everything else is refused and said to `heard` before the process goes on.
///
/// # Errors
///
/// The error of the system when there is no thread for it. The process is refused all the same: nobody has its listener then.
pub fn watch(listener: OwnedFd, places: Places, mut heard: impl FnMut(Refused) + Send + 'static) -> io::Result<Watching> {
    let machine = here()?;
    let (stop, stopped) = UnixStream::pair()?;
    let thread = std::thread::Builder::new().name("refused-calls".to_string()).stack_size(STACK).spawn(move || {
        let mut refusals = 0;
        while refusals < MOST {
            let Some(asked) = receive(&listener, &stopped) else { return };
            answer(&listener, asked.id, judged(&asked, &listener, &places, machine), &mut |refused| {
                refusals += 1;
                heard(refused);
            });
        }
    })?;
    Ok(Watching { stop: Some(stop), thread: Some(thread) })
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
