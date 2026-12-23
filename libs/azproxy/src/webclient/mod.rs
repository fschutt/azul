//! What the browser of a visitor needs to keep a site: the service worker, the page script, the list of a version and the one small answer
//! that says which version is current (PAGES-NEXT, "The cache in the visitor's browser"). One worker serves PHP sites and packed Azul apps;
//! its files are `libs/php-client/web/`.
//!
//! | Path | What | Kept by a browser |
//! |---|---|---|
//! | `/_azl/version` | `{"v": VERSION}`; `"kill"` and `"clean"` when the owner says so; `"server": true` for a visitor with a session | asked each time (`no-cache`, a tag) |
//! | `/_azl/sw.js` | the worker with the versions of this visitor, or the one that removes itself | asked each time |
//! | `/_azl/start.js` | the page script | asked each time |
//! | `/_azl/m/VERSION.json` | the files of the version with their hashes ([`list`]) | one year |
//!
//! A site that has nothing for a browser to keep answers `/_azl/sw.js` with the worker that removes itself, always: a browser that was here
//! when the site had a worker asks for it, and a 404 would leave the old one in place for good. While no version is loaded nobody knows what the site
//! has: then the two answers are a 503, and a browser goes on with what it kept.
//!
//! A request with the header `Azl-Version` is for a file of that version. It is answered from the version when this proxy still holds it (the
//! live one, the one before, the two of a share, a preview that is on), so a tab goes on with the files it began with, and a new version is loaded
//! whole while another one is live. What the live version closes is closed in every version, and what needs a sign-in is not answered here. The
//! owner's word `off` or `reload` ends it: then every file is the one of the live version.
//!
//! The worker trusts what it gets over TLS from its own origin, and nothing that lies in the caches of the browser: every script of the site can write
//! there, also one that got in through a hole, and what it wrote would go on after the hole is closed. So the proxy writes into the worker which
//! versions count ([`named`]): the list of a version has to have that hash, and each file the hash that the list names.
//!
//! The owner's word ([`switch::Order`]) comes to the proxy as a signed record.

pub mod list;
pub mod switch;

use std::sync::{Arc, OnceLock, PoisonError, RwLock};

use azul_crypto::compat::sha256;

use crate::{
    http::{self, Body, Method, Request, Response},
    rollout::{self, Chosen, Visit},
    server::Shared,
    site::{Route, Site},
};

use self::switch::{Switch, Told};

/// The worker, the page script, and the worker that takes everything away.
pub static WORKER: &str = include_str!("../../../php-client/web/sw.js");
pub static START: &str = include_str!("../../../php-client/web/start.js");
pub static OFF: &str = include_str!("../../../php-client/web/off.js");

/// The lines of the two scripts that the proxy writes anew ([`named`], [`numbered`]).
static WORKER_SITE: &str = "const SITE = { now: \"\", before: [], clean: 0 };";
static START_CLEAN: &str = "const CLEAN = 0;";
/// The most scripts that a site keeps ready: one worker for each version that visitors get, and the page script.
const MADE: usize = 8;

/// The paths of this module, and the folders whose files a version holds for the browser.
pub const VERSION_PATH: &str = "/_azl/version";
pub const WORKER_PATH: &str = "/_azl/sw.js";
pub const START_PATH: &str = "/_azl/start.js";
const LIST_DIR: &str = "/_azl/m/";
static FILE_DIRS: [&str; 2] = ["/_azl/rt/", "/_azl/app/"];
/// The hexadecimal digits of the name of a version.
pub const VERSION_DIGITS: usize = 32;

/// The answer for the version where a browser keeps nothing.
const ALL_OFF: &str = "{\"kill\":{\"do\":\"off\"}}";
const JAVASCRIPT: &str = "text/javascript; charset=utf-8";
const JSON: &str = "application/json";
/// A name that holds the hash of what it names.
const FOREVER: &str = "public, max-age=31536000, immutable";

/// Whether the proxy answers `path` itself and never hands it to the app of the site.
#[must_use]
pub fn is_own(path: &str) -> bool {
    is_said(path) || is_file(path)
}

/// Whether this module makes the answer for `path` by itself: the version, the two scripts, the list of a version.
#[must_use]
pub fn is_said(path: &str) -> bool {
    [VERSION_PATH, WORKER_PATH, START_PATH].contains(&path) || path.starts_with(LIST_DIR) && is_plain(path)
}

/// Whether `path` is written the one way that leads where it says: `/_azl/rt/../../wp-config.php` begins like a file of the runtime and is none.
fn is_plain(path: &str) -> bool {
    crate::edge::as_folder(path).trim_end_matches('/') == path
}

/// Whether `path` is a file of a version that the packager put there for the browser: the runtime and the archive of the site's code. A list
/// (`.toml`) in these folders is for the proxy ([`crate::kept::fixed::is_runtime`]).
#[must_use]
pub fn is_file(path: &str) -> bool {
    FILE_DIRS.iter().any(|dir| path.starts_with(dir)) && is_plain(path) && crate::kept::fixed::is_runtime(path.trim_start_matches('/'))
}

/// What a version has for the browser.
#[derive(Debug)]
pub struct Client {
    /// The first [`VERSION_DIGITS`] digits of the SHA-256 of the list: the name of the version for the browser.
    pub version: String,
    /// All 64 digits.
    digest: String,
    pub list: Kept,
}

