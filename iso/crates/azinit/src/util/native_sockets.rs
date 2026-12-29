//! Opens the UDP sockets of the door for `azlin/1` (node.toml's `[native]`). init does it for the store,
//! which has no right to open a port itself, and a node of the local test cluster does it for itself.

use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};

use azlin_proto::node_toml::{ListenAddress, NativeToml};

#[cfg(target_os = "linux")]
use crate::contract::started::SOCKETS_MAX;

/// The sockets of `native`: one per processor on Linux, all on the same address and port, so that each
/// has a queue of its own and the kernel gives a client always to the same one. Elsewhere one.
///
/// # Errors
/// The address or the port cannot be taken.
pub fn open(native: &NativeToml) -> io::Result<Vec<UdpSocket>> {
    match native.address {
        ListenAddress::Only(address) => all_on(address, native.port),
        ListenAddress::Every => match all_on(Ipv6Addr::UNSPECIFIED.into(), native.port) {
            // a machine without IPv6
            Err(e) if has_no_ipv6(&e) => all_on(Ipv4Addr::UNSPECIFIED.into(), native.port),
            opened => opened,
        },
    }
}

fn has_no_ipv6(e: &io::Error) -> bool {
    // Linux says "address family not supported" for the socket, and "address not available" at the
    // bind when IPv6 is switched off by a setting
    e.kind() == io::ErrorKind::AddrNotAvailable || e.raw_os_error() == Some(AF_NOT_SUPPORTED)
}

#[cfg(target_os = "linux")]
const AF_NOT_SUPPORTED: i32 = 97;
#[cfg(target_os = "macos")]
const AF_NOT_SUPPORTED: i32 = 47;
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
const AF_NOT_SUPPORTED: i32 = 10_047;

fn all_on(address: IpAddr, port: u16) -> io::Result<Vec<UdpSocket>> {
    let first = one(SocketAddr::new(address, port))?;
    // port 0: the system picked one, and the others take the same
    let picked = SocketAddr::new(address, first.local_addr()?.port());
    let mut all = vec![first];
    while all.len() < wanted() {
        all.push(one(picked)?);
    }
    Ok(all)
}

#[cfg(target_os = "linux")]
fn wanted() -> usize {
    std::thread::available_parallelism()
        .map_or(1, std::num::NonZero::get)
        .min(SOCKETS_MAX)
}

#[cfg(target_os = "linux")]
fn one(at: SocketAddr) -> io::Result<UdpSocket> {
    use rustix::net::{sockopt, AddressFamily, SocketFlags, SocketType};
    let family = match at {
        SocketAddr::V4(_) => AddressFamily::INET,
        SocketAddr::V6(_) => AddressFamily::INET6,
    };
    let flags = SocketFlags::CLOEXEC | SocketFlags::NONBLOCK;
    let socket = rustix::net::socket_with(family, SocketType::DGRAM, flags, None)?;
    sockopt::set_socket_reuseport(&socket, true)?;
    if at.ip() == IpAddr::V6(Ipv6Addr::UNSPECIFIED) {
        // clients of IPv4 come in here too
        sockopt::set_ipv6_v6only(&socket, false)?;
    }
    rustix::net::bind(&socket, &at)?;
    Ok(UdpSocket::from(socket))
}

/// The other systems have no such queues: a second socket on the port would get nothing, or all of it.
#[cfg(not(target_os = "linux"))]
fn wanted() -> usize {
    1
}

#[cfg(not(target_os = "linux"))]
fn one(at: SocketAddr) -> io::Result<UdpSocket> {
    let socket = UdpSocket::bind(at)?;
    socket.set_nonblocking(true)?;
    Ok(socket)
}

#[cfg(test)]
#[path = "native_sockets_test.rs"]
mod tests;
