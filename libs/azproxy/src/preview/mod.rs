//! `azproxy preview PATH`: a site on the own computer, before it is deployed. `PATH` is a folder with an `azproxy.json` or a `.sdt` file.
//!
//! The folder is packed by the packager of `azproxy package`, taken as a server takes a file ([`crate::push::accept`]) and answered by the same server
//! ([`crate::server`]), so the redirects, the headers and the closed paths are those that visitors get later. What differs is in this module:
//!
//! - [`watch`] sees that a file changed, [`command`] packs again, and the tab loads the page anew. A folder that cannot be packed changes nothing: the last good
//!   version goes on, and the reason stands in the terminal and in the tab. With `--lan` the tab only says that there is one ([`Preview::failed`]).
//! - Each page ends with one more script, `reload.js`. It is added to the answer; the package never holds it. A `Content-Security-Policy` that would stop it
//!   is opened for this one script ([`policy`]), and the terminal says so.
//! - A preview runs no app, no server function, no statement of a database and no sign-in. Such an address says so by name ([`Cannot`]).
//! - Only a request for this computer is answered (`localhost`, `127.0.0.1`, with `--lan` also the address on the network). A page of the internet whose name was
//!   pointed at 127.0.0.1 sends its own name in `Host`, and gets nothing.
//! - The keys are made for this run and forgotten ([`bench`]). The key of the owner is not asked for.

use std::{
    collections::BTreeSet,
    net::IpAddr,
    sync::{Arc, Mutex, PoisonError, RwLock, RwLockReadGuard},
};

use azlin_sdt::{sitemeta::SiteMeta, sitemeta_run::Program};
use azul_crypto::compat::sha256;
use serde_json::json;

use crate::{
    http::{self, HostSaid, Method, Request, Response},
    server::Shared,
    site::Site,
    sites::{Route, Sites},
    visitor::page::escaped,
};

pub mod bench;
pub mod command;
pub mod policy;
pub mod watch;

/// The script that a page gets, and the address where it asks what is new. It stands in the page itself: a policy can name such a script by its hash, which
/// every browser reads.
static SCRIPT: &str = include_str!("reload.js");
static NEWS_PATH: &str = "/_azl/preview";
/// What the tab says with `--lan` in the place of the reason.
static TROUBLE_ON_THE_NETWORK: &str = "The site cannot be packed as it is now. The reason stands in the terminal of azproxy preview.";

/// What a site has that only a server runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cannot {
    /// The app of the site, by its name: `php 8.4.2` or `app.wasm`.
    App(String),
    Function,
    Statements,
    Line,
    SignIn,
}

impl Cannot {
    /// Everything of this kind that the site of `meta` has.
    #[must_use]
    pub fn all_of(meta: &SiteMeta) -> Vec<Cannot> {
        let app = meta.run.as_ref().map(|run| {
            Cannot::App(match &run.program {
                Program::Package { tool, version, .. } => format!("{tool} {version}"),
                Program::Module(path) => path.clone(),
            })
        });
        let line = &meta.web.line;
        let others = [
            (!meta.web.functions.is_empty(), Cannot::Function),
            (meta.relay.is_some(), Cannot::Statements),
            (!line.tcp.is_empty() || !line.udp.is_empty() || line.mail.is_some(), Cannot::Line),
            (meta.access.is_some(), Cannot::SignIn),
        ];
        app.into_iter().chain(others.into_iter().filter_map(|(is_there, cannot)| is_there.then_some(cannot))).collect()
    }

    /// A few words for a list: `the app (php 8.4.2)`.
    #[must_use]
    pub fn words(&self) -> String {
        match self {
            Cannot::App(name) => format!("the app ({name})"),
            Cannot::Function => "server functions".to_string(),
            Cannot::Statements => "statements of the database".to_string(),
            Cannot::Line => "connections of a page to other servers".to_string(),
            Cannot::SignIn => "sign-in and the paths behind it".to_string(),
        }
    }

    /// The sentence for whoever opens such an address.
    #[must_use]
    pub fn sentence(&self) -> String {
        let what = match self {
            Cannot::App(name) => format!("This address belongs to the app of the site ({name})"),
            Cannot::Function => "This address is a server function".to_string(),
            Cannot::Statements => "This address asks the database".to_string(),
            Cannot::Line => "This address connects the page to another server".to_string(),
            Cannot::SignIn => "This address needs a sign-in".to_string(),
        };
        format!("{what}, and azproxy preview does not run that. Deploy the site to see it: azproxy deploy")
    }

