//! Who may talk to the debug server: the checks one request has to pass, apart from the socket.
//!
//! The server listens on `127.0.0.1` only, which keeps other computers out and nothing else: any web
//! page open in the user's browser can send a `POST` to a port on the user's own machine (a form or a
//! `fetch` of type `text/plain` needs no preflight), and a name the page's owner controls can be made
//! to point at `127.0.0.1` (DNS rebinding). Every other account of the computer reaches the port too. So
//! every request passes three checks:
//!
//! * `Host` names this computer: `localhost`, a name under it, or an IP address. A name on the internet
//!   is refused, so a rebound name reaches nothing.
//! * `Origin`, when the request has one (a browser adds it to every `POST` and to every request a
//!   page makes to another site), is what the request calls this server in `Host`, port included: a page
//!   on another local port is refused too. (Not the port the server listens on: `adb forward` can give
//!   the server of a phone another one on this computer.)
//! * The request carries the key of this run, as the cookie the first visit set, or as the `X-Azul-Key`
//!   header (a script, which gave the key in `AZ_DEBUG_KEY`). The key is in no address: the address the
//!   app opens carries the word of a link ([`Links`]), which works once and for a minute. A `GET` with
//!   such a word is answered with the cookie and a redirect to the same address without the word. A
//!   program that is known to be of another account ([`Caller`]) gets no cookie for a word.
//!
//! A cookie does not keep ports apart: a browser has one jar for `127.0.0.1` and sends what is in it to
//! every port, so also to a server that another account runs there. Two things follow. The name of the
//! cookie carries the port, so two editors on one machine do not overwrite each other's key. And the
//! cookie is good for one folder only ([`Guard::folder`]), whose name is random and new in each run: the
//! browser sends the key with addresses in that folder, and no other server has it.

use std::{sync::Arc, time::Instant};

use azul_layout::e2e::links::{Links, Secret, Trade, LINK_PARAMETER};

use super::caller::Caller;

/// What the server does with one request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Access {
    /// Answer it.
    Open,
    /// The address carried the word of a link that works: answer with a redirect to `to` that sets the cookie.
    Enter {
        /// The address the request asked for, in the folder of this run and without the word.
        to: String,
    },
    /// The address carried a word that was used before, or is too old: answer with this page ([`Opener::page`]).
    OpenAgain(&'static str),
    /// Refuse it (403), in these words.
    Refuse(&'static str),
}

/// The checks of one server.
#[derive(Debug, Clone)]
pub struct Guard {
    /// The port the server listens on.
    pub port: u16,
    /// The key of this run.
    pub key: Secret,
    /// The name of the folder of this run ([`Guard::folder`]).
    pub place: Secret,
    /// The links that nobody has used yet.
    pub links: Arc<Links>,
    /// Who makes a new link when one is used up.
    pub opener: Opener,
}

/// Who opens the page of the server in a browser.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opener {
    /// The app itself, for the person who uses it (`RemoteControlConfig::require_key`): `AzBuilder`, which opens a link when it starts.
    App,
    /// The developer who started the app with `AZ_DEBUG=<port>`: the one link of the run stands in their terminal.
    Terminal,
}

impl Opener {
    /// The page for a link that was used before, or is too old: where a new one comes from.
    #[must_use]
    pub const fn page(self) -> &'static str {
        match self {
            Self::App => OPEN_AGAIN,
            Self::Terminal => START_AGAIN,
        }
    }
}

/// The words of a refusal for a `Host` that is not this computer.
pub const REFUSED_HOST: &str = "Refused: the request names a web site, not this computer.";
/// The words of a refusal for a request that comes from another web page.
pub const REFUSED_ORIGIN: &str = "Refused: the request comes from another web page.";
/// The words of a refusal for a request without the key of this run.
pub const REFUSED_KEY: &str = "Refused: this address opens only with a link of the app, which shows one when it starts. A script starts the \
                               app with a key of its own in AZ_DEBUG_KEY (32 digits 0-9 a-f) and sends it as the header X-Azul-Key.";
/// The words of a refusal for a link that a program of another account sends.
pub const REFUSED_ACCOUNT: &str = "Refused: this link belongs to another account of this computer.";
/// The words of a refusal while the system cannot be asked which account a program has.
pub const REFUSED_NOT_READ: &str = "Refused: the account of the browser could not be read just now. Load this page again.";
/// [`Opener::App`]'s page.
pub const OPEN_AGAIN: &str = "<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\"><title>AzBuilder</title></head>\n\
                              <body style=\"font-family: sans-serif; margin: 40px;\"><h1>This link does not work any more</h1>\n\
                              <p>A link works once, and for one minute. The browser that used it still opens the editor, from its history. \
                              For another browser, start AzBuilder again.</p></body></html>\n";
