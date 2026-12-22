//! What the browser of a visitor needs to keep a site: the service worker, the page script, the list of a version and the one small answer
//! that says which version is current (PAGES-NEXT, "The cache in the visitor's browser"). One worker serves PHP sites and packed Azul apps;
//! its files are `libs/php-client/web/`.
//!
//! | Path | What | Kept by a browser |
//! |---|---|---|
//! | `/_azl/version` | `{"v": VERSION}`; `"kill"` when the owner says so; `"server": true` for a visitor with a session | asked each time (`no-cache`, a tag) |
//! | `/_azl/sw.js` | the worker, or the one that removes itself | asked each time |
//! | `/_azl/start.js` | the page script | asked each time |
//! | `/_azl/m/VERSION.json` | the files of the version with their hashes ([`list`]) | one year |
//!
//! A site that has nothing for a browser to keep answers `/_azl/sw.js` with the worker that removes itself, always: a browser that was here
//! when the site had a worker asks for it, and a 404 would leave the old one in place for good.
//!
//! A request with the header `Azl-Version` is for a file of that version. It is answered from the version when this proxy still holds it (the
//! live one, the one before, the two of a share), so a tab goes on with the files it began with, and a new version is loaded whole while
//! another one is live.
//!
//! The worker trusts what it gets over TLS from its own origin. The owner's word ([`switch::Switch`]) comes to the proxy as a signed record.

pub mod list;
pub mod switch;

use std::sync::{Arc, OnceLock, PoisonError, RwLock};

use azlin_sdt::sitemeta_run::glob_matches;
use azul_crypto::compat::sha256;

use crate::{
    http::{self, Body, Method, Request, Response},
    rollout::{self, Chosen, Visit},
    server::Shared,
    site::{Route, Site},
};

use self::switch::Switch;

/// The worker, the page script, and the worker that takes everything away.
pub static WORKER: &str = include_str!("../../../php-client/web/sw.js");
pub static START: &str = include_str!("../../../php-client/web/start.js");
pub static OFF: &str = include_str!("../../../php-client/web/off.js");

/// The paths of this module, and the folders whose files a version holds for the browser.
pub const VERSION_PATH: &str = "/_azl/version";
pub const WORKER_PATH: &str = "/_azl/sw.js";
pub const START_PATH: &str = "/_azl/start.js";
const LIST_DIR: &str = "/_azl/m/";
static FILE_DIRS: [&str; 2] = ["/_azl/rt/", "/_azl/app/"];
/// The hexadecimal digits of the name of a version.
pub const VERSION_DIGITS: usize = 32;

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
    pub list: Kept,
}

impl Client {
    /// The list of `site`, `None` when a browser keeps nothing of it.
    #[must_use]
    pub fn of(site: &Site) -> Option<Client> {
        let text = list::of(site)?;
        let mut version = azlin_sdt::text::hex(&sha256(text.as_bytes()));
        version.truncate(VERSION_DIGITS);
        Some(Client { version, list: Kept::new(text) })
    }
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

/// What the proxy holds for the browsers of one site besides its versions: the three scripts, packed once, and the owner's word.
#[derive(Debug)]
pub struct Desk {
    worker: Kept,
    start: Kept,
    off: Kept,
    switch: RwLock<Switch>,
}

impl Default for Desk {
    fn default() -> Desk {
        Desk { worker: Kept::new(WORKER), start: Kept::new(START), off: Kept::new(OFF), switch: RwLock::default() }
    }
}

impl Desk {
    #[must_use]
    pub fn switch(&self) -> Switch {
        *self.switch.read().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn set_switch(&self, switch: Switch) {
        *self.switch.write().unwrap_or_else(PoisonError::into_inner) = switch;
    }
}

/// Whether the visitor sends a cookie that may belong to a session at the server: every cookie but the ones of the proxy, and the ones that
/// `app_cache.allow_cookies` calls harmless. Such a visitor gets the pages of a PHP site from the server: PHP in the browser knows neither the session
/// nor, as a rule, the cookie. (A packed app has no pages of the server, so it does not ask.)
fn has_session(site: &Site, cookies: Option<&str>) -> bool {
    let Some(meta) = site.meta.as_deref().filter(|meta| meta.web.php.is_some()) else { return false };
    let harmless = |name: &str| [rollout::BUCKET_COOKIE, rollout::PREVIEW_COOKIE].contains(&name) || meta.app_cache.as_ref().is_some_and(|rule| rule.allow_cookies.iter().any(|allowed| glob_matches(allowed, name)));
    cookies.unwrap_or("").split(';').map(|part| part.split_once('=').map_or(part, |(name, _)| name).trim()).any(|name| !name.is_empty() && !harmless(name))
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

/// The answer for a path of this module, or for a file of a named version. `None`: the request is an ordinary one.
#[must_use]
pub fn answer(shared: &Shared, request: &Request, visit: &Visit<'_>, now: u64) -> Option<(Response, Option<Arc<Site>>)> {
    if !matches!(request.method, Method::Get | Method::Head) {
        return None;
    }
    if let Some(version) = visit.extras.azl_version.as_deref() {
        // The tab names the version it shows. Without it here (it is too old, or it comes from another proxy) the request is an ordinary one, and the
        // script finds by the hash that it got another file.
        // What else lies in the folder of the proxy (the list of statements) is for the proxy, in this version as in the live one.
        let site = shared.held().into_iter().find(|site| site.client().is_some_and(|client| client.version == version)).filter(|_| !crate::relay::route::is_own(&request.path));
        if let Some(site) = site.filter(|site| matches!(site.route(&request.path, None), Route::File { file, status: 200 } if site.gives(&request.path, file))) {
            return Some((http::respond(Some(&site), request, now), Some(site)));
        }
    }
    let path = request.path.as_str();
    if !is_said(path) {
        return None;
    }
    let desk = &shared.desk;
    let switch = desk.switch();
    let on = switch != Switch::Off && shared.held().iter().any(|site| site.client().is_some());
    let response = match path {
        WORKER_PATH => {
            let mut response = (if on { &desk.worker } else { &desk.off }).answer(request, JAVASCRIPT, "no-cache", now);
            response.headers.push(("Service-Worker-Allowed", "/".to_string()));
            response
        }
        START_PATH if on => desk.start.answer(request, JAVASCRIPT, "no-cache", now),
        VERSION_PATH => {
            let (site, cookies) = version_for(shared, request, visit, now);
            let version = site.as_ref().filter(|_| on).and_then(|site| site.client()).map(|client| client.version.clone());
            let text = match version {
                Some(version) => {
                    let kill = if switch == Switch::Reload { ",\"kill\":{\"do\":\"reload\"}" } else { "" };
                    let server = if site.is_some_and(|site| has_session(&site, visit.extras.cookie.as_deref())) { ",\"server\":true" } else { "" };
                    format!("{{\"v\":\"{version}\"{kill}{server}}}")
                }
                None => "{\"kill\":{\"do\":\"off\"}}".to_string(),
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
mod tests;
