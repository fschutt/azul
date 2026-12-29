//! The requests of a sign-in, answered by the proxy itself on every site that has access settings, and the gate in front of the paths
//! that need one. Called once for each request, before the app and the files of the site ([`crate::server`]).
//!
//! | Request | Does |
//! |---|---|
//! | `GET /_azl/azl.js` | the script of the page: `azl.signIn()`, `azl.signOut()`, `azl.account()`, `azl.fetch()` |
//! | `GET /_azl/auth/sign-in?to=PATH` | the page of the mode |
//! | `POST /_azl/auth/token` | the token of the session, for the script |
//! | `POST /_azl/auth/site` | login and password of the site's own users |
//! | `POST /_azl/auth/mail`, `GET /_azl/auth/mail` | a link by mail, and the link |
//! | `GET /_azl/auth/idp`, `GET /_azl/auth/callback` | to the identity provider and back |
//! | `POST /_azl/auth/passkey/{start,finish,remove}` | passkeys |
//! | `POST /_azl/auth/key/{start,finish}` | a native app that holds a key |
//! | `GET /_azl/auth/account`, `POST /_azl/auth/sign-out` | the devices of the visitor, and the end of the session |
//!
//! A `POST` is taken from the site itself only ([`same_site`]). A place to go to after a sign-in is a path of the site and nothing else
//! ([`own_path`]). The body of a request is at most [`MAX_BODY`] bytes.

use std::{
    collections::HashMap,
    io::Cursor,
    net::IpAddr,
    sync::Arc,
    time::{Duration, Instant},
};

use azlin_sdt::text::{base64url, unhex_vec};
use azrun::http as raw;
use azul_crypto::{
    ct::ct_eq,
    hash::blake3_256,
    registry::SUITE_STRONG_1024,
    sig::{self, SigSet, VerifyKeys},
    Policy,
};
use serde_json::{json, Map, Value};

use super::{
    access::{Mode, Signup},
    claims_of_member, claims_of_row, idp,
    journal::Passkey,
    locked, mark_of, page, random, subject_of, throttle,
    token::Purpose,
    words::Words,
    Closing, Known, Pages, Person, Place, Session, Site, Trouble, Visitor, FLOW_COOKIE, FLOW_SECONDS, FRESH_SECONDS, KNOWN_COOKIE, KNOWN_SECONDS, MOST_MAILING, SESSION_COOKIE,
};
use crate::{
    http::{self, cookie_value, Response},
    relay::backend::BindValue,
    server::{Mode as Listener, Shared, Wire},
    sites::{Route, Sites},
};

/// The most bytes of a body. The signature and the public key of a native app are the largest.
pub const MAX_BODY: usize = 32 * 1024;
/// The longest path to go back to.
const MAX_TO: usize = 1_000;
/// How long a mail waits for its turn.
const MAILING_WAIT: Duration = Duration::from_secs(20);
/// The domain of the signature of a native app.
pub const KEY_DOMAIN: &str = "azproxy-visitor-key-1";
/// The seconds a native app has to sign the challenge.
const CHALLENGE_SECONDS: u64 = 120;

/// What the listener knows about a request that it hands to [`own`].
pub(crate) struct Door<'a> {
    pub listener: &'a Listener,
    pub sites: &'a Sites,
    pub server_name: Option<&'a str>,
    pub address: Option<IpAddr>,
    /// The port that the listener has.
    pub port: Option<u16>,
    pub read_seconds: u64,
    pub now: u64,
}

/// What [`guard`] says about a request that is about to be answered from the site.
pub(crate) enum Guard {
    /// Everybody sees it.
    Open,
    /// This visitor may see it, and no shared cache may keep the answer.
    Private,
    /// This is the answer instead.
    Refused(Box<Response>),
}

/// One request for a path of the sign-in, read.
struct Ask<'a> {
    request: &'a raw::Request,
    /// The decoded path.
    path: String,
    /// The name of the site, from its signed settings.
    host: &'a str,
    /// The origin of the pages of the site ([`origin_of`]). It is what a link in a mail and the address at the provider begin with, so it
    /// is made from the name of the site and never from what a request says.
    origin: String,
    address: Option<IpAddr>,
    now: u64,
    words: Words,
}

impl Ask<'_> {
    fn cookies(&self) -> Option<&str> {
        self.request.header("Cookie")
    }

    fn cookie(&self, name: &str) -> Option<&str> {
        cookie_value(self.cookies()?, name)
    }

    /// The value of a parameter of the address, decoded.
    fn parameter(&self, name: &str) -> Option<String> {
        fields(self.request.query()).remove(name)
    }
}

/// A name of this computer: a site for a trial.
fn local_name(site: &str) -> bool {
    site == "localhost" || site.ends_with(".localhost")
}

/// The address of the visitor, for the counts of tries and for the app. A request that comes from this computer comes from a front that does not say
/// for whom it asks (one that does is in `proxy-from`): all visitors would share one count, and the app would take each of them for the person at this
/// computer. So the address is not known then.
pub(crate) fn visitor_address(address: Option<IpAddr>, site: &str) -> Option<IpAddr> {
    address.filter(|address| !address.to_canonical().is_loopback() || local_name(site))
}

/// The origin of the pages of the site `site` for a request whose `Host` is `authority`, or `None` when that is not an address of the site.
///
/// Visitors reach a site over HTTPS, also when a TLS front hands the request to the plain listener, so the origin is `https://SITE`. A port
/// counts only when it is the one of this HTTPS listener. A name of this computer (`localhost`, `shop.localhost`) is for a trial: there the
/// scheme is the one of the listener and any port will do.
fn origin_of(site: &str, authority: &str, secure: bool, own_port: Option<u16>) -> Option<String> {
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) => (host, Some(port.bytes().all(|b| b.is_ascii_digit()).then(|| port.parse::<u16>().ok()).flatten()?)),
        None => (authority, None),
    };
    if !host.eq_ignore_ascii_case(site) {
        return None;
    }
    if local_name(site) {
        let port = port.map(|port| format!(":{port}")).unwrap_or_default();
        return Some(format!("{}://{site}{port}", if secure { "https" } else { "http" }));
    }
    match port {
        None | Some(443) => Some(format!("https://{site}")),
        Some(port) if secure && own_port == Some(port) => Some(format!("https://{site}:{port}")),
        Some(_) => None,
    }
}

/// Reads `name=value&name=value` with `+` and `%XX`. At most 32 fields; the first of a name counts.
fn fields(text: &str) -> HashMap<String, String> {
    let decode = |text: &str| -> Option<String> {
        let bytes = text.as_bytes();
        let (mut out, mut at) = (Vec::with_capacity(bytes.len()), 0);
        while at < bytes.len() {
            match bytes[at] {
                b'+' => out.push(b' '),
                b'%' => {
                    let pair = std::str::from_utf8(bytes.get(at + 1..at + 3)?).ok()?;
                    out.push(u8::from_str_radix(pair, 16).ok()?);
                    at += 2;
                }
                byte => out.push(byte),
            }
            at += 1;
        }
        String::from_utf8(out).ok()
    };
    let mut found = HashMap::new();
    for part in text.split('&').take(32) {
        let (name, value) = part.split_once('=').unwrap_or((part, ""));
        if let (Some(name), Some(value)) = (decode(name), decode(value)) {
            found.entry(name).or_insert(value);
        }
    }
    found
}

/// The path to go to after a sign-in: a path of this site, or `/`. An address of another host in any spelling that a browser reads as
/// one (`//host`, `/\host`, a scheme, a tab in between) is not a path, and neither is one of the pages of the sign-in.
#[must_use]
pub fn own_path(to: Option<&str>) -> String {
    let to = to.unwrap_or("/");
    let good = to.starts_with('/') && !to[1..].starts_with(['/', '\\']) && to.len() <= MAX_TO && !to.contains('\\') && !to.chars().any(|c| c.is_control() || c.is_whitespace()) && to.is_ascii() && (!to.starts_with("/_azl/auth/") || to == "/_azl/auth/account");
    if good {
        to.to_string()
    } else {
        "/".to_string()
    }
}

