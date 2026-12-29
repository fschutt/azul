//! The way to the hosts that `reach` of the function names. The sandbox knows no other place: a name that is not on the list has no address there, and an
//! address that is not on it answers nobody.

use std::{
    io,
    net::{SocketAddr, TcpStream},
};

/// Connects to a host of the function: `connect("db.example.org", 5432)` for `"reach": ["tcp://db.example.org:5432"]`, and `connect("127.0.0.1", 3306)` for the
/// database of the site, when the `env` of the function names it (`DB_HOST`).
///
/// The bytes go as they are. To a host with `https://` in `reach` the first ones have to be the beginning of TLS with the name of that host: the proxy looks at
/// it and connects nothing else.
///
/// # Errors
///
/// The error of the network: a host that this function may not reach has no address, and one that does not answer refuses or lets the time run out.
pub fn connect(host: &str, port: u16) -> io::Result<TcpStream> {
    connect_to_one_of(&addresses_of(host, port)?)
}

/// The addresses of `host` in the sandbox. None at all is an error that says where the host has to stand.
pub(crate) fn addresses_of(host: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
    let none = || io::Error::new(io::ErrorKind::NotFound, format!("{host} has no address here: is it in reach of this function in azproxy.json?"));
    system::addresses_of(host, port).ok().filter(|found| !found.is_empty()).ok_or_else(none)
}

/// Connects to the first of `addresses` that answers, or gives the error of the last one.
pub(crate) fn connect_to_one_of(addresses: &[SocketAddr]) -> io::Result<TcpStream> {
    let mut last = io::Error::from(io::ErrorKind::NotFound);
    for address in addresses {
        match connect_to(*address) {
            Ok(stream) => return Ok(stream),
            Err(error) => last = error,
        }
    }
    Err(last)
}

/// [`connect`] by an address. The only one that is known before is the database of the site (127.0.0.1:3306), so [`connect`] is the usual way.
///
/// # Errors
///
/// As [`connect`].
pub fn connect_to(address: SocketAddr) -> io::Result<TcpStream> {
    system::connect(address)
}

/// On the computer of the author the program connects as every program does.
#[cfg(not(target_os = "wasi"))]
mod system {
    use std::{
        io,
        net::{SocketAddr, TcpStream, ToSocketAddrs},
    };

    pub(super) fn addresses_of(host: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
        Ok((host, port).to_socket_addrs()?.collect())
    }

    pub(super) fn connect(to: SocketAddr) -> io::Result<TcpStream> {
        TcpStream::connect(to)
    }
}

/// The few calls of the engine for which the standard library has no word on this target: `wasm32-wasip1` knows no way to connect. The engine gives them to
/// every program beside the usual ones, under the name `wasix_32v1`.
#[cfg(target_os = "wasi")]
pub(crate) mod system {
    use std::{
        io,
        net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream},
        os::fd::{FromRawFd, RawFd},
    };

    /// The words of the engine for the two kinds of addresses, for a connection, and for TCP.
    const V4: u8 = 1;
    const V6: u8 = 2;
    const STREAM: i32 = 1;
    const TCP: i32 = 6;
    /// The most addresses of one name that are tried.
    const MOST: usize = 8;

    /// An address as the engine writes it: the kind, an empty byte, and the parts, of which the first four count for the older kind.
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Address {
        kind: u8,
        empty: u8,
        parts: [u8; 16],
    }

    /// An address with a port as the engine reads it: the port comes first, its lowest byte before the other.
    #[repr(C)]
    struct Place {
        kind: u8,
        empty: u8,
        parts: [u8; 18],
    }

    #[link(wasm_import_module = "wasix_32v1")]
    extern "C" {
        fn fd_dup(from: RawFd, to: *mut RawFd) -> i32;
        fn resolve(host: *const u8, host_len: usize, port: u16, addresses: *mut Address, most: usize, count: *mut usize) -> i32;
        fn sock_open(kind: i32, way: i32, protocol: i32, socket: *mut RawFd) -> i32;
        fn sock_connect(socket: RawFd, to: *const Place) -> i32;
    }

    #[link(wasm_import_module = "wasi_snapshot_preview1")]
    extern "C" {
        fn fd_renumber(from: RawFd, to: RawFd) -> i32;
    }

    fn done(code: i32) -> io::Result<()> {
        if code == 0 { Ok(()) } else { Err(io::Error::from_raw_os_error(code)) }
    }

    /// Another number for what is open under `from`.
    pub(crate) fn copy_of(from: RawFd) -> io::Result<RawFd> {
        let mut to = 0;
        // SAFETY: the engine writes one number to the place that is named, which lives until the call is over.
        done(unsafe { fd_dup(from, &raw mut to) })?;
        Ok(to)
    }

    /// Whoever writes to `to` writes to what is open under `from` from here on. `from` is not used any more.
    pub(crate) fn put_in_place_of(from: RawFd, to: RawFd) -> io::Result<()> {
        // SAFETY: two numbers go in and no memory is touched.
        done(unsafe { fd_renumber(from, to) })
    }

    pub(super) fn addresses_of(host: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
        let mut found = [Address { kind: 0, empty: 0, parts: [0; 16] }; MOST];
        let mut count = 0usize;
        // SAFETY: the text and the list live until the call is over, and the engine is told how long both are.
        done(unsafe { resolve(host.as_ptr(), host.len(), port, found.as_mut_ptr(), found.len(), &raw mut count) })?;
        let address = |found: &Address| match found.kind {
            V4 => Some(IpAddr::V4(Ipv4Addr::new(found.parts[0], found.parts[1], found.parts[2], found.parts[3]))),
            V6 => Some(IpAddr::V6(Ipv6Addr::from(found.parts))),
            _ => None,
        };
        Ok(found.iter().take(count).filter_map(address).map(|ip| SocketAddr::new(ip, port)).collect())
    }

    pub(super) fn connect(to: SocketAddr) -> io::Result<TcpStream> {
        let mut place = Place { kind: V4, empty: 0, parts: [0; 18] };
        place.parts[..2].copy_from_slice(&to.port().to_ne_bytes());
        match to.ip() {
            IpAddr::V4(ip) => place.parts[2..6].copy_from_slice(&ip.octets()),
            IpAddr::V6(ip) => {
                place.kind = V6;
                place.parts[2..].copy_from_slice(&ip.octets());
            }
        }
        let mut socket = 0;
        // SAFETY: the engine writes one number to the place that is named, which lives until the call is over.
        done(unsafe { sock_open(i32::from(place.kind), STREAM, TCP, &raw mut socket) })?;
        // SAFETY: the socket was opened a line ago and nobody else has its number. The stream closes it, also when the next call fails.
        let stream = unsafe { TcpStream::from_raw_fd(socket) };
        // SAFETY: the engine reads the place, which lives until the call is over and has the form that it expects.
        done(unsafe { sock_connect(socket, &raw const place) })?;
        Ok(stream)
    }
}
