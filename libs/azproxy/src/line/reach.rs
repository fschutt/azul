//! The way out for `tcp` and `udp` streams: a name of `azproxy.json` becomes a connection to exactly the address that was checked.
//!
//! The name is resolved here, once, and what it gives is judged as an address: everything that is not an address of the public internet is
//! refused ([`is_public`]), and so is an address of this very server. The connection goes to the address that was judged and the name is not
//! asked again, so a name that answers with another address the second time gains nothing. When one of the addresses of a name is refused,
//! the whole name is: a public name that also points inside is a mistake or an attack. There is nothing here that follows a redirect.

use std::{
    io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket},
    sync::Arc,
    time::{Duration, Instant},
};

use crate::address::is_public;

/// The most addresses of a name that are looked at.
const MOST_ADDRESSES: usize = 16;

/// How a name is asked: a test has its own.
pub type Resolve = Arc<dyn Fn(&str, u16) -> io::Result<Vec<SocketAddr>> + Send + Sync>;

/// How the way out is judged and made. One for the proxy.
#[derive(Clone)]
pub struct Reach {
    pub resolve: Resolve,
    /// Which addresses may be reached. It is [`is_public`]; a test bed on one computer has another one.
    pub allowed: fn(IpAddr) -> bool,
    /// Whether a connection to this computer itself is refused by asking the system for the way.
    pub not_here: bool,
}

impl Default for Reach {
    fn default() -> Reach {
        Reach { resolve: Arc::new(|host, port| Ok((host, port).to_socket_addrs()?.collect())), allowed: is_public, not_here: true }
    }
}

impl std::fmt::Debug for Reach {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Reach(..)")
    }
}

/// Why there is no connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Away {
    /// The name is not known, or nobody answers there.
    Silent,
    /// The name leads to an address that no visitor may reach.
    Inside,
}

/// Whether the way to `to` begins and ends at the same address, so that it is this computer. Asks the system and sends nothing.
fn is_here(to: SocketAddr) -> bool {
    let from: SocketAddr = if to.is_ipv4() { (Ipv4Addr::UNSPECIFIED, 0).into() } else { (Ipv6Addr::UNSPECIFIED, 0).into() };
    UdpSocket::bind(from).and_then(|socket| socket.connect(to).and_then(|()| socket.local_addr())).is_ok_and(|own| own.ip() == to.ip())
}

impl Reach {
    /// The addresses of a name, each of which may be reached.
    ///
    /// # Errors
    ///
    /// [`Away::Silent`] for a name without an address, [`Away::Inside`] when one of its addresses may not be reached.
    pub fn addresses(&self, host: &str, port: u16) -> Result<Vec<SocketAddr>, Away> {
        let mut found = (self.resolve)(host, port).map_err(|_| Away::Silent)?;
        found.truncate(MOST_ADDRESSES);
        if found.is_empty() {
            return Err(Away::Silent);
        }
        // The port is the one of the file, whatever the answer says.
        found.iter_mut().for_each(|address| address.set_port(port));
        if found.iter().any(|address| !(self.allowed)(address.ip()) || (self.not_here && is_here(*address))) {
            return Err(Away::Inside);
        }
        Ok(found)
    }

    /// A TCP connection to the first address that answers within `time`, not blocking.
    ///
    /// # Errors
    ///
    /// As [`Reach::addresses`], and [`Away::Silent`] when no address answers.
    pub fn tcp(&self, host: &str, port: u16, time: Duration) -> Result<TcpStream, Away> {
        let until = Instant::now() + time;
        for address in self.addresses(host, port)? {
            let Some(left) = until.checked_duration_since(Instant::now()).filter(|left| !left.is_zero()) else { break };
            let Ok(stream) = TcpStream::connect_timeout(&address, left) else { continue };
            if stream.set_nonblocking(true).is_ok() {
                let _ = stream.set_nodelay(true);
                return Ok(stream);
            }
        }
        Err(Away::Silent)
    }

    /// A UDP socket that sends to the first address and takes datagrams from no other, not blocking.
    ///
    /// # Errors
    ///
    /// As [`Reach::addresses`], and [`Away::Silent`] when the system has no way there.
    pub fn udp(&self, host: &str, port: u16) -> Result<UdpSocket, Away> {
        for address in self.addresses(host, port)? {
            let from: SocketAddr = if address.is_ipv4() { (Ipv4Addr::UNSPECIFIED, 0).into() } else { (Ipv6Addr::UNSPECIFIED, 0).into() };
            let made = UdpSocket::bind(from).and_then(|socket| {
                socket.connect(address)?;
                socket.set_nonblocking(true)?;
                Ok(socket)
            });
            if let Ok(socket) = made {
                return Ok(socket);
            }
        }
        Err(Away::Silent)
    }
}

#[cfg(test)]
#[path = "reach_test.rs"]
mod tests;
