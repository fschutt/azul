//! Whose answers of the database the app gets for a request, on the server that runs it.
//!
//! A person who is signed in may have to see at once what somebody wrote past every server, so nothing that is kept is for him: his questions are asked
//! ahead ([`crate::answers::ahead`]). A visitor with a cart, a language or an answer to the question about cookies gets a page of his own, and what the
//! page asks of the products and the settings is the same as for everybody: he gets the kept answers ([`crate::answers`]), and none of his is kept.
//!
//! No name of an app is needed for that. Every cookie that nobody knows may be the one of a sign-in, so who has one is a person, and never gets a kept
//! answer. A site names its own cookies in `run.cookies` of its `azproxy.json` ([`Said`]).

use std::{
    io::{self, Write},
    net::IpAddr,
};

use azlin_sdt::{sitemeta::SiteMeta, sitemeta_run::Cookies};
use azrun::{
    bridge::RENDERER,
    http::{percent_decode, Request},
};

use super::{hub::Hub, pass::status_of};
use crate::answers::{
    ahead::{Ahead, Guest, Names, Page, Running, Who},
    key_of, Key,
};
use crate::{
    backstage::backstage_of,
    kept::rules::{has_name, is_harmless},
    visitor::COOKIE_PREFIX,
};

/// The cookies of this program: they say which version somebody gets, or that he wrote something, and not who he is.
static OURS: &str = "azp-";
/// Headers that say who somebody is.
static SIGNS: [&str; 2] = ["authorization", "proxy-authorization"];
/// The ends of the names of headers that a signed-in page sends with what it asks for.
static ENDS_OF_SIGNS: [&str; 3] = ["-nonce", "-token", "-key"];
/// Parts of the names in a query that may say who somebody is, words of such names, and the ends of one. They count where a site does not name the cookies
/// of its sign-in: there nobody said how a person is known.
static SIGNS_OF_A_QUERY: [&str; 12] = ["auth", "credential", "hmac", "invit", "jwt", "login", "nonce", "pass", "secret", "sess", "ticket", "token"];
static WORDS_OF_A_QUERY: [&str; 13] = ["code", "email", "hash", "mail", "member", "otp", "pin", "sig", "sign", "signature", "state", "uid", "user"];
static ENDS_OF_A_QUERY: [&str; 3] = ["key", "sid", "zenid"];
/// The headers that browsers and the networks before a server send with every request. At such a site another one may say who somebody is.
static HEADERS: [&str; 63] = [
    "accept*", "access-control-request-*", "alt-used", "cache-control", "cdn-loop", "cf-connecting*", "cf-ip*", "cf-ray", "cf-visitor", "cf-worker", "client-ip", "connection", "content-*", "cookie", "date", "device-memory",
    "dnt", "downlink", "dpr", "early-data", "ect", "expect", "fastly-client-ip", "forwarded", "from", "host", "if-*", "keep-alive", "origin", "pragma", "priority", "purpose", "range", "referer", "rtt", "save-data",
    "sec-ch-*", "sec-fetch-*", "sec-gpc", "sec-purpose", "te", "traceparent", "tracestate", "trailer", "transfer-encoding", "true-client-ip", "upgrade", "upgrade-insecure-requests", "user-agent", "via",
    "viewport-width", "width", "x-amzn-trace-id", "x-forwarded-for", "x-forwarded-host", "x-forwarded-port", "x-forwarded-proto", "x-forwarded-scheme", "x-forwarded-server", "x-forwarded-ssl", "x-real-ip", "x-request-id", "x-requested-with",
];
/// The cookies of the services that ask about cookies: they may make another page and say nothing of who somebody is.
static CONSENTS: [&str; 5] = ["hu-consent", "cookieyes-consent", "CookieConsent", "OptanonConsent", "OptanonAlertBoxClosed"];
/// Names of a query that are another one each time.
static EACH_TIME: [&str; 3] = ["_", "*nonce", "*token"];

/// What a site says of its cookies.
#[derive(Default)]
struct Said {
    /// The ones that change no page.
    harmless: Vec<String>,
    cookies: Cookies,
}