/// Whether a request that changes something was made by a page of this site. A browser says where a request comes from in
/// `Sec-Fetch-Site`, which no script can set; one that does not is judged by `Origin`. Without either the request is refused, but for a
/// native app (`app`), whose requests carry a signature and no cookie.
fn same_site(ask: &Ask<'_>, app: bool) -> bool {
    let origin = ask.request.header("Origin");
    match (ask.request.header("Sec-Fetch-Site"), origin) {
        (Some(site), _) => site.eq_ignore_ascii_case("same-origin") && origin.is_none_or(|origin| origin == "null" || origin.eq_ignore_ascii_case(&ask.origin)),
        (None, Some(origin)) => origin.eq_ignore_ascii_case(&ask.origin),
        (None, None) => app,
    }
}

fn typed(status: u16, kind: &str, bytes: Vec<u8>, now: u64) -> Response {
    let mut response = http::bytes(status, bytes, now);
    for (name, value) in &mut response.headers {
        if *name == "Content-Type" {
            kind.clone_into(value);
        }
    }
    response
}

fn answer(status: u16, value: &Value, now: u64) -> Response {
    typed(status, "application/json", value.to_string().into_bytes(), now)
}

fn error(status: u16, code: &str, now: u64) -> Response {
    answer(status, &json!({"error": code}), now)
}

/// Sends the browser to `to` with a `GET`.
fn go(to: &str, now: u64) -> Response {
    let mut response = http::plain(303, "go on", now);
    response.headers.push(("Location", to.to_string()));
    response
}

fn cookie(name: &str, value: &str, seconds: u64) -> (&'static str, String) {
    ("Set-Cookie", format!("{name}={value}; Max-Age={seconds}; Path=/; Secure; HttpOnly; SameSite=Lax"))
}

fn trouble_status(trouble: &Trouble) -> (u16, &'static str) {
    match trouble {
        Trouble::Wait(_) => (429, "too-many"),
        Trouble::Busy => (503, "busy"),
        Trouble::Away(_) => (503, "away"),
    }
}

/// Puts the time to wait into the answer to a trouble, and what it was into the log. The visitor is not told what it was.
fn after_trouble(visitor: &Visitor, response: &mut Response, trouble: &Trouble) {
    let seconds = match trouble {
        Trouble::Wait(seconds) => *seconds,
        Trouble::Busy => 5,
        Trouble::Away(why) => {
            visitor.note(format!("access: {why}"));
            30
        }
    };
    response.headers.push(("Retry-After", seconds.to_string()));
}

/// The page that says what a visitor can do about a trouble.
fn troubled_page(visitor: &Visitor, site: &Site, ask: &Ask<'_>, trouble: &Trouble) -> Response {
    let (status, name) = trouble_status(trouble);
    let mut response = match trouble {
        Trouble::Wait(seconds) => page::waiting(&ask.words, site.title(), seconds.div_ceil(60), ask.now),
        _ => page::message(&ask.words, site.title(), status, name, ask.now),
    };
    after_trouble(visitor, &mut response, trouble);
    response
}

/// The host of a request and whether the connection is one that signs in: not the listener that sends to HTTPS.
fn site_of(listener: &Listener, sites: &Sites, server_name: Option<&str>, host: &str) -> Option<Arc<Shared>> {
    match listener {
        Listener::Redirect { .. } => None,
        Listener::Tls { .. } => server_name.filter(|name| *name == host).and_then(|name| sites.get(name)),
        Listener::Plain => match sites.route_plain(Some(host)) {
            Route::Site(shared) => Some(shared),
            _ => None,
        },
    }
}

/// The files that the versions of the site would answer with, and their names of an index.
fn files_of(shared: &Shared, request: &http::Request) -> (Vec<String>, Pages) {
    let picture = shared.picture();
    let mut versions: Vec<_> = shared.get().into_iter().collect();
    if let Some(split) = &picture.split {
        versions.extend([Arc::clone(&split.new), Arc::clone(&split.old)]);
    }
    versions.extend(picture.previews.iter().map(|preview| Arc::clone(&preview.site)));
    let files = versions
        .iter()
        .filter_map(|version| match version.route(&request.path, request.query.as_deref()) {
            crate::site::Route::File { file, status: 200 } => Some(version.address(file)),
            crate::site::Route::File { .. } | crate::site::Route::Redirect { .. } | crate::site::Route::Folder(_) | crate::site::Route::Denied(_) | crate::site::Route::MissingFile(_) | crate::site::Route::Missing => None,
        })
        .collect();
    let app = versions.iter().any(|version| version.meta.as_ref().is_some_and(|meta| meta.run.is_some()));
    (files, Pages { index: versions.iter().flat_map(|version| version.index.iter().map(|name| name.to_lowercase())).collect(), app })
}

/// Takes the cookies of the sign-in out of the headers that go to an app.
pub(crate) fn without_own_cookies(headers: &mut Vec<(String, String)>) {
    for (_, value) in headers.iter_mut().filter(|(name, _)| name.eq_ignore_ascii_case("cookie")) {
        if value.contains(super::COOKIE_PREFIX) {
            *value = value.split(';').map(str::trim).filter(|pair| !pair.starts_with(super::COOKIE_PREFIX)).collect::<Vec<_>>().join("; ");
        }
    }
    headers.retain(|(name, value)| !(name.eq_ignore_ascii_case("cookie") && value.is_empty()));
}

/// What the settings of a site say about an address, whoever asks.
enum Stands {
    /// Settings cannot be read: nobody sees anything.
    Closed,
    Open,
    /// The folder of the proxy, on a site with a sign-in.
    Ours,
    /// Only who has signed in.
    SignIn(Arc<Site>),
    /// Only who has signed in, and that at another host of the site: these are its settings.
    SignInThere(Arc<Site>),
    /// The version closes it to everybody who has not signed in with this mode, and no host of the site has a sign-in of it: nobody gets in.
    NoSignIn(Mode),
}

/// The versions of the site that visitors get without a preview link, when they close paths themselves (`access` of `azproxy.json`). `version` is
/// the one that was chosen for the request, when it was chosen before: it may have come or gone since.
fn closing(shared: &Shared, version: Option<&crate::site::Site>) -> Vec<Closing> {
    let picture = shared.picture();
    let mut all: Vec<_> = shared.get().into_iter().collect();
    if let Some(split) = &picture.split {
        all.extend([Arc::clone(&split.new), Arc::clone(&split.old)]);
    }
    let mut found: Vec<Closing> = all.iter().filter_map(|site| site.closing().cloned()).collect();
    // A preview is for whoever holds its link.
    let is_preview = |site: &crate::site::Site| picture.previews.iter().any(|preview| preview.site.root == site.root);
    found.extend(version.filter(|site| !is_preview(site)).and_then(|site| site.closing().cloned()));
    found
}

/// Whether the version closes the file at `path` to whoever has not signed in.
pub(crate) fn closed_in(site: &crate::site::Site, path: &str) -> bool {
    let pages = Pages { index: site.index.iter().map(|name| name.to_lowercase()).collect(), app: site.meta.as_ref().is_some_and(|meta| meta.run.is_some()) };
    site.closing().is_some_and(|closing| closing.covers_file(path, &pages))
}

/// The modes that the versions of the site ask for at the address of the statements, at any of its hosts.
fn modes_of_statements(shared: &Shared) -> Vec<Mode> {
    if shared.is_alone() {
        return Vec::new();
    }
    let of = |shared: &Shared| closing(shared, None).into_iter().filter(Closing::covers_statements).map(|closing| closing.mode).collect::<Vec<_>>();
    let mut modes = of(shared);
    modes.extend(shared.beside().iter().flat_map(|other| of(other)));
    modes
}

