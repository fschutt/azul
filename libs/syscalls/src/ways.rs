//! Makes the `connect`, `bind` and `listen` calls of an engine for it, after a look at the address: for the engine of an app in azrun
//! ([`crate::Who::Engine`]) and for the one of a step in azci ([`crate::Who::CiEngine`]).
//!
//! A seccomp filter sees the numbers of a call and not the address behind its pointer. Landlock looks at the port alone, from Linux 6.7 on, and it has no
//! rule for a unix socket that is reached by its path. So the kernel hands these calls to this watch, which runs in the program that started the engine:
//!
//! 1. The engine calls `connect(5, 127.0.0.1:5432)`. The kernel stops the thread and tells the watch.
//! 2. The watch copies the address out of the engine, once. The engine can change its memory afterwards; the watch uses the copy.
//! 3. It compares the address with [`Ways`]. The door of the job is open; port 5432 is another address, and the engine gets `EACCES`.
//! 4. For an open address the watch takes a copy of the socket (`pidfd_getfd`) and connects that one, which connects the socket of the engine too.
//!
//! An app listens on its own port, and only programs of the same machine reach it there: a `bind` to `0.0.0.0:20007` is made on `127.0.0.1:20007`. Many
//! programs write `0.0.0.0` when they mean "here", and an app that was open to the internet would have no proxy in front of it.
//!
//! `listen` is open for unix sockets, and for a TCP socket that got its port from this watch. On any other one the kernel would choose a port and open it on
//! every address of the machine, and Landlock looks at ports in `bind` and `connect` alone.
//!
//! `fchmod` of an app comes here as well: an open file that the app writes gets the mode, and one that it only reads keeps its own ([`mode`]).
//!
//! The path of a unix socket is opened first and judged by where it really leads, so a link out of the folder of the job is refused.
//!
//! The watch has one thread. A `connect` that waits holds up the other connections of the same engine; the engines use sockets that do not wait.

use std::{
    collections::VecDeque,
    ffi::CString,
    fs::{File, Permissions},
    io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::{ffi::OsStrExt, fs::{MetadataExt, PermissionsExt}},
    },
    path::{Path, PathBuf},
    time::Duration,
};

use crate::{
    linux::{answer, handle, here, option, receive, socket_of, tried, Asked, Said, Watching},
    name_of, Machine, Refused,
};

/// Where TCP may go, and UDP where the filter has it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Internet {
    Closed,
    /// These addresses of this machine: the door of a job, or the doors of an app. `::ffff:127.0.0.1` counts as `127.0.0.1`.
    Only(Vec<SocketAddr>),
    /// Any address with one of these ports.
    Ports(Vec<u16>),
}

/// The addresses of one engine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ways {
    pub internet: Internet,
    /// The ports that it may listen on, for programs of this machine: the one of an app. A step has none.
    pub listen: Vec<u16>,
    /// The folder with the unix sockets of the job, and the folders in it: it listens and connects there.
    pub local: Option<PathBuf>,
    /// Sockets of other programs that it connects to, for example the one of the database of the job. Each by where it really lies: the name of a link is
    /// no use here, because the engine could make a link of that name to another socket.
    pub sockets: Vec<PathBuf>,
}

/// So many refusals are answered at once, and each one after them only when [`PAUSE`] is over. A program that got out of its engine and asks in a loop
/// takes little time from the machine then. The watch goes on for the others: an app needs it for each connection to its database.
pub const MOST: u32 = 1000;
pub(crate) const PAUSE: Duration = Duration::from_millis(5);

/// So many sockets with a port are known of one engine; it needs one. A new one takes the place of the oldest, which cannot listen again then.
const MOST_OWN: usize = 64;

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

/// Answers the calls of the process `child`, which was started with this listener. Call it before `wait`: until then the number `child` belongs to this
/// process alone. `heard` gets what was refused, before the engine goes on: for example `Refused::Address` for a connection to 127.0.0.1:5432.
///
/// # Errors
///
/// The error of the system: no handle on the process, or no thread. A sentence for a machine that does not let the watch copy a socket. Every call that
/// needs an answer fails in the process then.
pub fn serve(listener: OwnedFd, child: u32, ways: Ways, mut heard: impl FnMut(Refused) + Send + 'static) -> io::Result<Watching> {
    let ways = Ways { local: ways.local.map(|folder| folder.canonicalize()).transpose()?, ..ways };
    let process = handle(child)?;
    tried(&process)?;
    // the user of the engine: an app of azrun may have another one than the watch
    let user = std::fs::metadata(format!("/proc/{child}")).map(|meta| (meta.uid(), meta.gid()))?;
    let mut watch = Watch { machine: here()?, listener, child, process, ways, own: VecDeque::new() };
    let mut refusals = 0u32;
    Watching::begin("ways-of-an-engine", move |stopped| {
        files_as(user);
        while let Some(asked) = receive(&watch.listener, stopped) {
            let said = watch.judged(&asked);
            answer(&watch.listener, asked.id, said, &mut |refused| {
                refusals = refusals.saturating_add(1);
                heard(refused);
                if refusals > MOST {
                    std::thread::sleep(PAUSE);
                }
            });
        }
    })
}

