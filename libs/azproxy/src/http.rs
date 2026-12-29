//! The HTTP the proxy speaks: HTTP/1.1 with keep-alive, one response after the other. A request is a
//! `GET`, `HEAD` or `OPTIONS` for a path; there is no request body, no upgrade and no proxying. A request that says it has a body
//! (`Content-Length` other than 0, any `Transfer-Encoding`) is answered and the connection is closed after it, so the bytes of a
//! body are never read as the next request: there is nothing to smuggle. The path is decoded and looked up in the table of the live
//! version ([`Site::route`]); it is never joined to a folder.
//!
//! A file answers with the copy that the browser asks for (`Accept-Encoding`: br, then gzip, else the file as it is), with
//! a tag for each copy, so that `If-None-Match` is answered with a 304. A `Range` of one span is answered from the file
//! as it is, with a 206.
//!
//! Everything here is pure (text in, text out) except [`write_response`], which copies the body to a writer.

use std::io::{self, Seek, SeekFrom, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::Arc;

use crate::site::{Encoding, Route, Site, SiteFile};

/// What a request may use.
pub static ALLOW: &str = "GET, HEAD, OPTIONS";
/// The most header lines of a request.
pub const MAX_HEADERS: usize = 100;
/// The seconds a client is told to wait when no version is live yet.
pub const RETRY_SECONDS: u64 = 30;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Method {
    #[default]
    Get,
    Head,
    Options,
}

impl Method {
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Method::Get => "GET",
            Method::Head => "HEAD",
            Method::Options => "OPTIONS",
        }
    }
}

/// A request that was understood.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Request {
    pub method: Method,
    /// The decoded path, starting with `/`, without the query. `*` for `OPTIONS *`.
    pub path: String,
    /// The path as it was sent: with its `%XX`, and with every slash it starts with. An app behind the proxy gets this one, so the gate in
    /// front of the paths that need a sign-in looks at both ([`crate::visitor::front::guard`]).
    pub sent: String,
    pub if_none_match: Option<String>,
    /// The `Host` header: lower case, without its port, only letters, digits, `.`, `-` and `_`. `None` when there is none
    /// or it is not that (an IP address in brackets, a name with a space).
    pub host: Option<String>,
    /// The query as it was sent, when it holds only characters that are safe in an address; else `None`. It is used
    /// for the address of a redirect and for nothing else.
    pub query: Option<String>,
    /// The `Accept-Encoding` header (more than one line is one list).
    pub accept_encoding: Option<String>,
    /// The `Accept` header (more than one line is one list): which kinds of pictures the browser knows.
    pub accept: Option<String>,
    /// The `Range` header.
    pub range: Option<String>,
    /// Whether the request has an `If-Range` header: a range is then not answered, the whole file is.
    pub if_range: bool,
    /// Whether the connection may carry the next request after this one: HTTP/1.1, no `Connection: close`, and no body announced.
    pub keep_alive: bool,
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
    head_end_from(buffer, 0)
}

/// [`head_end`] for a buffer that grows: the bytes before `from` were looked at already (`from` is the length they had, less 3 for an end
/// that was cut in two by the reads), so each read costs its own bytes and not all that came before.
#[must_use]
pub fn head_end_from(buffer: &[u8], from: usize) -> Option<(usize, usize)> {
    let from = from.min(buffer.len());
    let mut at = from;
    // Only the ends of the lines are looked at.
    while let Some(next) = buffer[at..].iter().position(|byte| *byte == b'\n') {
        let end = at + next;
        match &buffer[end + 1..] {
            [b'\n', ..] => return Some((end, end + 2)),
            [b'\r', b'\n', ..] if end > from && buffer[end - 1] == b'\r' => return Some((end - 1, end + 3)),
            _ => at = end + 1,
        }
    }
    None
}

