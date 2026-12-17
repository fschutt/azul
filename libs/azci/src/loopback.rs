//! The one test of an address on this machine. A database, a tool store or a web store may be reached over plain `http://` when it
//! runs on this machine (the fakes of the tests, a store in a container); every other address needs `https://`. The host is read from
//! the address and compared as a whole, so a longer name (`localhost.example`) or a user part in front of another host
//! (`127.0.0.1:80@example`) is a different host.

/// The hosts that are this machine.
static HOSTS: [&str; 3] = ["127.0.0.1", "localhost", "[::1]"];

/// Is `url` an `http://` address whose host is this machine? The host is `127.0.0.1`, `localhost` or `[::1]`, with a port of digits or
/// the default port, and the host stands first in the address (a user name or a password in front of it makes another address).
pub fn this_machine(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("http://") else {
        return false;
    };
    if url.chars().any(|c| c.is_control() || c.is_whitespace() || c == '\\') {
        return false;
    }
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    // a bracketed host holds colons, so the port is split off after the closing bracket
    let (host, port) = match authority.rfind(':') {
        Some(at) if !authority.ends_with(']') => (&authority[..at], Some(&authority[at + 1..])),
        _ => (authority, None),
    };
    HOSTS.contains(&host) && port.is_none_or(port_is_valid)
}

/// A port is one to five digits and at most 65535.
fn port_is_valid(port: &str) -> bool {
    (1..=5).contains(&port.len()) && port.bytes().all(|b| b.is_ascii_digit()) && port.parse::<u32>().is_ok_and(|n| n <= 65535)
}

/// May a request go to `url`? `https://` goes anywhere, plain `http://` only to this machine.
pub fn reachable(url: &str) -> bool {
    url.starts_with("https://") || this_machine(url)
}

#[cfg(test)]
#[path = "loopback_test.rs"]
mod tests;