impl Said {
    fn of(meta: Option<&SiteMeta>) -> Said {
        let harmless = meta.and_then(|meta| meta.app_cache.as_ref()).map(|cache| cache.allow_cookies.clone()).unwrap_or_default();
        let cookies = meta.and_then(|meta| meta.run.as_ref()).map(|run| run.cookies.clone()).unwrap_or_default();
        Said { harmless, cookies }
    }

    /// Whether the site says that a cookie is the one of a sign-in.
    fn is_of_a_person(&self, name: &str) -> bool {
        has_name(self.cookies.person.iter().map(String::as_str), name)
    }

    /// Whether a cookie may be the one of a sign-in.
    fn may_say_who(&self, name: &str) -> bool {
        self.is_of_a_person(name) || !(is_harmless(name, &self.harmless) || has_name(CONSENTS.into_iter().chain(self.cookies.visitor.iter().map(String::as_str)), name))
    }
}

/// The cookies of a request, with the empty ones.
fn cookies(request: &Request) -> impl Iterator<Item = (&str, &str)> {
    let all = request.headers.iter().filter(|(name, _)| name.eq_ignore_ascii_case("cookie")).flat_map(|(_, value)| value.split(';'));
    all.map(|pair| pair.split_once('=').unwrap_or((pair, ""))).map(|(name, value)| (name.trim(), value.trim())).filter(|(name, _)| !name.is_empty())
}

/// What a request says of who sends it. What it holds is checked by the app; here it only tells one person from another.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Jar {
    /// The cookies in order, so a browser that sends them in another one is the same person.
    cookies: Vec<(String, String)>,
    signs: Vec<(String, String)>,
}

impl Jar {
    /// `None` for a request that says nothing of anybody. Where the site names the cookies of its sign-in, these alone count: others may change all the
    /// time. Where it does not, everything counts that may be one.
    fn of(request: &Request, said: &Said) -> Option<Jar> {
        let is_own = |name: &str| name.starts_with(OURS) || name.starts_with(COOKIE_PREFIX);
        let counts = |name: &str| if said.cookies.person.is_empty() { said.may_say_who(name) } else { said.is_of_a_person(name) };
        let mut own: Vec<(String, String)> = cookies(request).filter(|(name, value)| !value.is_empty() && !is_own(name) && counts(name)).map(|(name, value)| (name.to_string(), value.to_string())).collect();
        own.sort();
        own.dedup();
        let signs: Vec<(String, String)> = request.headers.iter().map(|(name, value)| (name.to_ascii_lowercase(), value.clone())).filter(|(name, _)| SIGNS.contains(&name.as_str())).collect();
        (!own.is_empty() || !signs.is_empty()).then_some(Jar { cookies: own, signs })
    }

    fn name(&self) -> Key {
        let between = (String::new(), String::new());
        key_of(self.cookies.iter().chain([&between]).chain(&self.signs).flat_map(|(name, value)| [name.as_bytes(), value.as_bytes()]))
    }

    /// What the head of the answer does to it. Only the cookies that he came with count: with another one he is somebody else, for he may have signed in.
    fn after(&self, head: &[u8]) -> Names {
        let end = head.windows(4).position(|four| four == b"\r\n\r\n").unwrap_or(head.len());
        let text = String::from_utf8_lossy(&head[..end]);
        let mut now = self.clone();
        for (name, line) in text.split("\r\n").skip(1).filter_map(|line| line.split_once(':')).filter(|(name, _)| name.eq_ignore_ascii_case("set-cookie")).filter_map(|(_, line)| line.split_once('=')) {
            let name = name.trim();
            if !self.cookies.iter().any(|(own, _)| own == name) {
                continue;
            }
            let mut parts = line.split(';').map(str::trim);
            let value = parts.next().unwrap_or("");
            // The last line for a name counts, as in a browser.
            now.cookies.retain(|(own, _)| own != name);
            if !value.is_empty() && !parts.any(is_over) {
                now.cookies.push((name.to_string(), value.to_string()));
            }
        }
        now.cookies.sort();
        if self.cookies.iter().any(|(own, _)| !now.cookies.iter().any(|(name, _)| name == own)) {
            return Names::Ended;
        }
        if now == *self { Names::Same } else { Names::Also(now.name()) }
    }
}