fn is_token(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

/// The path of a request target, decoded.
pub(crate) fn decode_path(raw: &str) -> Result<String, &'static str> {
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
    let mut sent = String::new();
    let path = if *target == "*" && method == Method::Options {
        "*".to_string()
    } else if target.starts_with('/') {
        let (before_fragment, _) = target.split_once('#').unwrap_or((target, ""));
        let (raw, asked) = before_fragment.split_once('?').unwrap_or((before_fragment, ""));
        query = (!asked.is_empty() && asked.len() <= MAX_QUERY && asked.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._~%!$&'()*+,;=:@/?".contains(&b))).then(|| asked.to_string());
        // A path that starts with several slashes is one that starts with one: a `//host` that was put in a redirect would take the
        // visitor to another host.
        let decoded = decode_path(raw).map_err(Refusal::Bad)?;
        // With what a `#` begins: a browser never sends one, and an app gets it.
        target.split('?').next().unwrap_or(target).clone_into(&mut sent);
        format!("/{}", decoded.trim_start_matches('/'))
    } else {
        return Err(Refusal::Bad("the target is not a path that starts with /"));
    };
    let mut if_none_match = None;
    let mut host = None;
    let mut seen_host = false;
    let mut accept_encoding: Option<String> = None;
    let mut accept: Option<String> = None;
    let mut range = None;
    let mut if_range = false;
    let mut keep_alive = *version == "HTTP/1.1";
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
        } else if name.eq_ignore_ascii_case("host") {
            if seen_host {
                return Err(Refusal::Bad("more than one Host header"));
            }
            seen_host = true;
            host = host_of(value)?;
        } else if name.eq_ignore_ascii_case("accept-encoding") {
            let joined = match accept_encoding.take() {
                Some(before) => format!("{before}, {}", value.trim()),
                None => value.trim().to_string(),
            };
            accept_encoding = Some(joined.chars().take(MAX_ENCODING_CHARS).collect());
        } else if name.eq_ignore_ascii_case("accept") {
            let joined = match accept.take() {
                Some(before) => format!("{before}, {}", value.trim()),
                None => value.trim().to_string(),
            };
            accept = Some(joined.chars().take(MAX_ACCEPT_CHARS).collect());
        } else if name.eq_ignore_ascii_case("range") && range.is_none() {
            range = Some(value.trim().chars().take(MAX_RANGE_CHARS).collect());
        } else if name.eq_ignore_ascii_case("if-range") {
            if_range = true;
        } else if name.eq_ignore_ascii_case("connection") {
            if value.split(',').any(|word| word.trim().eq_ignore_ascii_case("close")) {
                keep_alive = false;
            }
        } else if name.eq_ignore_ascii_case("content-length") {
            if value.trim() != "0" {
                keep_alive = false;
            }
        } else if name.eq_ignore_ascii_case("transfer-encoding") {
            keep_alive = false;
        }
    }
    Ok(Request { method, path, sent, if_none_match, host, query, accept_encoding, accept, range, if_range, keep_alive })
}

/// The most characters of a `Cookie` header that are kept.
pub const MAX_COOKIE_CHARS: usize = 4096;
/// The most characters of a `User-Agent` that are kept.
pub const MAX_USER_AGENT_CHARS: usize = 512;

/// The value of the cookie `name` in the text of a `Cookie` header.
#[must_use]
pub fn cookie_value<'a>(header: &'a str, name: &str) -> Option<&'a str> {
    header.split(';').filter_map(|pair| pair.trim().split_once('=')).find(|(key, _)| *key == name).map(|(_, value)| value.trim())
}

/// The headers that a rollout ([`crate::rollout`]), the sign-in ([`crate::visitor`]) and a tab of a kept site ([`crate::webclient`]) look at. They
/// are read from the head of the request a second time, so [`Request`] stays what the rest of the program knows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Extras {
    pub cookie: Option<String>,
    pub user_agent: Option<String>,
    /// The sealed session of a visitor who has signed in. It is taken before the other cookies are cut to their cap.
    pub session: Option<String>,
    /// Whether a person asks for a page (`Accept` names HTML), and not a script or a picture.
    pub page: bool,
    /// The page the visitor came from ([`crate::numbers`] keeps its host at most).
    pub referrer: Option<String>,
    /// Whether a browser fetches the script of a service worker (`Service-Worker: script`).
    pub service_worker: bool,
    /// The version that the tab of a kept site shows (`Azl-Version`, [`crate::webclient`]).
    pub azl_version: Option<String>,
    /// The languages of the visitor, for a page of the proxy itself.
    pub accept_language: Option<String>,
}

