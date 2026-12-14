//! The HTTP the proxy speaks: one request, one response, then the connection is closed. A request is a
//! `GET`, `HEAD` or `OPTIONS` for a path; there is no body, no range, no keep-alive, no upgrade and no
//! proxying, so there is nothing to smuggle. The path is decoded and looked up in the index of the live
//! version ([`Site::find`]); it is never joined to a folder.
//!
//! Everything here is pure (text in, text out) except [`write_response`], which copies a file to a writer.

use std::io::{self, Write};

use crate::site::{Found, Site, SiteFile};

/// What a request may use.
pub static ALLOW: &str = "GET, HEAD, OPTIONS";
/// The most header lines of a request.
pub const MAX_HEADERS: usize = 100;
/// The seconds a client is told to wait when no version is live yet.
pub const RETRY_SECONDS: u64 = 30;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Head,
    Options,
}

/// A request that was understood.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub method: Method,
    /// The decoded path, starting with `/`, without the query. `*` for `OPTIONS *`.
    pub path: String,
    pub if_none_match: Option<String>,
    /// The `Host` header: lower case, without its port, only letters, digits, `.`, `-` and `_`. `None` when there is none
    /// or it is not that (an IP address in brackets, a name with a space).
    pub host: Option<String>,
    /// The query as it was sent, when it holds only characters that are safe in an address; else `None`. It is used
    /// for the address of a redirect and for nothing else.
    pub query: Option<String>,
}

/// A request that was not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// 400, with what is wrong.
    Bad(&'static str),
    /// 405: a method this server does not have.
    Method,
}

/// Where the head of a request ends: the offset of the empty line that closes it, and the offset after it.
#[must_use]
pub fn head_end(buffer: &[u8]) -> Option<(usize, usize)> {
    let mut at = 0;
    while at < buffer.len() {
        if buffer[at..].starts_with(b"\r\n\r\n") {
            return Some((at, at + 4));
        }
        if buffer[at..].starts_with(b"\n\n") {
            return Some((at, at + 2));
        }
        at += 1;
    }
    None
}

fn is_token(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

/// The path of a request target, decoded.
fn decode_path(raw: &str) -> Result<String, &'static str> {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            let pair = bytes.get(at + 1..at + 3).filter(|pair| pair.iter().all(u8::is_ascii_hexdigit)).ok_or("a % in the path is not followed by two hexadecimal digits")?;
            let text = std::str::from_utf8(pair).map_err(|_| "a % in the path is not followed by two hexadecimal digits")?;
            out.push(u8::from_str_radix(text, 16).map_err(|_| "a % in the path is not followed by two hexadecimal digits")?);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    let text = String::from_utf8(out).map_err(|_| "the path is not UTF-8")?;
    if text.chars().any(char::is_control) {
        return Err("the path holds a control character");
    }
    Ok(text)
}

