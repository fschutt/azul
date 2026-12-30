//! Whether a request to a port of this computer calls it by a name of this computer.
//!
//! A server that listens on `127.0.0.1` keeps other computers out, but not the web pages in the person's browser: the owner of a page can
//! let the name of his own site point to `127.0.0.1` (DNS rebinding). The page may then read what the local server answers, because for the
//! browser it is still the same site. The `Host` header gives it away: it says `evil.example`, never `localhost`.

/// Whether the text of a `Host` header (`localhost:8080`, `[::1]:8080`) names this computer: `localhost`, a name under it, or an IP address.
/// A page can put none of them in place of the name of its own site.
#[must_use]
pub fn names_this_computer(authority: &str) -> bool {
    let host = host_of(authority)
        .trim_end_matches('.')
        .to_ascii_lowercase();
    host == "localhost" || host.ends_with(".localhost") || host.parse::<core::net::IpAddr>().is_ok()
}

/// The host of an authority (`host`, `host:port`, `[::1]:port`), without its port.
#[must_use]
pub fn host_of(authority: &str) -> &str {
    if let Some(rest) = authority.strip_prefix('[') {
        return rest.split_once(']').map_or(authority, |(host, _)| host);
    }
    match authority.rsplit_once(':') {
        Some((host, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => host,
        _ => authority,
    }
}

#[cfg(test)]
#[path = "local_host_test.rs"]
mod tests;