/// Whether the versions of the site let a visitor send a statement who has signed in at this host, or has not (`signed_in`).
pub(crate) fn may_send_statements(shared: &Shared, signed_in: bool) -> bool {
    let modes = modes_of_statements(shared);
    modes.is_empty() || (signed_in && shared.visitor.site().is_some_and(|site| modes.iter().all(|mode| *mode == site.settings().mode)))
}

fn stands(shared: &Shared, version: Option<&crate::site::Site>, request: &http::Request) -> Stands {
    let Ok(own) = shared.visitor.in_front() else { return Stands::Closed };
    // The version may be one that the site no longer has, so its own word is asked for as well.
    let alone = shared.is_alone() && version.is_none_or(|version| version.closing().is_none());
    let (others, mut rules) = if alone { (Vec::new(), Vec::new()) } else { (shared.beside(), closing(shared, version)) };
    rules.extend(others.iter().flat_map(|other| closing(other, None)));
    if own.is_none() && others.is_empty() && rules.is_empty() {
        return Stands::Open;
    }
    let (files, pages) = files_of(shared, request);
    // The modes that the versions ask for here. A visitor who signed in with another one is not the one they mean.
    let asked: Vec<Mode> = rules.iter().filter(|closing| closing.covers(request, &files, &pages)).map(|closing| closing.mode).collect();
    let fits = |site: &Site| asked.iter().all(|mode| *mode == site.settings().mode);
    // What the proxy answers under this folder it has answered before it asks here. Nothing of the site and no app is there.
    let ours = request.path == "/_azl" || request.path.starts_with("/_azl/");
    if let Some(site) = own {
        if ours {
            return Stands::Ours;
        }
        let closed = Visitor::needs_sign_in(&site, request, &files, &pages);
        if (closed || !asked.is_empty()) && fits(&site) {
            return Stands::SignIn(site);
        }
        if let (true, Some(mode)) = (closed, asked.first()) {
            return Stands::NoSignIn(*mode);
        }
    }
    if ours && !rules.is_empty() {
        return Stands::Ours;
    }
    // `www.example.org` beside `example.org`: the same pages, and settings for each host. What closes a page at one of them closes it at all
    // of them, or whoever closed the one would show it at the other.
    for other in others {
        let site = match other.visitor.in_front() {
            Err(super::Closed) => return Stands::Closed,
            Ok(None) => continue,
            Ok(Some(site)) => site,
        };
        if ours {
            return Stands::Ours;
        }
        if (!asked.is_empty() || Visitor::needs_sign_in(&site, request, &files, &pages)) && fits(&site) {
            return Stands::SignInThere(site);
        }
    }
    asked.first().map_or(Stands::Open, |mode| Stands::NoSignIn(*mode))
}

/// Whether the folder of the proxy is closed at this site, because it has a sign-in or its settings cannot be read.
pub(crate) fn is_behind_sign_in(shared: &Shared, request: &http::Request) -> bool {
    request.path.starts_with("/_azl/") && matches!(stands(shared, None, request), Stands::Ours | Stands::Closed)
}

/// Whether everybody may see what is at `path` (as it was sent, without the query), by the same judgement as [`guard`]. The memory of the pages
/// ([`crate::kept`]) asks it for each request that it answers, because it answers before [`guard`] is asked, and before it has a page made.
pub(crate) fn is_for_everybody(shared: &Shared, path: &str) -> bool {
    // Nothing to judge: no settings here, no other host that could have some, and no version that closes paths.
    if shared.visitor.is_open() && shared.is_alone() {
        return true;
    }
    http::parse(format!("GET {path} HTTP/1.1\r\nHost: x").as_bytes()).is_ok_and(|request| matches!(stands(shared, None, &request), Stands::Open))
}

/// Whether a request may be answered from the site. The two places that answer with content ask this themselves, with the request that they
/// answer: the files (`from_site` in [`crate::server`]) and the app ([`crate::app::serve`]). So there is no second reading of a request that
/// could see another path or another site, and a request that nobody could read reaches neither. The third place is the memory of the pages, which
/// holds only what everybody may see ([`is_for_everybody`]).
pub(crate) fn guard(shared: &Shared, request: &http::Request, method: &str, extras: &http::Extras, now: u64) -> Guard {
    guard_for(shared, None, request, method, extras, now)
}

/// [`guard`] for a request whose version is chosen already.
pub(crate) fn guard_for(shared: &Shared, version: Option<&crate::site::Site>, request: &http::Request, method: &str, extras: &http::Extras, now: u64) -> Guard {
    let visitor = &shared.visitor;
    let refused = |mut response: Response| {
        response.send_body = method != "HEAD";
        Guard::Refused(Box::new(response))
    };
    let query = || request.query.as_deref().map(|query| format!("?{query}")).unwrap_or_default();
    let site = match stands(shared, version, request) {
        Stands::Closed => return refused(closed(now)),
        Stands::NoSignIn(mode) => {
            visitor.note(format!("access: the version has paths that are only for who has signed in with the mode {}, and the site has no sign-in of it, so nobody gets them: azproxy access set", mode.word()));
            return refused(closed(now));
        }
        Stands::Open => return Guard::Open,
        Stands::Ours => return refused(error(404, "not-found", now)),
        // A session belongs to its host, so the visitor signs in there.
        Stands::SignInThere(site) => {
            let there = format!("https://{}{}", site.ring().access().site, own_path(Some(&format!("{}{}", request.sent, query()))));
            return refused(if method == "GET" && extras.page { go(&there, now) } else { error(401, "sign-in", now) });
        }
        Stands::SignIn(site) => site,
    };
    match visitor.current(&site, extras.session.as_deref(), now) {
        Ok(Some(_)) => Guard::Private,
        // A person who opens a page is sent to the sign-in; a script, a picture or a form is told that there is none.
        Ok(None) if method == "GET" && extras.page => {
            refused(go(&format!("/_azl/auth/sign-in?to={}", idp::encoded(&own_path(Some(&format!("{}{}", request.sent, query()))))), now))
        }
        Ok(None) => refused(error(401, "sign-in", now)),
        Err(trouble) => {
            if let Trouble::Away(why) = &trouble {
                visitor.note(format!("access: {why}"));
            }
            refused(closed(now))
        }
    }
}