/// Reads the head of a request (without the empty line that ends it).
///
/// # Errors
///
/// [`Refusal::Bad`] for a request that is not HTTP/1.0 or 1.1 or has a path that cannot be decoded,
/// [`Refusal::Method`] for a method other than `GET`, `HEAD` and `OPTIONS`.
pub fn parse(head: &[u8]) -> Result<Request, Refusal> {
    let text = std::str::from_utf8(head).map_err(|_| Refusal::Bad("the request is not text"))?;
    let mut lines = text.split('\n').map(|line| line.strip_suffix('\r').unwrap_or(line));
    let first = lines.next().unwrap_or("");
    let parts: Vec<&str> = first.split(' ').collect();
    let [method, target, version] = parts.as_slice() else { return Err(Refusal::Bad("the first line is not METHOD TARGET VERSION")) };
    if !matches!(*version, "HTTP/1.1" | "HTTP/1.0") {
        return Err(Refusal::Bad("the version is not HTTP/1.0 or HTTP/1.1"));
    }
    if !is_token(method) {
        return Err(Refusal::Bad("the method is not a word"));
    }
    let method = match *method {
        "GET" => Method::Get,
        "HEAD" => Method::Head,
        "OPTIONS" => Method::Options,
        _ => return Err(Refusal::Method),
    };
    let mut query = None;
    let path = if *target == "*" && method == Method::Options {
        "*".to_string()
    } else if target.starts_with('/') {
        let (before_fragment, _) = target.split_once('#').unwrap_or((target, ""));
        let (raw, asked) = before_fragment.split_once('?').unwrap_or((before_fragment, ""));
        query = (!asked.is_empty() && asked.len() <= MAX_QUERY && asked.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._~%!$&'()*+,;=:@/?".contains(&b))).then(|| asked.to_string());
        decode_path(raw).map_err(Refusal::Bad)?
    } else {
        return Err(Refusal::Bad("the target is not a path that starts with /"));
    };
    let mut if_none_match = None;
    let mut host = None;
    let mut count = 0;
    for line in lines {
        count += 1;
        if count > MAX_HEADERS {
            return Err(Refusal::Bad("too many header lines"));
        }
        let (name, value) = line.split_once(':').ok_or(Refusal::Bad("a header line has no colon"))?;
        if !is_token(name) {
            return Err(Refusal::Bad("a header name is not a word"));
        }
        if name.eq_ignore_ascii_case("if-none-match") {
            if_none_match = Some(value.trim().to_string());
        } else if name.eq_ignore_ascii_case("host") && host.is_none() {
            host = clean_host(value);
        }
    }
    Ok(Request { method, path, if_none_match, host, query })
}

/// The most characters of a `Cookie` header that are kept.
pub const MAX_COOKIE_CHARS: usize = 4096;
/// The most characters of a `User-Agent` that are kept.
pub const MAX_USER_AGENT_CHARS: usize = 512;

/// The two headers a rollout looks at ([`crate::rollout`]): the cookies of the visitor and its `User-Agent`. They are read from
/// the head of the request a second time, so [`Request`] stays what the rest of the program knows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Extras {
    pub cookie: Option<String>,
    pub user_agent: Option<String>,
}

/// The headers of a request that a rollout looks at. A head that [`parse`] refused has none that matter, so nothing here fails.
#[must_use]
pub fn extras(head: &[u8]) -> Extras {
    let mut extras = Extras::default();
    let Ok(text) = std::str::from_utf8(head) else { return extras };
    for line in text.split('\n').skip(1).map(|line| line.strip_suffix('\r').unwrap_or(line)) {
        let Some((name, value)) = line.split_once(':') else { continue };
        if name.eq_ignore_ascii_case("cookie") {
            // A client may send the cookies in more than one header; they are one list.
            let joined = match extras.cookie.take() {
                Some(before) => format!("{before}; {}", value.trim()),
                None => value.trim().to_string(),
            };
            extras.cookie = Some(joined.chars().take(MAX_COOKIE_CHARS).collect());
        } else if name.eq_ignore_ascii_case("user-agent") && extras.user_agent.is_none() {
            extras.user_agent = Some(value.trim().chars().take(MAX_USER_AGENT_CHARS).collect());
        }
    }
    extras
}

/// The longest query that is kept for a redirect.
pub const MAX_QUERY: usize = 2048;

/// The host of a `Host` header: lower case, without the port, or `None` when it is not a plain name.
fn clean_host(value: &str) -> Option<String> {
    let value = value.trim().to_ascii_lowercase();
    let host = match value.rsplit_once(':') {
        Some((host, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => host,
        Some(_) => return None,
        None => &value,
    };
    let plain = !host.is_empty() && host.len() <= 253 && host.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b));
    plain.then(|| host.to_string())
}

/// The date of a header, `Sun, 06 Nov 1994 08:49:37 GMT`.
#[must_use]
pub fn http_date(seconds: u64) -> String {
    const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let days = (seconds / 86_400) as i64;
    let of_day = seconds % 86_400;
    let weekday = ((days + 4) % 7) as usize;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 { shifted + 3 } else { shifted - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{}, {day:02} {} {year} {:02}:{:02}:{:02} GMT", DAYS[weekday], MONTHS[(month - 1) as usize], of_day / 3600, of_day % 3600 / 60, of_day % 60)
}

/// The path as a `Location`: unreserved characters and `/` stay, every other byte is `%XX`.
#[must_use]
pub fn encode_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~/".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Whether an `If-None-Match` header names `etag` (or is `*`). A weak tag matches its strong twin.
#[must_use]
pub fn etag_matches(header: &str, etag: &str) -> bool {
    header.split(',').map(str::trim).any(|tag| tag == "*" || tag.strip_prefix("W/").unwrap_or(tag).trim_matches('"') == etag)
}

/// What is sent after the head.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Body {
    None,
    Bytes(Vec<u8>),
    /// A file of the live version.
    File(SiteFile),
}

