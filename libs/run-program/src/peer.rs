//! Whose program holds the other end of a connection.
//!
//! A server on `127.0.0.1` is reached by every account of the computer. So a stranger can ask it, and he can listen on its port while it
//! does not run, for example on that of the mail bridge, where a mail program sends its password by itself. [`owner_of`] asks the system
//! after each accept. What the system does not say is an answer of its own ([`Owner::Unknown`]), and a server treats it as a stranger.
//!
//! - **Linux**: `/proc/net/tcp` and `tcp6` name the account of every connection.
//! - **macOS**: libproc shows the open sockets of a person's own programs, and nothing of the others'. The connection is in
//!   one of ours, or it is not known.
//! - **Windows**: the table of connections names the process, its token the account. The network drives of Explorer are opened by
//!   the system service "WebClient", which runs as an account of its own: [`Owner::FilesService`].

use std::net::SocketAddr;

/// Who holds the other end of a connection.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    /// A program of the account that this program runs as.
    Same,
    /// Windows' "WebClient" service, which opens network drives for every account. Whose drive it is, it does not say.
    FilesService,
    /// A program of another account.
    Other,
    /// It could not be found out.
    Unknown(Unknown),
}

/// Why it is not known who holds a connection.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unknown {
    /// The system lists no such connection: its program has closed it, or (macOS) it is none of this person's.
    NotListed,
    /// The system's list could not be read; the error's number.
    List(i32),
    /// The program could not be asked for its account; the error's number.
    Program(i32),
    /// Windows' service manager did not say which process the "WebClient" service is; the error's number.
    Services(i32),
    /// The connection has no addresses any more.
    Addresses,
    /// A system nobody has written this for.
    System,
}

impl std::fmt::Display for Unknown {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Unknown::NotListed => write!(f, "no program of this person has it open"),
            Unknown::List(code) => write!(f, "the system's list of connections cannot be read (error {code})"),
            Unknown::Program(code) => write!(f, "the program does not say its account (error {code})"),
            Unknown::Services(code) => write!(f, "the service manager does not answer (error {code})"),
            Unknown::Addresses => write!(f, "it was closed at once"),
            Unknown::System => write!(f, "this system is not supported"),
        }
    }
}

/// Who holds the other end of `stream`, a connection this process accepted.
pub fn owner_of(stream: &std::net::TcpStream) -> Owner {
    match (stream.peer_addr(), stream.local_addr()) {
        (Ok(theirs), Ok(ours)) => system::owner(plain(theirs), plain(ours)),
        _ => Owner::Unknown(Unknown::Addresses),
    }
}

/// `::ffff:127.0.0.1` is 127.0.0.1.
fn plain(address: SocketAddr) -> SocketAddr {
    SocketAddr::new(address.ip().to_canonical(), address.port())
}