/// Answers a request for a path of the sign-in itself: the answer, and whether the connection may go on (the body was read whole). `None` for
/// every other request, and for one that cannot be read: it goes on to the listener, which refuses it, or to [`guard`]. `rest` holds what
/// the client sent after the head: the start of a body is taken out of it.
pub(crate) fn own(head: &[u8], rest: &mut Vec<u8>, wire: &mut Wire, door: &Door<'_>) -> Option<(Response, bool)> {
    // Most requests end here: the folder is written as it is, or with an escaped character.
    if !head.iter().take(4096).take_while(|byte| **byte != b'\n').any(|byte| matches!(byte, b'_' | b'%')) {
        return None;
    }
    let now = door.now;
    let mut text = head.to_vec();
    text.extend_from_slice(b"\r\n\r\n");
    let request = raw::read_request(&mut Cursor::new(text), head.len().saturating_add(4)).ok()?;
    let mut hosts = request.headers.iter().filter(|(name, _)| name.eq_ignore_ascii_case("host"));
    let (Some((_, authority)), None) = (hosts.next(), hosts.next()) else { return None };
    let probe = http::parse(format!("GET {} HTTP/1.1\r\nHost: {authority}", request.target).as_bytes()).ok()?;
    if probe.path != "/_azl/azl.js" && !probe.path.starts_with("/_azl/auth/") {
        return None;
    }
    let shared = site_of(door.listener, door.sites, door.server_name, probe.host.as_deref()?)?;
    let reads = matches!(request.method.as_str(), "GET" | "HEAD");
    // Whether the connection may go on is said by the reader of the listener, about the same head: a front that sends the requests of many
    // visitors over one connection has to count the bytes of this one as it does. The body of a `GET` is not read, so nothing comes after it.
    let strict = head.iter().position(|byte| *byte == b' ').and_then(|at| http::parse(&[b"GET", &head[at..]].concat()).ok());
    let open = strict.is_some_and(|strict| if reads { strict.keep_alive } else { request.version == "HTTP/1.1" })
        && !request.headers.iter().any(|(name, value)| name.eq_ignore_ascii_case("connection") && value.to_ascii_lowercase().contains("close"));
    let answered = |mut response: Response, keep: bool| {
        response.send_body = request.method != "HEAD";
        Some((response, keep && open))
    };
    let visitor = &shared.visitor;
    if visitor.is_broken() {
        return answered(closed(now), false);
    }
    let Some(site) = visitor.site() else { return without_settings(&probe.path, &request.method, now).and_then(|response| answered(response, false)) };
    if reads && probe.path == "/_azl/azl.js" {
        return answered(script(page::AZL_JS, now), true);
    }
    let secure = matches!(door.listener, Listener::Tls { .. });
    let host = site.ring().access().site.clone();
    // Under another name nobody signs in: a cookie or a link of the site would go to whoever has that name.
    let Some(origin) = origin_of(&host, authority, secure, door.port) else { return answered(error(421, "host", now), false) };
    let address = visitor_address(door.address, &host);
    let ask = Ask { request: &request, path: probe.path.clone(), host: &host, origin, address, now, words: Words::of(request.header("Accept-Language")) };
    if reads {
        return answered(get(visitor, &site, &ask), true);
    }
    if request.method != "POST" {
        return answered(error(405, "method", now), false);
    }
    match body(&request, rest, wire, door.read_seconds, now) {
        Ok(body) => answered(post(visitor, &site, &ask, &body), true),
        Err(refused) => answered(*refused, false),
    }
}

/// A site without access settings: everybody sees it, and a page that calls `azl.signIn()` is told that nobody signs in here.
fn without_settings(path: &str, method: &str, now: u64) -> Option<Response> {
    match (method, path) {
        ("GET" | "HEAD", "/_azl/azl.js") => Some(script(page::AZL_JS, now)),
        ("POST", "/_azl/auth/token") => Some(answer(200, &json!({"signedIn": false, "mode": Mode::Anonymous.word()}), now)),
        _ => None,
    }
}

fn script(text: &str, now: u64) -> Response {
    let mut response = typed(200, "text/javascript; charset=utf-8", text.as_bytes().to_vec(), now);
    for (name, value) in &mut response.headers {
        if *name == "Cache-Control" {
            "no-cache".clone_into(value);
        }
    }
    response
}

/// The answer of a site whose settings cannot be read.
fn closed(now: u64) -> Response {
    let mut response = http::plain(503, super::stranger::CLOSED, now);
    response.headers.push(("Retry-After", http::RETRY_SECONDS.to_string()));
    response
}

/// Reads the body of a request.
fn body(request: &raw::Request, rest: &mut Vec<u8>, wire: &mut Wire, seconds: u64, now: u64) -> Result<Vec<u8>, Box<Response>> {
    let refused = |status, code| Box::new(error(status, code, now));
    let mut lengths = request.headers.iter().filter(|(name, _)| name.eq_ignore_ascii_case("content-length"));
    let (Some((_, length)), None, None) = (lengths.next(), lengths.next(), request.header("Transfer-Encoding")) else { return Err(refused(411, "length")) };
    let length = length.trim();
    let length: usize = Some(length).filter(|text| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())).and_then(|text| text.parse().ok()).ok_or_else(|| refused(400, "length"))?;
    if length > MAX_BODY {
        return Err(refused(413, "too-large"));
    }
    let mut body = std::mem::take(rest);
    let deadline = Instant::now() + Duration::from_secs(seconds);
    let mut chunk = [0u8; 4096];
    while body.len() < length {
        match wire.read_by(&mut chunk, deadline) {
            Ok(0) | Err(_) => return Err(refused(408, "body")),
            Ok(count) => body.extend_from_slice(&chunk[..count]),
        }
    }
    // What comes after the body is the next request.
    *rest = body.split_off(length);
    Ok(body)
}

fn get(visitor: &Visitor, site: &Site, ask: &Ask<'_>) -> Response {
    match ask.path.as_str() {
        "/_azl/auth/sign-in.js" => script(page::SIGN_IN_JS, ask.now),
        "/_azl/auth/sign-in.css" => typed(200, "text/css; charset=utf-8", page::style(site.settings().accent.as_deref()).into_bytes(), ask.now),
        "/_azl/auth/sign-in" => sign_in_page(visitor, site, ask),
        "/_azl/auth/account" => match visitor.current(site, ask.cookie(SESSION_COOKIE), ask.now) {
            Ok(Some(session)) => page::account(&ask.words, site.title(), &session, &devices(visitor, &session), allows_passkeys(site), ask.now),
            Ok(None) => go("/_azl/auth/sign-in?to=%2F", ask.now),
            Err(trouble) => troubled_page(visitor, site, ask, &trouble),
        },
        "/_azl/auth/idp" => to_provider(visitor, site, ask),
        "/_azl/auth/callback" => from_provider(visitor, site, ask),
        "/_azl/auth/mail" => from_mail(visitor, site, ask),
        _ => error(404, "not-found", ask.now),
    }
}

/// The passkeys of the visitor: the id and the name of each.
fn devices(visitor: &Visitor, session: &Session) -> Vec<(String, String)> {
    locked(&visitor.journal).passkeys_of(&session.subject).map(|(id, key)| (base64url(id), key.name.clone())).collect()
}

/// Whether people sign in with passkeys here. The people of a team that has an identity provider do not: who is switched off there would
/// else still come in with a passkey.
fn allows_passkeys(site: &Site) -> bool {
    match site.settings().mode {
        Mode::Passkeys => true,
        Mode::Team => site.settings().idp.is_none(),
        _ => false,
    }
}

fn sign_in_page(visitor: &Visitor, site: &Site, ask: &Ask<'_>) -> Response {
    let to = own_path(ask.parameter("to").as_deref());
    let settings = site.settings();
    if settings.mode == Mode::Anonymous {
        return go(&to, ask.now);
    }
    // `again`: a visitor who is signed in proves once more who it is, before something that lasts (a new passkey).
    if ask.parameter("again").is_none() && ask.parameter("invite").is_none() {
        match visitor.current(site, ask.cookie(SESSION_COOKIE), ask.now) {
            Ok(Some(_)) => return go(&to, ask.now),
            Ok(None) => {}
            Err(trouble) => return troubled_page(visitor, site, ask, &trouble),
        }
    }
    let invite = ask.parameter("invite").filter(|_| allows_passkeys(site));
    if let Some(sealed) = &invite {
        if invited(visitor, site, sealed, ask.now).is_none() {
            return page::message(&ask.words, site.title(), 410, "invite-old", ask.now);
        }
    }
    let shown = page::Shown {
        to: &to,
        password: settings.mode == Mode::Users,
        mail: offers_mail(site),
        provider: settings.idp.as_ref().filter(|_| matches!(settings.mode, Mode::Idp | Mode::Team)).map(|idp| idp.name.as_str()),
        passkey: allows_passkeys(site),
        new_account: settings.mode == Mode::Passkeys && settings.signup == Signup::Open,
        invite: invite.as_deref(),
        app: settings.mode == Mode::Keys,
        login: "",
        wrong: None,
    };
    page::sign_in(&ask.words, site.title(), &shown, 200, ask.now)
}

/// The fields of a body: JSON or a form.
struct Fields {
    json: bool,
    values: Map<String, Value>,
}

