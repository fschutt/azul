//! A network with no sockets: the HTTP calls of the app go through the `Transport` seam, and this
//! one hands each call to the simulator that is registered for its host. A host nobody registered
//! does not resolve, the way a mistyped host does not (`dns failed: ...`). Nothing leaves the
//! machine, and a test can ask which calls were made.

use std::sync::{Arc, Mutex};

use azul_storage::transport::{HttpCall, HttpReply, Method, Transport};

/// A service the network can route to.
pub trait Site: Send + Sync {
    /// Answers one call. `path` has no query; `query` is the text after `?` (may be empty).
    fn handle(&self, call: &HttpCall, path: &str, query: &str) -> HttpReply;
}

/// One call that went through.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    pub host: String,
    pub method: Method,
    pub path: String,
    pub status: u16,
}

#[derive(Default)]
struct Inner {
    sites: Vec<(String, Arc<dyn Site>)>,
    seen: Vec<Seen>,
    /// Hosts whose calls fail before they reach the site (a timeout, a reset): the reason text.
    broken: Vec<(String, String)>,
}

/// The routing table and the list of calls. Clones share both.
#[derive(Clone, Default)]
pub struct VirtualNet {
    inner: Arc<Mutex<Inner>>,
}

/// The scheme, the host (with its port, lower case), the path and the query of an address.
#[must_use]
pub fn split_url(url: &str) -> Option<(&str, String, &str, &str)> {
    let (scheme, rest) = url.split_once("://")?;
    let (authority, tail) = match rest.find(['/', '?']) {
        Some(at) => (&rest[..at], &rest[at..]),
        None => (rest, ""),
    };
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let (path, query) = tail.split_once('?').unwrap_or((tail, ""));
    Some((scheme, authority.to_ascii_lowercase(), if path.is_empty() { "/" } else { path }, query))
}

impl VirtualNet {
    /// An empty network.
    #[must_use]
    pub fn new() -> VirtualNet {
        VirtualNet::default()
    }

    fn with<T>(&self, f: impl FnOnce(&mut Inner) -> T) -> T {
        let mut guard = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        f(&mut guard)
    }

    /// Registers `site` for `host` (`api.cloudflare.com`, or `127.0.0.1:8081`); a second site for
    /// the same host replaces the first.
    pub fn add(&self, host: &str, site: Arc<dyn Site>) {
        let host = host.to_ascii_lowercase();
        self.with(|inner| {
            inner.sites.retain(|(h, _)| *h != host);
            inner.sites.push((host, site));
        });
    }

    /// Makes every call to `host` fail the way a dead link does (`reason` is the transport's text,
    /// e.g. `timed out`). The call is not listed in [`VirtualNet::seen`].
    pub fn break_host(&self, host: &str, reason: &str) {
        let host = host.to_ascii_lowercase();
        self.with(|inner| {
            inner.broken.retain(|(h, _)| *h != host);
            inner.broken.push((host, reason.to_string()));
        });
    }

    /// Undoes [`VirtualNet::break_host`].
    pub fn mend_host(&self, host: &str) {
        let host = host.to_ascii_lowercase();
        self.with(|inner| inner.broken.retain(|(h, _)| *h != host));
    }

    /// The calls so far, in order.
    #[must_use]
    pub fn seen(&self) -> Vec<Seen> {
        self.with(|inner| inner.seen.clone())
    }

    /// The calls so far to `host`.
    #[must_use]
    pub fn seen_for(&self, host: &str) -> Vec<Seen> {
        self.seen().into_iter().filter(|s| s.host == host.to_ascii_lowercase()).collect()
    }
}

impl Transport for VirtualNet {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        let Some((_, host, path, query)) = split_url(&call.url) else {
            return Err(format!("bad address: {}", call.url));
        };
        if let Some(reason) = self.with(|inner| inner.broken.iter().find(|(h, _)| *h == host).map(|(_, r)| r.clone())) {
            return Err(reason);
        }
        let site = self.with(|inner| inner.sites.iter().find(|(h, _)| *h == host).map(|(_, s)| s.clone()));
        let Some(site) = site else {
            return Err(format!("dns failed: {host}"));
        };
        let reply = site.handle(call, path, query);
        self.with(|inner| inner.seen.push(Seen { host, method: call.method, path: path.to_string(), status: reply.status }));
        Ok(reply)
    }
}

/// A JSON answer.
#[must_use]
pub fn json_reply(status: u16, body: &serde_json::Value) -> HttpReply {
    HttpReply { status, headers: vec![("Content-Type".to_string(), "application/json".to_string())], body: body.to_string().into_bytes() }
}

/// The value of `name` in a query string (`a=1&b=2`), percent-decoded, or `None`.
#[must_use]
pub fn query_value(query: &str, name: &str) -> Option<String> {
    query.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=')?;
        (key == name).then(|| decode(value))
    })
}

/// Percent-decoding as a form does it (`+` is a space).
#[must_use]
pub fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok());
                match hex {
                    Some(byte) => {
                        out.push(byte);
                        i += 2;
                    }
                    None => out.push(b'%'),
                }
            }
            other => out.push(other),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
