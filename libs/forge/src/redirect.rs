//! Where a request may be sent on to. No request follows a redirect by itself.
//!
//! A CALL OF THE API follows one only on its own server: the same scheme, host and port
//! ([`same_server`], for a repository that was renamed). Any other is an error that names the address. It
//! is not tried without the token either: the answer would be another server's.
//!
//! A DOWNLOAD (a file, the log of a job) is the exception. A forge answers a file with a redirect to its storage. The server is somebody else's, and so may be the
//! link: the next address can be anything, also a router or a cloud's own data service inside the person's
//! network, and what it answers would end in a copy that others read. So the door of the files follows
//! by itself: https only, at most [`MAX_HOPS`] times, and to no address of this computer or of a private
//! network, unless it is the host of the account. The token stays behind at the first redirect.
//!
//! The name is looked up here and again when the connection is made. A server that changes its answer in
//! between is not caught.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, ToSocketAddrs};
use std::sync::Arc;

use crate::transport::valid_host;

/// How often one download is sent on.
pub const MAX_HOPS: usize = 5;
/// The longest address of a redirect: a signed one of a storage service is one or two thousand.
const MAX_LOCATION: usize = 8192;

/// The addresses behind a host name; empty when there are none.
pub type Lookup = Arc<dyn Fn(&str) -> Vec<IpAddr> + Send + Sync>;

/// The system's resolver.
#[must_use]
pub fn system_lookup() -> Lookup {
    Arc::new(|host| {
        let bare = host.split(':').next().unwrap_or_default();
        (bare, 443).to_socket_addrs().map(|a| a.map(|s| s.ip()).collect()).unwrap_or_default()
    })
}

fn inside_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_multicast()
        || ip.is_broadcast()
        || a == 0
        || a >= 240
        // Carrier networks (100.64/10), special uses (192.0.0/24), test networks (198.18/15).
        || (a == 100 && (64..128).contains(&b))
        || (a, b, c) == (192, 0, 0)
        || (a == 198 && (b == 18 || b == 19))
}

fn inside_v6(ip: Ipv6Addr) -> bool {
    let s = ip.segments();
    // An address that carries an IPv4 one: mapped, compatible, NAT64, 6to4.
    let low = Ipv4Addr::from((u32::from(s[6]) << 16) | u32::from(s[7]));
    let within = if s[..5].iter().all(|x| *x == 0) && (s[5] == 0 || s[5] == 0xffff) {
        Some(low)
    } else if s[0] == 0x64 && s[1] == 0xff9b {
        Some(low)
    } else if s[0] == 0x2002 {
        Some(Ipv4Addr::from((u32::from(s[1]) << 16) | u32::from(s[2])))
    } else {
        None
    };
    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || (s[0] & 0xfe00) == 0xfc00
        || (s[0] & 0xffc0) == 0xfe80
        || within.is_some_and(inside_v4)
}

/// Whether `ip` is this computer, a private network or no public address at all.
#[must_use]
pub fn is_inside(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => inside_v4(ip),
        IpAddr::V6(ip) => inside_v6(ip),
    }
}

/// The address a redirect from `at` to `location` leads to, when a download may go there. `own` is the
/// host of the account.
///
/// # Errors
///
/// A sentence that says why not. It never repeats the address: a signed one is a key.
pub fn next_address(at: &str, location: &str, own: &str, lookup: &Lookup) -> Result<String, &'static str> {
    if location.len() > MAX_LOCATION || location.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("the host sent the download on to no usable address");
    }
    let next = if location.starts_with("https://") {
        location.to_string()
    } else if location.starts_with('/') && !location.starts_with("//") {
        let host = host_of(at).ok_or("the host sent the download on to no usable address")?;
        format!("https://{host}{location}")
    } else {
        return Err("the host sent the download on to an address without https");
    };
    let host = host_of(&next)
        .filter(|h| valid_host(h))
        .ok_or("the host sent the download on to no usable address")?;
    if host.eq_ignore_ascii_case(own) {
        return Ok(next);
    }
    let addresses = match host.split(':').next().unwrap_or_default().parse::<IpAddr>() {
        Ok(ip) => vec![ip],
        Err(_) => lookup(host),
    };
    if addresses.is_empty() {
        return Err("the host the download was sent on to is not known");
    }
    if addresses.into_iter().any(is_inside) {
        return Err("the host sent the download on into a private network");
    }
    Ok(next)
}

/// The address an API call at `at` is sent on to, when it is on the same server. It is https as `at` is.
///
/// # Errors
///
/// The address, without its query and cut to a readable length, for the message.
pub fn same_server(at: &str, location: &str) -> Result<String, String> {
    let named = || {
        let shown = location.split(['?', '#']).next().unwrap_or_default();
        let shown: String = shown.chars().filter(|c| !c.is_control()).take(200).collect();
        // A name and password in front of the host are no part of a message.
        let Some((scheme, rest)) = shown.split_once("://") else {
            return shown;
        };
        let (server, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
        let server = server.rsplit('@').next().unwrap_or_default();
        format!("{scheme}://{server}{path}")
    };
    if location.len() > MAX_LOCATION || location.chars().any(|c| c.is_control() || c.is_whitespace() || c == '\\') {
        return Err(named());
    }
    let own = host_of(at).ok_or_else(named)?;
    let next = if location.starts_with('/') && !location.starts_with("//") {
        format!("https://{own}{location}")
    } else {
        location.to_string()
    };
    let server = |host: &str| {
        let (name, port) = host.split_once(':').unwrap_or((host, "443"));
        (name.to_ascii_lowercase(), port.to_string())
    };
    match host_of(&next) {
        Some(host) if server(host) == server(own) => Ok(next),
        _ => Err(named()),
    }
}

/// The host (with its port) of an https address; `None` with user info in it.
#[must_use]
pub fn host_of(url: &str) -> Option<&str> {
    let host = url.strip_prefix("https://")?.split(['/', '?', '#']).next()?;
    (!host.is_empty() && !host.contains('@')).then_some(host)
}

#[cfg(test)]
#[path = "redirect_test.rs"]
mod redirect_test;
