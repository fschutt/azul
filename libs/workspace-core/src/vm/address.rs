//! The address a person pastes for the server they made at a provider: read, and refused when it
//! cannot be a server on the internet. From there on the server is like any other.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use crate::{
    limits::Limits,
    words::{Outcome, Words},
};

/// The port of SSH on a new server.
pub const SSH_PORT: u16 = 22;

/// Why an address cannot be a server on the internet, as a word for the message.
fn private_kind_v4(address: Ipv4Addr) -> Option<&'static str> {
    let [a, b, _, _] = address.octets();
    if address.is_unspecified() {
        Some("unspecified")
    } else if address.is_loopback() {
        Some("loopback")
    } else if address.is_private() {
        Some("private")
    } else if address.is_link_local() {
        Some("link-local")
    } else if address.is_multicast() || address.is_broadcast() {
        Some("multicast")
    } else if a == 100 && (64..=127).contains(&b) {
        Some("shared")
    } else if a >= 240 {
        Some("reserved")
    } else {
        None
    }
}

fn private_kind_v6(address: Ipv6Addr) -> Option<&'static str> {
    let first = address.segments()[0];
    if address.is_unspecified() {
        Some("unspecified")
    } else if address.is_loopback() {
        Some("loopback")
    } else if address.is_multicast() {
        Some("multicast")
    } else if first & 0xffc0 == 0xfe80 {
        Some("link-local")
    } else if first & 0xfe00 == 0xfc00 {
        Some("private")
    } else {
        None
    }
}

/// The address a user pasted as the one of the new server. Spaces around it are ignored. An
/// address that cannot be a server on the internet (private, loopback, link-local, shared,
/// multicast) is refused with its kind, so that a pasted `192.168.1.5` is told to the user
/// instead of being tried.
///
/// # Errors
///
/// `azworkspace-vm-ip-too-long`, `azworkspace-vm-ip-not-address` (a name, a port, text) or
/// `azworkspace-vm-ip-private` with the kind.
pub fn parse_server_address(text: &str, limits: &Limits) -> Outcome<IpAddr> {
    let text = text.trim();
    if text.chars().count() > limits.host_chars {
        return Err(Words::new("azworkspace-vm-ip-too-long").arg("max", limits.host_chars));
    }
    let shown: String = text.chars().filter(|c| !c.is_control()).take(64).collect();
    let Ok(address) = text.parse::<IpAddr>() else {
        return Err(Words::new("azworkspace-vm-ip-not-address").arg("text", shown));
    };
    let kind = match address {
        IpAddr::V4(v4) => private_kind_v4(v4),
        IpAddr::V6(v6) => private_kind_v6(v6),
    };
    match kind {
        Some(kind) => Err(Words::new("azworkspace-vm-ip-private").arg("address", address).arg("kind", kind)),
        None => Ok(address),
    }
}

#[cfg(test)]
#[path = "address_test.rs"]
mod address_test;