/// An answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(&'static str, String)>,
    pub body: Body,
    /// Whether the body is sent (it is not for `HEAD`, though its length is in the head).
    pub send_body: bool,
}

impl Response {
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(key, _)| key.eq_ignore_ascii_case(name)).map(|(_, value)| value.as_str())
    }
}

/// The words of a status line.
#[must_use]
pub fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        204 => "No Content",
        301 => "Moved Permanently",
        304 => "Not Modified",
        302 => "Found",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        421 => "Misdirected Request",
        431 => "Request Header Fields Too Large",
        503 => "Service Unavailable",
        _ => "Status",
    }
}

fn base(status: u16, now: u64) -> Response {
    let headers = vec![("Date", http_date(now)), ("Server", "azproxy".to_string()), ("Connection", "close".to_string()), ("X-Content-Type-Options", "nosniff".to_string()), ("Accept-Ranges", "none".to_string())];
    Response { status, headers, body: Body::None, send_body: true }
}

/// A short plain-text answer.
#[must_use]
pub fn plain(status: u16, text: &str, now: u64) -> Response {
    let mut response = base(status, now);
    let bytes = format!("{text}\n").into_bytes();
    response.headers.push(("Content-Type", "text/plain; charset=utf-8".to_string()));
    response.headers.push(("Content-Length", bytes.len().to_string()));
    response.headers.push(("Cache-Control", "no-store".to_string()));
    response.body = Body::Bytes(bytes);
    response
}

/// The answer to the request of a certificate authority for a challenge: 200 and the text, which is `TOKEN.THUMBPRINT` and nothing of
/// the request. It has no `Cache-Control` and no other header that a page has: an authority reads it once.
#[must_use]
pub fn challenge_answer(text: &str, now: u64) -> Response {
    let mut response = base(200, now);
    let bytes = text.as_bytes().to_vec();
    response.headers.push(("Content-Type", "application/octet-stream".to_string()));
    response.headers.push(("Content-Length", bytes.len().to_string()));
    response.body = Body::Bytes(bytes);
    response
}

/// The seconds a browser is told to remember that this host speaks HTTPS only: 180 days. It is sent on every answer of
/// the HTTPS listener and on no other.
pub const HSTS_SECONDS: u64 = 15_552_000;

/// The answer of the plain listener to a request when HTTPS is on: where the same address is on HTTPS (308, so the
/// method stays). `host` must be a name of the certificate; the caller checks that.
#[must_use]
pub fn redirect_to_https(host: &str, https_port: u16, request: &Request, now: u64) -> Response {
    let authority = if https_port == 443 { host.to_string() } else { format!("{host}:{https_port}") };
    let query = request.query.as_deref().map_or_else(String::new, |query| format!("?{query}"));
    let path = if request.path == "*" { "/".to_string() } else { encode_path(&request.path) };
    let mut response = plain(308, "this site is on https", now);
    response.headers.push(("Location", format!("https://{authority}{path}{query}")));
    response.send_body = request.method == Method::Get;
    response
}

/// Adds the header that makes a browser come back by HTTPS only.
pub fn add_hsts(response: &mut Response) {
    response.headers.push(("Strict-Transport-Security", format!("max-age={HSTS_SECONDS}")));
}

/// The answer to a request that was refused.
#[must_use]
pub fn refuse(refusal: &Refusal, now: u64) -> Response {
    match refusal {
        Refusal::Bad(why) => plain(400, &format!("bad request: {why}"), now),
        Refusal::Method => {
            let mut response = plain(405, &format!("this server answers {ALLOW} only"), now);
            response.headers.push(("Allow", ALLOW.to_string()));
            response
        }
    }
}

/// The answer to a request for a site that has no released version: the site is in the mode staged and no rollout has named a
/// version yet.
#[must_use]
pub fn no_release(request: &Request, now: u64) -> Response {
    let mut response = plain(503, "this site has no released version yet: the owner has not let any version go live (mode staged)", now);
    response.headers.push(("Retry-After", RETRY_SECONDS.to_string()));
    response.send_body = request.method == Method::Get;
    response
}