impl Fields {
    fn of(ask: &Ask<'_>, body: &[u8]) -> Option<Fields> {
        let kind = ask.request.header("Content-Type").unwrap_or("").split(';').next().unwrap_or("").trim().to_ascii_lowercase();
        match kind.as_str() {
            "application/json" => serde_json::from_slice::<Value>(body).ok()?.as_object().cloned().map(|values| Fields { json: true, values }),
            "application/x-www-form-urlencoded" => Some(Fields { json: false, values: fields(std::str::from_utf8(body).ok()?).into_iter().map(|(name, value)| (name, Value::String(value))).collect() }),
            _ => None,
        }
    }

    fn text(&self, name: &str) -> &str {
        self.values.get(name).and_then(Value::as_str).unwrap_or("")
    }

    fn bytes(&self, name: &str) -> Option<Vec<u8>> {
        crate::acme::unbase64(self.text(name), true).filter(|bytes| !bytes.is_empty())
    }
}

fn post(visitor: &Arc<Visitor>, site: &Arc<Site>, ask: &Ask<'_>, body: &[u8]) -> Response {
    let now = ask.now;
    let app = ask.path.starts_with("/_azl/auth/key/");
    if !same_site(ask, app) {
        return error(403, "origin", now);
    }
    let Some(fields) = Fields::of(ask, body) else { return error(400, "body", now) };
    let mode = site.settings().mode;
    match ask.path.as_str() {
        "/_azl/auth/token" => token(visitor, site, ask),
        "/_azl/auth/sign-out" => sign_out(visitor, site, ask, &fields),
        "/_azl/auth/site" if mode == Mode::Users => password(visitor, site, ask, &fields),
        "/_azl/auth/mail" if mode == Mode::Users => ask_for_mail(visitor, site, ask, &fields),
        "/_azl/auth/passkey/start" if allows_passkeys(site) => passkey_start(visitor, site, ask, &fields),
        "/_azl/auth/passkey/finish" if allows_passkeys(site) => passkey_finish(visitor, site, ask, &fields),
        "/_azl/auth/passkey/remove" if allows_passkeys(site) => passkey_remove(visitor, site, ask, &fields),
        "/_azl/auth/key/start" if mode == Mode::Keys => key_start(site, ask),
        "/_azl/auth/key/finish" if mode == Mode::Keys => key_finish(visitor, site, ask, &fields),
        _ => error(404, "not-found", now),
    }
}

/// What the script is told about the visitor.
fn described(sealed: &str, ends: u64, claims: &Map<String, Value>, name: &str, now: u64) -> Value {
    json!({"signedIn": true, "token": sealed, "expiresIn": ends.saturating_sub(now), "user": claims, "name": name})
}

fn token(visitor: &Visitor, site: &Site, ask: &Ask<'_>) -> Response {
    let nobody = || answer(200, &json!({"signedIn": false, "mode": site.settings().mode.word()}), ask.now);
    let Some(session) = visitor.session(site, ask.cookie(SESSION_COOKIE), ask.now) else { return nobody() };
    match visitor.token(site, &session, ask.now) {
        Ok(Some((sealed, ends, claims))) => answer(200, &described(&sealed, ends, &claims, &session.name, ask.now), ask.now),
        Ok(None) => {
            let mut response = nobody();
            response.headers.push(cookie(SESSION_COOKIE, "", 0));
            response
        }
        Err(trouble) => troubled(visitor, ask, &trouble),
    }
}

/// The JSON answer to a trouble.
fn troubled(visitor: &Visitor, ask: &Ask<'_>, trouble: &Trouble) -> Response {
    let (status, code) = trouble_status(trouble);
    let mut response = error(status, code, ask.now);
    after_trouble(visitor, &mut response, trouble);
    response
}

/// The browser of the request, when somebody has signed in there before.
fn known(site: &Site, ask: &Ask<'_>) -> Option<Known> {
    let value = site.ring.open(Purpose::Known, ask.cookie(KNOWN_COOKIE)?, ask.now)?;
    let known = Known { device: part(&value, "d").to_string(), subject: part(&value, "u").to_string() };
    (value.get("e").and_then(Value::as_u64).is_some_and(|end| ask.now < end) && !known.device.is_empty()).then_some(known)
}

/// Begins the session of `person` and answers: the cookies, and the way on.
fn signed_in(visitor: &Visitor, site: &Site, ask: &Ask<'_>, person: Person, json: bool, to: &str) -> Response {
    let subject = person.subject.clone();
    let trouble = |trouble: &Trouble| if json { troubled(visitor, ask, trouble) } else { troubled_page(visitor, site, ask, trouble) };
    let (session, sealed) = match visitor.begin(site, person, ask.address, ask.now) {
        Ok(begun) => begun,
        Err(why) => return trouble(&why),
    };
    let mut response = if json {
        match visitor.token(site, &session, ask.now) {
            Ok(Some((token, ends, claims))) => {
                let mut value = described(&token, ends, &claims, &session.name, ask.now);
                value["to"] = json!(to);
                answer(200, &value, ask.now)
            }
            Ok(None) => return error(503, "away", ask.now),
            Err(why) => return trouble(&why),
        }
    } else {
        go(to, ask.now)
    };
    response.headers.push(cookie(SESSION_COOKIE, &sealed, session.ends - ask.now));
    response.headers.push(cookie(FLOW_COOKIE, "", 0));
    // Only passwords and mails can be used up by strangers, so only their people have a browser that is known.
    if site.settings().mode == Mode::Users && known(site, ask).is_none_or(|known| known.subject != subject) {
        let sealed = random(16).map_err(|_| ()).and_then(|device| site.ring.seal(Purpose::Known, &json!({"d": device, "u": subject, "e": ask.now + KNOWN_SECONDS}), ask.now).map_err(|_| ()));
        if let Ok(sealed) = sealed {
            response.headers.push(cookie(KNOWN_COOKIE, &sealed, KNOWN_SECONDS));
        }
    }
    response
}

/// Whether the site signs its own users in by a link in a mail.
fn offers_mail(site: &Site) -> bool {
    let settings = site.settings();
    settings.mode == Mode::Users && settings.mail.is_some() && settings.users.as_ref().is_some_and(|users| users.email_link.is_some())
}

fn password(visitor: &Visitor, site: &Site, ask: &Ask<'_>, fields: &Fields) -> Response {
    let (login, secret, to) = (fields.text("login").trim(), fields.text("password"), own_path(fields.values.get("to").and_then(Value::as_str)));
    let refuse = |status: u16, code: &'static str, minutes: u64| {
        if fields.json {
            return error(status, code, ask.now);
        }
        let shown = page::Shown {
            to: &to,
            password: true,
            mail: offers_mail(site),
            login,
            wrong: Some((code, minutes)),
            ..page::Shown::default()
        };
        page::sign_in(&ask.words, site.title(), &shown, status, ask.now)
    };
    if login.is_empty() || login.len() > 254 || secret.is_empty() || secret.len() > azul_crypto::compat_password::MAX_PASSWORD_BYTES {
        return refuse(401, "wrong", 0);
    }
    match visitor.password(site, login, secret, ask.address, known(site, ask).as_ref(), ask.now) {
        Ok(Some(row)) => {
            let person = Person { subject: subject_of(site, &row), claims: claims_of_row(&row), name: login.to_string(), mark: mark_of(site, &row) };
            signed_in(visitor, site, ask, person, fields.json, &to)
        }
        Ok(None) => refuse(401, "wrong", 0),
        Err(trouble) => {
            let (status, code) = trouble_status(&trouble);
            let mut response = refuse(status, code, if let Trouble::Wait(seconds) = &trouble { seconds.div_ceil(60) } else { 0 });
            after_trouble(visitor, &mut response, &trouble);
            response
        }
    }
}