/// [`Opener::Terminal`]'s page.
pub const START_AGAIN: &str = "<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\"><title>Debug server</title></head>\n\
                               <body style=\"font-family: sans-serif; margin: 40px;\"><h1>Start the app again for a new link</h1>\n\
                               <p>A link works once, and for one minute. The browser that used it still opens the page, from its history. \
                               A script starts the app with a key of its own in AZ_DEBUG_KEY and \
                               sends it as the header X-Azul-Key.</p></body></html>\n";

impl Guard {
    /// A server on `port` with the key of this run and the name of its folder. `links` are the ones that are made for it.
    #[must_use]
    pub fn new(port: u16, key: Secret, place: Secret, links: Arc<Links>, opener: Opener) -> Self {
        Self { port, key, place, links, opener }
    }

    /// The folder of this run, `/<32 digits>/`. A browser that came in by a link finds the page there.
    #[must_use]
    pub fn folder(&self) -> String {
        format!("/{}/", self.place.digits())
    }

    /// What a request asks for, without the folder of this run: `/<32 digits>/debugger.js` is `/debugger.js`, as a script asks for it.
    #[must_use]
    pub fn inside<'a>(&self, target: &'a str) -> &'a str {
        target
            .strip_prefix('/')
            .and_then(|rest| rest.strip_prefix(self.place.digits()))
            .filter(|rest| rest.starts_with('/'))
            .unwrap_or(target)
    }

    /// The name of the cookie that holds the key of the server on this port.
    #[must_use]
    pub fn cookie_name(&self) -> String {
        format!("azul_key_{}", self.port)
    }

    /// The header line that sets the cookie (the key is hex, nothing to escape). It outlives the browser: a person who closed the whole
    /// browser comes back to the design from its history. The key is worth nothing once the app has ended, and a day later the cookie is
    /// gone, so a browser does not collect one for every run.
    #[must_use]
    pub fn set_cookie(&self) -> String {
        format!("{}={}; Path={}; Max-Age=86400; HttpOnly; SameSite=Strict", self.cookie_name(), self.key.digits(), self.folder())
    }

    /// What to do with a request: `method` and `target` from its first line, `request` the whole text
    /// (its head is read up to the first empty line, never its body), at the time `now`. `caller` finds out
    /// who asks; only a request with the word of a link needs to know.
    #[must_use]
    pub fn judge(&self, method: &str, target: &str, request: &str, caller: &dyn Fn() -> Caller, now: Instant) -> Access {
        let target = self.inside(target);
        if let Some(host) = header(request, "host") {
            if !is_local_host(host_of(host)) {
                return Access::Refuse(REFUSED_HOST);
            }
        }
        if let Some(origin) = header(request, "origin") {
            if !origin_is_host(origin, header(request, "host")) {
                return Access::Refuse(REFUSED_ORIGIN);
            }
        }
        let held = header(request, "x-azul-key")
            .or_else(|| cookie(request, &self.cookie_name()))
            .is_some_and(|given| self.key.is(given));
        // The redirect goes to a path of this server: never `//host` or `/\host`, which a browser reads as another site.
        let is_path = target.starts_with('/') && !target[1..].starts_with(['/', '\\']);
        if method == "GET" && is_path {
            if let Some(word) = query_value(target, LINK_PARAMETER) {
                match caller() {
                    // (the word is not spent: the browser it was made for may still be on its way)
                    Caller::OtherAccount => return Access::Refuse(REFUSED_ACCOUNT),
                    Caller::NotRead => return Access::Refuse(REFUSED_NOT_READ),
                    Caller::OwnAccount | Caller::NotTold => {}
                }
                return match self.links.trade(word, now) {
                    Trade::Entered => Access::Enter { to: format!("/{}{}", self.place.digits(), without_word(target)) },
                    Trade::Refused => Access::OpenAgain(self.opener.page()),
                };
            }
        }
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

/// The value of the query parameter `name` of a request target (no percent decoding: a word is hex).
fn query_value<'a>(target: &'a str, name: &str) -> Option<&'a str> {
    let (_, query) = target.split_once('?')?;
    query.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=')?;
        (key == name).then_some(value)
    })
}

/// A request target without the word of a link: `/?enter=abc` is `/`, `/p?a=1&enter=abc` is `/p?a=1`.
fn without_word(target: &str) -> String {
    let Some((path, query)) = target.split_once('?') else {
        return target.to_string();
    };
    let kept: Vec<&str> = query
        .split('&')
        .filter(|pair| !pair.is_empty() && pair.split_once('=').map_or(*pair, |(key, _)| key) != LINK_PARAMETER)
        .collect();
    if kept.is_empty() {
        path.to_string()
    } else {
        format!("{path}?{}", kept.join("&"))
    }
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

#[cfg(test)]
#[path = "guard_test.rs"]
mod tests;
