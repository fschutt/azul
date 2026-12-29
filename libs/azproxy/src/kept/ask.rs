//! What a request asks of the memory: read from the bytes of its head, without a copy of any of them.
//!
//! [`Ask::read`] takes a strict part of what a browser sends and nothing else: a `GET` or a `HEAD` of HTTP/1.1 with a plain target, one
//! `Host`, no body, no login, no range. Everything else is `None` and goes the way that every request went before there was a memory, so a
//! head that two readers could read in two ways is never answered from here. What [`Ask::read`] takes, `http::parse` and the reader of the
//! runner take as well, and in the same way (`ask_test.rs` compares them).

use std::sync::atomic::{AtomicU16, Ordering};

/// The most headers of a head.
const MOST_HEADERS: usize = 100;
/// The most parts of a query that make a page of their own.
pub const MOST_PAIRS: usize = 16;

/// The way a visitor came in: an app writes it into the links of its pages, so it makes a page of its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Door {
    pub secure: bool,
    /// The port in the `Host`; 0 for the usual one of the scheme, which browsers leave out.
    pub port: u16,
}

/// The ports that the listeners of the proxy have: 0 until one is bound.
#[derive(Debug, Default)]
pub struct Ports {
    plain: AtomicU16,
    secure: AtomicU16,
}

impl Ports {
    fn of(&self, secure: bool) -> &AtomicU16 {
        if secure {
            &self.secure
        } else {
            &self.plain
        }
    }

    pub fn set(&self, secure: bool, port: u16) {
        self.of(secure).store(port, Ordering::Relaxed);
    }

    /// The door of a request whose `Host` has this port (0 for none); `None` for a port that nobody listens on. Whoever writes ports of
    /// his own into the `Host` gets no pages of their own for them.
    #[must_use]
    pub fn door(&self, secure: bool, port: u16) -> Option<Door> {
        let usual = if secure { 443 } else { 80 };
        if port == 0 || port == usual {
            return Some(Door { secure, port: 0 });
        }
        (port == self.of(secure).load(Ordering::Relaxed)).then_some(Door { secure, port })
    }
}

/// The languages of a visitor, the best one first, as small text (`de-de,de,en`) that ends in zeros. The last ones are left out when there
/// are more than fit.
pub type Languages = [u8; 24];

/// What a page may differ by besides its address.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Class {
    pub door: Door,
    /// Set only for pages that say that they differ for a phone.
    pub phone: bool,
    /// The languages, only for pages that say that they differ by them; else zeros.
    pub language: Languages,
}

/// The form of a body that a browser takes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Wants {
    #[default]
    Plain,
    Gzip,
    Br,
    /// Both, and br at least as well.
    BrOrGzip,
    /// Both, and gzip better.
    GzipOrBr,
}

/// A request that the memory may answer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ask<'a> {
    /// `HEAD`: the head of the answer without its body.
    pub head_only: bool,
    /// The path as it was sent, percent-encoded.
    pub path: &'a str,
    /// The query as it was sent; empty for none.
    pub query: &'a str,
    /// The `Host` without its port, as it was sent.
    pub host: &'a str,
    pub port: u16,
    pub if_none_match: &'a str,
    /// Which kinds of pictures the browser names.
    pub accept: &'a str,
    pub accept_encoding: &'a str,
    pub accept_language: &'a str,
    pub user_agent: &'a str,
    pub cookie: &'a str,
    /// The page the visitor came from: the numbers of the site keep its host at most, no answer differs by it.
    pub referrer: &'a str,
    /// Whether a browser fetches the script of a service worker.
    pub service_worker: bool,
    /// Whether the client keeps the connection for the next request.
    pub keep_alive: bool,
}

fn plain_target(target: &str) -> bool {
    target.starts_with('/') && !target.starts_with("//") && target.bytes().all(|byte| byte.is_ascii_graphic() && byte != b'#' && byte != b'\\')
}