    /// What the request `asked` needs of a server, when a file of `live` does not answer it. `is_read` is whether it is a GET or a HEAD.
    fn of(asked: &Request, is_read: bool, shared: &Shared, live: &Site) -> Option<Cannot> {
        if asked.path.starts_with("/_azl/auth/") || !crate::visitor::front::is_for_everybody(shared, &asked.sent) {
            return Some(Cannot::SignIn);
        }
        if asked.path.starts_with(crate::functions::route::PATH) {
            return Some(Cannot::Function);
        }
        if asked.path == crate::relay::route::SQL_PATH {
            return Some(Cannot::Statements);
        }
        if asked.path == crate::line::PATH {
            return Some(Cannot::Line);
        }
        if asked.path.starts_with("/_azl/") {
            return None;
        }
        let app = Cannot::all_of(live.meta.as_deref()?).into_iter().find(|cannot| matches!(cannot, Cannot::App(_)))?;
        crate::app::for_the_app(live, asked, is_read, || false).then_some(app)
    }
}

/// What the tabs are told.
#[derive(Debug)]
struct News {
    /// Another number after each version that was taken.
    turn: u64,
    /// Why the folder cannot be shown as it is now.
    trouble: Option<String>,
}

/// The preview that runs in this process. The listener asks it before and after the site ([`Sites::preview`]).
#[derive(Debug)]
pub struct Preview {
    /// The address that it listens on.
    bind: IpAddr,
    news: RwLock<News>,
    /// `'sha256-...'` of [`SCRIPT`], as a policy names it.
    hash: String,
    policies: Mutex<Policies>,
}

/// What the policies of the site would have stopped, each kind once.
#[derive(Debug, Default)]
struct Policies {
    seen: BTreeSet<BTreeSet<policy::Stop>>,
    /// The ones that the terminal did not say yet.
    new: Vec<BTreeSet<policy::Stop>>,
}

impl Preview {
    /// `turn` is a number that no earlier preview had: a tab that is still open from yesterday loads anew too.
    #[must_use]
    pub fn new(bind: IpAddr, turn: u64) -> Preview {
        let hash = format!("'sha256-{}'", crate::relay::backend::base64_encode(&sha256(SCRIPT.as_bytes())));
        Preview { bind, news: RwLock::new(News { turn, trouble: None }), hash, policies: Mutex::default() }
    }

    /// Lets the reload script through the policies of `response`, and keeps what they would have stopped for the terminal.
    fn open(&self, response: &mut Response) {
        let mut stops = BTreeSet::new();
        let headers = response.headers.iter_mut().map(|(name, value)| (*name, value));
        for (name, value) in headers.chain(response.extra.iter_mut().map(|(name, value)| (name.as_str(), value))) {
            if name.eq_ignore_ascii_case("Content-Security-Policy") {
                let opened = policy::open(value, &self.hash);
                *value = opened.value;
                stops.extend(opened.stops);
            }
        }
        self.keep(stops);
    }

    /// Keeps for the terminal what would have stopped the reload at a page, once.
    fn keep(&self, stops: BTreeSet<policy::Stop>) {
        if stops.is_empty() {
            return;
        }
        let mut policies = self.policies.lock().unwrap_or_else(PoisonError::into_inner);
        if policies.seen.insert(stops.clone()) {
            policies.new.push(stops);
        }
    }

    /// The sentences about the policies that were seen since the last call.
    #[must_use]
    pub fn policies_to_say(&self) -> Vec<String> {
        std::mem::take(&mut self.policies.lock().unwrap_or_else(PoisonError::into_inner).new).iter().map(policy::sentence).collect()
    }

