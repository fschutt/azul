//! The address of a visitor, as the limits count it: one computer on the net is one address, also where it has a whole block of them.

use std::net::IpAddr;

pub use azrun::address::address_key;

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
