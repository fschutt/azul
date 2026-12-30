//! The addresses of a server: `https://` only, a host, a port and a path. A server writes addresses of its
//! own (a principal, a home set, each entry), so they are untrusted text: this reads the few forms a server
//! may use, joins them to the address of the request, and compares them however they were percent-encoded.
//!
//! `http://` is refused. A build of tests (feature `testing`) takes it for this computer only
//! (`127.0.0.1`, `[::1]`, `localhost`), where the test servers listen.

use std::fmt;

use crate::limits::HREF_MAX;

/// Why a text is no address this client goes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UrlError {
    /// Empty, too long, with blanks or control characters, without a host.
    NotAnAddress,
    /// `http://`: the password and the contacts would go over the network in the clear.
    NotEncrypted,
    /// Another scheme (`file:`, `ftp:`).
    Scheme(String),
    /// A name and password inside the address (`https://ann:secret@host`).
    HasLogin,
}

impl fmt::Display for UrlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            UrlError::NotAnAddress => f.write_str("this is not a server address"),
            UrlError::NotEncrypted => f.write_str("the address is not encrypted (https)"),
            UrlError::Scheme(scheme) => write!(f, "{scheme}: is not a server address"),
            UrlError::HasLogin => f.write_str("the address has a name and password in it"),
        }
    }
}

impl std::error::Error for UrlError {}

/// An address on a server.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Url {
    https: bool,
    /// Lower case; an IPv6 address without its brackets.
    host: String,
    port: u16,
    /// Starts with `/`, percent-encoded, without `.` and `..` parts and without a fragment; the
    /// query, when there is one, is part of it.
    path: String,
}

impl fmt::Debug for Url {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Url({self})")
    }
}

impl fmt::Display for Url {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", self.origin(), self.path)
    }
}

/// Whether `host` is this computer.
fn is_this_computer(host: &str) -> bool {
    matches!(host, "127.0.0.1" | "::1" | "localhost")
}

/// Whether `http://` is taken for this computer: in a build of tests only.
fn plain_loopback() -> bool {
    #[cfg(feature = "testing")]
    azlin_build_marker::weakened!("testing", "it-takes-plain-http-from-this-computer");
    cfg!(any(test, feature = "testing"))
}

/// Whether `host` can be a host: a DNS name, an IPv4 address, an IPv6 address.
fn is_host(host: &str) -> bool {
    if host.contains(':') {
        return host.parse::<std::net::Ipv6Addr>().is_ok();
    }
    !host.is_empty()
        && host.len() <= 253
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
}

/// `path` with every byte that may not stand in an address percent-encoded and what is encoded already
/// left as it is (a lone `%` becomes `%25`).
fn encoded(path: &str) -> String {
    let bytes = path.as_bytes();
    let mut out = String::with_capacity(path.len());
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        let hex = |at: usize| bytes.get(at).is_some_and(u8::is_ascii_hexdigit);
        if b == b'%' && hex(i + 1) && hex(i + 2) {
            out.push('%');
            out.push(char::from(bytes[i + 1].to_ascii_uppercase()));
            out.push(char::from(bytes[i + 2].to_ascii_uppercase()));
            i += 3;
            continue;
        }
        if b.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=:@/?".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
        i += 1;
    }
    out
}

/// `path` without its `.` and `..` parts; it always starts with `/`.
fn without_dots(path: &str) -> String {
    let (path, query) = match path.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (path, None),
    };
    let mut parts: Vec<&str> = Vec::new();
    let mut folder = true;
    for part in path.split('/').skip(1) {
        folder = false;
        match part {
            "." => folder = true,
            ".." => {
                parts.pop();
                folder = true;
            }
            part => parts.push(part),
        }
    }
    let mut out = String::from("/");
    out.push_str(&parts.join("/"));
    if folder && !out.ends_with('/') {
        out.push('/');
    }
    if let Some(query) = query {
        out.push('?');
        out.push_str(query);
    }
    out
}

impl Url {
    /// Reads a whole address (`https://dav.example.org/remote.php/dav/`).
    ///
    /// # Errors
    ///
    /// What is wrong with it.
    pub fn parse(text: &str) -> Result<Url, UrlError> {
        let text = text.trim();
        if text.is_empty() || text.len() > HREF_MAX || text.chars().any(|c| c.is_control() || c == ' ' || c == '\\') {
            return Err(UrlError::NotAnAddress);
        }
        let (scheme, rest) = text.split_once("://").ok_or(UrlError::NotAnAddress)?;
        let https = match scheme.to_ascii_lowercase().as_str() {
            "https" => true,
            "http" => false,
            other => return Err(UrlError::Scheme(other.to_string())),
        };
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let (authority, tail) = rest.split_at(end);
        if authority.contains('@') {
            return Err(UrlError::HasLogin);
        }
        let (host, port) = if let Some(v6) = authority.strip_prefix('[') {
            let (host, rest) = v6.split_once(']').ok_or(UrlError::NotAnAddress)?;
            (host, rest.strip_prefix(':'))
        } else {
            match authority.split_once(':') {
                Some((host, port)) => (host, Some(port)),
                None => (authority, None),
            }
        };
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        if !is_host(&host) {
            return Err(UrlError::NotAnAddress);
        }
        let port = match port {
            None | Some("") => {
                if https {
                    443
                } else {
                    80
                }
            }
            Some(port) => port
                .parse::<u16>()
                .ok()
                .filter(|port| *port > 0)
                .ok_or(UrlError::NotAnAddress)?,
        };
        if !https && !(plain_loopback() && is_this_computer(&host)) {
            return Err(UrlError::NotEncrypted);
        }
        let tail = tail.split('#').next().unwrap_or_default();
        let path = if tail.starts_with('/') {
            encoded(tail)
        } else {
            encoded(&format!("/{tail}"))
        };
        Ok(Url { https, host, port, path: without_dots(&path) })
    }

