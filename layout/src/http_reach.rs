//! The requests that reach the public internet only ([`HttpReach::PublicInternet`]).
//!
//! Such a request goes to an address that a stranger wrote: a picture in a mail names `http://192.168.1.1/restart`, and the reader's
//! computer would ask the router in the reader's home. The check is made at the connection, after the name is resolved and again for
//! every redirect: a name that anybody may register can resolve to `127.0.0.1`, and a public server can answer "look at 192.168.1.1".

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use ureq::{config::Config, http::Uri, unversioned::transport::ConnectionDetails, Error};

use crate::http::HttpReach;

/// Why a connection was not made: the server is on this computer or in a private network.
#[derive(Debug)]
pub(crate) struct NotPublic {
    host: String,
    address: IpAddr,
}

impl core::fmt::Display for NotPublic {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(
            f,
            "{} is at {}, an address of this computer or of a private network, and this request reaches the public internet only (HttpReach::PublicInternet)",
            self.host, self.address
        )
    }
}

impl std::error::Error for NotPublic {}

/// Which connections an agent makes.
#[derive(Debug)]
pub(crate) enum Reach {
    Anywhere,
    /// The proxy is the one the person set: it may be in their own network, the server behind it may not.
    PublicInternet { proxy: Option<Uri> },
}

impl Reach {
    /// `reach` for an agent with the settings `config`.
    pub(crate) fn of(reach: HttpReach, config: &Config) -> Self {
        match reach {
            HttpReach::Anywhere => Self::Anywhere,
            HttpReach::PublicInternet => Self::PublicInternet {
                proxy: config.proxy().map(|proxy| proxy.uri().clone()),
            },
        }
    }

    /// Refuses the connection of `details` when one of the server's addresses is not on the public internet.
    pub(crate) fn check(&self, details: &ConnectionDetails<'_>) -> Result<(), Error> {
        let proxy = match self {
            Self::Anywhere => return Ok(()),
            Self::PublicInternet { proxy } => proxy,
        };
        // The connection to the proxy itself: the library makes it with a configuration that has no proxy.
        if details.config.proxy().is_none() && proxy.as_ref() == Some(details.uri) {
            return Ok(());
        }
        // A proxy resolves the name of the server itself, so the name is looked up here to be checked. Without an answer there is no
        // connection.
        let looked_up;
        let addresses = if details.addrs.is_empty() {
            looked_up = details.resolver.resolve(details.uri, details.config, details.timeout)?;
            &looked_up
        } else {
            &details.addrs
        };
        match addresses.iter().map(std::net::SocketAddr::ip).find(|ip| is_local(*ip)) {
            None if addresses.is_empty() => Err(Error::HostNotFound),
            None => Ok(()),
            Some(address) => Err(Error::Other(Box::new(NotPublic {
                host: details.uri.host().unwrap_or_default().to_owned(),
                address,
            }))),
        }
    }
}

/// Whether `ip` belongs to this computer or to a network that is not the public internet: loopback, private (10/8, 172.16/12,
/// 192.168/16, fc00::/7), link-local (169.254/16, where a cloud machine keeps its keys, and fe80::/10), shared (100.64/10),
/// unspecified, multicast and reserved. An IPv4 address inside an IPv6 address (`::ffff:a.b.c.d`, NAT64 `64:ff9b::/96`, 6to4
/// `2002::/16`) is judged by the IPv4 address in it.
pub(crate) fn is_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_local_v4(v4),
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or_else(|| is_local_v6(v6), is_local_v4),
    }
}

fn is_local_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_multicast()
        || a == 0
        || (a == 100 && (64..=127).contains(&b))
        || (a == 192 && b == 0 && c == 0)
        || (a == 198 && (b == 18 || b == 19))
        || a >= 240
}

fn is_local_v6(ip: Ipv6Addr) -> bool {
    let words = ip.segments();
    let holds_local_v4 = |high: u16, low: u16| {
        let [a, b] = high.to_be_bytes();
        let [c, d] = low.to_be_bytes();
        is_local_v4(Ipv4Addr::new(a, b, c, d))
    };
    let nat64 = words[0] == 0x64 && words[1] == 0xff9b;
    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || (words[0] & 0xfe00) == 0xfc00
        || (words[0] & 0xffc0) == 0xfe80
        || (words[0] & 0xffc0) == 0xfec0
        || (nat64 && words[2..6] == [0; 4] && holds_local_v4(words[6], words[7]))
        || (nat64 && words[2] == 1)
        || (words[0] == 0x2002 && holds_local_v4(words[1], words[2]))
}

#[cfg(test)]
#[path = "http_reach_test.rs"]
mod tests;
