//! Makes the `connect` and `bind` calls of the engine of a step ([`crate::Who::CiEngine`]) for it, after a look at the address.
//!
//! A seccomp filter sees the numbers of a call and not the address behind its pointer, and Landlock (Linux 6.12) has no rule for a unix socket that is
//! reached by its path. So the kernel hands both calls to this watch, which runs in azci:
//!
//! 1. The engine calls `connect(5, 127.0.0.1:5432)`. The kernel stops the thread and tells the watch.
//! 2. The watch copies the address out of the engine, once. The engine can change its memory afterwards; the watch uses the copy.
//! 3. It compares the address with [`Ways`]. The door of the job is open; port 5432 is another address, and the engine gets `EACCES`.
//! 4. For an open address the watch takes a copy of the socket (`pidfd_getfd`) and connects that one, which connects the socket of the engine too.
//!
//! The path of a unix socket is opened first and judged by where it really leads, so a link out of the folder of the job is refused.
//!
//! The watch has one thread. A `connect` that waits holds up the other connections of the same engine; the engines use sockets that do not wait.

use std::{
    ffi::CString,
    io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::{ffi::OsStrExt, net::UnixStream},
    },
    path::{Path, PathBuf},
};

use crate::{
    linux::{here, receive, Answered, Asked, Watching, ANSWER, STACK},
    name_of, Machine, Refused,
};

/// Where TCP may go, and UDP where the filter has it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Internet {
    Closed,
    /// One address of this machine: the door of the job.
    Only(SocketAddr),
    /// Any address with one of these ports.
    Ports(Vec<u16>),
}

/// The addresses of one step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ways {
    pub internet: Internet,
    /// The folder with the unix sockets of the job, and the folders in it.
    pub local: Option<PathBuf>,
}

/// `struct seccomp_notif` is answered only while its call waits (`SECCOMP_IOCTL_NOTIF_ID_VALID`).
const STILL_WAITS: libc::c_ulong = 0x4008_2102;
const LONGEST: usize = size_of::<libc::sockaddr_storage>();

/// An address, aligned as the kernel wants it.
#[repr(C, align(8))]
struct Address {
    bytes: [u8; LONGEST],
    length: usize,
}

fn error(number: i32) -> io::Error {
    io::Error::from_raw_os_error(number)
}

fn done(result: libc::c_int) -> io::Result<()> {
    if result < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

/// Answers the calls of the process `child`, which was started with this listener and which nobody has waited for yet. `heard` gets what was refused.
///
/// # Errors
///
/// The error of the system: no handle on the process, or no thread. Every call that needs an answer fails in the process then.
pub fn serve(listener: OwnedFd, child: u32, ways: Ways, mut heard: impl FnMut(Refused) + Send + 'static) -> io::Result<Watching> {
    let machine = here()?;
    let ways = Ways { local: ways.local.map(|folder| folder.canonicalize()).transpose()?, ..ways };
    // SAFETY: plain numbers; the descriptor is new and nobody else's.
    let process = unsafe {
        let fd = libc::syscall(libc::SYS_pidfd_open, child, 0u32);
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        OwnedFd::from_raw_fd(RawFd::try_from(fd).map_err(|_| error(libc::EBADF))?)
    };
    let (stop, stopped) = UnixStream::pair()?;
    let thread = std::thread::Builder::new().name("ways-of-a-step".to_string()).stack_size(STACK).spawn(move || {
        while let Some(asked) = receive(&listener, &stopped) {
            let answer = match judged(&asked, &listener, &process, &ways, machine) {
                Ok(()) => 0,
                Err(Said::System(why)) => why.raw_os_error().unwrap_or(libc::EACCES),
                Err(Said::Refused(refused)) => {
                    heard(refused);
                    refused.error()
                }
            };
            let answer = Answered { id: asked.id, value: 0, error: -answer, flags: 0 };
            // SAFETY: the kernel reads one struct of this size. The process may have ended while it waited: then nobody takes the answer.
            unsafe { libc::syscall(libc::SYS_ioctl, listener.as_raw_fd(), ANSWER, &raw const answer) };
        }
    })?;
    Ok(Watching { stop: Some(stop), thread: Some(thread) })
}

/// Why a call did not happen.
enum Said {
    /// It was allowed, and the system said no.
    System(io::Error),
    Refused(Refused),
}

impl From<io::Error> for Said {
    fn from(why: io::Error) -> Said {
        Said::System(why)
    }
}

/// Which of the two calls.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Call {
    Connect,
    Bind,
}