/// Whether a part of a `Set-Cookie` line takes the cookie away.
fn is_over(part: &str) -> bool {
    let Some((name, value)) = part.split_once('=') else { return false };
    match name.trim().to_ascii_lowercase().as_str() {
        "max-age" => value.trim().parse::<i64>().is_ok_and(|seconds| seconds <= 0),
        // Whoever takes one away names the first day that there is.
        "expires" => value.contains("1970"),
        _ => false,
    }
}

/// Whose answers the app gets.
#[must_use]
pub enum Whose {
    /// The ones that are asked for this request alone, ahead of the app.
    Person(Running, Jar),
    /// The ones that are kept for everybody.
    Guest(Running),
    /// Each question is asked when the app asks it.
    Each,
}

impl Whose {
    /// The name of the request at the door of the relay, when it has one.
    #[must_use]
    pub fn name(&self) -> Option<&str> {
        match self {
            Whose::Person(running, _) | Whose::Guest(running) => Some(running.id()),
            Whose::Each => None,
        }
    }

    /// The head of the answer of the app, before the visitor has it.
    fn answered(&self, head: &[u8]) {
        match self {
            Whose::Person(running, jar) => {
                let page = if status_of(head).is_some_and(|status| status < 400) { Page::Made } else { Page::NotMade };
                running.answered(page, jar.after(head));
            }
            Whose::Guest(_) | Whose::Each => {}
        }
    }
}

/// The way of an answer to the visitor, whose head says how the person is known from now on.
pub struct Heard<'a> {
    inner: &'a mut dyn Write,
    /// Whom the head is for, until it came.
    whose: Option<&'a Whose>,
}

impl<'a> Heard<'a> {
    pub fn new(inner: &'a mut dyn Write, whose: Option<&'a Whose>) -> Heard<'a> {
        Heard { inner, whose }
    }
}