/// A link by mail. The answer is the same whether there is an account or not, and it does not wait for the lookup or the mail.
fn ask_for_mail(visitor: &Arc<Visitor>, site: &Arc<Site>, ask: &Ask<'_>, fields: &Fields) -> Response {
    let now = ask.now;
    let email = fields.text("email").trim().to_string();
    if !offers_mail(site) {
        return error(404, "not-found", now);
    }
    let secret = match random(16) {
        Ok(secret) => secret,
        Err(trouble) => return troubled(visitor, ask, &trouble),
    };
    if super::access::mail_address(&email) {
        // No exception for a known browser here: it could send mails to everybody.
        if let Err(seconds) = locked(&visitor.throttle).enter(&throttle::MAIL, &email.to_lowercase(), ask.address, None, now) {
            let trouble = Trouble::Wait(seconds);
            return if fields.json { troubled(visitor, ask, &trouble) } else { troubled_page(visitor, site, ask, &trouble) };
        }
        let to = own_path(fields.values.get("to").and_then(Value::as_str));
        let bound = azlin_sdt::text::hex(&blake3_256(secret.as_bytes()));
        let (own, own_site, origin, words, host) = (Arc::clone(visitor), Arc::clone(site), ask.origin.clone(), ask.words, ask.host.to_string());
        let spawned = std::thread::Builder::new().name("azl-mail".to_string()).spawn(move || crate::fault::hold(&azlin_contain::Wall::new(), "one mail with a sign-in link", || {
            let Some(_place) = Place::wait(&own.mailing, MOST_MAILING, MAILING_WAIT) else {
                own.note("access: a mail with a sign-in link was not sent: too many are on their way".to_string());
                return;
            };
            if let Err(why) = send_link(&own, &own_site, &email, &to, &bound, &origin, &host, &words, now) {
                own.note(format!("access: the mail with a sign-in link: {why}"));
            }
        }));
        if spawned.is_err() {
            visitor.note("access: no thread for a mail".to_string());
        }
    }
    let flow = json!({"k": "mail", "s": secret, "e": now + super::TOKEN_SECONDS});
    let mut response = if fields.json { answer(200, &json!({"sent": true}), now) } else { page::message(&ask.words, site.title(), 200, "link-sent", now) };
    match site.ring.seal(Purpose::Flow, &flow, now) {
        Ok(sealed) => response.headers.push(cookie(FLOW_COOKIE, &sealed, super::TOKEN_SECONDS)),
        Err(why) => visitor.note(format!("access: {why}")),
    }
    response
}

#[allow(clippy::too_many_arguments)]
fn send_link(visitor: &Visitor, site: &Site, email: &str, to: &str, bound: &str, origin: &str, host: &str, words: &Words, now: u64) -> Result<(), String> {
    let (Some(people), Some(server)) = (&site.people, &site.settings().mail) else { return Ok(()) };
    let Some(row) = people.by_email(email, now).map_err(|error| error.to_string())? else { return Ok(()) };
    // The mail goes to the address in the table, not to the one that was typed: a database may take two spellings for one.
    let Some(address) = row.email.as_deref().filter(|address| super::access::mail_address(address)) else { return Ok(()) };
    let id = random(16).map_err(|_| "no random source".to_string())?;
    let link = json!({"j": id, "u": claims_of_row(&row).get("user.id"), "n": address, "s": bound, "to": to, "e": now + super::TOKEN_SECONDS});
    let sealed = site.ring.seal(Purpose::Mail, &link, now)?;
    let text = super::mail::message(server, address, host, &format!("{origin}/_azl/auth/mail?t={sealed}"), words, &id, now);
    (visitor.outside.mail)(server, address, &text)
}

/// The state of a sign-in that this browser began, of the kind `kind`.
fn flow(site: &Site, ask: &Ask<'_>, kind: &str) -> Option<Value> {
    let value = site.ring.open(Purpose::Flow, ask.cookie(FLOW_COOKIE)?, ask.now)?;
    let good = value.get("k").and_then(Value::as_str) == Some(kind) && value.get("e").and_then(Value::as_u64).is_some_and(|end| ask.now < end);
    good.then_some(value)
}

fn part<'a>(value: &'a Value, name: &str) -> &'a str {
    value.get(name).and_then(Value::as_str).unwrap_or("")
}

fn from_mail(visitor: &Visitor, site: &Site, ask: &Ask<'_>) -> Response {
    let old = || page::message(&ask.words, site.title(), 410, "link-old", ask.now);
    let Some(link) = ask.parameter("t").and_then(|sealed| site.ring.open(Purpose::Mail, &sealed, ask.now)) else { return old() };
    let ends = link.get("e").and_then(Value::as_u64).unwrap_or(0);
    // The link opens in the browser that asked for it: a program that looks at mails uses nothing up, and nobody is signed in by a link
    // that somebody else sent.
    let Some(begun) = flow(site, ask, "mail") else { return old() };
    let bound = azlin_sdt::text::hex(&blake3_256(part(&begun, "s").as_bytes()));
    if ask.now >= ends || site.settings().mode != Mode::Users || !ct_eq(bound.as_bytes(), part(&link, "s").as_bytes()) {
        return old();
    }
    let id = match link.get("u") {
        Some(Value::Number(number)) => number.as_i64().map(BindValue::Int),
        Some(Value::String(text)) => Some(BindValue::Text(text.clone())),
        _ => None,
    };
    let (Some(id), Some(people)) = (id, &site.people) else { return old() };
    match people.by_id(&id, ask.now) {
        // The address may have been changed since the mail was sent.
        // `once` counts on this server: on another one of the network the link works once more, in the browser that asked for it.
        Ok(Some(row)) if row.email.as_deref() == Some(part(&link, "n")) && visitor.once("mail", part(&link, "j"), ends, ask.now) => {
            let person = Person { subject: subject_of(site, &row), claims: claims_of_row(&row), name: part(&link, "n").to_string(), mark: mark_of(site, &row) };
            signed_in(visitor, site, ask, person, false, &own_path(Some(part(&link, "to"))))
        }
        Ok(_) => old(),
        Err(error) => troubled_page(visitor, site, ask, &Trouble::Away(format!("the user table: {error}"))),
    }
}

fn redirect_of(ask: &Ask<'_>) -> String {
    format!("{}/_azl/auth/callback", ask.origin)
}

fn to_provider(visitor: &Visitor, site: &Site, ask: &Ask<'_>) -> Response {
    let settings = site.settings();
    let Some(provider) = settings.idp.as_ref().filter(|_| matches!(settings.mode, Mode::Idp | Mode::Team)) else { return error(404, "not-found", ask.now) };
    let started = (|| -> Result<(String, String), Trouble> {
        let begun = idp::Flow { state: random(16)?, nonce: random(16)?, verifier: random(32)? };
        let out = (visitor.outside.provider)(provider, ask.now).map_err(Trouble::Away)?;
        let address = site.provider.start(provider, &*out, &redirect_of(ask), &begun, ask.now).map_err(Trouble::Away)?;
        let value = json!({"k": "idp", "s": begun.state, "n": begun.nonce, "v": begun.verifier, "to": own_path(ask.parameter("to").as_deref()), "e": ask.now + FLOW_SECONDS});
        Ok((address, site.ring.seal(Purpose::Flow, &value, ask.now).map_err(Trouble::Away)?))
    })();
    match started {
        Ok((address, sealed)) => {
            let mut response = go(&address, ask.now);
            response.headers.push(cookie(FLOW_COOKIE, &sealed, FLOW_SECONDS));
            response
        }
        Err(Trouble::Away(why)) => troubled_page(visitor, site, ask, &Trouble::Away(format!("the identity provider: {why}"))),
        Err(trouble) => troubled_page(visitor, site, ask, &trouble),
    }
}