impl Client {
    /// The list of `site`, `None` when a browser keeps nothing of it.
    #[must_use]
    pub fn of(site: &Site) -> Option<Client> {
        let text = list::of(site)?;
        let digest = azlin_sdt::text::hex(&sha256(text.as_bytes()));
        Some(Client { version: digest[..VERSION_DIGITS].to_string(), digest, list: Kept::new(text) })
    }
}

/// The line of the worker for a visitor who gets the version `client`. Of the other versions that a tab may still show it says the second half of the
/// hash only: a browser that has the list can check it, and nobody learns here the name by which the proxy gives out the files of an older version.
fn named(shared: &Shared, client: &Client, clean: u64) -> String {
    let mut before: Vec<String> = shared.released().iter().filter_map(|site| site.client()).filter(|other| other.digest != client.digest).map(|other| other.digest[VERSION_DIGITS..].to_string()).collect();
    before.sort_unstable();
    before.dedup();
    format!("const SITE = {{ now: \"{}\", before: {}, clean: {clean} }};", client.digest, serde_json::json!(before))
}

/// The line of the page script.
fn numbered(clean: u64) -> String {
    format!("const CLEAN = {clean};")
}

/// A text that is sent often: with its tag, and packed once.
#[derive(Debug)]
pub struct Kept {
    text: Arc<[u8]>,
    tag: String,
    br: OnceLock<Option<Arc<[u8]>>>,
    gzip: OnceLock<Option<Arc<[u8]>>>,
}

impl Kept {
    #[must_use]
    pub fn new(text: impl Into<String>) -> Kept {
        let text = text.into().into_bytes();
        let tag = azlin_sdt::text::base64url(&sha256(&text)[..16]);
        Kept { text: text.into(), tag, br: OnceLock::new(), gzip: OnceLock::new() }
    }

    fn answer(&self, request: &Request, content_type: &str, cache: &str, now: u64) -> Response {
        let mut response = http::bytes(200, Vec::new(), now);
        response.headers.retain(|(name, _)| !["Content-Type", "Content-Length", "Cache-Control"].contains(name));
        response.headers.push(("Cache-Control", cache.to_string()));
        response.headers.push(("ETag", format!("\"{}\"", self.tag)));
        response.headers.push(("Vary", "Accept-Encoding".to_string()));
        if request.if_none_match.as_deref().is_some_and(|sent| http::etag_matches(sent, &self.tag)) {
            response.status = 304;
            response.send_body = false;
            response.body = Body::None;
            return response;
        }
        let accepted = request.accept_encoding.as_deref().unwrap_or("");
        let packed = |place: &OnceLock<Option<Arc<[u8]>>>, pack: fn(&[u8]) -> azlin_sdt::Result<Vec<u8>>| place.get_or_init(|| pack(&self.text).ok().map(Arc::from)).clone();
        let copy = if http::quality(accepted, "br") > 0.0 {
            packed(&self.br, azlin_sdt::pack::brotli_bytes).map(|bytes| ("br", bytes))
        } else if http::quality(accepted, "gzip") > 0.0 {
            packed(&self.gzip, azlin_sdt::pack::gzip_bytes).map(|bytes| ("gzip", bytes))
        } else {
            None
        };
        let bytes = match copy {
            Some((word, bytes)) => {
                response.headers.push(("Content-Encoding", word.to_string()));
                bytes
            }
            None => Arc::clone(&self.text),
        };
        response.headers.push(("Content-Type", content_type.to_string()));
        response.headers.push(("Content-Length", bytes.len().to_string()));
        response.send_body = request.method == Method::Get;
        response.body = Body::Memory { start: 0, len: bytes.len(), bytes };
        response
    }
}

/// What the proxy holds for the browsers of one site besides its versions: the scripts, packed once, and the owner's word.
#[derive(Debug)]
pub struct Desk {
    /// The worker and the page script with a line of the proxy in them, by that line; the one that was made last is at the end.
    made: RwLock<Vec<(String, Arc<Kept>)>>,
    off: Kept,
    told: RwLock<Told>,
}

impl Default for Desk {
    fn default() -> Desk {
        Desk { made: RwLock::default(), off: Kept::new(OFF), told: RwLock::default() }
    }
}

impl Desk {
    #[must_use]
    pub fn told(&self) -> Told {
        *self.told.read().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn tell(&self, told: Told) {
        *self.told.write().unwrap_or_else(PoisonError::into_inner) = told;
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
    let harmless = |name: &str| [rollout::BUCKET_COOKIE, rollout::PREVIEW_COOKIE].contains(&name) || crate::kept::rules::is_harmless(name, meta.app_cache.as_ref().map_or(&[][..], |rule| rule.allow_cookies.as_slice()));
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
    if shared.desk.told().switch != Switch::On || crate::relay::route::is_own(&request.path) {
        return None;
    }
    let site = shared.open_to_visitors(now).into_iter().find(|site| site.client().is_some_and(|client| client.version == version))?;
    let Route::File { file, status: 200 } = site.route(&request.path, None) else { return None };
    let at = format!("/{}", file.path);
    let live = shared.get();
    let closed = |path: &str| live.as_ref().is_some_and(|live| matches!(live.route(path, None), Route::Denied(_)));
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

/// The version that `text`, the value of the header `Azl-Version`, names.
#[must_use]
pub fn version_of(text: &str) -> Option<String> {
    let text = text.trim();
    (text.len() == VERSION_DIGITS && text.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))).then(|| text.to_string())
}

#[cfg(test)]
#[path = "mod_test.rs"]
pub(crate) mod tests;
