//! The address of the visitor behind a balancer: the PROXY protocol, version 2.
//!
//! A balancer that forwards the bytes of a connection (HAProxy, nginx `stream`, the network balancers of the clouds) opens its own
//! connection to the proxy, so every visitor arrives from the address of the balancer. With a PROXY header in front of the bytes
//! the balancer says whose connection it is. The header is read only from the addresses the settings name (`proxy-from`, a list of
//! addresses and `ADDRESS/PREFIX` networks): a header from any other address is never read, because a client could write any address into it.
//! The address of the header is what the per-address cap ([`crate::limits::Limits::per_address`]) and the rollout bucket
//! ([`crate::rollout`]) use. Only version 2 is spoken (the binary one: a text header is ambiguous with a request).
//!
//! A connection from a listed address must start with the header; one that does not is answered with a 400 that names the
//! setting (over HTTPS it is closed), so a balancer that is set up without the header shows up at the first request.

use std::{
    io::Read,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, TcpStream},
    time::{Duration, Instant},
};

/// The twelve bytes that start every header of version 2.
pub static SIGNATURE: [u8; 12] = *b"\r\n\r\n\0\r\nQUIT\n";
/// The most bytes after the sixteen of the fixed part (the header carries optional fields, such as the id of a private link of a cloud).
pub const MOST_BYTES: usize = 1024;
/// The most entries of the list.
pub const MOST_LISTED: usize = 64;

const FIXED: usize = 16;
const COMMAND_LOCAL: u8 = 0;
const COMMAND_PROXY: u8 = 1;
const FAMILY_INET: u8 = 1;
const FAMILY_INET6: u8 = 2;
const PROTOCOL_STREAM: u8 = 1;

/// The addresses a header is read from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Trusted {
    nets: Vec<(IpAddr, u8)>,
}

fn canonical(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(IpAddr::V6(v6), IpAddr::V4),
        v4 @ IpAddr::V4(_) => v4,
    }
}

fn longest(ip: IpAddr) -> u8 {
    match ip {
        IpAddr::V4(_) => 32,
        IpAddr::V6(_) => 128,
    }
}

impl Trusted {
    /// Reads a list: addresses and `ADDRESS/PREFIX` networks, separated by commas.
    ///
    /// # Errors
    ///
    /// A sentence for an empty list or entry, more than [`MOST_LISTED`] entries, an entry that is no address, a prefix that is no
    /// number up to the length of the address, and a prefix of 0 (every address of the internet).
    pub fn parse(text: &str) -> Result<Trusted, String> {
        let mut nets = Vec::new();
        for part in text.split(',') {
            let part = part.trim();
            if part.is_empty() {
                return Err("an empty entry (a list is ADDRESS or ADDRESS/PREFIX, separated by commas)".to_string());
            }
            let (address, prefix) = match part.split_once('/') {
                Some((address, prefix)) => (address, Some(prefix)),
                None => (part, None),
            };
            let ip: IpAddr = address.parse().map_err(|_| format!("{address:?} is not an IP address"))?;
            let ip = canonical(ip);
            let prefix = match prefix {
                Some(text) => text.parse::<u8>().ok().filter(|prefix| *prefix <= longest(ip)).ok_or_else(|| format!("{text:?} is not a prefix length from 0 to {} for {ip}", longest(ip)))?,
                None => longest(ip),
            };
            if prefix == 0 {
                return Err(format!("{part} is every address of the internet: a client could then write any address into the header"));
            }
            nets.push((ip, prefix));
        }
        if nets.len() > MOST_LISTED {
            return Err(format!("{} entries, and at most {MOST_LISTED} are read", nets.len()));
        }
        Ok(Trusted { nets })
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.nets.is_empty()
    }

    /// Whether a connection from `ip` starts with a header.
    #[must_use]
    pub fn contains(&self, ip: IpAddr) -> bool {
        let ip = canonical(ip);
        self.nets.iter().any(|(net, prefix)| match (net, ip) {
            (IpAddr::V4(net), IpAddr::V4(ip)) => {
                let mask = u32::MAX << (32 - u32::from(*prefix));
                u32::from(*net) & mask == u32::from(ip) & mask
            }
            (IpAddr::V6(net), IpAddr::V6(ip)) => {
                let mask = u128::MAX << (128 - u32::from(*prefix));
                u128::from(*net) & mask == u128::from(ip) & mask
            }
            _ => false,
        })
    }

    /// The list as the settings file has it (the form [`Trusted::parse`] reads).
    #[must_use]
    pub fn to_text(&self) -> String {
        self.nets.iter().map(|(ip, prefix)| if *prefix == longest(*ip) { ip.to_string() } else { format!("{ip}/{prefix}") }).collect::<Vec<_>>().join(",")
    }
}