fn from_provider(visitor: &Visitor, site: &Site, ask: &Ask<'_>) -> Response {
    let settings = site.settings();
    let failed = |status: u16, name: &'static str| {
        let mut response = page::message(&ask.words, site.title(), status, name, ask.now);
        response.headers.push(cookie(FLOW_COOKIE, "", 0));
        response
    };
    let Some(provider) = settings.idp.as_ref().filter(|_| matches!(settings.mode, Mode::Idp | Mode::Team)) else { return error(404, "not-found", ask.now) };
    let Some(begun) = flow(site, ask, "idp") else { return failed(410, "link-old") };
    let state = ask.parameter("state").unwrap_or_default();
    // RFC 9207: a provider that says who answers must be the one that was asked.
    let other = ask.parameter("iss").is_some_and(|issuer| issuer != provider.issuer);
    if !ct_eq(state.as_bytes(), part(&begun, "s").as_bytes()) || other || visitor.taken("provider", &state) {
        return failed(410, "link-old");
    }
    let Some(code) = ask.parameter("code").filter(|code| !code.is_empty() && code.len() <= 4_096) else { return failed(403, "not-allowed") };
    // A code that is made up costs the provider a call, so an address has only so many.
    let done = match locked(&visitor.throttle).enter(&throttle::PROVIDER, "", ask.address, None, ask.now) {
        Ok(done) => done,
        Err(seconds) => return troubled_page(visitor, site, ask, &Trouble::Wait(seconds)),
    };
    let secrets = idp::Flow { state: state.clone(), nonce: part(&begun, "n").to_string(), verifier: part(&begun, "v").to_string() };
    let checked = (visitor.outside.provider)(provider, ask.now).and_then(|out| site.provider.finish(provider, &*out, &redirect_of(ask), &secrets, &code, ask.now));
    let token = match checked {
        Ok(token) => token,
        Err(why) => {
            visitor.note(format!("access: the identity provider: {why}"));
            return failed(503, "away");
        }
    };
    locked(&visitor.throttle).succeeded(&done);
    // Used up only now that it is good: what does not check takes no room from the ones that do.
    if !visitor.once("provider", &state, ask.now + FLOW_SECONDS, ask.now) {
        return failed(410, "link-old");
    }
    let text = |name: &str| token.claim(name).and_then(Value::as_str).unwrap_or("").to_string();
    let (subject, claims, name) = if settings.mode == Mode::Team {
        let Some(member) = idp::member(provider, &settings.team, token.claims()) else { return failed(403, "not-allowed") };
        (site.ring.subject(&[b"team", member.id.as_bytes()]), claims_of_member(member), member.name.clone())
    } else {
        let subject = site.ring.subject(&[b"idp", provider.issuer.as_bytes(), token.subject.as_bytes()]);
        let mut claims = idp::mapped(provider, token.claims());
        claims.insert("user.id".to_string(), json!(subject));
        let name = [text("name"), text("preferred_username"), text("email")].into_iter().find(|name| !name.is_empty()).unwrap_or_default();
        (subject, claims, name)
    };
    signed_in(visitor, site, ask, Person { subject, claims, name, mark: String::new() }, false, &own_path(Some(part(&begun, "to"))))
}

/// Whom an invitation is for: its id, and the subject that the passkey will have.
fn invited(visitor: &Visitor, site: &Site, sealed: &str, now: u64) -> Option<(String, Option<String>, String)> {
    let value = site.ring.open(Purpose::Invite, sealed, now)?;
    let id = part(&value, "j").to_string();
    if id.is_empty() || value.get("e").and_then(Value::as_u64).is_none_or(|end| now >= end) || locked(&visitor.journal).invite_used(&id) {
        return None;
    }
    match (site.settings().mode, value.get("m").and_then(Value::as_str)) {
        (Mode::Team, Some(member)) => {
            let member = site.settings().team.iter().find(|known| known.id == member)?;
            Some((id, Some(site.ring.subject(&[b"team", member.id.as_bytes()])), member.name.clone()))
        }
        (Mode::Passkeys, None) => Some((id, None, String::new())),
        _ => None,
    }
}

fn passkey_start(visitor: &Visitor, site: &Site, ask: &Ask<'_>, fields: &Fields) -> Response {
    let now = ask.now;
    let kind = fields.text("for");
    let session = match visitor.current(site, ask.cookie(SESSION_COOKIE), now) {
        Ok(session) => session,
        Err(trouble) => return troubled(visitor, ask, &trouble),
    };
    let sealed = fields.text("invite");
    // The session that adds a device has to be there still when the device answers: a sign-out in between ends this too.
    let mut adding = String::new();
    let (subject, invite, name) = match (kind, &session) {
        ("in", _) => (String::new(), "-".to_string(), String::new()),
        // An invitation is for the person it names, whoever is signed in in this browser.
        ("new", _) if !sealed.is_empty() => {
            let Some((id, subject, name)) = invited(visitor, site, sealed, now) else { return error(410, "invite-old", now) };
            (subject.unwrap_or_default(), id, name)
        }
        ("new", Some(session)) => {
            // A passkey outlives the session, so a cookie alone that somebody took does not make one.
            if now >= session.began.saturating_add(FRESH_SECONDS) {
                return error(403, "again", now);
            }
            adding.clone_from(&session.id);
            (session.subject.clone(), "-".to_string(), session.name.clone())
        }
        ("new", None) if site.settings().mode == Mode::Passkeys && site.settings().signup == Signup::Open => {
            // An account costs a stranger nothing, so an address makes only so many.
            if let Err(seconds) = locked(&visitor.throttle).enter(&throttle::NEW_ACCOUNT, "", ask.address, None, now) {
                return troubled(visitor, ask, &Trouble::Wait(seconds));
            }
            (String::new(), "-".to_string(), String::new())
        }
        ("new", None) => return error(403, "not-allowed", now),
        _ => return error(400, "body", now),
    };
    let made = (|| -> Result<(String, String, String), Trouble> {
        let challenge = random(32)?;
        // A new person is a random name that says nothing.
        let subject = if kind == "new" && subject.is_empty() { random(16)? } else { subject };
        let value = json!({"k": "passkey", "for": kind, "c": challenge, "u": subject, "j": invite, "i": adding, "e": now + FLOW_SECONDS});
        Ok((challenge, subject, site.ring.seal(Purpose::Flow, &value, now).map_err(Trouble::Away)?))
    })();
    match made {
        Ok((challenge, subject, sealed)) => {
            let shown = if name.is_empty() { site.title().to_string() } else { name };
            let held: Vec<String> = locked(&visitor.journal).passkeys_of(&subject).map(|(id, _)| base64url(id)).collect();
            let mut response = answer(200, &json!({"challenge": base64url(challenge.as_bytes()), "rpId": ask.host, "rpName": site.title(), "userId": base64url(subject.as_bytes()), "userName": shown, "known": held}), now);
            response.headers.push(cookie(FLOW_COOKIE, &sealed, FLOW_SECONDS));
            response
        }
        Err(trouble) => troubled(visitor, ask, &trouble),
    }
}