fn judged(asked: &Asked, listener: &OwnedFd, process: &OwnedFd, ways: &Ways, machine: Machine) -> Result<(), Said> {
    let call = match u32::try_from(asked.number).ok().and_then(|number| name_of(number, machine)) {
        Some("connect") => Call::Connect,
        Some("bind") => Call::Bind,
        _ => return Err(Said::Refused(asked.refused(machine))),
    };
    let address = copied(asked)?;
    let socket = i32::try_from(asked.arguments[0] & 0xFFFF_FFFF).map_err(|_| error(libc::EBADF))?;
    // SAFETY: plain numbers; the descriptor is new and nobody else's.
    let socket = unsafe {
        let fd = libc::syscall(libc::SYS_pidfd_getfd, process.as_raw_fd(), socket, 0u32);
        if fd < 0 {
            return Err(io::Error::last_os_error().into());
        }
        OwnedFd::from_raw_fd(RawFd::try_from(fd).map_err(|_| error(libc::EBADF))?)
    };
    // the number of a thread can be somebody else's by now: what was copied counts only while the call still waits
    // SAFETY: the kernel reads one number.
    done(unsafe { libc::syscall(libc::SYS_ioctl, listener.as_raw_fd(), STILL_WAITS, &raw const asked.id) } as libc::c_int)?;
    let outside = Said::Refused(Refused::Address);
    if address.length < 2 {
        return Err(error(libc::EINVAL).into());
    }
    match (i32::from(u16::from_ne_bytes([address.bytes[0], address.bytes[1]])), call) {
        (libc::AF_UNIX, _) => local(&socket, &address, call, ways.local.as_deref().ok_or(outside)?),
        (libc::AF_INET | libc::AF_INET6, Call::Connect) => {
            let to = internet(&address).ok_or(error(libc::EINVAL))?;
            let open = match &ways.internet {
                Internet::Closed => false,
                Internet::Only(door) => to == *door,
                Internet::Ports(ports) => ports.contains(&to.port()),
            };
            if !open {
                return Err(outside);
            }
            Ok(made(&socket, &address, Call::Connect)?)
        }
        // a UDP socket takes a port of the system's choice before it asks the DNS
        (libc::AF_INET | libc::AF_INET6, Call::Bind) => match (&ways.internet, internet(&address)) {
            (Internet::Ports(_), Some(own)) if own.port() == 0 => Ok(made(&socket, &address, Call::Bind)?),
            _ => Err(outside),
        },
        _ => Err(outside),
    }
}

/// The address behind the pointer of the call, copied once.
fn copied(asked: &Asked) -> io::Result<Address> {
    let length = usize::try_from(asked.arguments[2] & 0xFFFF_FFFF).unwrap_or(usize::MAX);
    if length > LONGEST {
        return Err(error(libc::EINVAL));
    }
    let mut address = Address { bytes: [0; LONGEST], length };
    let to = libc::iovec { iov_base: address.bytes.as_mut_ptr().cast(), iov_len: length };
    let from = libc::iovec { iov_base: asked.arguments[1] as *mut libc::c_void, iov_len: length };
    let pid = i32::try_from(asked.pid).map_err(|_| error(libc::ESRCH))?;
    // SAFETY: the kernel writes at most `length` bytes into `bytes`, which is as long; the other address is one of the other process.
    let read = unsafe { libc::process_vm_readv(pid, &raw const to, 1, &raw const from, 1, 0) };
    match usize::try_from(read) {
        Ok(read) if read == length => Ok(address),
        Ok(_) => Err(error(libc::EFAULT)),
        Err(_) => Err(io::Error::last_os_error()),
    }
}