/// The headers of a request that [`Extras`] names. A byte that is no text is read as the reader of the app reads it, so the two do not
/// disagree about the rest of the head.
#[must_use]
pub fn extras(head: &[u8]) -> Extras {
    let mut extras = Extras::default();
    let mut cookies: Option<String> = None;
    let text = String::from_utf8_lossy(head);
    for line in text.split('\n').skip(1).map(|line| line.strip_suffix('\r').unwrap_or(line)) {
        let Some((name, value)) = line.split_once(':') else { continue };
        if name.eq_ignore_ascii_case("cookie") {
            // A client may send the cookies in more than one header; they are one list.
            cookies = Some(match cookies.take() {
                Some(before) => format!("{before}; {}", value.trim()),
                None => value.trim().to_string(),
            });
        } else if name.eq_ignore_ascii_case("user-agent") && extras.user_agent.is_none() {
            extras.user_agent = Some(value.trim().chars().take(MAX_USER_AGENT_CHARS).collect());
        } else if name.eq_ignore_ascii_case("accept") {
            extras.page |= value.contains("text/html");
        } else if name.eq_ignore_ascii_case("referer") && extras.referrer.is_none() {
            extras.referrer = Some(value.trim().chars().take(MAX_USER_AGENT_CHARS).collect());
        } else if name.eq_ignore_ascii_case("accept-language") && extras.accept_language.is_none() {
            extras.accept_language = Some(value.trim().chars().take(MAX_ENCODING_CHARS).collect());
        } else if name.eq_ignore_ascii_case("service-worker") {
            extras.service_worker = true;
        } else if name.eq_ignore_ascii_case("azl-version") {
            extras.azl_version = crate::webclient::version_of(value);
        }
    }
    extras.session = cookies.as_deref().and_then(|cookies| cookie_value(cookies, crate::visitor::SESSION_COOKIE)).map(str::to_string);
    // The one of a preview comes first, or the cut would take it from a browser with many cookies, and he would be on the live site.
    let preview = cookies.as_deref().filter(|cookies| cookies.len() > MAX_COOKIE_CHARS).and_then(|cookies| cookie_value(cookies, PREVIEW_COOKIE));
    let first = preview.map_or_else(String::new, |token| format!("{PREVIEW_COOKIE}={token}; "));
    extras.cookie = cookies.map(|cookies| first.chars().chain(cookies.chars()).take(MAX_COOKIE_CHARS).collect());
    extras
}

/// Whether a request went through a balancer, a tunnel or another proxy: they add a header such as `X-Forwarded-For: 203.0.113.7` or `Via: 1.1 name`.
#[must_use]
pub fn is_passed_on(head: &[u8]) -> bool {
    static STARTS: [&[u8]; 5] = [b"x-forwarded-", b"forwarded:", b"via:", b"x-real-ip:", b"cf-connecting-ip:"];
    head.split(|byte| *byte == b'\n').skip(1).any(|line| STARTS.iter().any(|start| line.get(..start.len()).is_some_and(|name| name.eq_ignore_ascii_case(start))))
}

/// The longest query that is kept for a redirect.
pub const MAX_QUERY: usize = 2048;
/// The most characters of an `Accept-Encoding` header that are kept.
pub const MAX_ENCODING_CHARS: usize = 256;
/// The characters of an `Accept` header that are looked at.
const MAX_ACCEPT_CHARS: usize = 1024;
/// The most characters of a `Range` header that are kept.
pub const MAX_RANGE_CHARS: usize = 128;

/// What a `Host` header names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostSaid {
    /// A name, lower case, without the port.
    Name(String),
    Address(IpAddr),
}

/// Reads a whole `Host` header: `site.example:8080` is a name, `192.168.1.5` and `[::1]:80` are addresses. Anything else is `None`, such as
/// `site.example:@evil.example`. So are the unusual spellings of an IPv4 address: a browser opens 100.100.100.100 for `1684300900` and 100.0.0.1 for `0x64.1`.
#[must_use]
pub fn host_said(value: &str) -> Option<HostSaid> {
    if let Some(rest) = value.trim().strip_prefix('[') {
        let (address, after) = rest.split_once(']')?;
        let port = after.is_empty() || after.strip_prefix(':').is_some_and(|port| !port.is_empty() && port.bytes().all(|byte| byte.is_ascii_digit()));
        return address.parse::<Ipv6Addr>().ok().filter(|_| port).map(|address| HostSaid::Address(IpAddr::V6(address)));
    }
    let name = clean_host(value)?;
    if let Ok(address) = name.parse::<Ipv4Addr>() {
        return Some(HostSaid::Address(IpAddr::V4(address)));
    }
    let whole = name.strip_suffix('.').unwrap_or(&name);
    let last = whole.rsplit('.').next().unwrap_or("");
    let number = last.strip_prefix("0x").map_or_else(|| !last.is_empty() && last.bytes().all(|byte| byte.is_ascii_digit()), |hex| hex.bytes().all(|byte| byte.is_ascii_hexdigit()));
    (!number).then_some(HostSaid::Name(name))
}