fn passkey_finish(visitor: &Visitor, site: &Site, ask: &Ask<'_>, fields: &Fields) -> Response {
    let now = ask.now;
    let refuse = |code: &str| error(403, code, now);
    let Some(begun) = flow(site, ask, "passkey") else { return refuse("passkey-failed") };
    let challenge = part(&begun, "c");
    let (Some(id), Some(client), Some(auth)) = (fields.bytes("id"), fields.bytes("clientData"), fields.bytes("authData")) else { return error(400, "body", now) };
    let done = match locked(&visitor.throttle).enter(&throttle::PROOF, &base64url(&id), ask.address, None, now) {
        Ok(done) => done,
        Err(seconds) => return troubled(visitor, ask, &Trouble::Wait(seconds)),
    };
    let expected = azlin_webauthn::Expected { rp_id: ask.host, origin: &ask.origin, challenge: challenge.as_bytes(), user_verified: true };
    let to = own_path(fields.values.get("to").and_then(Value::as_str));
    // The answer is checked first and the challenge used up then: an answer that is made up takes no room from a real one.
    let once = || visitor.once("passkey", challenge, now + FLOW_SECONDS, now);
    let adding = part(&begun, "i");
    let subject = if part(&begun, "for") == "in" {
        let Some(key) = locked(&visitor.journal).passkey(&id).cloned() else { return refuse("not-allowed") };
        let signature = fields.bytes("signature").unwrap_or_default();
        match azlin_webauthn::verify_assertion_of(&key.public, &azlin_webauthn::Assertion { auth_data: &auth, client_data_json: &client, signature_der: &signature }, &expected) {
            Ok(flags) if once() && visitor.counts_on(&id, flags.sign_count) => key.subject,
            _ => return refuse("passkey-failed"),
        }
    } else {
        let algorithm = fields.values.get("alg").and_then(Value::as_i64).unwrap_or(0);
        let public = fields.bytes("key").unwrap_or_default();
        if azlin_webauthn::check_registration_of(&client, &auth, &public, algorithm, &expected).is_err() {
            return refuse("passkey-failed");
        }
        let (subject, invite) = (part(&begun, "u").to_string(), part(&begun, "j").to_string());
        if !adding.is_empty() {
            match visitor.current(site, ask.cookie(SESSION_COOKIE), now) {
                Ok(Some(session)) if session.id == adding => {}
                Ok(_) => return refuse("again"),
                Err(trouble) => return troubled(visitor, ask, &trouble),
            }
        }
        if let Err(seconds) = locked(&visitor.throttle).enter(&throttle::DEVICE, &subject, ask.address, None, now) {
            return troubled(visitor, ask, &Trouble::Wait(seconds));
        }
        if !once() {
            return refuse("passkey-failed");
        }
        let key = Passkey { subject: subject.clone(), public, made: now, invite, name: fields.text("name").to_string() };
        match visitor.change(&site.store, |journal| journal.add_passkey(&id, key, now)) {
            Ok(Ok(())) => subject,
            Ok(Err(code)) => return refuse(code),
            Err(trouble) => return troubled(visitor, ask, &trouble),
        }
    };
    locked(&visitor.throttle).succeeded(&done);
    // A visitor who adds a device stays in the session of before.
    if !adding.is_empty() {
        return answer(200, &json!({"signedIn": true, "to": to}), now);
    }
    let (claims, name) = if site.settings().mode == Mode::Team {
        let Some(member) = site.member(&subject) else { return refuse("not-allowed") };
        (claims_of_member(member), member.name.clone())
    } else {
        (Map::from_iter([("user.id".to_string(), json!(subject))]), String::new())
    };
    signed_in(visitor, site, ask, Person { subject, claims, name, mark: String::new() }, true, &to)
}

fn passkey_remove(visitor: &Visitor, site: &Site, ask: &Ask<'_>, fields: &Fields) -> Response {
    let session = match visitor.current(site, ask.cookie(SESSION_COOKIE), ask.now) {
        Ok(Some(session)) => session,
        Ok(None) => return error(401, "sign-in", ask.now),
        Err(trouble) => return troubled(visitor, ask, &trouble),
    };
    let Some(id) = fields.bytes("id") else { return error(400, "body", ask.now) };
    if let Err(seconds) = locked(&visitor.throttle).enter(&throttle::DEVICE, &session.subject, ask.address, None, ask.now) {
        let trouble = Trouble::Wait(seconds);
        return if fields.json { troubled(visitor, ask, &trouble) } else { troubled_page(visitor, site, ask, &trouble) };
    }
    match visitor.change(&site.store, |journal| journal.remove_passkey(&id, &session.subject, ask.now)) {
        Ok(Ok(())) if fields.json => answer(200, &json!({"removed": true}), ask.now),
        Ok(Ok(())) => go("/_azl/auth/account", ask.now),
        Ok(Err(code)) if fields.json => error(403, code, ask.now),
        Ok(Err(code)) => page::message(&ask.words, site.title(), 403, if code == "passkey-last" { "passkey-last" } else { "passkey-failed" }, ask.now),
        Err(trouble) if fields.json => troubled(visitor, ask, &trouble),
        Err(trouble) => troubled_page(visitor, site, ask, &trouble),
    }
}

fn key_start(site: &Site, ask: &Ask<'_>) -> Response {
    let sealed = random(16).ok().and_then(|id| site.ring.seal(Purpose::Challenge, &json!({"j": id, "e": ask.now + CHALLENGE_SECONDS}), ask.now).ok());
    match sealed {
        Some(sealed) => answer(200, &json!({"challenge": sealed, "domain": KEY_DOMAIN, "site": site.ring.access().site}), ask.now),
        None => error(503, "away", ask.now),
    }
}

/// The text that a native app signs under [`KEY_DOMAIN`]: the site and the challenge, so that a signature for one site is none for another.
#[must_use]
pub fn key_message(site: &str, challenge: &str) -> Vec<u8> {
    format!("{site}\n{challenge}").into_bytes()
}

/// A native app shows that it holds a key: the person is the key, by a hash of it.
fn key_finish(visitor: &Visitor, site: &Site, ask: &Ask<'_>, fields: &Fields) -> Response {
    let now = ask.now;
    let refused = || error(403, "key-failed", now);
    let challenge = fields.text("challenge");
    let Some(value) = site.ring.open(Purpose::Challenge, challenge, now) else { return refused() };
    let ends = value.get("e").and_then(Value::as_u64).unwrap_or(0);
    if now >= ends {
        return refused();
    }
    let policy = Policy::strongest().at(now);
    let public = unhex_vec(fields.text("public")).unwrap_or_default();
    let subject = site.ring.subject(&[b"key", &public]);
    let done = match locked(&visitor.throttle).enter(&throttle::PROOF, &subject, ask.address, None, now) {
        Ok(done) => done,
        Err(seconds) => return troubled(visitor, ask, &Trouble::Wait(seconds)),
    };
    let (Ok(keys), Some(set)) = (VerifyKeys::from_bytes(SUITE_STRONG_1024, &public), unhex_vec(fields.text("signature")).and_then(|bytes| SigSet::from_bytes(&bytes, &policy.limits).ok())) else { return refused() };
    let good = set.suite == keys.suite && sig::verify(&policy, &keys, KEY_DOMAIN, &key_message(&site.ring.access().site, challenge), &set).is_verified();
    if !good || !visitor.once("key", part(&value, "j"), ends, now) {
        return refused();
    }
    locked(&visitor.throttle).succeeded(&done);
    let claims = Map::from_iter([("user.id".to_string(), json!(subject))]);
    signed_in(visitor, site, ask, Person { subject, claims, name: String::new(), mark: String::new() }, true, "/")
}

fn sign_out(visitor: &Visitor, site: &Site, ask: &Ask<'_>, fields: &Fields) -> Response {
    let everywhere = match fields.values.get("everywhere") {
        Some(Value::Bool(flag)) => *flag,
        Some(Value::String(text)) => text == "1",
        _ => false,
    };
    if let Some(session) = Visitor::session_to_end(site, ask.cookie(SESSION_COOKIE), ask.now) {
        // A session that is not ended here would still open the site for whoever has the cookie. The visitor hears that, and can try again.
        if !visitor.sign_out(site, &session, everywhere, ask.now) {
            return if fields.json { error(503, "sign-out-failed", ask.now) } else { page::message(&ask.words, site.title(), 503, "sign-out-failed", ask.now) };
        }
    }
    let mut response = if fields.json { answer(200, &json!({"signedIn": false}), ask.now) } else { go("/", ask.now) };
    response.headers.push(cookie(SESSION_COOKIE, "", 0));
    response
}

#[cfg(test)]
#[path = "front_test.rs"]
mod tests;
