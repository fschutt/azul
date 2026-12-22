//! What keeps the sandbox on this computer and out of releases: loopback names and addresses
//! only (for the Host of every request and for the webhook URL), no button that a website of
//! another origin can press ([`from_another_site`]), and no start in a release build unless the
//! local test stack opts in.

use std::net::IpAddr;

use crate::Error;

/// Whether a host (no port) names this computer: `localhost`, a 127.0.0.0/8 address or `::1`.
fn loopback_name(host: &str) -> bool {
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    let bare = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')).unwrap_or(host);
    bare.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// Whether a `Host` header names this computer (`127.0.0.1:8784`, `localhost`, `[::1]:8784`).
/// Anything else is refused, which is also what makes DNS rebinding fail: a public name that
/// resolves to 127.0.0.1 still says its own name here.
pub fn loopback_host(header: &str) -> bool {
    let h = header.trim();
    if h.is_empty() || h.contains('@') || h.contains('/') {
        return false;
    }
    let host = if let Some(rest) = h.strip_prefix('[') {
        // [::1] or [::1]:8784
        match rest.split_once(']') {
            Some((inner, port)) if port.is_empty() || port.strip_prefix(':').is_some_and(valid_port) => {
                format!("[{inner}]")
            }
            _ => return false,
        }
    } else {
        match h.rsplit_once(':') {
            Some((name, port)) if valid_port(port) => name.to_string(),
            Some(_) => return false,
            None => h.to_string(),
        }
    };
    loopback_name(&host)
}

/// Why a request is another website's, when it is one: a page the developer visits can send a form
/// or a `no-cors` fetch to `http://127.0.0.1:8784` - it names the loopback host as our own pages do -
/// and would flip the dev switches or mark a top-up paid (L17). What it cannot do is speak for
/// itself about where it comes from: the browser writes `Sec-Fetch-Site` and `Origin`, and no page
/// can change either.
///
/// - `Sec-Fetch-Site` says `same-origin` (our own pages) or `none` (the person's address bar):
///   taken. `same-site` is another port of this computer - some other local page - and is refused
///   with `cross-site`.
/// - Without it (older browsers) the `Origin` is ours, letter for letter: `http://` and the Host of
///   the request. `null` (a sandboxed frame, a page that hides its referrer) is nobody's.
/// - With neither, no browser sent it: every browser puts an `Origin` on a request that is not GET
///   or HEAD. That is curl, a test or the app's backend, which run on this computer anyway.
/// - A body of a kind only a form of another site has a use for here (`text/plain`,
///   `multipart/form-data`) is refused in any case: our pages and the providers' APIs send JSON or
///   url-encoded forms.
///
/// A GET shows a page or a state and presses nothing, but for the bridge's messages
/// (`/_bridge/...`), which only our own pages send.
pub fn from_another_site(method: &str, path: &str, headers: &[(String, String)]) -> Option<&'static str> {
    let reads = method.eq_ignore_ascii_case("GET") || method.eq_ignore_ascii_case("HEAD");
    if reads && !path.starts_with("/_bridge/") {
        return None;
    }
    let all = |name: &str| -> Vec<String> {
        headers.iter().filter(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.trim().to_ascii_lowercase()).collect()
    };
    // A header that is there twice says two things: neither counts.
    let one = |name: &str| match all(name).as_slice() {
        [] => None,
        [one] => Some(one.clone()),
        _ => Some(String::from("twice")),
    };
    match (one("sec-fetch-site"), one("origin")) {
        (Some(site), _) if site == "same-origin" || site == "none" => {}
        (Some(_), _) => return Some("another website sent this request"),
        (None, Some(origin)) => {
            let ours = one("host").is_some_and(|host| origin == format!("http://{host}"));
            if !ours {
                return Some("another website sent this request");
            }
        }
        (None, None) => {}
    }
    let kind = one("content-type").unwrap_or_default();
    let kind = kind.split(';').next().unwrap_or_default().trim();
    if matches!(kind, "text/plain" | "multipart/form-data" | "twice") {
        return Some("a request here is JSON or a url-encoded form");
    }
    None
}

fn valid_port(p: &str) -> bool {
    !p.is_empty() && p.len() <= 5 && p.bytes().all(|b| b.is_ascii_digit()) && p.parse::<u16>().is_ok()
}

/// A webhook URL that stays on this computer, split for the plain HTTP client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoopbackUrl {
    /// The host as written (`127.0.0.1`, `localhost`, `[::1]`).
    pub host: String,
    pub port: u16,
    /// The path and query, `/` at least.
    pub path: String,
}

/// `url` when it is `http://<loopback>[:port]/...` and nothing else: no other scheme (the
/// sandbox speaks plain HTTP on this computer), no userinfo, no public name.
pub fn loopback_webhook_url(url: &str) -> Result<LoopbackUrl, Error> {
    let refuse = || Error::NotLoopback(format!("the webhook URL {url:?} is not http:// on this computer"));
    let rest = url.trim().strip_prefix("http://").ok_or_else(refuse)?;
    let (authority, path) = match rest.find(['/', '?', '#']) {
        Some(i) => (rest.get(..i).unwrap_or(""), rest.get(i..).unwrap_or("/")),
        None => (rest, "/"),
    };
    if authority.contains('@') || !loopback_host(authority) {
        return Err(refuse());
    }
    let (host, port) = if let Some(inner) = authority.strip_prefix('[') {
        let (h, p) = inner.split_once(']').ok_or_else(refuse)?;
        (format!("[{h}]"), p.strip_prefix(':').unwrap_or(""))
    } else {
        match authority.rsplit_once(':') {
            Some((h, p)) => (h.to_string(), p),
            None => (authority.to_string(), ""),
        }
    };
    let port = if port.is_empty() { 80 } else { port.parse::<u16>().map_err(|_| refuse())? };
    let path = if path.starts_with('/') { path.to_string() } else { format!("/{path}") };
    Ok(LoopbackUrl { host, port, path })
}

/// The environment variable that opts a release build in for the local test stack, set to `1`.
pub const ALLOW_RELEASE_ENV: &str = "AZ_PAY_SANDBOX_ALLOW_RELEASE";

/// Whether the value of [`ALLOW_RELEASE_ENV`] opts in: exactly `1`, so a stray `0` or an empty
/// variable never does.
pub fn release_opted_in(value: Option<&str>) -> bool {
    value.is_some_and(|v| v.trim() == "1")
}

/// A release build runs the sandbox only for the local test stack's explicit opt-in
/// (`local_test_stack`: `--local-test-stack` or [`ALLOW_RELEASE_ENV`]); `debug` is
/// `cfg!(debug_assertions)`. The opt-in lifts this check alone: the sandbox still listens on
/// 127.0.0.1, answers loopback names, posts webhooks to this computer and takes test data only.
/// (A `compile_error!` would break every workspace-wide release build.)
pub fn refuse_in_release(debug: bool, local_test_stack: bool) -> Result<(), Error> {
    if debug || local_test_stack {
        Ok(())
    } else {
        Err(Error::Release)
    }
}