/// The host of a `Host` header, or a refusal: a name (lower case, without the port), or an address in brackets (no site has
/// that name, so the request is answered as one without a host). A header that is neither is a mistake that two readers could
/// read two ways, so it is a 400.
fn host_of(value: &str) -> Result<Option<String>, Refusal> {
    if let Some(host) = clean_host(value) {
        return Ok(Some(host));
    }
    let trimmed = value.trim();
    let bracketed = trimmed.strip_prefix('[').and_then(|rest| rest.split_once(']')).is_some_and(|(address, after)| {
        !address.is_empty() && address.bytes().all(|byte| byte.is_ascii_hexdigit() || byte == b':' || byte == b'.') && (after.is_empty() || after.strip_prefix(':').is_some_and(|port| !port.is_empty() && port.bytes().all(|byte| byte.is_ascii_digit())))
    });
    if bracketed {
        return Ok(None);
    }
    Err(Refusal::Bad("the Host header is not a host name"))
}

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

/// Whether an `If-None-Match` header names `etag` (or is `*`). A weak tag matches its strong twin. A tag is written in double quotes
/// (`"abc"` or `W/"abc"`), as in RFC 9110: one without them, or with more, is not the tag.
#[must_use]
pub fn etag_matches(header: &str, etag: &str) -> bool {
    header.split(',').map(str::trim).any(|tag| {
        if tag == "*" {
            return true;
        }
        let quoted = tag.strip_prefix("W/").unwrap_or(tag);
        quoted.len() >= 2 && quoted.starts_with('"') && quoted.ends_with('"') && quoted[1..quoted.len() - 1] == *etag
    })
}

/// What is sent after the head.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Body {
    None,
    Bytes(Vec<u8>),
    /// Bytes of the live version that are kept in memory: `len` of them from `start`.
    Memory { bytes: Arc<[u8]>, start: usize, len: usize },
    /// `len` bytes from `start` of a file of the live version (or of its br or gzip copy), read from the disk.
    File { file: SiteFile, copy: Option<Encoding>, start: u64, len: u64 },
}

impl Body {
    /// How many bytes the body is.
    #[must_use]
    pub fn len(&self) -> u64 {
        match self {
            Body::None => 0,
            Body::Bytes(bytes) => bytes.len() as u64,
            Body::Memory { len, .. } => *len as u64,
            Body::File { len, .. } => *len,
        }
    }

    /// Whether the body holds no bytes.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// An answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(&'static str, String)>,
    /// The headers that the rules of the site add (`[[header]]`, the isolation of an app): their names are the site's.
    pub extra: Vec<(String, String)>,
    pub body: Body,
    /// Whether the body is sent (it is not for `HEAD`, though its length is in the head).
    pub send_body: bool,
}

impl Response {
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().map(|(key, value)| (*key, value)).chain(self.extra.iter().map(|(key, value)| (key.as_str(), value))).find(|(key, _)| key.eq_ignore_ascii_case(name)).map(|(_, value)| value.as_str())
    }
}

/// The words of a status line.
#[must_use]
pub fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        204 => "No Content",
        206 => "Partial Content",
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        304 => "Not Modified",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        416 => "Range Not Satisfiable",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        410 => "Gone",
        411 => "Length Required",
        413 => "Content Too Large",
        421 => "Misdirected Request",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        503 => "Service Unavailable",
        _ => "Status",
    }
}

fn base(status: u16, now: u64) -> Response {
    let headers = vec![("Date", http_date(now)), ("Server", "azproxy".to_string()), ("Connection", "close".to_string()), ("X-Content-Type-Options", "nosniff".to_string())];
    Response { status, headers, extra: Vec::new(), body: Body::None, send_body: true }
}

/// Says in the head of `response` whether the connection stays open after it (`Connection: keep-alive`) or closes.
pub fn set_connection(response: &mut Response, keep: bool) {
    let word = if keep { "keep-alive" } else { "close" };
    match response.headers.iter_mut().find(|(name, _)| *name == "Connection") {
        Some((_, value)) => word.clone_into(value),
        None => response.headers.push(("Connection", word.to_string())),
    }
}

/// A small HTML page that the proxy itself writes (no script, nothing of a site), not kept by a cache.
#[must_use]
pub fn html(status: u16, bytes: Vec<u8>, now: u64) -> Response {
    let mut response = base(status, now);
    response.headers.push(("Content-Type", "text/html; charset=utf-8".to_string()));
    response.headers.push(("Content-Length", bytes.len().to_string()));
    response.headers.push(("Cache-Control", "no-store".to_string()));
    response.headers.push(("Content-Security-Policy", "default-src 'none'; style-src 'unsafe-inline'".to_string()));
    response.body = Body::Bytes(bytes);
    response
}

