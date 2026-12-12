//! The addresses of Cloudflare's own servers.
//!
//! A record that Cloudflare "proxies" (the orange cloud) is not answered with the address in the
//! record. The name servers answer with an address of Cloudflare's edge. For a web page that is
//! what the user wants. For a mail host it is wrong: mail servers and mail programs then talk to
//! Cloudflare on ports it does not serve. The Advanced page recognises such an answer, so it can
//! say "switch the cloud to grey" in place of a bare "wrong".
//!
//! The ranges are the ones Cloudflare publishes at `www.cloudflare.com/ips-v4` and
//! `www.cloudflare.com/ips-v6` (read 2026-12-09). They change rarely. A range that is missing
//! here only means that the page says "wrong" and shows the address, as before.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// The IPv4 ranges of the edge: the first address and the length of the prefix.
pub static CLOUDFLARE_V4: [([u8; 4], u8); 15] = [
    ([173, 245, 48, 0], 20),
    ([103, 21, 244, 0], 22),
    ([103, 22, 200, 0], 22),
    ([103, 31, 4, 0], 22),
    ([141, 101, 64, 0], 18),
    ([108, 162, 192, 0], 18),
    ([190, 93, 240, 0], 20),
    ([188, 114, 96, 0], 20),
    ([197, 234, 240, 0], 22),
    ([198, 41, 128, 0], 17),
    ([162, 158, 0, 0], 15),
    ([104, 16, 0, 0], 13),
    ([104, 24, 0, 0], 14),
    ([172, 64, 0, 0], 13),
    ([131, 0, 72, 0], 22),
];

/// The IPv6 ranges of the edge: the first eight groups and the length of the prefix.
pub static CLOUDFLARE_V6: [([u16; 8], u8); 7] = [
    ([0x2400, 0xcb00, 0, 0, 0, 0, 0, 0], 32),
    ([0x2606, 0x4700, 0, 0, 0, 0, 0, 0], 32),
    ([0x2803, 0xf800, 0, 0, 0, 0, 0, 0], 32),
    ([0x2405, 0xb500, 0, 0, 0, 0, 0, 0], 32),
    ([0x2405, 0x8100, 0, 0, 0, 0, 0, 0], 32),
    ([0x2a06, 0x98c0, 0, 0, 0, 0, 0, 0], 29),
    ([0x2c0f, 0xf248, 0, 0, 0, 0, 0, 0], 32),
];

/// Whether the first `bits` bits of `address` and `network` are the same; both are `width` bits wide.
fn same_prefix(address: u128, network: u128, bits: u8, width: u8) -> bool {
    let shift = u32::from(width.saturating_sub(bits));
    address >> shift == network >> shift
}

/// Whether `text` is an address of Cloudflare's edge. Text that is no address is not.
#[must_use]
pub fn is_cloudflare_edge(text: &str) -> bool {
    match text.trim().parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => CLOUDFLARE_V4.iter().any(|(net, bits)| same_prefix(u128::from(u32::from(ip)), u128::from(u32::from(Ipv4Addr::from(*net))), *bits, 32)),
        Ok(IpAddr::V6(ip)) => CLOUDFLARE_V6.iter().any(|(net, bits)| same_prefix(u128::from(ip), u128::from(Ipv6Addr::from(*net)), *bits, 128)),
        Err(_) => false,
    }
}

#[cfg(test)]
#[path = "cloudflare_edge_test.rs"]
mod cloudflare_edge_test;
