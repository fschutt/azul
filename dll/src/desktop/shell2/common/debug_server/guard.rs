//! Who may talk to the debug server: the checks one request has to pass, apart from the socket.
//!
//! The server listens on `127.0.0.1` only, which keeps other computers out and nothing else: any web
//! page open in the user's browser can send a `POST` to a port on the user's own machine (a form or a
//! `fetch` of type `text/plain` needs no preflight), and a name the page's owner controls can be made
//! to point at `127.0.0.1` (DNS rebinding). So every request passes two checks, and a server that was
//! asked for a key passes a third:
//!
//! * `Host` names this computer: `localhost`, a name under it, or an IP address. A name on the internet
//!   is refused, so a rebound name reaches nothing.
//! * `Origin`, when the request has one (a browser adds it to every `POST` and to every request a
//!   page makes to another site), is the page of this server, port included: a page on another local
//!   port is refused too. A server with a key knows its port. One without a key compares with `Host`,
//!   because `adb forward` can give the server of a phone another port on this computer.
//! * With a key (`RemoteControlConfig::require_key`): the request carries the key made for this run, as
//!   the cookie the first visit set, as the `X-Azul-Key` header (a script), or as `?key=` of a `GET`
//!   (the address the app opens). The address with the key is answered with a redirect to the same
//!   address without it and the cookie, so the key does not stay in the address bar, the history or a
//!   copied link.
//!
//! A cookie does not keep ports apart (one jar for `127.0.0.1`), so its name carries the port: two
//! editors on one machine do not overwrite each other's key.

/// What the server does with one request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Access {
    /// Answer it.
    Open,
    /// The address carried the key: answer with a redirect to `to` that sets the cookie.
    Enter {
        /// The address the request asked for, without the key.
        to: String,
    },
    /// Refuse it (403), in these words.
    Refuse(&'static str),
}

/// The checks of one server.
#[derive(Debug, Clone)]
pub struct Guard {
    /// The port the server listens on.
    pub port: u16,
    /// The key of this run; `None` is a server without one (`AZ_DEBUG`, a developer's tool).
    pub key: Option<String>,
}

/// The words of a refusal for a `Host` that is not this computer.
pub const REFUSED_HOST: &str = "Refused: the request names a web site, not this computer.";
/// The words of a refusal for a request that comes from another web page.
pub const REFUSED_ORIGIN: &str = "Refused: the request comes from another web page.";
/// The words of a refusal for a request without the key of this run.
pub const REFUSED_KEY: &str = "Refused: this address needs the link the app opened for you, which carries a key made for this run. \
                               Use the app's link again (the app shows it in a window, with a Copy button, when it could not open your browser).";

impl Guard {
    /// A server for `port`, with a key or without.
    #[must_use]
    pub fn new(port: u16, key: Option<String>) -> Self {
        Self { port, key }
    }

    /// The name of the cookie that holds the key of the server on this port.
    #[must_use]
    pub fn cookie_name(&self) -> String {
        format!("azul_key_{}", self.port)
    }

    /// The header line that sets the cookie (the key is hex, nothing to escape).
    #[must_use]
    pub fn set_cookie(&self) -> Option<String> {
        let key = self.key.as_deref()?;
        Some(format!("{}={key}; Path=/; HttpOnly; SameSite=Strict", self.cookie_name()))
    }

    /// What to do with a request: `method` and `target` from its first line, `request` the whole text
    /// (its head is read up to the first empty line, never its body).
    #[must_use]
    pub fn judge(&self, method: &str, target: &str, request: &str) -> Access {
        if let Some(host) = header(request, "host") {
            if !is_local_host(host_of(host)) {
                return Access::Refuse(REFUSED_HOST);
            }
        }
        if let Some(origin) = header(request, "origin") {
            let fine = match &self.key {
                Some(_) => origin_is(origin, self.port),
                None => origin_is_host(origin, header(request, "host")),
            };
            if !fine {
                return Access::Refuse(REFUSED_ORIGIN);
            }
        }
        let Some(key) = self.key.as_deref() else {
            return Access::Open;
        };
        // The redirect goes to a path of this server: never `//host` or `/\host`, which a browser reads as another site.
        let is_path = target.starts_with('/') && !target[1..].starts_with(['/', '\\']);
        if method == "GET" && is_path && query_value(target, "key").is_some_and(|given| same_key(given, key)) {
            // (also for a browser that has the cookie already: the link brings a person back to the page after its tab was closed)
            return Access::Enter { to: without_key(target) };
        }
        let held = header(request, "x-azul-key")
            .or_else(|| cookie(request, &self.cookie_name()))
            .is_some_and(|given| same_key(given, key));
        if held {
            return Access::Open;
        }
        Access::Refuse(REFUSED_KEY)
    }
}