impl Write for Heard<'_> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        // The head comes in one piece; a `100 Continue` may come before it.
        if !buffer.is_empty() && !buffer.starts_with(b"HTTP/1.1 1") {
            if let Some(whose) = self.whose.take() {
                whose.answered(buffer);
            }
        }
        self.inner.write_all(buffer)?;
        Ok(buffer.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// Whether a value of a query, as it was sent, is the path of a page: an app without plain addresses has all its paths there. One that cannot be read
/// may be anything.
fn is_path(value: &str) -> bool {
    percent_decode(value).is_none_or(|value| value.starts_with('/'))
}

/// Whether the name of a value in a query may say who somebody is. It is a guess, and a mistake costs a kept answer.
fn may_be_a_sign(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    SIGNS_OF_A_QUERY.iter().any(|part| name.contains(part)) || name.split(|c: char| !c.is_ascii_alphanumeric()).any(|word| WORDS_OF_A_QUERY.contains(&word) || ENDS_OF_A_QUERY.iter().any(|end| word.ends_with(end)))
}

/// Whether something in a request may say who asks, apart from its cookies, at a site that does not say how a person is known: a session in the address
/// (`?sid=1`), a page behind the site (`?mode=login`), or a header that no browser sends by itself.
fn may_say_who_asks(request: &Request, query: &str) -> bool {
    let is_sign = |pair: &str| percent_decode(name_of(pair)).is_none_or(|name| may_be_a_sign(&name)) || percent_decode(value_of(pair)).is_none_or(|value| backstage_of(&value).is_some());
    query.split('&').any(is_sign) || request.headers.iter().any(|(name, _)| !has_name(HEADERS.into_iter(), &name.to_ascii_lowercase()))
}

fn name_of(pair: &str) -> &str {
    pair.split('=').next().unwrap_or("")
}

fn value_of(pair: &str) -> &str {
    pair.split_once('=').map_or("", |(_, value)| value)
}

/// Whether a request only looks at something, and nothing in it says who asks.
fn is_of_a_visitor(request: &Request, said: &Said) -> bool {
    if !matches!(request.method.as_str(), "GET" | "HEAD") {
        return false;
    }
    let (path, query) = request.target.split_once('?').unwrap_or((&request.target, ""));
    // Behind a path in the query (`?route=/x`, `?/x`) is the interface of an app for programs, or a page that nobody looked at here.
    if percent_decode(path).is_none_or(|path| backstage_of(&path).is_some()) || query.split('&').any(|pair| is_path(name_of(pair)) || is_path(value_of(pair))) {
        return false;
    }
    if said.cookies.person.is_empty() && may_say_who_asks(request, query) {
        return false;
    }
    let is_sign = |name: &str| {
        let name = name.to_ascii_lowercase();
        SIGNS.contains(&name.as_str()) || ENDS_OF_SIGNS.iter().any(|end| name.ends_with(end))
    };
    !cookies(request).any(|(name, _)| said.may_say_who(name)) && !request.headers.iter().any(|(name, _)| is_sign(name))
}

/// The page of a request, and its path alone.
fn page(request: &Request) -> (Key, Key) {
    let (path, query) = request.target.split_once('?').unwrap_or((&request.target, ""));
    let method = request.method.as_bytes();
    let parts = query.split('&').filter(|pair| !has_name(EACH_TIME.into_iter(), name_of(pair))).map(str::as_bytes);
    // An app without plain addresses has all its paths in the query of its first page.
    let is_first = path.ends_with('/') || path.ends_with("/index.php");
    let route = query.split('&').find(|pair| is_first && percent_decode(value_of(pair)).is_some_and(|value| value.contains('/'))).unwrap_or("");
    (key_of([method, path.as_bytes()].into_iter().chain(parts)), key_of([method, path.as_bytes(), route.trim_end_matches(|c: char| c.is_ascii_digit()).as_bytes()].into_iter()))
}

impl Hub {
    /// Whose answers the app `app` gets for a request, until the value is dropped. For a visitor and a person each question is asked while the database is
    /// away, and `ask_ahead` in the `azproxy.json` of the site says whether something is asked ahead.
    pub fn whose(&self, app: &str, request: &Request, from: IpAddr) -> Whose {
        let Some(site) = self.sites().and_then(|sites| sites.get(app)) else { return Whose::Each };
        // An app that keeps its connections would keep the name of the first request with them.
        let Some(answers) = self.answers_of(app).into_iter().next().filter(|answers| answers.ahead.may_name()) else { return Whose::Each };
        // Without a name for it, and when too many run, its questions are asked one after the other.
        let Ok(id) = crate::random::hex_token(&mut azul_crypto::rng::OsRng, 10) else { return Whose::Each };
        // The pages for everybody are made from the kept answers while the database is away.
        if from == RENDERER {
            return Ahead::begin_guest(&answers, id, Guest::Everybody).map_or(Whose::Each, Whose::Guest);
        }
        if answers.is_down() {
            return Whose::Each;
        }
        let live = site.get();
        let meta = live.as_ref().and_then(|live| live.meta.as_deref());
        let said = Said::of(meta);
        let Some(jar) = Jar::of(request, &said) else {
            return if is_of_a_visitor(request, &said) { Ahead::begin_guest(&answers, id, Guest::Visitor).map_or(Whose::Each, Whose::Guest) } else { Whose::Each };
        };
        if meta.and_then(|meta| meta.run.as_ref()).is_some_and(|run| !run.ask_ahead) {
            return Whose::Each;
        }
        let (page, path) = page(request);
        let running = Ahead::begin(&answers, id, Who { name: jar.name(), from }, page, path, !matches!(request.method.as_str(), "GET" | "HEAD"));
        running.map_or(Whose::Each, |running| Whose::Person(running, jar))
    }
}

#[cfg(test)]
#[path = "ahead_test.rs"]
mod tests;
