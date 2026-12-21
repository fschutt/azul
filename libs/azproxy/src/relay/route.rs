//! The paths of the relay on a site, for the listener: `POST /_azl/sql`, and the client `/_azl/client.<digest>.js`.
//!
//! A request to `/_azl/sql` has to come from a page of the site itself: its `Origin` is the one of the site (a browser sends it with every
//! POST, and no page can change it), and `Sec-Fetch-Site`, where the browser sends it, says the same. The body is JSON, so a form of
//! another site cannot make it. Without a database, or with `browser = "off"`, the path is one like any other that is not there.

use std::{
    io::{self, Cursor, Read, Write},
    net::IpAddr,
    sync::Arc,
    time::{Duration, Instant},
};

use super::{
    client::{self, Asked},
    RelayHttpResponse, VisitorClaims, MAX_REQUEST_BYTES,
};
use crate::{
    http,
    relay::store::BrowserAccess,
    server::{Mode, Shared, Wire},
    sites::{Route, Sites},
};

/// The folder of the proxy on every site. A file of the package under it (the list of its statements) is for the proxy and is not given out.
static FOLDER: &str = "/_azl/";

/// The path of the statements.
pub static SQL_PATH: &str = "/_azl/sql";

/// The head of a request, as the listener read it.
pub struct Head<'a> {
    pub method: &'a str,
    /// The path without its query.
    pub path: &'a str,
    pub host: &'a str,
    pub headers: &'a [(String, String)],
    pub secure: bool,
    pub address: Option<IpAddr>,
}

impl Head<'_> {
    /// The one value of a header; `None` when it is not there, or there twice.
    fn header(&self, name: &str) -> Option<&str> {
        let mut found = self.headers.iter().filter(|(have, _)| have.eq_ignore_ascii_case(name)).map(|(_, value)| value.trim());
        let first = found.next();
        if found.next().is_some() { None } else { first }
    }
}

/// A request under `/_azl/` of a site that is served here.
pub struct Claim {
    shared: Arc<Shared>,
    request: azrun::http::Request,
    path: String,
    host: String,
    keep: bool,
}

/// The claim of this module on a request: a path under `/_azl/`, however it is written, on a site of this proxy (over TLS the one of the
/// handshake). `None` for every other request.
#[must_use]
pub fn claims(head: &[u8], mode: &Mode, sites: &Sites, server_name: Option<&str>) -> Option<Claim> {
    // Most requests end here: the folder is written as it is, or with an escaped character.
    if matches!(mode, Mode::Redirect { .. }) || !head.iter().take(4096).take_while(|byte| **byte != b'\n').any(|byte| matches!(byte, b'_' | b'%')) {
        return None;
    }
    let mut text = head.to_vec();
    text.extend_from_slice(b"\r\n\r\n");
    let request = azrun::http::read_request(&mut Cursor::new(text), head.len().saturating_add(4)).ok()?;
    let host = request.header("Host")?.split(':').next()?.to_ascii_lowercase();
    let probe = http::parse(format!("GET {} HTTP/1.1\r\nHost: {host}", request.target).as_bytes()).ok()?;
    if !probe.path.starts_with(FOLDER) {
        return None;
    }
    let shared = match mode {
        Mode::Tls { .. } => sites.get(server_name.filter(|name| *name == host)?)?,
        _ => match sites.route_plain(Some(host.as_str())) {
            Route::Site(shared) => shared,
            _ => return None,
        },
    };
    let keep = !request.header("Connection").is_some_and(|value| value.to_ascii_lowercase().contains("close"));
    Some(Claim { shared, request, path: probe.path, host, keep })
}

/// The bytes of a body: what came with the head, then what the connection gives until the deadline.
struct Body<'a> {
    rest: &'a mut Vec<u8>,
    wire: &'a mut Wire,
    until: Instant,
}

impl Read for Body<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.rest.is_empty() {
            return self.wire.read_by(buf, self.until);
        }
        let count = buf.len().min(self.rest.len());
        buf[..count].copy_from_slice(&self.rest[..count]);
        self.rest.drain(..count);
        Ok(count)
    }
}

/// Answers a claim. `rest` holds what the client sent after the head; what is left of it is the next request. Returns whether the
/// connection may carry one.
pub(crate) fn serve(claim: &Claim, rest: &mut Vec<u8>, wire: &mut Wire, address: Option<IpAddr>, secure: bool, read_seconds: u64, more: bool) -> bool {
    let head = Head { method: &claim.request.method, path: &claim.path, host: &claim.host, headers: &claim.request.headers, secure, address };
    let mut body = Body { rest, wire, until: Instant::now() + Duration::from_secs(read_seconds) };
    let found = answer(&claim.shared, &head, &mut body, &no_sign_in);
    // A refusal before the body was read leaves it on the connection, which then ends.
    let read = found.status == 200 || !claim.request.headers.iter().any(|(name, _)| name.eq_ignore_ascii_case("Content-Length") || name.eq_ignore_ascii_case("Transfer-Encoding"));
    let keep = claim.keep && more && read;
    write_answer(wire, &found, claim.request.method == "HEAD", secure, keep).is_ok() && keep
}

/// The visitors of a site without a sign-in: nobody has a token.
fn no_sign_in(token: Option<&str>) -> Result<VisitorClaims, (u16, String, String)> {
    match token {
        None => Ok(VisitorClaims::anonymous()),
        Some(_) => Err((401, "AZ_TOKEN".to_string(), "this site has no sign-in, so there is no token".to_string())),
    }
}

fn refusal(status: u16, code: &str, message: &str) -> RelayHttpResponse {
    RelayHttpResponse::json(status, &serde_json::json!({ "error": code, "message": message }), None)
}