/// Bytes for a program, not for a browser (the sealed answer to a peer of the network).
#[must_use]
pub fn bytes(status: u16, bytes: Vec<u8>, now: u64) -> Response {
    let mut response = base(status, now);
    response.headers.push(("Content-Type", "application/octet-stream".to_string()));
    response.headers.push(("Content-Length", bytes.len().to_string()));
    response.headers.push(("Cache-Control", "no-store".to_string()));
    response.body = Body::Bytes(bytes);
    response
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

/// The answer to a peer that asks for the signed proxy list of a network: 200 and the text, never cached (a newer list may come at any
/// moment).
#[must_use]
pub fn list_answer(text: &str, now: u64) -> Response {
    let mut response = base(200, now);
    let bytes = text.as_bytes().to_vec();
    response.headers.push(("Content-Type", "text/plain; charset=utf-8".to_string()));
    response.headers.push(("Content-Length", bytes.len().to_string()));
    response.headers.push(("Cache-Control", "no-store".to_string()));
    response.body = Body::Bytes(bytes);
    response
}

/// The seconds a browser is told to remember that this host speaks HTTPS only: 180 days. It is sent on every answer of
/// the HTTPS listener and on no other.
pub use crate::tls::HSTS_SECONDS;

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
/// a day longer than the grant lasts ([`PREVIEW_COOKIE_EXTRA`]). The answer is `no-store`.
#[must_use]
pub fn preview_redirect(request: &Request, token: &str, until: u64, secure: bool, now: u64) -> Response {
    let rest: Vec<&str> = request.query.as_deref().map_or_else(Vec::new, |query| query.split('&').filter(|part| !part.is_empty() && !part.starts_with("azp-preview=")).collect());
    let query = if rest.is_empty() { String::new() } else { format!("?{}", rest.join("&")) };
    let mut response = plain(302, "this browser sees the preview now", now);
    // The path starts with one slash (`parse` makes it so); a `//` here would be another host.
    response.headers.push(("Location", format!("/{}{query}", encode_path(request.path.trim_start_matches('/')))));
    response.headers.push(("Set-Cookie", format!("azp-preview={token}; Max-Age={}; Path=/; HttpOnly; SameSite=Lax{}", until.saturating_sub(now).saturating_add(PREVIEW_COOKIE_EXTRA), if secure { "; Secure" } else { "" })));
    response.send_body = request.method == Method::Get;
    response
}

/// The seconds that the cookie of a preview lives longer than its grant: a browser without it would be on the live site at the next click.
pub const PREVIEW_COOKIE_EXTRA: u64 = 86_400;
/// The cookie, and the parameter of a link, that hold the token of a preview.
pub const PREVIEW_COOKIE: &str = "azp-preview";

/// The answer for a preview link, or its cookie, that no open grant has: it is not loaded yet, or it is over, taken back or replaced. It is said
/// in place of the site, so nobody takes the live site for the preview: 404 for a page, and 409 for a request that `writes`, which nobody gets.
/// "Try again" asks for the same address, with the token in it: the page sets no cookie, and any other address would be the live site.
#[must_use]
pub fn preview_unavailable(writes: bool, now: u64) -> Response {
    let (not_sent, nicht_gesendet) = if writes { ("<p><b>What you sent was not saved.</b></p>", "<p><b>Was Sie abgeschickt haben, wurde nicht gespeichert.</b></p>") } else { ("", "") };
    let page = format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>Preview not available</title>\
         <style>body{{font-family:sans-serif;max-width:40em;margin:3em auto;padding:0 1em;line-height:1.5}}a{{margin-right:1.5em}}</style></head><body>\
         <h1>This preview is not available</h1><p>The link is not ready yet, or its time is over. This is not the site itself.</p>{not_sent}\
         <div lang=\"de\"><p>Diese Vorschau ist nicht verfügbar: Der Link ist noch nicht bereit oder abgelaufen. Dies ist nicht die Website selbst.</p>{nicht_gesendet}</div>\
         <p><a href=\"\">Try again / Erneut versuchen</a> <a href=\"/?azp-exit=1\">Go to the site / Zur Website</a></p></body></html>\n"
    );
    html(if writes { 409 } else { 404 }, page.into_bytes(), now)
}

