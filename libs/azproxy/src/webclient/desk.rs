//! What the running server says to the browsers that keep a site: the worker and the page script, the version of a visitor, the list of a version,
//! and the files of the version that a tab names.

use std::sync::{Arc, PoisonError, RwLock};

use super::{
    before::{self, Before},
    is_file, is_said,
    switch::{Switch, Told},
    Client, Kept, LIST_DIR, START_PATH, VERSION_DIGITS, VERSION_PATH, WORKER_PATH,
};
use crate::{
    http::{self, Method, Request, Response},
    rollout::{self, Chosen, Visit},
    server::Shared,
    site::{Route, Site},
    store::Store,
};

/// The worker, the page script, and the worker that takes everything away.
pub static WORKER: &str = include_str!("../../../php-client/web/sw.js");
pub static START: &str = include_str!("../../../php-client/web/start.js");
pub static OFF: &str = include_str!("../../../php-client/web/off.js");

/// The lines of the two scripts that the proxy writes anew ([`named`], [`numbered`]).
static WORKER_SITE: &str = "const SITE = { now: \"\", before: [], clean: 0 };";
static START_CLEAN: &str = "const CLEAN = 0;";
/// The most scripts that a site keeps ready: one worker for each version that visitors get, and the page script.
const MADE: usize = 8;

/// The answer for the version where a browser keeps nothing.
const ALL_OFF: &str = "{\"kill\":{\"do\":\"off\"}}";
const JAVASCRIPT: &str = "text/javascript; charset=utf-8";
const JSON: &str = "application/json";
/// A name that holds the hash of what it names.
const FOREVER: &str = "public, max-age=31536000, immutable";

/// The line of the worker for a visitor who gets the version `client`. Of the other versions that a tab may still show it says the second half of the
/// hash only: a browser that has the list can check it, and nobody learns here the name by which the proxy gives out the files of an older version.
fn named(shared: &Shared, client: &Client, clean: u64) -> String {
    let held = shared.released();
    let held = held.iter().filter_map(|site| site.client()).map(|other| other.digest.clone());
    let mut before: Vec<String> = held.chain(shared.desk.before().digests().iter().cloned()).filter(|digest| *digest != client.digest).filter_map(|digest| digest.get(VERSION_DIGITS..).map(str::to_string)).collect();
    before.sort_unstable();
    before.dedup();
    format!("const SITE = {{ now: \"{}\", before: {}, clean: {clean} }};", client.digest, serde_json::json!(before))
}

/// The line of the page script.
fn numbered(clean: u64) -> String {
    format!("const CLEAN = {clean};")
}

/// What the proxy holds for the browsers of one site besides its versions: the scripts, packed once, and the owner's word.
#[derive(Debug)]
pub struct Desk {
    /// The worker and the page script with a line of the proxy in them, by that line; the one that was made last is at the end.
    made: RwLock<Vec<(String, Arc<Kept>)>>,
    off: Kept,
    told: RwLock<Told>,
    before: RwLock<Before>,
}

impl Default for Desk {
    fn default() -> Desk {
        Desk { made: RwLock::default(), off: Kept::new(OFF), told: RwLock::default(), before: RwLock::default() }
    }
}