    /// The address `href` names, read at this address: a whole address, a path from the root
    /// (`/dav/ann/`), `//host/path`, or a path beside this one.
    ///
    /// # Errors
    ///
    /// As [`Url::parse`].
    pub fn join(&self, href: &str) -> Result<Url, UrlError> {
        let href = href.trim();
        if href.is_empty() || href.len() > HREF_MAX || href.chars().any(char::is_control) {
            return Err(UrlError::NotAnAddress);
        }
        // `scheme:` before the first `/`: a whole address. An entry's name may hold a colon, so only
        // what looks like a scheme with `//` counts.
        if let Some((scheme, _)) = href.split_once("://") {
            if !scheme.is_empty() && scheme.bytes().all(|b| b.is_ascii_alphanumeric()) {
                return Url::parse(&href.replace(' ', "%20"));
            }
        }
        if let Some(rest) = href.strip_prefix("//") {
            let scheme = if self.https { "https" } else { "http" };
            return Url::parse(&format!("{scheme}://{}", rest.replace(' ', "%20")));
        }
        let href = href.split('#').next().unwrap_or_default();
        let path = if href.starts_with('/') {
            encoded(href)
        } else {
            let folder = self.path.split('?').next().unwrap_or("/");
            let folder = &folder[..=folder.rfind('/').unwrap_or(0)];
            format!("{folder}{}", encoded(href))
        };
        Ok(Url { path: without_dots(&path), ..self.clone() })
    }

    /// The host: what the certificate names.
    #[must_use]
    pub fn host(&self) -> &str {
        &self.host
    }

    /// The path, with the query when there is one.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// `https://host` or `https://host:8443`.
    #[must_use]
    pub fn origin(&self) -> String {
        let scheme = if self.https { "https" } else { "http" };
        let host = if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        let usual = if self.https { 443 } else { 80 };
        if self.port == usual {
            format!("{scheme}://{host}")
        } else {
            format!("{scheme}://{host}:{}", self.port)
        }
    }

    /// Whether the two are on the same server (scheme, host and port).
    #[must_use]
    pub fn same_origin(&self, other: &Url) -> bool {
        self.https == other.https && self.host == other.host && self.port == other.port
    }

    /// This address with a `/` at its end: a collection's.
    #[must_use]
    pub fn as_folder(&self) -> Url {
        if self.path.ends_with('/') || self.path.contains('?') {
            return self.clone();
        }
        Url { path: format!("{}/", self.path), ..self.clone() }
    }

    /// The path as it is compared: percent-encoding of characters that need none is taken off, so
    /// `/a%2Db/` and `/a-b/` are one address. A `/` at the end does not count.
    #[must_use]
    pub fn key(&self) -> String {
        let bytes = self.path.as_bytes();
        let mut out = String::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'%' {
                let code = self
                    .path
                    .get(i + 1..i + 3)
                    .and_then(|hex| u8::from_str_radix(hex, 16).ok());
                if let Some(code) = code {
                    // `/` and `%` stay encoded: decoded they would name another place.
                    if code.is_ascii_graphic() && !matches!(code, b'/' | b'%' | b'?') {
                        out.push(char::from(code));
                    } else {
                        out.push_str(&format!("%{code:02X}"));
                    }
                    i += 3;
                    continue;
                }
            }
            out.push(char::from(bytes[i]));
            i += 1;
        }
        while out.len() > 1 && out.ends_with('/') {
            out.pop();
        }
        out
    }

    /// Whether `other` is an entry directly in this collection: same server, one part more in the path,
    /// and no collection itself.
    #[must_use]
    pub fn holds(&self, other: &Url) -> bool {
        if !self.same_origin(other) || other.path.ends_with('/') || other.path.contains('?') {
            return false;
        }
        let folder = self.key();
        let entry = other.key();
        let rest = if folder == "/" {
            entry.strip_prefix('/')
        } else {
            entry.strip_prefix(&folder).and_then(|rest| rest.strip_prefix('/'))
        };
        rest.is_some_and(|name| !matches!(name, "" | "." | "..") && !name.contains('/'))
    }

    /// The entry `entry` of another collection as the one of the same name in this one.
    #[must_use]
    pub fn same_entry(&self, entry: &Url) -> Url {
        let folder = self.as_folder();
        let name = entry.path.rsplit('/').next().unwrap_or_default();
        Url { path: format!("{}{name}", folder.path), ..folder }
    }

    /// The address of the entry `name` (a file name, encoded here) in this collection.
    #[must_use]
    pub fn entry(&self, name: &str) -> Url {
        let mut encoded = String::new();
        for b in name.bytes() {
            if b.is_ascii_alphanumeric() || b"-._~@".contains(&b) {
                encoded.push(char::from(b));
            } else {
                encoded.push_str(&format!("%{b:02X}"));
            }
        }
        let folder = self.as_folder();
        Url { path: format!("{}{encoded}", folder.path), ..folder }
    }
}

#[cfg(test)]
#[path = "url_test.rs"]
mod url_test;