/// Clears the preview cookie and sends the visitor to the live site.
#[must_use]
pub fn preview_exit(secure: bool, now: u64) -> Response {
    let mut response = plain(302, "leaving the preview", now);
    response.headers.push(("Location", "/".to_string()));
    response.headers.push(("Set-Cookie", format!("azp-preview=; Max-Age=0; Path=/; HttpOnly; SameSite=Lax{}", if secure { "; Secure" } else { "" })));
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
        } else if value.starts_with("no-cache") {
            Some(format!("private, {value}"))
        } else {
            None
        };
        if let Some(new) = replaced {
            *value = new;
        }
    }
    response.headers.push(("Vary", "Cookie".to_string()));
}

/// Makes an answer one that nobody keeps, whatever the rules of the site say.
pub fn never_stored(response: &mut Response) {
    let cached = |name: &str| ["cache-control", "expires", "surrogate-control"].iter().any(|known| name.eq_ignore_ascii_case(known)) || name.to_ascii_lowercase().ends_with("-cache-control");
    response.headers.retain(|(name, _)| !cached(name));
    response.extra.retain(|(name, _)| !cached(name));
    response.headers.push(("Cache-Control", "no-store".to_string()));
}

/// Makes an answer the one of a visitor who has signed in: `Cache-Control` says `private`, whatever the rules of the site say, and no shared
/// cache is given a time. What says `no-store` stays as it is.
pub fn make_personal(response: &mut Response) {
    let personal = |value: &str| -> String {
        if value.split(',').any(|word| word.trim().eq_ignore_ascii_case("no-store")) {
            return value.to_string();
        }
        let shared = |word: &&str| !["public", "private"].iter().any(|name| word.eq_ignore_ascii_case(name)) && !["s-maxage", "stale-while-revalidate", "stale-if-error"].iter().any(|name| word.to_ascii_lowercase().starts_with(name));
        let mut words = vec!["private"];
        words.extend(value.split(',').map(str::trim).filter(|word| !word.is_empty()).filter(shared));
        words.join(", ")
    };
    let mut there = false;
    let own = response.headers.iter_mut().map(|(name, value)| ((*name).to_string(), value));
    let added = response.extra.iter_mut().map(|(name, value)| (name.clone(), value));
    for (name, value) in own.chain(added) {
        if name.eq_ignore_ascii_case("cache-control") {
            *value = personal(value);
            there = true;
        }
    }
    // Headers with a time for one kind of cache only (CDN-Cache-Control, Surrogate-Control) would win over it there.
    response.extra.retain(|(name, _)| !name.to_ascii_lowercase().ends_with("cache-control") || name.eq_ignore_ascii_case("cache-control"));
    response.extra.retain(|(name, _)| !name.eq_ignore_ascii_case("surrogate-control") && !name.eq_ignore_ascii_case("expires"));
    if !there {
        response.headers.push(("Cache-Control", "private, no-cache".to_string()));
    }
    response.headers.push(("Vary", "Cookie".to_string()));
}

/// What a `Range` header asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Span {
    /// The whole file: no range, one that is not understood, or several (a client that sends several is answered with the whole file).
    Whole,
    /// These bytes, first and last included.
    Part(u64, u64),
    /// A range that starts after the end of the file.
    Outside,
}

/// Reads a `Range` header for a file of `size` bytes: one span of `bytes=A-B`, `bytes=A-` or `bytes=-N`.
#[must_use]
pub fn span_of(header: Option<&str>, size: u64) -> Span {
    let Some(spec) = header.and_then(|text| text.trim().strip_prefix("bytes=")) else { return Span::Whole };
    if spec.contains(',') {
        return Span::Whole;
    }
    let Some((first, last)) = spec.trim().split_once('-') else { return Span::Whole };
    let number = |text: &str| -> Option<u64> { (!text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())).then(|| text.parse().ok()).flatten() };
    match (number(first), number(last)) {
        (Some(from), Some(to)) if from <= to => {
            if from >= size {
                Span::Outside
            } else {
                Span::Part(from, to.min(size - 1))
            }
        }
        (Some(from), None) if last.is_empty() => {
            if from >= size {
                Span::Outside
            } else {
                Span::Part(from, size - 1)
            }
        }
        (None, Some(count)) if first.is_empty() && count > 0 => {
            if size == 0 {
                Span::Outside
            } else {
                Span::Part(size.saturating_sub(count), size - 1)
            }
        }
        _ => Span::Whole,
    }
}