impl Desk {
    #[must_use]
    pub fn told(&self) -> Told {
        *self.told.read().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn tell(&self, told: Told) {
        *self.told.write().unwrap_or_else(PoisonError::into_inner) = told;
        self.before.write().unwrap_or_else(PoisonError::into_inner).start_clean(told.clean);
    }

    /// The versions that a tab may still show besides the ones that are held.
    #[must_use]
    pub fn before(&self) -> Before {
        self.before.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Visitors have, or had, this version.
    pub fn was_shown(&self, site: &Site) {
        if let Some(client) = site.client() {
            self.before.write().unwrap_or_else(PoisonError::into_inner).add(&client.digest);
        }
    }

    /// What the owner said to the browsers of the site, and which versions they may have, as it is in the state folder: for a site that is opened.
    pub fn recall(&self, store: &Store) {
        *self.before.write().unwrap_or_else(PoisonError::into_inner) = before::load(store);
        self.tell(super::switch::load(store));
    }

    /// `script` with `line` in the place of `place`.
    fn made(&self, script: &str, place: &str, line: String) -> Arc<Kept> {
        let find = |made: &[(String, Arc<Kept>)]| made.iter().find(|(have, _)| *have == line).map(|(_, kept)| Arc::clone(kept));
        if let Some(kept) = find(&self.made.read().unwrap_or_else(PoisonError::into_inner)) {
            return kept;
        }
        let mut made = self.made.write().unwrap_or_else(PoisonError::into_inner);
        if let Some(kept) = find(&made) {
            return kept;
        }
        let kept = Arc::new(Kept::new(script.replacen(place, &line, 1)));
        if made.len() >= MADE {
            made.remove(0);
        }
        made.push((line, Arc::clone(&kept)));
        kept
    }
}

/// Whether the visitor sends a cookie that may belong to a session at the server: every cookie but the ones of the proxy, and the harmless
/// ones ([`crate::kept::rules::is_harmless`]). Such a visitor gets the pages of a PHP site from the server: PHP in the browser knows neither the session
/// nor, as a rule, the cookie. (A packed app has no pages of the server, so it does not ask.)
fn has_session(site: &Site, cookies: Option<&str>) -> bool {
    let Some(meta) = site.meta.as_deref().filter(|meta| meta.web.php.is_some()) else { return false };
    let harmless = |name: &str| [rollout::BUCKET_COOKIE, http::PREVIEW_COOKIE].contains(&name) || crate::kept::rules::is_harmless(name, meta.app_cache.as_ref().map_or(&[][..], |rule| rule.allow_cookies.as_slice()));
    cookies.unwrap_or("").split(';').map(|part| part.split_once('=').map_or(part, |(name, _)| name).trim()).any(|name| !name.is_empty() && !harmless(name))
}

/// The answer for a script that may be the worker of the whole site. No other site needs to read which version this visitor gets.
fn script(kept: &Kept, request: &Request, cache: &str, now: u64) -> Response {
    let mut response = kept.answer(request, JAVASCRIPT, cache, now);
    response.headers.push(("Service-Worker-Allowed", "/".to_string()));
    response.headers.push(("Cross-Origin-Resource-Policy", "same-origin".to_string()));
    response
}

/// The answer while no version of the site is loaded for this visitor, after a start of the proxy for example. Not "off": a browser that hears that throws away
/// what it kept and loads its open pages again.
fn not_yet(request: &Request, now: u64) -> Response {
    let mut response = http::plain(503, "this site is not loaded yet", now);
    response.headers.push(("Retry-After", http::RETRY_SECONDS.to_string()));
    response.send_body = request.method == Method::Get;
    response
}

fn nothing(request: &Request, now: u64) -> Response {
    let mut response = http::plain(404, "not found", now);
    response.send_body = request.method == Method::Get;
    response
}

/// The version of the site that this visitor gets, and the cookies that keep a visitor on one side of a share.
fn version_for(shared: &Shared, request: &Request, visit: &Visit<'_>, now: u64) -> (Option<Arc<Site>>, Vec<String>) {
    // The parameter of a preview link belongs to a page; here it would be a redirect.
    let plain = Request { query: None, ..request.clone() };
    match rollout::choose(shared, &plain, visit, now) {
        Chosen::Serve { site, cookies, .. } => (site, cookies),
        Chosen::Answer(_) => (None, Vec::new()),
    }
}

/// The version that a tab names, when it has the file of `request` and everybody may have it. Without it here (it is too old, or it comes from
/// another proxy) the request is an ordinary one, and the script finds by the hash that it got another file.
fn named_version(shared: &Shared, request: &Request, version: &str, now: u64) -> Option<Arc<Site>> {
    // What else lies in the folder of the proxy (the list of statements) is for the proxy, in this version as in the live one.
    if shared.desk.told().switch != Switch::On || crate::relay::is_own(&request.path) {
        return None;
    }
    let site = shared.open_to_visitors(now).into_iter().find(|site| site.client().is_some_and(|client| client.version == version))?;
    let Route::File { file, status: 200 } = site.route(&request.path, None) else { return None };
    let at = site.address(file);
    let live = shared.get();
    let closed = |path: &str| live.as_ref().is_some_and(|live| matches!(live.route(path, None), Route::Denied(_))) || crate::visitor::front::closed_in(&site, path);
    // The gate judged the address, by the versions that are live. An older one may lead from there to a file that is closed today.
    let given = site.gives(&request.path, file) && !closed(&request.path) && !closed(&at) && crate::visitor::front::is_for_everybody(shared, &at);
    given.then_some(site)
}

/// What a browser is told that kept a site which has a sign-in now, for the two paths by which it asks: to take everything away. The pages of such a
/// site are for who has signed in, and the worker of before would show the old ones for good. `None` for every other request.
#[must_use]
pub fn farewell(shared: &Shared, request: &Request, now: u64) -> Option<Response> {
    if !matches!(request.method, Method::Get | Method::Head) {
        return None;
    }
    match request.path.as_str() {
        WORKER_PATH => Some(script(&shared.desk.off, request, "no-cache", now)),
        VERSION_PATH => Some(Kept::new(ALL_OFF).answer(&Request { accept_encoding: None, ..request.clone() }, JSON, "private, no-cache", now)),
        _ => None,
    }
}

/// The cookie by which a browser says with which clean start it has removed the workers of this site.
pub const CLEAN_COOKIE: &str = "azp-clean";
/// The longest that browsers keep a cookie.
const CLEAN_COOKIE_SECONDS: u64 = 400 * 86_400;

/// What a browser gets that asks for the script of a worker which is not ours, once after each clean start: the word to remove every worker of the
/// site and all that they kept. `None` for every other request. A browser without cookies has no workers.
#[must_use]
pub fn cleared(head: &[u8], mode: &crate::server::Mode, sites: &crate::sites::Sites, server_name: Option<&str>, now: u64) -> Option<Response> {
    // Nearly every request ends here.
    if matches!(mode, crate::server::Mode::Redirect { .. }) || !head.windows(15).any(|part| part.eq_ignore_ascii_case(b"service-worker:")) {
        return None;
    }
    let extras = http::extras(head);
    let request = http::parse(head).ok().filter(|request| extras.service_worker && request.path != WORKER_PATH)?;
    let shared = match mode {
        crate::server::Mode::Tls { .. } => sites.get(server_name?)?,
        _ => match sites.route_plain(request.host.as_deref()) {
            crate::sites::Route::Site(shared) => shared,
            _ => return None,
        },
    };
    let clean = shared.desk.told().clean;
    let has = extras.cookie.as_deref().and_then(|cookies| http::cookie_value(cookies, CLEAN_COOKIE)).and_then(|value| value.parse().ok());
    if clean == 0 || has == Some(clean) {
        return None;
    }
    let mut response = http::plain(404, "this site starts clean: ask again", now);
    response.headers.push(("Clear-Site-Data", "\"storage\"".to_string()));
    response.headers.push(("Set-Cookie", format!("{CLEAN_COOKIE}={clean}; Max-Age={CLEAN_COOKIE_SECONDS}; Path=/; HttpOnly; SameSite=Lax{}", if mode.is_tls() { "; Secure" } else { "" })));
    response.send_body = request.method == Method::Get;
    Some(response)
}

/// The answer for a path of this module, or for a file of a named version. `None`: the request is an ordinary one.
#[must_use]
pub fn answer(shared: &Shared, request: &Request, visit: &Visit<'_>, now: u64) -> Option<(Response, Option<Arc<Site>>)> {
    if !matches!(request.method, Method::Get | Method::Head) {
        return None;
    }
    if let Some(version) = visit.extras.azl_version.as_deref() {
        if let Some(site) = named_version(shared, request, version, now) {
            let mut response = http::respond(Some(&site), request, now);
            // The same address has another file for another version. The runtime and the archive have their hash in their name.
            if !is_file(&request.path) {
                http::make_personal(&mut response);
                response.headers.push(("Vary", "Azl-Version".to_string()));
            }
            return Some((response, Some(site)));
        }
    }
    let path = request.path.as_str();
    if !is_said(path) {
        return None;
    }
    let desk = &shared.desk;
    let Told { switch, clean } = desk.told();
    // The owner may look at a preview of a site that has no live version yet.
    let too_early = || switch != Switch::Off && shared.get().is_none() && version_for(shared, request, visit, now).0.is_none();
    let on = switch != Switch::Off && shared.held().iter().any(|site| site.client().is_some());
    let response = match path {
        WORKER_PATH | VERSION_PATH if too_early() => not_yet(request, now),
        WORKER_PATH => {
            let (site, cookies) = version_for(shared, request, visit, now);
            let mut response = match site.as_ref().filter(|_| on).and_then(|site| site.client()) {
                // `private`: it names the version of this visitor.
                Some(client) => script(&desk.made(WORKER, WORKER_SITE, named(shared, client, clean)), request, "private, no-cache", now),
                None => script(&desk.off, request, "private, no-cache", now),
            };
            response.headers.extend(cookies.into_iter().map(|cookie| ("Set-Cookie", cookie)));
            response
        }
        START_PATH if on => script(&desk.made(START, START_CLEAN, numbered(clean)), request, "no-cache", now),
        VERSION_PATH => {
            let (site, cookies) = version_for(shared, request, visit, now);
            let version = site.as_ref().filter(|_| on).and_then(|site| site.client()).map(|client| client.version.clone());
            let text = match version {
                Some(version) => {
                    let kill = if switch == Switch::Reload { ",\"kill\":{\"do\":\"reload\"}" } else { "" };
                    let clean = if clean == 0 { String::new() } else { format!(",\"clean\":{clean}") };
                    let server = if site.is_some_and(|site| has_session(&site, visit.extras.cookie.as_deref())) { ",\"server\":true" } else { "" };
                    format!("{{\"v\":\"{version}\"{clean}{kill}{server}}}")
                }
                None => ALL_OFF.to_string(),
            };
            // `private`: the answer is this visitor's, a cache in between must not hand it to another one.
            let mut response = Kept::new(text).answer(&Request { accept_encoding: None, ..request.clone() }, JSON, "private, no-cache", now);
            response.headers.extend(cookies.into_iter().map(|cookie| ("Set-Cookie", cookie)));
            response
        }
        _ => {
            let version = path.strip_prefix(LIST_DIR).and_then(|name| name.strip_suffix(".json")).unwrap_or("");
            match shared.held().iter().find_map(|site| site.client().filter(|client| client.version == version).cloned()) {
                Some(client) => client.list.answer(request, JSON, FOREVER, now),
                None => nothing(request, now),
            }
        }
    };
    Some((response, None))
}

/// The two lines that tell the browser which version an HTML page is of: the worker reads the first, the script of the page can read only the
/// second. Empty for a site that has nothing for the browser.
#[must_use]
pub fn head_lines(site: &Site) -> Vec<(&'static str, String)> {
    site.client().map_or_else(Vec::new, |client| vec![("Azl-Version", client.version.clone()), ("Server-Timing", format!("azl;desc=\"{}\"", client.version))])
}

/// Adds [`head_lines`] to the answer for a page. A 304 needs them too: the browser puts its headers over the ones of the copy it has, and without
/// them a page that a deploy did not change would count as one of the version before.
pub fn mark(response: &mut Response, site: &Site, request: &Request) {
    let page = match response.header("Content-Type") {
        Some(kind) => kind.starts_with("text/html"),
        None => response.status == 304 && matches!(site.route(&request.path, request.query.as_deref()), Route::File { file, .. } if file.content_type.starts_with("text/html")),
    };
    if page {
        response.headers.extend(head_lines(site));
    }
}

#[cfg(test)]
#[path = "desk_test.rs"]
pub(crate) mod tests;
