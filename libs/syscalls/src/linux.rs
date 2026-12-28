//! The filter on a process of this machine, and the watch that hears of what it refuses.

use std::{
    collections::VecDeque,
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

use crate::{
    compiled, last, name_of,
    ways::{copied, internet, made, Address, Call},
    Machine, Refused, Signals, Step, ToItself, Told, Who,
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

/// Closes in this process, a sandbox of the server functions, what only its host needed ([`last`]), and with [`Signals::ByFilter`] the signals to others.
///
/// # Errors
///
/// As [`install`].
pub fn install_last(signals: Signals) -> io::Result<()> {
    let machine = here()?;
    if signals == Signals::ByFilter {
        // before the other one: that closes the call which puts a filter on
        put(&to_itself(machine)?.of(std::process::id()), KEEP_SPEED)?;
    }
    put(&last(machine), KEEP_SPEED).map(|_| ())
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
    let machine = here()?;
    let signals = match (who, signals) {
        (Who::Engine | Who::CiEngine(_), Signals::ByFilter) => Some(to_itself(machine)?),
        // the box of a job has a list of processes of its own
        (Who::Engine | Who::CiEngine(_), Signals::ByLandlock) | (Who::Host | Who::Job { .. }, _) => None,
    };
    let (tell, ear) = UnixStream::pair()?;
    ear.set_nonblocking(true)?;
    Ok((Ready { told: compiled(machine, who, Told::ToTheWatch), alone: compiled(machine, who, Told::Nobody), signals, tell }, Ear(ear)))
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
/// After so many refusals of one process nobody listens any longer, and the kernel refuses by itself: a guest that asks in a loop takes no time from the server.
pub const MOST: u32 = 1000;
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
            // The thread holds the last copy of a socket that sends for as long as its process said (`SO_LINGER`), for example an hour. It ends by itself
            // after that, and the caller goes on now.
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

/// Where a socket may listen.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Listens {
    /// On a port that the watch gave it: a `bind` with a port holds for good.
    OnItsPort,
    /// Only a unix socket: one of the internet is refused.
    OnThisMachine,
}

/// Makes the `listen` that a process asked for, on a copy of its socket.
pub(crate) fn listened(socket: &OwnedFd, waiting: u64, listens: Listens) -> Result<(), Said> {
    if listens == Listens::OnThisMachine && option::<libc::c_int>(socket, libc::SO_DOMAIN)? != libc::AF_UNIX {
        return Err(Said::Refused(Refused::Address));
    }
    let waiting = libc::c_int::try_from(waiting & 0xFFFF_FFFF).unwrap_or(libc::c_int::MAX);
    // SAFETY: plain numbers.
    if unsafe { libc::listen(socket.as_raw_fd(), waiting) } == 0 { Ok(()) } else { Err(io::Error::last_os_error().into()) }
}

/// A number that the kernel keeps about a socket (`SOL_SOCKET`): `libc::c_int` for most of them, `u64` for `SO_COOKIE`.
fn option<Number: Copy + Default>(socket: &OwnedFd, name: libc::c_int) -> io::Result<Number> {
    let mut value = Number::default();
    let mut length = libc::socklen_t::try_from(size_of::<Number>()).map_err(|_| io::ErrorKind::InvalidInput)?;
    // SAFETY: the kernel writes at most `length` bytes into `value`, and both kinds of number take every value.
    let done = unsafe { libc::getsockopt(socket.as_raw_fd(), libc::SOL_SOCKET, name, (&raw mut value).cast(), &raw mut length) };
    if done == 0 { Ok(value) } else { Err(io::Error::last_os_error()) }
}

/// So many sockets with a port are known of one engine; it needs one. A new one takes the place of the oldest, which cannot listen again then.
const MOST_BOUND: usize = 64;

/// The ports of an engine, and its sockets that have one of them.
///
/// A socket is known by its cookie, a number that the kernel gives each socket once. The port that the kernel tells of a socket says too little: one that
/// `accept` made shows the port of the engine. After `connect` with the family 0 it has none, still shows the old number, and a `listen` would open a port
/// of the system's choice.
struct Bound {
    ports: Vec<u16>,
    cookies: VecDeque<u64>,
}

impl Bound {
    /// Makes the `bind` that an engine asked for, when the port is one of its own.
    fn bind(&mut self, socket: &OwnedFd, address: &Address) -> Result<(), Said> {
        if !internet(address).is_some_and(|own| own.port() != 0 && self.ports.contains(&own.port())) {
            return Err(Said::Refused(Refused::Address));
        }
        made(socket, address, Call::Bind)?;
        if self.cookies.len() >= MOST_BOUND {
            self.cookies.pop_front();
        }
        self.cookies.push_back(option(socket, libc::SO_COOKIE)?);
        Ok(())
    }

    fn listen(&self, socket: &OwnedFd, waiting: u64) -> Result<(), Said> {
        let known = self.cookies.contains(&option(socket, libc::SO_COOKIE)?);
        listened(socket, waiting, if known { Listens::OnItsPort } else { Listens::OnThisMachine })
    }

    /// What the watch of an engine says to a call: `bind` and `listen` are made here, and everything else is refused.
    fn judged(&mut self, asked: &Asked, listener: &OwnedFd, machine: Machine) -> Result<(), Said> {
        let name = u32::try_from(asked.number).ok().and_then(|number| name_of(number, machine));
        let socket = || socket_of(asked, listener, &handle(process_of(asked.pid)?)?);
        match name {
            Some("bind") => {
                // what was copied counts only while the call still waits: `socket` looks at that after it
                let address = copied(asked)?;
                self.bind(&socket()?, &address)
            }
            Some("listen") => self.listen(&socket()?, asked.arguments[1]),
            _ => Err(Said::Refused(asked.refused(machine))),
        }
    }
}

/// The number of the process that a thread belongs to.
fn process_of(thread: u32) -> io::Result<u32> {
    // a program names its threads as it likes, also with bytes that are no text
    let status = std::fs::read(format!("/proc/{thread}/status"))?;
    String::from_utf8_lossy(&status).lines().find_map(|line| line.strip_prefix("Tgid:")?.trim().parse().ok()).ok_or_else(|| io::ErrorKind::InvalidData.into())
}

/// Copies one file of the process, as the watch does for each `bind` and `listen`, so that a machine that forbids it says so when the app starts.
fn tried(process: &OwnedFd) -> io::Result<()> {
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

/// Answers the calls of the process `child`, which was started with this listener. `ports` are the ones that it may listen on: a `bind` to one of them and the
/// `listen` after it are made for it. Everything else is refused and said to `heard` before the process goes on.
///
/// # Errors
///
/// The error of the system when there is no thread for it, or a sentence for a machine that does not let the watch copy a socket. The process is refused all
/// the same: nobody has its listener then.
pub fn watch(listener: OwnedFd, child: u32, ports: Vec<u16>, mut heard: impl FnMut(Refused) + Send + 'static) -> io::Result<Watching> {
    let machine = here()?;
    if !ports.is_empty() {
        tried(&handle(child)?)?;
    }
    let mut bound = Bound { ports, cookies: VecDeque::new() };
    Watching::begin("refused-calls", move |stopped| {
        let mut refusals = 0;
        while refusals < MOST {
            let Some(asked) = receive(&listener, stopped) else { return };
            answer(&listener, asked.id, bound.judged(&asked, &listener, machine), &mut |refused| {
                refusals += 1;
                heard(refused);
            });
        }
    })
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