/// The quality of the coding `name` in an `Accept-Encoding` header: its own `q`, else the one of `*`, else 0 (the browser did not ask for it).
#[must_use]
pub fn quality(header: &str, name: &str) -> f32 {
    let mut star = None;
    for item in header.split(',') {
        let (token, rest) = item.split_once(';').map_or((item, ""), |(token, rest)| (token, rest));
        let token = token.trim();
        let value = rest.split(';').find_map(|part| part.trim().strip_prefix("q=").or_else(|| part.trim().strip_prefix("Q="))).and_then(|text| text.trim().parse::<f32>().ok()).unwrap_or(1.0);
        if token.eq_ignore_ascii_case(name) {
            return value;
        }
        if token == "*" {
            star = Some(value);
        }
    }
    star.unwrap_or(0.0)
}

/// The copy of a file that the browser asks for, if it asks for one that the version holds: the one it likes better by the
/// `q` of its header, br when both are liked the same. `None` is the file as it is.
#[must_use]
pub fn copy_for(header: Option<&str>, file: &SiteFile) -> Option<Encoding> {
    let header = header?;
    let br = if file.br.is_some() { quality(header, "br") } else { 0.0 };
    let gzip = if file.gzip.is_some() { quality(header, "gzip") } else { 0.0 };
    if br > 0.0 && br >= gzip {
        Some(Encoding::Br)
    } else if gzip > 0.0 {
        Some(Encoding::Gzip)
    } else {
        None
    }
}

/// The answer with a file of the version: the status of the route, the copy and the span that were asked for, the tag, the
/// `Cache-Control` and the other headers of the rules of the site. A picture goes out in the smallest form that the browser names in `Accept`,
/// at the address and with the headers of the picture and under a tag of its own.
fn file_answer(site: &Site, request: &Request, file: &SiteFile, status: u16, now: u64) -> Response {
    let dress = site.dress(file, &request.path);
    let has_forms = site.has_forms(file);
    let file = site.form_for(file, request.accept.as_deref()).unwrap_or(file);
    let complete = status == 200;
    let span = if complete && !request.if_range { span_of(request.range.as_deref(), file.size) } else { Span::Whole };
    let copy = if span == Span::Whole { copy_for(request.accept_encoding.as_deref(), file) } else { None };
    let (tag, size) = match copy {
        Some(Encoding::Br) => (format!("{}-br", file.etag), file.br.unwrap_or(file.size)),
        Some(Encoding::Gzip) => (format!("{}-gzip", file.etag), file.gzip.unwrap_or(file.size)),
        None => (file.etag.clone(), file.size),
    };
    let varies = match (has_forms, file.br.is_some() || file.gzip.is_some()) {
        (true, true) => Some("Accept, Accept-Encoding"),
        (true, false) => Some("Accept"),
        (false, true) => Some("Accept-Encoding"),
        (false, false) => None,
    };
    let mut response = base(status, now);
    let stamp = |response: &mut Response| {
        if complete {
            response.headers.push(("ETag", format!("\"{tag}\"")));
        }
        response.headers.push(("Cache-Control", if complete { dress.cache_control.clone() } else { crate::edge::REVALIDATE.to_string() }));
        if let Some(varies) = varies {
            response.headers.push(("Vary", varies.to_string()));
        }
        response.extra.extend(dress.extra.iter().cloned());
    };
    if complete && request.if_none_match.as_deref().is_some_and(|header| etag_matches(header, &tag)) {
        response.status = 304;
        stamp(&mut response);
        return response;
    }
    if span == Span::Outside {
        let mut response = plain(416, "the range starts after the end of the file", now);
        response.headers.push(("Content-Range", format!("bytes */{}", file.size)));
        return response;
    }
    let (start, len) = match span {
        Span::Part(first, last) => {
            response.status = 206;
            response.headers.push(("Content-Range", format!("bytes {first}-{last}/{}", file.size)));
            (first, last - first + 1)
        }
        _ => (0, size),
    };
    if complete {
        response.headers.push(("Accept-Ranges", "bytes".to_string()));
    }
    response.headers.push(("Content-Type", file.content_type.clone()));
    response.headers.push(("Content-Length", len.to_string()));
    if let Some(copy) = copy {
        response.headers.push(("Content-Encoding", copy.word().to_string()));
    }
    stamp(&mut response);
    let pinned = site.pinned(file);
    let kept = match copy {
        Some(Encoding::Br) => pinned.br.as_ref(),
        Some(Encoding::Gzip) => pinned.gzip.as_ref(),
        None => pinned.identity.as_ref(),
    };
    response.body = match kept {
        Some(bytes) => Body::Memory { bytes: Arc::clone(bytes), start: usize::try_from(start).unwrap_or(0), len: usize::try_from(len).unwrap_or(0) },
        None => Body::File { file: file.clone(), copy, start, len },
    };
    response
}