/// What is wrong with the start of a connection from a listed address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// The first bytes are no header.
    Missing,
    /// A header of another version or kind, or of a transport that is no stream.
    Unsupported,
    /// A header that says it is longer than [`MOST_BYTES`], or too short for its address family.
    Length,
    /// The connection ended, or the time ran out, before the header was complete.
    Gone,
}

impl Fault {
    /// The sentence of the answer.
    #[must_use]
    pub fn sentence(self) -> &'static str {
        match self {
            Fault::Missing => "this address is listed in proxy-from, and the connection did not start with a PROXY protocol v2 header: turn the header on at the balancer, or take the address out of proxy-from",
            Fault::Unsupported => "the PROXY header is not version 2 for a TCP stream: set the balancer to send version 2",
            Fault::Length => "the PROXY header has a bad length",
            Fault::Gone => "the PROXY header did not arrive in time",
        }
    }
}

/// The address a header names, from its fixed part and the rest.
///
/// `Ok(None)`: the header is valid and names no address (a check of the balancer itself, an unknown family): the address of the
/// connection stays.
///
/// # Errors
///
/// A [`Fault`] for a version or command that is not 2 and LOCAL or PROXY, a transport that is no stream, or a length too short for the family.
pub fn address_of(fixed: &[u8; FIXED], rest: &[u8]) -> Result<Option<IpAddr>, Fault> {
    if fixed[..12] != SIGNATURE {
        return Err(Fault::Missing);
    }
    if fixed[12] >> 4 != 2 {
        return Err(Fault::Unsupported);
    }
    match fixed[12] & 0x0f {
        COMMAND_LOCAL => return Ok(None),
        COMMAND_PROXY => {}
        _ => return Err(Fault::Unsupported),
    }
    let (family, protocol) = (fixed[13] >> 4, fixed[13] & 0x0f);
    match (family, protocol) {
        (FAMILY_INET, PROTOCOL_STREAM) => match rest.get(..4) {
            Some(bytes) if rest.len() >= 12 => Ok(Some(IpAddr::V4(Ipv4Addr::new(bytes[0], bytes[1], bytes[2], bytes[3])))),
            _ => Err(Fault::Length),
        },
        (FAMILY_INET6, PROTOCOL_STREAM) => match rest.get(..16) {
            Some(bytes) if rest.len() >= 36 => {
                let mut octets = [0u8; 16];
                octets.copy_from_slice(bytes);
                Ok(Some(canonical(IpAddr::V6(Ipv6Addr::from(octets)))))
            }
            _ => Err(Fault::Length),
        },
        (FAMILY_INET | FAMILY_INET6, _) => Err(Fault::Unsupported),
        _ => Ok(None),
    }
}

/// Whether `buffer` starts with the signature of a header: for a connection from an address that is not listed, to answer it
/// with the setting to change.
#[must_use]
pub fn is_header(buffer: &[u8]) -> bool {
    buffer.starts_with(&SIGNATURE)
}

fn fill(stream: &TcpStream, buffer: &mut [u8], filled: &mut usize, deadline: Instant, signature: bool) -> Result<(), Fault> {
    while *filled < buffer.len() {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(Fault::Gone);
        }
        stream.set_read_timeout(Some(left.max(Duration::from_millis(1)))).map_err(|_| Fault::Gone)?;
        match (&*stream).read(&mut buffer[*filled..]) {
            Ok(0) | Err(_) => return Err(Fault::Gone),
            Ok(count) => *filled += count,
        }
        if signature {
            let shown = (*filled).min(SIGNATURE.len());
            if buffer[..shown] != SIGNATURE[..shown] {
                return Err(Fault::Missing);
            }
        }
    }
    Ok(())
}

/// Reads the header at the start of `stream`, and no byte after it (what follows is the request, or the handshake).
///
/// `Ok(None)`: the connection keeps the address it has ([`address_of`]). The read timeout of the stream is left set to the time that remained.
///
/// # Errors
///
/// A [`Fault`]: no header (it names the first byte that is none, so a short plain request is told at once), a header that is not
/// version 2, too long or too short, or one that does not arrive by `deadline`.
pub fn read_header(stream: &TcpStream, deadline: Instant) -> Result<Option<IpAddr>, Fault> {
    let mut fixed = [0u8; FIXED];
    let mut filled = 0;
    fill(stream, &mut fixed, &mut filled, deadline, true)?;
    let length = usize::from(u16::from_be_bytes([fixed[14], fixed[15]]));
    if length > MOST_BYTES {
        return Err(Fault::Length);
    }
    let mut rest = vec![0u8; length];
    let mut filled = 0;
    fill(stream, &mut rest, &mut filled, deadline, false)?;
    address_of(&fixed, &rest)
}

#[cfg(test)]
#[path = "proxy_protocol_test.rs"]
mod tests;
