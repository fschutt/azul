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
//! versions count ([`desk`]; the last ones that were live before are among them, [`before`]): the list of a version has to have that hash, and each
//! file the hash that the list names.
//!
//! After a break-in a worker of somebody else may live on in the browsers of visitors, at an address of its own, and it decides what they see of the
//! site. No page can get past it, but the browser itself asks the server for the script of that worker after each page. So after the owner's word `clean`
//! the first such request of a browser is answered with `Clear-Site-Data: "storage"` ([`cleared`]): the browser then removes every worker of the site and
//! all that its pages have written there, but no cookie. A worker that the site has of its own comes back with the next page.
//!
//! The owner's word ([`switch::Order`]) comes to the proxy as a signed record.

#[cfg(feature = "server")]
pub mod before;
#[cfg(feature = "server")]
pub mod desk;
pub mod list;
pub mod switch;

use std::sync::{Arc, OnceLock};

use azul_crypto::compat::sha256;

use crate::{
    http::{self, Body, Method, Request, Response},
    site::Site,
};

#[cfg(feature = "server")]
pub use desk::{answer, cleared, farewell, head_lines, mark, Desk};

/// The paths of this module, and the folders whose files a version holds for the browser.
pub const VERSION_PATH: &str = "/_azl/version";
pub const WORKER_PATH: &str = "/_azl/sw.js";
pub const START_PATH: &str = "/_azl/start.js";
const LIST_DIR: &str = "/_azl/m/";
static FILE_DIRS: [&str; 2] = ["/_azl/rt/", "/_azl/app/"];
/// The folders of a version whose files the browser loads to run the site: always in memory, whatever their size.
pub static RUNTIME: [&str; 3] = ["_azl/rt/", "_azl/app/", "_azl/sw"];
/// The hexadecimal digits of the name of a version.
pub const VERSION_DIGITS: usize = 32;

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
/// (`.toml`) in these folders is for the proxy ([`is_runtime`]).
#[must_use]
pub fn is_file(path: &str) -> bool {
    FILE_DIRS.iter().any(|dir| path.starts_with(dir)) && is_plain(path) && is_runtime(path.trim_start_matches('/'))
}

/// Whether a file is one that the browser needs to run the site.
#[must_use]
pub fn is_runtime(path: &str) -> bool {
    RUNTIME.iter().any(|folder| path.starts_with(folder)) && !path.ends_with(".toml")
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

/// The version that `text`, the value of the header `Azl-Version`, names.
#[must_use]
pub fn version_of(text: &str) -> Option<String> {
    let text = text.trim();
    (text.len() == VERSION_DIGITS && text.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))).then(|| text.to_string())
}