fn moved(site: &Site, to: String, status: u16, now: u64) -> Response {
    let mut response = plain(status, "this address has moved", now);
    response.headers.push(("Location", to));
    response.extra.extend(site.always().iter().cloned());
    response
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
    let mut response = match site.route(&request.path, request.query.as_deref()) {
        Route::File { file, status } if site.gives(&request.path, file) => file_answer(site, request, file, status, now),
        Route::Redirect { to, status } => moved(site, to, status, now),
        Route::Folder(to) => moved(site, to, 301, now),
        Route::Denied(page) => match page.filter(|file| !azrun::words::runs_as_code(&file.path)) {
            Some(file) => {
                let mut response = file_answer(site, request, file, 404, now);
                response.status = 403;
                response
            }
            None => {
                let mut response = plain(403, "forbidden", now);
                response.extra.extend(site.always().iter().cloned());
                response
            }
        },
        // The file may be there soon, or in another version: nobody keeps the answer.
        Route::MissingFile(Some(page)) if site.gives(&request.path, page) => {
            let mut response = file_answer(site, request, page, 404, now);
            never_stored(&mut response);
            response
        }
        // A file of an app that came here is a request that did not go to the app (no host, a head that its reader refuses).
        Route::File { .. } | Route::MissingFile(_) | Route::Missing => {
            let mut response = plain(404, "not found", now);
            response.extra.extend(site.always().iter().cloned());
            response
        }
    };
    response.send_body = request.method == Method::Get && response.status != 304;
    response
}

/// The most bytes of a body kept in memory that go out in the same write as the head (one packet, one TLS record for a small
/// file); a larger body is written after the head.
pub const JOINED_BODY_BYTES: usize = 16 * 1024;

/// Writes the head of `response`, then its body when it has one to send. A body that is kept in memory is written as it is (a small
/// one in the same write as the head); one that is on the disk is read from `site` and copied.
///
/// # Errors
///
/// The error of the writer, or of opening the file; [`io::ErrorKind::UnexpectedEof`] for a file that is shorter than its length (the
/// response is cut off there, and the connection must close).
pub fn write_response(out: &mut dyn Write, response: &Response, site: Option<&Site>) -> io::Result<()> {
    use std::fmt::Write as _;
    let mut head = String::with_capacity(512);
    let _ = write!(head, "HTTP/1.1 {} {}\r\n", response.status, reason(response.status));
    for (name, value) in &response.headers {
        let _ = write!(head, "{name}: {value}\r\n");
    }
    for (name, value) in &response.extra {
        let _ = write!(head, "{name}: {value}\r\n");
    }
    head.push_str("\r\n");
    let small: Option<&[u8]> = match &response.body {
        _ if !response.send_body => None,
        Body::Bytes(bytes) => Some(bytes),
        Body::Memory { bytes, start, len } => Some(bytes.get(*start..start.saturating_add(*len)).unwrap_or(&[])),
        _ => None,
    };
    if let Some(body) = small.filter(|body| body.len() <= JOINED_BODY_BYTES) {
        let mut joined = head.into_bytes();
        joined.extend_from_slice(body);
        out.write_all(&joined)?;
        return out.flush();
    }
    out.write_all(head.as_bytes())?;
    if response.send_body {
        match (&response.body, site) {
            (Body::Bytes(bytes), _) => out.write_all(bytes)?,
            (Body::Memory { bytes, start, len }, _) => out.write_all(bytes.get(*start..start.saturating_add(*len)).unwrap_or(&[]))?,
            (Body::File { file, copy, start, len }, Some(site)) => {
                let mut source = match copy {
                    Some(copy) => site.open_copy(file, *copy)?,
                    None => site.open(file)?,
                };
                if *start > 0 {
                    source.seek(SeekFrom::Start(*start))?;
                }
                if io::copy(&mut io::Read::take(&mut source, *len), out)? < *len {
                    return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "the file is shorter than its length"));
                }
            }
            _ => {}
        }
    }
    out.flush()
}

#[cfg(test)]
#[path = "http_test.rs"]
mod tests;