/// What a preview link gets: a 302 to the same address without the parameter of the link, and the cookie that holds the token
/// for as long as the grant lasts. The answer is `no-store`.
#[must_use]
pub fn preview_redirect(request: &Request, token: &str, until: u64, secure: bool, now: u64) -> Response {
    let rest: Vec<&str> = request.query.as_deref().map_or_else(Vec::new, |query| query.split('&').filter(|part| !part.is_empty() && !part.starts_with("azp-preview=")).collect());
    let query = if rest.is_empty() { String::new() } else { format!("?{}", rest.join("&")) };
    let mut response = plain(302, "this browser sees the preview now", now);
    response.headers.push(("Location", format!("{}{query}", encode_path(&request.path))));
    response.headers.push(("Set-Cookie", format!("azp-preview={token}; Max-Age={}; Path=/; HttpOnly; SameSite=Lax{}", until.saturating_sub(now), if secure { "; Secure" } else { "" })));
    response.send_body = request.method == Method::Get;
    response
}

/// Makes the answer private to one visitor for every cache: `Vary: Cookie`, and `private` where the answer said `public` or
/// nothing. A cache that ignores `Vary` is kept out by `private`. An answer that is `no-store` stays as it is.
pub fn make_private(response: &mut Response) {
    for (name, value) in &mut response.headers {
        if !name.eq_ignore_ascii_case("cache-control") {
            continue;
        }
        let replaced = if let Some(rest) = value.strip_prefix("public, ") {
            Some(format!("private, {rest}"))
        } else if value.as_str() == "no-cache" {
            Some("private, no-cache".to_string())
        } else {
            None
        };
        if let Some(new) = replaced {
            *value = new;
        }
    }
    response.headers.push(("Vary", "Cookie".to_string()));
}

fn file_head(response: &mut Response, file: &SiteFile) {
    response.headers.push(("ETag", format!("\"{}\"", file.etag)));
    let policy = if file.immutable { "public, max-age=31536000, immutable" } else { "no-cache" };
    response.headers.push(("Cache-Control", policy.to_string()));
}

/// The answer to a request, from the live version (`None` while there is none).
#[must_use]
pub fn respond(site: Option<&Site>, request: &Request, now: u64) -> Response {
    if request.method == Method::Options {
        let mut response = base(204, now);
        response.headers.push(("Allow", ALLOW.to_string()));
        response.headers.push(("Content-Length", "0".to_string()));
        return response;
    }
    let Some(site) = site else {
        let mut response = plain(503, "the site has no live version yet", now);
        response.headers.push(("Retry-After", RETRY_SECONDS.to_string()));
        response.send_body = request.method == Method::Get;
        return response;
    };
    let mut response = match site.find(&request.path) {
        Found::File(file) => {
            if request.if_none_match.as_deref().is_some_and(|header| etag_matches(header, &file.etag)) {
                let mut response = base(304, now);
                file_head(&mut response, file);
                response
            } else {
                let mut response = base(200, now);
                response.headers.push(("Content-Type", file.content_type.clone()));
                response.headers.push(("Content-Length", file.size.to_string()));
                file_head(&mut response, file);
                response.body = Body::File(file.clone());
                response
            }
        }
        Found::Redirect(to) => {
            let mut response = plain(301, "this is a folder: its address ends with a /", now);
            response.headers.push(("Location", encode_path(&to)));
            response
        }
        Found::Missing(Some(page)) => {
            let mut response = base(404, now);
            response.headers.push(("Content-Type", page.content_type.clone()));
            response.headers.push(("Content-Length", page.size.to_string()));
            response.headers.push(("Cache-Control", "no-cache".to_string()));
            response.body = Body::File(page.clone());
            response
        }
        Found::Missing(None) => plain(404, "not found", now),
    };
    response.send_body = request.method == Method::Get && response.status != 304;
    response
}

/// Writes the head of `response`, then its body when it has one to send. A file of the body is read from
/// `site` and copied; a file that is shorter than its length is cut off there (the connection closes).
///
/// # Errors
///
/// The error of the writer, or of opening the file.
pub fn write_response(out: &mut dyn Write, response: &Response, site: Option<&Site>) -> io::Result<()> {
    let mut head = format!("HTTP/1.1 {} {}\r\n", response.status, reason(response.status));
    for (name, value) in &response.headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    out.write_all(head.as_bytes())?;
    if response.send_body {
        match (&response.body, site) {
            (Body::Bytes(bytes), _) => out.write_all(bytes)?,
            (Body::File(file), Some(site)) => {
                let mut source = site.open(file)?;
                io::copy(&mut io::Read::take(&mut source, file.size), out)?;
            }
            _ => {}
        }
    }
    out.flush()
}

#[cfg(test)]
#[path = "http_test.rs"]
mod tests;