/// Whether a page of the site itself sent the request.
fn same_origin(head: &Head<'_>) -> bool {
    let scheme = if head.secure { "https" } else { "http" };
    let origin = head.header("Origin").is_some_and(|origin| {
        origin.strip_prefix(scheme).and_then(|rest| rest.strip_prefix("://")).is_some_and(|rest| rest.eq_ignore_ascii_case(head.header("Host").unwrap_or(head.host)))
    });
    let fetched = !head.headers.iter().any(|(name, value)| name.eq_ignore_ascii_case("Sec-Fetch-Site") && value.trim() != "same-origin");
    origin && fetched
}

/// The answer to a request on one of the paths. `body` gives the bytes of the request after its head; `claims` verifies the token of the
/// `Authorization` header (`None`: no token was sent) and refuses with a code and a sentence.
pub fn answer(shared: &Shared, head: &Head<'_>, body: &mut dyn Read, claims: &dyn Fn(Option<&str>) -> Result<VisitorClaims, (u16, String, String)>) -> RelayHttpResponse {
    if head.path != SQL_PATH {
        return if client::asked(head.path) == Asked::Other { refusal(404, "AZ_NOT_FOUND", "not found") } else { script(head) };
    }
    let relay = shared.relay();
    let Some(relay) = relay.as_ref().and_then(|relay| relay.visitors()).filter(|relay| relay.config().browser != BrowserAccess::Off) else {
        return refusal(404, "AZ_NOT_FOUND", "not found");
    };
    if head.method != "POST" {
        let mut answer = refusal(405, "AZ_METHOD_NOT_ALLOWED", "use POST");
        answer.headers.push(("Allow".to_string(), "POST".to_string()));
        return answer;
    }
    if !same_origin(head) {
        return refusal(403, "AZ_DENIED_ORIGIN", "the request does not come from a page of this site");
    }
    if !head.header("Content-Type").is_some_and(|kind| kind.split(';').next().is_some_and(|kind| kind.trim().eq_ignore_ascii_case("application/json"))) {
        return refusal(415, "AZ_BAD_REQUEST", "the body is JSON");
    }
    let length = match (head.headers.iter().any(|(name, _)| name.eq_ignore_ascii_case("Transfer-Encoding")), head.header("Content-Length").and_then(|text| text.parse::<usize>().ok())) {
        (false, Some(length)) if length <= MAX_REQUEST_BYTES => length,
        (false, Some(_)) => return refusal(413, "AZ_LIMIT_BODY", "the body is too large"),
        _ => return refusal(411, "AZ_BAD_REQUEST", "the length of the body is needed"),
    };
    let mut bytes = Vec::with_capacity(length.min(16 * 1024));
    if body.take(length as u64).read_to_end(&mut bytes).is_err() || bytes.len() != length {
        return refusal(408, "AZ_BAD_REQUEST", "the body did not arrive");
    }
    let bearer = match head.header("Authorization") {
        Some(text) => match text.split_once(' ') {
            Some((word, token)) if word.eq_ignore_ascii_case("Bearer") && !token.trim().is_empty() => Some(token.trim()),
            _ => return refusal(401, "AZ_TOKEN", "the token cannot be read"),
        },
        None => None,
    };
    // A token that does not hold is an error and never a visitor without one: the page then asks for a new one.
    let mut visitor = match claims(bearer) {
        Ok(visitor) => visitor,
        Err((status, code, message)) => return refusal(status, &code, &message),
    };
    visitor.address = head.address;
    relay.handle_http(&bytes, &visitor)
}

fn script(head: &Head<'_>) -> RelayHttpResponse {
    let text = |status: u16, headers: Vec<(&str, String)>, body: &[u8]| RelayHttpResponse { status, headers: headers.into_iter().map(|(name, value)| (name.to_string(), value)).collect(), body: body.to_vec() };
    if !matches!(head.method, "GET" | "HEAD") {
        return text(405, vec![("Allow", "GET, HEAD".to_string())], b"");
    }
    match client::asked(head.path) {
        Asked::Current => text(200, vec![("Content-Type", "text/javascript; charset=utf-8".to_string()), ("Cache-Control", "public, max-age=31536000, immutable".to_string()), ("X-Content-Type-Options", "nosniff".to_string())], client::SOURCE.as_bytes()),
        Asked::Moved(to) => text(302, vec![("Location", to), ("Cache-Control", "no-store".to_string())], b""),
        Asked::Other => text(404, Vec::new(), b""),
    }
}

/// Writes an answer. The connection closes after it, as it does after one of the app, unless `keep`.
///
/// # Errors
///
/// The error of the connection.
pub fn write_answer(out: &mut dyn Write, answer: &RelayHttpResponse, head_only: bool, secure: bool, keep: bool) -> io::Result<()> {
    let reason = match answer.status {
        200 => "OK",
        302 => "Found",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        411 => "Length Required",
        413 => "Content Too Large",
        415 => "Unsupported Media Type",
        429 => "Too Many Requests",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        _ => "Error",
    };
    let mut text = format!("HTTP/1.1 {} {reason}\r\nContent-Length: {}\r\nConnection: {}\r\n", answer.status, answer.body.len(), if keep { "keep-alive" } else { "close" });
    if secure {
        text.push_str(&format!("Strict-Transport-Security: max-age={}\r\n", crate::http::HSTS_SECONDS));
    }
    for (name, value) in &answer.headers {
        if !value.contains(['\r', '\n']) {
            text.push_str(&format!("{name}: {value}\r\n"));
        }
    }
    text.push_str("\r\n");
    let mut bytes = text.into_bytes();
    if !head_only {
        bytes.extend_from_slice(&answer.body);
    }
    out.write_all(&bytes)?;
    out.flush()
}

#[cfg(test)]
#[path = "route_test.rs"]
mod tests;