struct Watch {
    machine: Machine,
    listener: OwnedFd,
    child: u32,
    process: OwnedFd,
    ways: Ways,
    /// The sockets that got one of the ports of the engine here, by their cookies: a number that the kernel gives each socket once.
    ///
    /// The port that the kernel tells of a socket says too little: one that `accept` made shows the port of the engine too. After `connect` with the
    /// family 0 it has none, still shows the old number, and a `listen` would open a port of the system's choice.
    own: VecDeque<u64>,
}

/// Which of the two calls.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Call {
    Connect,
    Bind,
}

fn outside() -> Said {
    Said::Refused(Refused::Address)
}

impl Watch {
    fn judged(&mut self, asked: &Asked) -> Result<(), Said> {
        match u32::try_from(asked.number).ok().and_then(|number| name_of(number, self.machine)) {
            // what was copied counts only while the call still waits: `socket` looks at that after it
            Some("connect") => {
                let address = copied(asked)?;
                self.connect(&self.socket(asked)?, &address)
            }
            Some("bind") => {
                let address = copied(asked)?;
                self.bind(&self.socket(asked)?, &address)
            }
            Some("listen") => self.listen(&self.socket(asked)?, asked.arguments[1]),
            Some("fchmod") => Ok(mode(&File::from(self.socket(asked)?), asked.arguments[1])?),
            _ => Err(Said::Refused(asked.refused(self.machine))),
        }
    }

    /// A copy of the socket that the call is about, or of the file.
    fn socket(&self, asked: &Asked) -> io::Result<OwnedFd> {
        let other;
        let process = if Path::new(&format!("/proc/{}/task/{}", self.child, asked.pid)).exists() {
            &self.process
        } else {
            // a process that the first one started
            other = handle(process_of(asked.pid)?)?;
            &other
        };
        socket_of(asked, &self.listener, process)
    }

    fn connect(&self, socket: &OwnedFd, address: &Address) -> Result<(), Said> {
        match address.family()? {
            libc::AF_UNIX => local(socket, address, Call::Connect, &self.ways),
            libc::AF_INET | libc::AF_INET6 => {
                let to = internet(address).ok_or_else(|| error(libc::EINVAL))?;
                let open = match &self.ways.internet {
                    Internet::Closed => false,
                    Internet::Only(doors) => doors.iter().any(|door| plain(*door) == plain(to)),
                    Internet::Ports(ports) => ports.contains(&to.port()),
                };
                if open { Ok(made(socket, address, Call::Connect)?) } else { Err(outside()) }
            }
            _ => Err(outside()),
        }
    }

    fn bind(&mut self, socket: &OwnedFd, address: &Address) -> Result<(), Said> {
        match address.family()? {
            libc::AF_UNIX => local(socket, address, Call::Bind, &self.ways),
            libc::AF_INET | libc::AF_INET6 => {
                let named = internet(address).ok_or_else(|| error(libc::EINVAL))?;
                match (&self.ways.internet, named.port()) {
                    // a UDP socket takes a port of the system's choice before it asks the DNS
                    (Internet::Ports(_), 0) => return Ok(made(socket, address, Call::Bind)?),
                    (_, port) if port == 0 || !self.ways.listen.contains(&port) => return Err(outside()),
                    _ => {}
                }
                let sixth = named.is_ipv6() && option::<libc::c_int>(socket, libc::IPPROTO_IPV6, libc::IPV6_V6ONLY).is_ok_and(|only| only != 0);
                let here = at_home(named, if sixth { Takes::SixAlone } else { Takes::Both }).ok_or_else(outside)?;
                made(socket, &Address::of(here), Call::Bind)?;
                if self.own.len() >= MOST_OWN {
                    self.own.pop_front();
                }
                self.own.push_back(option(socket, libc::SOL_SOCKET, libc::SO_COOKIE)?);
                Ok(())
            }
            _ => Err(outside()),
        }
    }

    fn listen(&self, socket: &OwnedFd, waiting: u64) -> Result<(), Said> {
        let own = self.own.contains(&option(socket, libc::SOL_SOCKET, libc::SO_COOKIE)?);
        if !own && option::<libc::c_int>(socket, libc::SOL_SOCKET, libc::SO_DOMAIN)? != libc::AF_UNIX {
            return Err(outside());
        }
        let waiting = libc::c_int::try_from(waiting & 0xFFFF_FFFF).unwrap_or(libc::c_int::MAX);
        // SAFETY: plain numbers.
        Ok(done(unsafe { libc::listen(socket.as_raw_fd(), waiting) })?)
    }
}