fn internet(address: &Address) -> Option<SocketAddr> {
    let bytes = &address.bytes;
    let port = u16::from_be_bytes([bytes[2], bytes[3]]);
    match i32::from(u16::from_ne_bytes([bytes[0], bytes[1]])) {
        libc::AF_INET if address.length >= size_of::<libc::sockaddr_in>() => Some(SocketAddr::new(Ipv4Addr::new(bytes[4], bytes[5], bytes[6], bytes[7]).into(), port)),
        libc::AF_INET6 if address.length >= size_of::<libc::sockaddr_in6>() - 4 => {
            let ip: [u8; 16] = bytes[8..24].try_into().ok()?;
            Some(SocketAddr::new(IpAddr::V6(Ipv6Addr::from(ip)), port))
        }
        _ => None,
    }
}

fn made(socket: &OwnedFd, address: &Address, call: Call) -> io::Result<()> {
    let length = libc::socklen_t::try_from(address.length).map_err(|_| error(libc::EINVAL))?;
    let at = address.bytes.as_ptr().cast();
    // SAFETY: the address lives until the call returns, is aligned, and is as long as `length` says.
    done(unsafe {
        match call {
            Call::Connect => libc::connect(socket.as_raw_fd(), at, length),
            Call::Bind => libc::bind(socket.as_raw_fd(), at, length),
        }
    })
}

/// Opens a place without any right on it. The last part is not followed when it is a link, unless `through`.
fn place(path: &Path, through: Through) -> io::Result<OwnedFd> {
    let name = CString::new(path.as_os_str().as_bytes())?;
    let flags = match through {
        Through::Links => 0,
        Through::Nothing => libc::O_NOFOLLOW | libc::O_DIRECTORY,
    };
    // SAFETY: the name lives until the call returns; the descriptor is new and nobody else's.
    unsafe {
        let fd = libc::open(name.as_ptr(), libc::O_PATH | libc::O_CLOEXEC | flags);
        if fd < 0 { Err(io::Error::last_os_error()) } else { Ok(OwnedFd::from_raw_fd(fd)) }
    }
}

enum Through {
    Links,
    Nothing,
}

fn by_handle(handle: &OwnedFd) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", handle.as_raw_fd()))
}

/// A unix socket below `folder`. The place is held open while it is judged and used, so nobody puts another one there in between.
fn local(socket: &OwnedFd, address: &Address, call: Call, folder: &Path) -> Result<(), Said> {
    let outside = || Said::Refused(Refused::Address);
    let name = &address.bytes[2..address.length];
    let name = &name[..name.iter().position(|byte| *byte == 0).unwrap_or(name.len())];
    let path = Path::new(std::ffi::OsStr::from_bytes(name));
    // no name, a name without a file, and one that begins at a folder that this process does not know
    if !path.is_absolute() {
        return Err(outside());
    }
    match call {
        Call::Connect => {
            let there = place(path, Through::Links)?;
            if !std::fs::read_link(by_handle(&there))?.starts_with(folder) {
                return Err(outside());
            }
            Ok(made(socket, &named(&by_handle(&there))?, call)?)
        }
        Call::Bind => {
            let (Some(above), Some(own)) = (path.parent(), path.file_name()) else { return Err(outside()) };
            let above = place(above, Through::Nothing)?;
            if !std::fs::read_link(by_handle(&above))?.starts_with(folder) {
                return Err(outside());
            }
            Ok(made(socket, &named(&by_handle(&above).join(own))?, call)?)
        }
    }
}

/// The address of a unix socket at this path.
fn named(path: &Path) -> io::Result<Address> {
    let path = path.as_os_str().as_bytes();
    let mut address = Address { bytes: [0; LONGEST], length: 2 + path.len() + 1 };
    if address.length > size_of::<libc::sockaddr_un>() {
        return Err(error(libc::ENAMETOOLONG));
    }
    address.bytes[..2].copy_from_slice(&u16::try_from(libc::AF_UNIX).unwrap_or(1).to_ne_bytes());
    address.bytes[2..2 + path.len()].copy_from_slice(path);
    Ok(address)
}

#[cfg(test)]
#[path = "ways_test.rs"]
mod tests;
