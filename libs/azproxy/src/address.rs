//! The address of a visitor, as the limits count it: one computer on the net is one address, also where it has a whole block of them.

use std::net::IpAddr;

/// The address a connection is counted under.
#[must_use]
pub fn address_key(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V4(_) => ip,
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => IpAddr::V4(v4),
            None => {
                let mut octets = v6.octets();
                octets[8..].fill(0);
                IpAddr::V6(octets.into())
            }
        },
    }
}

/// An address as `azproxy status` writes it: an IPv4 address as it is, an IPv6 address as the /64 block it is counted under.
#[must_use]
pub fn address_text(ip: IpAddr) -> String {
    match address_key(ip) {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => format!("{v6}/64"),
    }
}

#[cfg(test)]
#[path = "address_test.rs"]
mod tests;