/// From here on this thread works with files as this user. Only the owner of a file changes its mode, and the files of an app belong to the user of the app.
/// Without the right to it the thread stays as it is: then the app is told that its `fchmod` is not allowed, and all else goes on.
fn files_as((user, group): (u32, u32)) {
    // SAFETY: plain numbers.
    unsafe {
        libc::syscall(libc::SYS_setfsgid, group);
        libc::syscall(libc::SYS_setfsuid, user);
    }
}

/// Sets the mode of a file that the app has open to write, for example of an upload that it has just written. Every other handle keeps its mode, and the
/// answer is "done" all the same: the compiled code that an app reads belongs to all sites, and with the mode 0 none of them would start any more.
fn mode(file: &File, wanted: u64) -> io::Result<()> {
    // SAFETY: plain numbers.
    let flags = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETFL) };
    if [libc::O_WRONLY, libc::O_RDWR].contains(&(flags & libc::O_ACCMODE)) && file.metadata()?.is_file() {
        let bits = u32::try_from(wanted & 0o777).unwrap_or(0);
        file.set_permissions(Permissions::from_mode(bits))?;
    }
    Ok(())
}

/// The number of the process that a thread belongs to.
fn process_of(thread: u32) -> io::Result<u32> {
    // a program names its threads as it likes, also with bytes that are no text
    let status = std::fs::read(format!("/proc/{thread}/status"))?;
    String::from_utf8_lossy(&status).lines().find_map(|line| line.strip_prefix("Tgid:")?.trim().parse().ok()).ok_or_else(|| io::ErrorKind::InvalidData.into())
}

/// `::ffff:127.0.0.1` as `127.0.0.1`: two ways to write one place.
fn plain(address: SocketAddr) -> SocketAddr {
    SocketAddr::new(address.ip().to_canonical(), address.port())
}

/// Which connections a socket for IPv6 takes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Takes {
    /// Also those over IPv4.
    Both,
    /// Those over IPv6 alone (`IPV6_V6ONLY`). Python opens such a one for `::` beside the one for `0.0.0.0`.
    SixAlone,
}

/// The address that an app gets when it asks for `named`: the same one when it belongs to this machine alone, and for "every address" the one of this
/// machine. `None` for another one, for example `192.0.2.7`.
fn at_home(named: SocketAddr, takes: Takes) -> Option<SocketAddr> {
    let ip = named.ip();
    let here = match ip.to_canonical() {
        place if place.is_loopback() => ip,
        place if place.is_unspecified() => match (ip, takes) {
            (IpAddr::V4(_), _) => Ipv4Addr::LOCALHOST.into(),
            (IpAddr::V6(_), Takes::Both) => Ipv4Addr::LOCALHOST.to_ipv6_mapped().into(),
            (IpAddr::V6(_), Takes::SixAlone) => Ipv6Addr::LOCALHOST.into(),
        },
        _ => return None,
    };
    Some(SocketAddr::new(here, named.port()))
}

impl Address {
    fn of(place: SocketAddr) -> Address {
        let mut bytes = [0; LONGEST];
        bytes[2..4].copy_from_slice(&place.port().to_be_bytes());
        let (family, length) = match place.ip() {
            IpAddr::V4(ip) => {
                bytes[4..8].copy_from_slice(&ip.octets());
                (libc::AF_INET, size_of::<libc::sockaddr_in>())
            }
            IpAddr::V6(ip) => {
                bytes[8..24].copy_from_slice(&ip.octets());
                (libc::AF_INET6, size_of::<libc::sockaddr_in6>())
            }
        };
        bytes[..2].copy_from_slice(&u16::try_from(family).unwrap_or(0).to_ne_bytes());
        Address { bytes, length }
    }

    fn family(&self) -> io::Result<libc::c_int> {
        if self.length < 2 { Err(error(libc::EINVAL)) } else { Ok(u16::from_ne_bytes([self.bytes[0], self.bytes[1]]).into()) }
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
    match address.family().ok()? {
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

/// A unix socket in the folder of the job, or one of those that the engine connects to. The place is held open while it is judged and used, so nobody puts
/// another one there in between.
fn local(socket: &OwnedFd, address: &Address, call: Call, ways: &Ways) -> Result<(), Said> {
    let folder = ways.local.as_deref().ok_or_else(outside)?;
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
            let real = std::fs::read_link(by_handle(&there))?;
            if !real.starts_with(folder) && !ways.sockets.contains(&real) {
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
