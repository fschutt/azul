//! The address of a visitor, as limits count it: one computer on the net is one address, also where it has a whole block of them.

use std::net::IpAddr;

/// The address a visitor is counted under: an IPv4 address, or an IPv6 address by its /64.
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