/// The value of the header `name` (any case) in the head of `request`: the lines up to the first empty one.
fn header<'a>(request: &'a str, name: &str) -> Option<&'a str> {
    request
        .lines()
        .skip(1)
        .take_while(|line| !line.is_empty())
        .find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.trim().eq_ignore_ascii_case(name).then_some(value.trim())
        })
}

/// The value of the cookie `name` in the `Cookie` header of `request`.
fn cookie<'a>(request: &'a str, name: &str) -> Option<&'a str> {
    header(request, "cookie")?.split(';').find_map(|pair| {
        let (key, value) = pair.split_once('=')?;
        (key.trim() == name).then_some(value.trim())
    })
}

/// The value of the query parameter `name` of a request target (no percent decoding: a key is hex).
fn query_value<'a>(target: &'a str, name: &str) -> Option<&'a str> {
    let (_, query) = target.split_once('?')?;
    query.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=')?;
        (key == name).then_some(value)
    })
}

/// A request target without its `key` parameter: `/?key=abc` is `/`, `/p?a=1&key=abc` is `/p?a=1`.
fn without_key(target: &str) -> String {
    let Some((path, query)) = target.split_once('?') else {
        return target.to_string();
    };
    let kept: Vec<&str> = query
        .split('&')
        .filter(|pair| !pair.is_empty() && pair.split_once('=').map_or(*pair, |(key, _)| key) != "key")
        .collect();
    if kept.is_empty() {
        path.to_string()
    } else {
        format!("{path}?{}", kept.join("&"))
    }
}

/// Whether two keys are the same, in a time that does not depend on where they differ.
fn same_key(given: &str, key: &str) -> bool {
    given.len() == key.len()
        && given
            .bytes()
            .zip(key.bytes())
            .fold(0u8, |difference, (a, b)| difference | (a ^ b))
            == 0
}

/// The host of an authority (`host`, `host:port`, `[::1]:port`), without its port.
fn host_of(authority: &str) -> &str {
    if let Some(rest) = authority.strip_prefix('[') {
        return rest.split_once(']').map_or(authority, |(host, _)| host);
    }
    match authority.rsplit_once(':') {
        Some((host, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => host,
        _ => authority,
    }
}

/// The port of an authority (`host:port`, `[::1]:port`), when it names one.
fn port_of(authority: &str) -> Option<u16> {
    let after = match authority.strip_prefix('[') {
        Some(rest) => rest.split_once(']')?.1.strip_prefix(':')?,
        None => authority.rsplit_once(':')?.1,
    };
    after.parse().ok()
}

/// Whether a host names this computer: `localhost`, a name under it, or an IP address (a name
/// on the internet is the only way a rebound address reaches the server).
fn is_local_host(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    host == "localhost" || host.ends_with(".localhost") || host.parse::<std::net::IpAddr>().is_ok()
}

/// The authority of an `Origin` of a web page (`http://host:port`), without the scheme.
fn origin_authority(origin: &str) -> Option<&str> {
    origin
        .strip_prefix("http://")
        .or_else(|| origin.strip_prefix("https://"))
        .map(|rest| rest.split('/').next().unwrap_or(rest))
}

/// Whether an `Origin` is what the browser calls this server in `Host`, which names this computer ([`Guard::judge`] has looked).
fn origin_is_host(origin: &str, host: Option<&str>) -> bool {
    origin_authority(origin).zip(host).is_some_and(|(authority, host)| authority.eq_ignore_ascii_case(host))
}

/// Whether an `Origin` is the server's own: this computer and `port`.
fn origin_is(origin: &str, port: u16) -> bool {
    origin_authority(origin)
        .is_some_and(|authority| is_local_host(host_of(authority)) && port_of(authority) == Some(port))
}

#[cfg(test)]
#[path = "guard_test.rs"]
mod tests;