fn token(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

/// `HOST` or `HOST:PORT`, with the letters of a host name.
fn host_and_port(value: &str) -> Option<(&str, u16)> {
    let (host, port) = match value.split_once(':') {
        Some((host, port)) => {
            let digits = !port.is_empty() && port.len() <= 5 && port.bytes().all(|byte| byte.is_ascii_digit());
            (host, digits.then(|| port.parse::<u16>().ok()).flatten().filter(|port| *port > 0)?)
        }
        None => (value, 0),
    };
    let plain = !host.is_empty() && host.len() <= 253 && host.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_'));
    plain.then_some((host, port))
}

impl<'a> Ask<'a> {
    /// Reads the head of a request, without the empty line that ends it. `None` for a request that the memory does not answer.
    #[must_use]
    pub fn read(head: &'a [u8]) -> Option<Ask<'a>> {
        if !head.is_ascii() {
            return None;
        }
        let text = std::str::from_utf8(head).ok()?;
        let mut lines = text.split("\r\n");
        let (method, rest) = lines.next()?.split_once(' ')?;
        let target = rest.strip_suffix(" HTTP/1.1")?;
        let mut ask = Ask { keep_alive: true, ..Ask::default() };
        match method {
            "GET" => {}
            "HEAD" => ask.head_only = true,
            _ => return None,
        }
        if !plain_target(target) {
            return None;
        }
        (ask.path, ask.query) = target.split_once('?').unwrap_or((target, ""));
        let mut seen_host = false;
        for (count, line) in lines.enumerate() {
            let (name, value) = line.split_once(':')?;
            if count >= MOST_HEADERS || !token(name) || value.bytes().any(|byte| byte < b' ' && byte != b'\t' || byte == 0x7f) {
                return None;
            }
            let value = value.trim_matches([' ', '\t']);
            // One of each: a second one is read by nobody here.
            let once = |slot: &mut &'a str| {
                let first = slot.is_empty();
                *slot = value;
                first
            };
            // The names that matter, by their length, so that most headers cost one comparison of a number.
            let taken = match name.len() {
                4 if name.eq_ignore_ascii_case("host") => {
                    let first = !seen_host;
                    seen_host = true;
                    (ask.host, ask.port) = host_and_port(value)?;
                    first
                }
                5 => !name.eq_ignore_ascii_case("range"),
                6 if name.eq_ignore_ascii_case("cookie") => once(&mut ask.cookie),
                6 if name.eq_ignore_ascii_case("accept") => once(&mut ask.accept),
                6 => !name.eq_ignore_ascii_case("expect"),
                7 if name.eq_ignore_ascii_case("referer") => {
                    ask.referrer = value;
                    true
                }
                7 => !name.eq_ignore_ascii_case("upgrade"),
                8 => !name.eq_ignore_ascii_case("if-range") && !name.eq_ignore_ascii_case("if-match"),
                10 if name.eq_ignore_ascii_case("user-agent") => once(&mut ask.user_agent),
                10 if name.eq_ignore_ascii_case("connection") => {
                    if value.eq_ignore_ascii_case("close") {
                        ask.keep_alive = false;
                        true
                    } else {
                        value.eq_ignore_ascii_case("keep-alive")
                    }
                }
                // A tab that asks for a file of its own version ([`crate::webclient`]).
                11 => !name.eq_ignore_ascii_case("azl-version"),
                13 if name.eq_ignore_ascii_case("if-none-match") => once(&mut ask.if_none_match),
                13 => !name.eq_ignore_ascii_case("authorization"),
                14 if name.eq_ignore_ascii_case("service-worker") => {
                    ask.service_worker = true;
                    true
                }
                14 => !name.eq_ignore_ascii_case("content-length"),
                15 if name.eq_ignore_ascii_case("accept-encoding") => once(&mut ask.accept_encoding),
                15 if name.eq_ignore_ascii_case("accept-language") => once(&mut ask.accept_language),
                17 => !name.eq_ignore_ascii_case("transfer-encoding"),
                19 => !name.eq_ignore_ascii_case("if-unmodified-since"),
                _ => true,
            };
            if !taken {
                return None;
            }
        }
        seen_host.then_some(ask)
    }

    /// Whether every cookie of the request is a harmless one ([`super::rules::is_harmless`]; `allowed`: what the site says): any other one may
    /// be a login. The ones of the sign-in of the proxy are between the visitor and the proxy: no app gets them, so no page differs by them, and
    /// what needs a sign-in is never in memory.
    #[must_use]
    pub fn only_cookies(&self, allowed: &[String]) -> bool {
        self.other_cookie(allowed).is_none()
    }

    /// The name of the first cookie that is none of these.
    #[must_use]
    pub fn other_cookie(&self, allowed: &[String]) -> Option<&str> {
        let names = self.cookie.split(';').map(|part| part.split_once('=').map_or(part, |(name, _)| name).trim());
        names.into_iter().find(|name| !(name.is_empty() || name.starts_with(crate::visitor::COOKIE_PREFIX) || super::rules::is_harmless(name, allowed)))
    }

    /// The languages that the visitor likes; zeros for none.
    #[must_use]
    pub fn language(&self) -> Languages {
        languages_of(self.accept_language)
    }

    /// Whether the visitor holds a phone, by the word that every phone browser has in its name.
    #[must_use]
    pub fn on_a_phone(&self) -> bool {
        self.user_agent.contains("Mobi")
    }

    /// The forms of a body that the browser takes.
    #[must_use]
    pub fn wants(&self) -> Wants {
        wants_of(self.accept_encoding)
    }
}

/// The languages of an `Accept-Language` in the order of their `q`, each once and without it: two browsers that say the same get the same page.
#[must_use]
pub fn languages_of(header: &str) -> Languages {
    let mut found = [("", 0.0f32); 8];
    let mut count = 0;
    for item in header.split(',') {
        let (tag, rest) = item.split_once(';').unwrap_or((item, ""));
        let tag = tag.trim();
        let quality = rest.trim().strip_prefix("q=").map_or(1.0, |text| text.trim().parse::<f32>().unwrap_or(0.0));
        let fine = !tag.is_empty() && tag.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-') && quality > 0.0;
        if fine && count < found.len() && !found[..count].iter().any(|(have, _)| have.eq_ignore_ascii_case(tag)) {
            found[count] = (tag, quality);
            count += 1;
        }
    }
    // The order of the header decides among the ones that are liked the same.
    found[..count].sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut out = [0u8; 24];
    let mut at = 0;
    for (tag, _) in &found[..count] {
        let start = at + usize::from(at > 0);
        let Some(room) = out.get_mut(start..start + tag.len()) else { break };
        room.iter_mut().zip(tag.bytes()).for_each(|(slot, byte)| *slot = byte.to_ascii_lowercase());
        if at > 0 {
            out[at] = b',';
        }
        at = start + tag.len();
    }
    out
}

/// The text of [`Languages`].
#[must_use]
pub fn languages_text(languages: &Languages) -> &str {
    let end = languages.iter().position(|byte| *byte == 0).unwrap_or(languages.len());
    std::str::from_utf8(&languages[..end]).unwrap_or("")
}

/// The forms that an `Accept-Encoding` asks for, by the `q` of each name; `*` stands for a name that is not in it.
#[must_use]
pub fn wants_of(header: &str) -> Wants {
    let (mut br, mut gzip, mut star) = (None, None, None);
    for item in header.split(',') {
        let (name, rest) = item.split_once(';').unwrap_or((item, ""));
        let name = name.trim();
        let quality = if rest.is_empty() { 1.0 } else { rest.split(';').find_map(|part| part.trim().strip_prefix(['q', 'Q'])?.strip_prefix('=')).and_then(|text| text.trim().parse::<f32>().ok()).unwrap_or(1.0) };
        let slot = if name.eq_ignore_ascii_case("br") {
            &mut br
        } else if name.eq_ignore_ascii_case("gzip") {
            &mut gzip
        } else if name == "*" {
            &mut star
        } else {
            continue;
        };
        slot.get_or_insert(quality);
    }
    let (br, gzip) = (br.or(star).unwrap_or(0.0), gzip.or(star).unwrap_or(0.0));
    match (br > 0.0, gzip > 0.0) {
        (true, true) if br >= gzip => Wants::BrOrGzip,
        (true, true) => Wants::GzipOrBr,
        (true, false) => Wants::Br,
        (false, true) => Wants::Gzip,
        (false, false) => Wants::Plain,
    }
}

/// Writes the address of a page into `out`: the path, and `?` with the parts of the query in the order of their letters, without the names of
/// `ignored`. `false` for a query with more parts than anybody writes.
#[must_use]
pub fn address(ignored: &[String], path: &str, query: &str, out: &mut String) -> bool {
    out.clear();
    out.push_str(path);
    if query.is_empty() {
        return true;
    }
    let mut pairs = [""; MOST_PAIRS];
    let mut count = 0;
    for pair in query.split('&').filter(|pair| !pair.is_empty()) {
        if ignored.iter().any(|pattern| azlin_sdt::sitemeta_run::glob_matches(pattern, name_of(pair))) {
            continue;
        }
        let Some(slot) = pairs.get_mut(count) else { return false };
        *slot = pair;
        count += 1;
    }
    let pairs = &mut pairs[..count];
    pairs.sort_unstable();
    for (at, pair) in pairs.iter().enumerate() {
        out.push(if at == 0 { '?' } else { '&' });
        out.push_str(pair);
    }
    true
}

/// The name of a part of a query.
#[must_use]
pub fn name_of(pair: &str) -> &str {
    pair.split_once('=').map_or(pair, |(name, _)| name)
}

#[cfg(test)]
#[path = "ask_test.rs"]
mod tests;