/// The number of the last system error.
#[cfg(any(target_os = "macos", windows))]
fn last_code() -> i32 {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

/// Linux' table of connections, as text: read on every system by the tests.
#[cfg(any(target_os = "linux", target_os = "android", test))]
mod table {
    use std::{
        io::{self, ErrorKind},
        net::{IpAddr, SocketAddr},
    };

    use super::{Owner, Unknown};

    /// An address of the table: the bytes of the address in groups of four, each as a number of this computer, then the port.
    fn address(word: &str) -> Option<SocketAddr> {
        let (ip, port) = word.split_once(':')?;
        let port = u16::from_str_radix(port, 16).ok()?;
        let mut bytes = Vec::with_capacity(16);
        for group in ip.as_bytes().chunks(8) {
            let number = u32::from_str_radix(std::str::from_utf8(group).ok()?, 16).ok()?;
            bytes.extend(number.to_ne_bytes());
        }
        let ip = match <[u8; 4]>::try_from(bytes.as_slice()) {
            Ok(four) => IpAddr::from(four),
            Err(_) => IpAddr::from(<[u8; 16]>::try_from(bytes.as_slice()).ok()?),
        };
        Some(super::plain(SocketAddr::new(ip, port)))
    }

    /// The account that has the connection from `theirs` to `ours` open. A closed one stays in the table for a while,
    /// without a file (inode 0) and as the system's own: none.
    pub(super) fn account(table: &str, theirs: SocketAddr, ours: SocketAddr) -> Option<u32> {
        table.lines().skip(1).find_map(|line| {
            let words: Vec<&str> = line.split_whitespace().collect();
            let (&local, &remote, &uid, &inode) = (words.get(1)?, words.get(2)?, words.get(7)?, words.get(9)?);
            let open = address(local)? == theirs && address(remote)? == ours && inode != "0";
            if open { uid.parse().ok() } else { None }
        })
    }

    /// Whose the end `theirs` is for a program of the account `own`. `read` has what came of reading the table of IPv4 and that of IPv6: a program
    /// that asks 127.0.0.1 over a socket of IPv6 stands in the second one. A table that cannot be read or is forbidden (a sandbox) might have the
    /// line, so without a line in the other one there is no answer. Only a computer without IPv6 has no second table.
    pub(super) fn owner(read: [io::Result<String>; 2], own: u32, theirs: SocketAddr, ours: SocketAddr) -> Owner {
        let has_no_ipv6 = matches!(&read[1], Err(why) if why.kind() == ErrorKind::NotFound);
        let mut unread = None;
        for (at, table) in read.into_iter().enumerate() {
            match table.map(|text| account(&text, theirs, ours)) {
                Ok(Some(uid)) if uid == own => return Owner::Same,
                Ok(Some(_)) => return Owner::Other,
                Ok(None) => {}
                Err(_) if at == 1 && has_no_ipv6 => {}
                Err(why) => unread = Some(why.raw_os_error().unwrap_or(0)),
            }
        }
        Owner::Unknown(unread.map_or(Unknown::NotListed, Unknown::List))
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
mod system {
    use std::net::SocketAddr;

    use super::{table, Owner};

    pub(super) fn owner(theirs: SocketAddr, ours: SocketAddr) -> Owner {
        // SAFETY: takes nothing and cannot fail.
        let own = unsafe { libc::geteuid() };
        table::owner(["/proc/self/net/tcp", "/proc/self/net/tcp6"].map(std::fs::read_to_string), own, theirs, ours)
    }
}

/// The record of one socket as macOS's libproc writes it (`struct socket_fdinfo` in `sys/proc_info.h`): the places of the
/// fields, from a C program over the header of the SDK.
#[cfg(any(target_os = "macos", test))]
mod record {
    use std::net::{IpAddr, SocketAddr};

    pub(super) const SIZE: usize = 792;
    const KIND: usize = 256;
    const KIND_TCP: i32 = 2;
    const REMOTE_PORT: usize = 264;
    const LOCAL_PORT: usize = 268;
    const FAMILY: usize = 288;
    const FAMILY_V6: u8 = 2;
    const REMOTE: usize = 296;
    const LOCAL: usize = 312;
    const STATE: usize = 344;
    /// `TSI_S_CLOSED` and `TSI_S_TIME_WAIT`: the program has the socket still, the connection is over, and its port may be
    /// another program's by now.
    const OVER: [i32; 2] = [0, 10];

    /// The local and the remote address of the TCP connection in `record`; none for another kind of socket, or when the
    /// connection is over.
    pub(super) fn addresses(record: &[u8; SIZE]) -> Option<(SocketAddr, SocketAddr)> {
        let four = |at: usize| [record[at], record[at + 1], record[at + 2], record[at + 3]];
        if i32::from_ne_bytes(four(KIND)) != KIND_TCP || OVER.contains(&i32::from_ne_bytes(four(STATE))) {
            return None;
        }
        let address = |ip: usize, port: usize| {
            // the port lies in network order in the first two bytes of a number
            let port = u16::from_be_bytes([record[port], record[port + 1]]);
            let ip = if record[FAMILY] & FAMILY_V6 == 0 {
                IpAddr::from(four(ip + 12))
            } else {
                let mut all = [0u8; 16];
                all.copy_from_slice(&record[ip..ip + 16]);
                IpAddr::from(all)
            };
            super::plain(SocketAddr::new(ip, port))
        };
        Some((address(LOCAL, LOCAL_PORT), address(REMOTE, REMOTE_PORT)))
    }
}

#[cfg(target_os = "macos")]
mod system {
    use std::{ffi::c_void, net::SocketAddr};

    use super::{last_code, record, Owner, Unknown};

    /// `PROC_UID_ONLY` of `sys/proc_info.h`: the processes that run as one account.
    const OF_ACCOUNT: u32 = 4;
    const LIST_FDS: i32 = 1;
    const SOCKET_INFO: i32 = 3;
    /// `PROX_FDTYPE_SOCKET`.
    const IS_SOCKET: u32 = 2;

    /// The numbers and kinds of what a process has open (`struct proc_fdinfo`).
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Fd {
        number: i32,
        kind: u32,
    }

    /// Calls `fill` with a room that grows until the answer does not fill it; the entries of the answer.
    fn all_of<T: Copy + Default>(fill: impl Fn(*mut c_void, i32) -> i32) -> Result<Vec<T>, i32> {
        let one = size_of::<T>();
        let mut room: Vec<T> = vec![T::default(); 1024];
        loop {
            let bytes = i32::try_from(room.len() * one).map_err(|_| 0)?;
            let got = usize::try_from(fill(room.as_mut_ptr().cast(), bytes)).unwrap_or(0);
            if got == 0 {
                return Err(last_code());
            }
            if got < room.len() * one {
                room.truncate(got / one);
                return Ok(room);
            }
            room = vec![T::default(); room.len() * 2];
        }
    }

    pub(super) fn owner(theirs: SocketAddr, ours: SocketAddr) -> Owner {
        // SAFETY: takes nothing and cannot fail.
        let own = unsafe { libc::geteuid() };
        // SAFETY: the room is as long as the call is told.
        let programs = all_of::<i32>(|room, bytes| unsafe { libc::proc_listpids(OF_ACCOUNT, own, room, bytes) });
        let programs = match programs {
            Ok(programs) => programs,
            Err(code) => return Owner::Unknown(Unknown::List(code)),
        };
        for program in programs {
            // A program that has ended since, or that shows nothing, has no connection to us that is worth keeping.
            // SAFETY: the room is as long as the call is told.
            let open = all_of::<Fd>(|room, bytes| unsafe { libc::proc_pidinfo(program, LIST_FDS, 0, room, bytes) });
            for fd in open.unwrap_or_default().into_iter().filter(|fd| fd.kind == IS_SOCKET) {
                let mut found = [0u8; record::SIZE];
                // SAFETY: `found` has `SIZE` bytes, and the call writes that many at most.
                let got = unsafe {
                    libc::proc_pidfdinfo(program, fd.number, SOCKET_INFO, found.as_mut_ptr().cast(), record::SIZE as i32)
                };
                if got == record::SIZE as i32 && record::addresses(&found) == Some((theirs, ours)) {
                    return Owner::Same;
                }
            }
        }
        Owner::Unknown(Unknown::NotListed)
    }
}

/// What the answers of Windows make of a connection: without a system call, so that every system tests it.
#[cfg(any(windows, test))]
mod rule {
    use super::{Owner, Unknown};

    /// The process of a service, as the service manager says.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(super) enum Service {
        Runs(u32),
        /// It is not installed, or does not run.
        Off,
        NotKnown(i32),
    }

    /// Whose a process is.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(super) enum Account {
        Own,
        Another,
        NotKnown(i32),
    }

    /// Whose the connection of the process `program` is. A service manager that does not answer is said only where the
    /// answer would count: a program of this person needs no service.
    pub(super) fn owner(program: u32, account: Account, web_client: impl FnOnce() -> Service) -> Owner {
        let other = match account {
            Account::Own => return Owner::Same,
            Account::Another => Owner::Other,
            Account::NotKnown(code) => Owner::Unknown(Unknown::Program(code)),
        };
        match web_client() {
            Service::Runs(service) if service == program && program != 0 => Owner::FilesService,
            Service::Runs(_) | Service::Off => other,
            Service::NotKnown(code) => Owner::Unknown(Unknown::Services(code)),
        }
    }
}

#[cfg(windows)]
mod system {
    use std::{net::IpAddr, net::SocketAddr, ptr};

    use windows_sys::Win32::{
        Foundation::{
            CloseHandle, ERROR_ACCESS_DENIED, ERROR_INSUFFICIENT_BUFFER, ERROR_SERVICE_DOES_NOT_EXIST, HANDLE, NO_ERROR,
        },
        NetworkManagement::IpHelper::{
            GetExtendedTcpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCP6TABLE_OWNER_PID, MIB_TCPROW_OWNER_PID,
            MIB_TCPTABLE_OWNER_PID, TCP_TABLE_OWNER_PID_CONNECTIONS,
        },
        Networking::WinSock::{AF_INET, AF_INET6},
        Security::{EqualSid, GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER},
        System::{
            Services::{
                CloseServiceHandle, OpenSCManagerW, OpenServiceW, QueryServiceStatusEx, SC_HANDLE, SC_MANAGER_CONNECT,
                SC_STATUS_PROCESS_INFO, SERVICE_QUERY_STATUS, SERVICE_STATUS_PROCESS,
            },
            Threading::{GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION},
        },
    };

    use super::{
        last_code,
        rule::{self, Account, Service},
        Owner, Unknown,
    };

    /// A handle that is closed when it goes.
    struct Handle(HANDLE);

    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: the handle was opened by this module and is closed once.
            unsafe { CloseHandle(self.0) };
        }
    }

    /// A handle of the service manager that is closed when it goes.
    struct ServiceHandle(SC_HANDLE);

    impl Drop for ServiceHandle {
        fn drop(&mut self) {
            // SAFETY: the handle was opened by this module and is closed once.
            unsafe { CloseServiceHandle(self.0) };
        }
    }

    /// The table of connections of one family, in memory that is aligned for its rows.
    fn connections(family: u16) -> Result<Vec<u64>, i32> {
        let mut bytes = 32 * 1024u32;
        // The table grows between the two calls when programs connect.
        for _ in 0..8 {
            let mut room = vec![0u64; bytes as usize / 8 + 1];
            // SAFETY: the room has at least `bytes` bytes.
            let code = unsafe {
                GetExtendedTcpTable(
                    room.as_mut_ptr().cast(),
                    &mut bytes,
                    0,
                    u32::from(family),
                    TCP_TABLE_OWNER_PID_CONNECTIONS,
                    0,
                )
            };
            match code {
                NO_ERROR => return Ok(room),
                ERROR_INSUFFICIENT_BUFFER => bytes = bytes.saturating_add(4096),
                other => return Err(other.cast_signed()),
            }
        }
        Err(ERROR_INSUFFICIENT_BUFFER.cast_signed())
    }

    /// The port lies in network order in the first two bytes of the number.
    fn port(number: u32) -> u16 {
        let bytes = number.to_ne_bytes();
        u16::from_be_bytes([bytes[0], bytes[1]])
    }

    /// The process that has the connection from `theirs` to `ours` open.
    fn program(theirs: SocketAddr, ours: SocketAddr) -> Result<Option<u32>, i32> {
        let room = connections(AF_INET)?;
        // SAFETY: the call filled the room with this table: its count, then so many rows, all inside the room.
        let rows: &[MIB_TCPROW_OWNER_PID] = unsafe {
            let table = room.as_ptr().cast::<MIB_TCPTABLE_OWNER_PID>();
            std::slice::from_raw_parts(ptr::addr_of!((*table).table).cast(), (*table).dwNumEntries as usize)
        };
        let v4 = |ip: u32, number: u32| SocketAddr::new(IpAddr::from(ip.to_ne_bytes()), port(number));
        let found = rows.iter().find(|row| {
            v4(row.dwLocalAddr, row.dwLocalPort) == theirs && v4(row.dwRemoteAddr, row.dwRemotePort) == ours
        });
        if let Some(row) = found {
            return Ok(Some(row.dwOwningPid));
        }
        let room = connections(AF_INET6)?;
        // SAFETY: as above, for the rows of IPv6.
        let rows: &[MIB_TCP6ROW_OWNER_PID] = unsafe {
            let table = room.as_ptr().cast::<MIB_TCP6TABLE_OWNER_PID>();
            std::slice::from_raw_parts(ptr::addr_of!((*table).table).cast(), (*table).dwNumEntries as usize)
        };
        let v6 = |ip: [u8; 16], number: u32| super::plain(SocketAddr::new(IpAddr::from(ip), port(number)));
        let found = rows.iter().find(|row| {
            v6(row.ucLocalAddr, row.dwLocalPort) == theirs && v6(row.ucRemoteAddr, row.dwRemotePort) == ours
        });
        Ok(found.map(|row| row.dwOwningPid))
    }

    /// The account of a process, in the memory the system wrote it to.
    fn user_of(process: HANDLE) -> Result<Vec<u64>, i32> {
        let mut token: HANDLE = ptr::null_mut();
        // SAFETY: `process` is open, `token` is written once.
        if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
            return Err(last_code());
        }
        let token = Handle(token);
        // An account's number has 68 bytes at most, behind a pointer and a word.
        let mut room = vec![0u64; 32];
        let mut written = 0u32;
        // SAFETY: the room has the bytes the call is told.
        let ok = unsafe { GetTokenInformation(token.0, TokenUser, room.as_mut_ptr().cast(), 256, &mut written) };
        if ok == 0 { Err(last_code()) } else { Ok(room) }
    }

    fn account_of(program: u32) -> Account {
        let of = |code: i32| {
            // Windows opens no process of another account for a program without the rights of an administrator.
            if code == ERROR_ACCESS_DENIED.cast_signed() { Account::Another } else { Account::NotKnown(code) }
        };
        // SAFETY: opens a process by its number, or answers null.
        let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, program) };
        if process.is_null() {
            return of(last_code());
        }
        let process = Handle(process);
        let theirs = match user_of(process.0) {
            Ok(room) => room,
            Err(code) => return of(code),
        };
        // SAFETY: a number that stands for this process and is not closed.
        let own = match user_of(unsafe { GetCurrentProcess() }) {
            Ok(room) => room,
            Err(code) => return Account::NotKnown(code),
        };
        // SAFETY: both rooms hold a `TOKEN_USER` whose pointer goes into the same room, and both live until the end.
        let same = unsafe {
            let (theirs, own) = (theirs.as_ptr().cast::<TOKEN_USER>(), own.as_ptr().cast::<TOKEN_USER>());
            EqualSid((*theirs).User.Sid, (*own).User.Sid)
        };
        if same == 0 { Account::Another } else { Account::Own }
    }

    /// The process of the running "WebClient" service, asked anew for every connection: a number is given to another
    /// process when the service has ended.
    fn web_client() -> Service {
        let name: Vec<u16> = "WebClient\0".encode_utf16().collect();
        // SAFETY: this computer's service manager, only to connect; answers null when it refuses.
        let manager = unsafe { OpenSCManagerW(ptr::null(), ptr::null(), SC_MANAGER_CONNECT) };
        if manager.is_null() {
            return Service::NotKnown(last_code());
        }
        let manager = ServiceHandle(manager);
        // SAFETY: `name` ends with a zero and lives until the end of the function.
        let service = unsafe { OpenServiceW(manager.0, name.as_ptr(), SERVICE_QUERY_STATUS) };
        if service.is_null() {
            return match last_code() {
                code if code == ERROR_SERVICE_DOES_NOT_EXIST.cast_signed() => Service::Off,
                code => Service::NotKnown(code),
            };
        }
        let service = ServiceHandle(service);
        let mut status = SERVICE_STATUS_PROCESS::default();
        let mut needed = 0u32;
        // SAFETY: the room is the record the call writes, with its own size.
        let ok = unsafe {
            QueryServiceStatusEx(
                service.0,
                SC_STATUS_PROCESS_INFO,
                ptr::addr_of_mut!(status).cast(),
                size_of::<SERVICE_STATUS_PROCESS>() as u32,
                &mut needed,
            )
        };
        match (ok, status.dwProcessId) {
            (0, _) => Service::NotKnown(last_code()),
            (_, 0) => Service::Off,
            (_, program) => Service::Runs(program),
        }
    }

    pub(super) fn owner(theirs: SocketAddr, ours: SocketAddr) -> Owner {
        match program(theirs, ours) {
            Ok(Some(program)) => rule::owner(program, account_of(program), web_client),
            Ok(None) => Owner::Unknown(Unknown::NotListed),
            Err(code) => Owner::Unknown(Unknown::List(code)),
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos", windows)))]
mod system {
    pub(super) fn owner(_theirs: std::net::SocketAddr, _ours: std::net::SocketAddr) -> super::Owner {
        super::Owner::Unknown(super::Unknown::System)
    }
}

#[cfg(test)]
#[path = "peer_test.rs"]
mod peer_test;