    fn news(&self) -> RwLockReadGuard<'_, News> {
        self.news.read().unwrap_or_else(PoisonError::into_inner)
    }

    /// A new version answers. It is called after the site has it, or a tab would load the old one again.
    pub fn took(&self) {
        let mut news = self.news.write().unwrap_or_else(PoisonError::into_inner);
        news.turn += 1;
        news.trouble = None;
    }

    /// The folder cannot be packed as it is now. The reason often names a path of this computer (`/home/anna/shop/azproxy.json cannot be read`), so the tab
    /// shows it only when no other computer can ask.
    pub fn failed(&self, why: &str) {
        let shown = if self.bind.is_loopback() { why } else { TROUBLE_ON_THE_NETWORK };
        self.news.write().unwrap_or_else(PoisonError::into_inner).trouble = Some(shown.to_string());
    }

    /// The answer that is due before the site is asked: to a request that is not for this computer, for the addresses of the preview itself, and for what
    /// a preview does not run.
    pub(crate) fn first(&self, head: &[u8], sites: &Sites, now: u64) -> Option<Response> {
        if !self.is_asked_for(head) {
            return Some(http::plain(421, "azproxy preview answers for this computer only: open http://localhost with the port that it says", now));
        }
        let (asked, is_read) = asked_of(head)?;
        if asked.path == NEWS_PATH {
            let news = self.news();
            let mut response = http::bytes(200, json!({ "turn": news.turn, "trouble": news.trouble }).to_string().into_bytes(), now);
            set(&mut response, "Content-Type", "application/json");
            return Some(response);
        }
        let extras = http::extras(head);
        if extras.service_worker {
            // It would stay in the browser and answer for the next site that is previewed on this port.
            return Some(http::plain(404, "a preview has no service worker", now));
        }
        let Route::Site(shared) = sites.route_plain(None) else { return None };
        let live = shared.get()?;
        let sentence = Cannot::of(&asked, is_read, &shared, &live)?.sentence();
        Some(if extras.page { self.page(503, &sentence, now) } else { http::plain(503, &sentence, now) })
    }

    /// Whether the one `Host` of a request names this computer.
    fn is_asked_for(&self, head: &[u8]) -> bool {
        let text = String::from_utf8_lossy(head);
        let mut hosts = text.lines().skip(1).filter_map(|line| line.split_once(':')).filter(|(name, _)| name.trim().eq_ignore_ascii_case("host")).map(|(_, value)| value);
        let (Some(host), None) = (hosts.next(), hosts.next()) else { return false };
        match http::host_said(host) {
            Some(HostSaid::Name(name)) => {
                let name = name.strip_suffix('.').unwrap_or(&name);
                name == "localhost" || name.ends_with(".localhost")
            }
            Some(HostSaid::Address(address)) => address.to_canonical().is_loopback() || address.to_canonical() == self.bind,
            None => false,
        }
    }

    /// The answer of the site to `asked`, for a tab that loads anew when the folder changes. `answer` is the site.
    pub(crate) fn dressed(&self, asked: &Request, now: u64, answer: impl FnOnce(&Request) -> (Response, Option<Arc<Site>>)) -> (Response, Option<Arc<Site>>) {
        // Read before the site answers: a version that comes in between has another number, and the tab loads once more.
        let turn = self.news().turn;
        let wants_page = asked.method == Method::Get && asked.accept.as_deref().is_some_and(|kinds| kinds.contains("text/html"));
        if !wants_page {
            let (mut response, site) = answer(asked);
            set(&mut response, "Cache-Control", "no-cache");
            return (response, site);
        }
        // The page is taken whole and as it is, so that the script can stand at its end.
        let (mut response, site) = answer(&Request { accept_encoding: None, if_none_match: None, range: None, ..asked.clone() });
        let is = |kind: &str| response.header("Content-Type").is_some_and(|said| said.starts_with(kind));
        let is_page = is("text/html");
        if !is_page && !(response.status >= 400 && is("text/plain")) {
            // A picture that is opened in a tab of its own.
            set(&mut response, "Cache-Control", "no-cache");
            return (response, site);
        }
        let mut whole = Vec::new();
        let body = match http::write_response(&mut whole, &response, site.as_deref()) {
            Ok(()) => http::head_end(&whole).map(|(_, from)| whole.split_off(from)),
            Err(_) => None,
        };
        let Some(mut body) = body else { return (http::plain(500, "the page could not be read", now), None) };
        if !is_page {
            return (self.page(response.status, String::from_utf8_lossy(&body).trim_end(), now), None);
        }
        if policy::is_in_page(&body) {
            self.keep(BTreeSet::from([policy::Stop::Page]));
        }
        body.extend_from_slice(tag(turn).as_bytes());
        for name in ["ETag", "Last-Modified", "Accept-Ranges"] {
            response.headers.retain(|(known, _)| !known.eq_ignore_ascii_case(name));
            response.extra.retain(|(known, _)| !known.eq_ignore_ascii_case(name));
        }
        self.open(&mut response);
        set(&mut response, "Cache-Control", "no-store");
        set(&mut response, "Content-Length", &body.len().to_string());
        response.body = http::Body::Bytes(body);
        (response, site)
    }

    /// A page with one sentence, which loads anew as the pages of the site do.
    fn page(&self, status: u16, sentence: &str, now: u64) -> Response {
        let turn = self.news().turn;
        let text = format!("<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><title>azproxy preview</title><body style=\"font:16px/1.5 system-ui,sans-serif;margin:3em\"><p>{}</p>{}", escaped(sentence), tag(turn));
        let mut response = http::html(status, text.into_bytes(), now);
        set(&mut response, "Content-Security-Policy", &format!("default-src 'none'; style-src 'unsafe-inline'; script-src {}; connect-src 'self'", self.hash));
        response
    }
}

/// The request in `head`, read as a GET, and whether it was a GET or a HEAD: a form is sent to an address of the app with POST. `None` for a head that is no
/// request; the server says what is wrong with it.
fn asked_of(head: &[u8]) -> Option<(Request, bool)> {
    let space = head.iter().position(|byte| *byte == b' ')?;
    let (method, rest) = head.split_at(space);
    let asked = http::parse(&[b"GET", rest].concat()).ok()?;
    Some((asked, matches!(method, b"GET" | b"HEAD")))
}

fn tag(turn: u64) -> String {
    format!("<script data-turn=\"{turn}\">{SCRIPT}</script>")
}

/// Puts one header in the place of all of its name, also of those that the rules of the site add.
fn set(response: &mut Response, name: &'static str, value: &str) {
    response.headers.retain(|(known, _)| !known.eq_ignore_ascii_case(name));
    response.extra.retain(|(known, _)| !known.eq_ignore_ascii_case(name));
    response.headers.push((name, value.to_string()));
}

#[cfg(test)]
#[path = "mod_test.rs"]
mod tests;
