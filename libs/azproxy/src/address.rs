//! The address of a visitor, as the limits count it: one computer on the net is one address, also where it has a whole block of them. And which
//! addresses and names lead to the public internet and which to this computer or its network.

use std::net::{IpAddr, Ipv4Addr};

pub use azrun::address::address_key;

/// An address as `azproxy status` writes it: an IPv4 address as it is, an IPv6 address as the /64 block it is counted under.
#[must_use]
pub fn address_text(ip: IpAddr) -> String {
    match address_key(ip) {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => format!("{v6}/64"),
    }
}

/// Whether an IPv4 address is one of the public internet: the registry of IANA of the special ones, and what clouds keep for themselves.
fn is_public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    let special = match a {
        // This network, private, loopback, multicast and everything above it.
        0 | 10 | 127 | 224..=255 => true,
        // Carriers behind one address (the metadata of one cloud is in it), link-local (the metadata of the others).
        100 => (64..=127).contains(&b),
        169 => b == 254,
        172 => (16..=31).contains(&b),
        // Protocol assignments, examples, the old way to IPv6, private.
        192 => (b == 0 && (c == 0 || c == 2)) || (b == 88 && c == 99) || b == 168,
        // Measurements of devices, examples.
        198 => b == 18 || b == 19 || (b == 51 && c == 100),
        203 => b == 0 && c == 113,
        _ => false,
    };
    // The host of a virtual machine at Azure: a public number that only answers from inside.
    !special && ip != Ipv4Addr::new(168, 63, 129, 16)
}

/// Whether an address is one of the public internet. For IPv6 only what is given out to networks counts (2000::/3), without the parts of it
/// that lead somewhere else; an address that carries an IPv4 address is judged by that one.
#[must_use]
pub fn is_public(ip: IpAddr) -> bool {
    let v6 = match ip {
        IpAddr::V4(v4) => return is_public_v4(v4),
        IpAddr::V6(v6) => v6,
    };
    let parts = v6.segments();
    // A network without IPv4 reaches it through this prefix (RFC 6052). Every other form that holds an IPv4 address is refused below.
    if parts[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
        let [a, b] = parts[6].to_be_bytes();
        let [c, d] = parts[7].to_be_bytes();
        return is_public_v4(Ipv4Addr::new(a, b, c, d));
    }
    match parts[0] {
        // Protocol assignments (tunnels among them), and examples.
        0x2001 => parts[1] >= 0x0200 && parts[1] != 0x0db8,
        // The old tunnel that has an IPv4 address in its number.
        0x2002 => false,
        // Examples, 3fff::/20.
        0x3fff => parts[1] >= 0x1000,
        first => first & 0xE000 == 0x2000,
    }
}

/// Whether a name, in small letters, is one of this computer or its network: `localhost`, `box.lan`.
#[must_use]
pub fn is_near_name(name: &str) -> bool {
    static NEAR: [&str; 5] = [".local", ".localhost", ".lan", ".internal", ".home.arpa"];
    !name.contains('.') || NEAR.iter().any(|end| name.ends_with(end))
}

#[cfg(test)]
#[path = "address_test.rs"]
mod tests;
