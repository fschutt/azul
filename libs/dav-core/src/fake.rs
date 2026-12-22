//! TESTS ONLY (feature `testing`): a CardDAV and CalDAV server in memory, for the tests of this crate and of
//! the apps. It does what the RFCs say (conditions, sync tokens, multiget, one UID once), in the ways servers
//! differ ([`Ways`]), and it fails when it is told to ([`Fault`]): before a request is done, or after it, so
//! that the answer is lost.

use std::{
    collections::{BTreeMap, VecDeque},
    fmt::Write as _,
    sync::{Mutex, MutexGuard, PoisonError},
};

use crate::{
    card::uid_of,
    client::Kind,
    http::{Http, NetError, Request, Response},
    url::Url,
    xml::{element, escape, CAL, CARD, DAV},
};

/// How this server does what servers do differently.
#[derive(Debug, Clone)]
pub struct Ways {
    /// It answers `sync-collection`.
    pub sync: bool,
    /// It answers `addressbook-multiget` and `calendar-multiget`.
    pub multiget: bool,
    /// It says the new entity tag of an entry it was sent.
    pub tag_on_put: bool,
    /// It writes entries in its own way (another order of the lines, a line of its own).
    pub rewrites: bool,
    /// It takes one UID once in a collection, and says where the other one is.
    pub one_uid: bool,
    /// How many entries one page of a sync answer holds.
    pub page: usize,
    /// Its tags are weak (`W/"1"`) and compared as they are.
    pub weak: bool,
    /// It names an entry that was deleted and made again both as there and as gone.
    pub names_twice: bool,
}

impl Default for Ways {
    fn default() -> Ways {
        Ways { sync: true, multiget: true, tag_on_put: true, rewrites: false, one_uid: true, page: usize::MAX, weak: false, names_twice: false }
    }
}

/// What goes wrong with one request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// Nothing: this request is done.
    None,
    /// The request does not arrive.
    Before,
    /// The request is done and the answer is lost.
    After,
    /// The server answers this status and does nothing.
    Status(u16),
}

/// An entry, or where one was.
#[derive(Debug, Clone)]
struct Entry {
    text: Option<String>,
    tag: u64,
    /// When it was deleted before it was made again.
    died: u64,
}

#[derive(Debug, Clone)]
struct Collection {
    kind: Kind,
    name: String,
    colour: Option<String>,
    read_only: bool,
    entries: BTreeMap<String, Entry>,
}

#[derive(Debug, Default)]
struct Inside {
    /// Counts every change of any entry: tags and tokens are made of it.
    clock: u64,
    /// Tokens before this one are forgotten.
    oldest: u64,
    collections: BTreeMap<String, Collection>,
    faults: VecDeque<Fault>,
    requests: Vec<String>,
}

/// The server.
#[derive(Debug)]
pub struct Fake {
    pub host: String,
    pub user: String,
    pub password: String,
    pub ways: Ways,
    inside: Mutex<Inside>,
}

impl Fake {
    /// A server at `https://<host>/` with one account and no collection.
    #[must_use]
    pub fn new(host: &str, user: &str, password: &str, ways: Ways) -> Fake {
        Fake { host: host.into(), user: user.into(), password: password.into(), ways, inside: Mutex::default() }
    }

    fn inside(&self) -> MutexGuard<'_, Inside> {
        self.inside.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A new collection called `name`; its address.
    #[must_use]
    pub fn collection(&self, kind: Kind, name: &str) -> Url {
        let folder = if kind == Kind::Contacts { "card" } else { "cal" };
        let plain: String = name.chars().filter(char::is_ascii_alphanumeric).collect();
        let path = format!("/dav/{folder}/me/{plain}/");
        let new = Collection { kind, name: name.into(), colour: Some("#FF8800FF".into()), read_only: false, entries: BTreeMap::new() };
        self.inside().collections.insert(path.clone(), new);
        Url::parse(&format!("https://{}{path}", self.host)).unwrap_or_else(|e| panic!("{e}"))
    }

    /// Whether the collection takes changes.
    pub fn set_read_only(&self, collection: &Url, read_only: bool) {
        if let Some(c) = self.inside().collections.get_mut(collection.path()) {
            c.read_only = read_only;
        }
    }

    /// Takes a whole collection away.
    pub fn remove_collection(&self, collection: &Url) {
        self.inside().collections.remove(collection.path());
    }

    /// Writes an entry as another client does.
    pub fn write(&self, collection: &Url, name: &str, text: Option<&str>) {
        let mut inside = self.inside();
        inside.clock += 1;
        let tag = inside.clock;
        if let Some(c) = inside.collections.get_mut(collection.path()) {
            let died = c.entries.get(name).map_or(0, |e| if e.text.is_none() { e.tag } else { e.died });
            c.entries.insert(name.into(), Entry { text: text.map(str::to_string), tag, died });
        }
    }

    /// The entries of the collection: names and texts.
    #[must_use]
    pub fn entries(&self, collection: &Url) -> BTreeMap<String, String> {
        self.inside()
            .collections
            .get(collection.path())
            .map(|c| c.entries.iter().filter_map(|(n, e)| Some((n.clone(), e.text.clone()?))).collect())
            .unwrap_or_default()
    }

    /// What goes wrong with the next requests, one after the other.
    pub fn fail(&self, faults: &[Fault]) {
        self.inside().faults.extend(faults);
    }

    /// No more faults.
    pub fn heal(&self) {
        self.inside().faults.clear();
    }

    /// Every token given out until now is too old.
    pub fn forget_tokens(&self) {
        let mut inside = self.inside();
        inside.clock += 1;
        inside.oldest = inside.clock;
    }

    /// The requests since the last call: `PUT /dav/card/me/a/1.vcf`.
    #[must_use]
    pub fn requests(&self) -> Vec<String> {
        std::mem::take(&mut self.inside().requests)
    }

    fn tag(&self, tag: u64) -> String {
        if self.ways.weak {
            format!("W/\"{tag}\"")
        } else {
            format!("\"{tag}\"")
        }
    }

    /// The text as this server keeps it.
    fn kept(&self, text: &str) -> String {
        if !self.ways.rewrites {
            return text.to_string();
        }
        // the property lines of the first component in another order, and one of its own
        let end = if text.contains("BEGIN:VCARD") { "END:VCARD" } else { "END:VEVENT" };
        text.replacen(end, &format!("X-FAKE-SERVER:1\r\n{end}"), usize::from(!text.contains("X-FAKE-SERVER")))
            .replace("TYPE=CELL,VOICE", "type=voice;type=cell")
    }

    fn answer(&self, request: &Request) -> Response {
        let mut inside = self.inside();
        let path = request.url.path().to_string();
        let header = |name: &str| request.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str());
        let status = |status: u16| Response { status, ..Response::default() };
        if path == "/.well-known/carddav" || path == "/.well-known/caldav" {
            return Response { status: 301, headers: vec![("Location".into(), "/dav/".into())], body: Vec::new() };
        }
        // a server that was set up anew: everything of before is under another address now
        if let Some(rest) = path.strip_prefix("/old/") {
            return Response { status: 301, headers: vec![("Location".into(), format!("/dav/{rest}"))], body: Vec::new() };
        }
        let login = crate::client::Client::login_header(&self.user, &self.password);
        if header("authorization") != Some(login.as_str()) {
            return Response { status: 401, headers: vec![("WWW-Authenticate".into(), "Basic realm=\"dav\"".into())], body: Vec::new() };
        }
        let folder = path[..=path.rfind('/').unwrap_or(0)].to_string();
        let name = path[folder.len()..].to_string();
        if name.is_empty() {
            return match request.method {
                "PROPFIND" => self.propfind(&inside, &path, header("depth") == Some("1")),
                "REPORT" => self.report(&inside, &path, &request.body),
                _ => status(405),
            };
        }
        inside.clock += 1;
        let clock = inside.clock;
        let Some(c) = inside.collections.get_mut(&folder) else {
            return status(if request.method == "PUT" { 409 } else { 404 });
        };
        let there = c.entries.get(&name).filter(|e| e.text.is_some()).cloned();
        if request.method == "GET" {
            return match there {
                Some(Entry { text: Some(text), tag, .. }) => Response { status: 200, headers: vec![("ETag".into(), self.tag(tag))], body: text.into_bytes() },
                _ => status(404),
            };
        }
        if !matches!(request.method, "PUT" | "DELETE") {
            return status(405);
        }
        if c.read_only {
            return status(403);
        }
        let holds = match (header("if-match"), &there) {
            (Some(tag), Some(e)) => tag.trim_start_matches("W/") == format!("\"{}\"", e.tag) && (!self.ways.weak || !tag.starts_with("W/")),
            (Some(_), None) => false,
            (None, _) => true,
        };
        if !holds || (header("if-none-match") == Some("*") && there.is_some()) {
            return status(412);
        }
        if request.method == "DELETE" {
            return match there {
                Some(_) => {
                    c.entries.insert(name, Entry { text: None, tag: clock, died: 0 });
                    status(204)
                }
                None => status(404),
            };
        }
        let text = String::from_utf8_lossy(&request.body).into_owned();
        let uid = uid_of(&text);
        if uid.is_none() {
            return status(400);
        }
        if self.ways.one_uid {
            let other = c.entries.iter().find(|(n, e)| **n != name && e.text.as_deref().is_some_and(|t| uid_of(t) == uid));
            if let Some((other, _)) = other {
                let body = format!(
                    "<d:error xmlns:d=\"DAV:\" xmlns:c=\"{CAL}\"><c:no-uid-conflict><d:href>{}</d:href></c:no-uid-conflict></d:error>",
                    escape(&format!("{folder}{other}"))
                );
                return Response { status: 409, headers: Vec::new(), body: body.into_bytes() };
            }
        }
        let new = there.is_none();
        let kept = self.kept(&text);
        let as_sent = kept == text;
        let died = c.entries.get(&name).map_or(0, |e| if e.text.is_none() { e.tag } else { e.died });
        c.entries.insert(name, Entry { text: Some(kept), tag: clock, died });
        let mut answer = status(if new { 201 } else { 204 });
        if self.ways.tag_on_put && as_sent {
            answer.headers.push(("ETag".into(), self.tag(clock)));
        }
        answer
    }

    fn about(&self, inside: &Inside, path: &str, c: &Collection) -> String {
        let (kind, parts) = match c.kind {
            Kind::Contacts => ("<b:addressbook/>", "<b:supported-address-data><b:address-data-type content-type=\"text/vcard\" version=\"3.0\"/></b:supported-address-data>"),
            Kind::Events => ("<c:calendar/>", "<c:supported-calendar-component-set><c:comp name=\"VEVENT\"/></c:supported-calendar-component-set>"),
        };
        let rights = if c.read_only { "<d:read/>" } else { "<d:read/></d:privilege><d:privilege><d:write/>" };
        let (token, reports) = if self.ways.sync {
            (
                format!("<d:sync-token>t{}</d:sync-token>", inside.clock),
                "<d:supported-report-set><d:supported-report><d:report><d:sync-collection/></d:report></d:supported-report></d:supported-report-set>",
            )
        } else {
            (String::new(), "<d:supported-report-set/>")
        };
        let ctag = c.entries.values().map(|e| e.tag).max().unwrap_or(0);
        let colour = c.colour.as_deref().unwrap_or_default();
        self.found(
            path,
            &format!(
                "<d:resourcetype><d:collection/>{kind}</d:resourcetype><d:displayname>{}</d:displayname>{token}\
                 <cs:getctag>{ctag}</cs:getctag><a:calendar-color>{colour}</a:calendar-color>{parts}{reports}\
                 <d:current-user-privilege-set><d:privilege>{rights}</d:privilege></d:current-user-privilege-set>",
                escape(&c.name)
            ),
        )
    }

    fn found(&self, href: &str, props: &str) -> String {
        format!(
            "<d:response><d:href>{}</d:href><d:propstat><d:prop>{props}</d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>",
            escape(href)
        )
    }

    fn multi(inner: &str) -> Response {
        let body = format!(
            "<?xml version=\"1.0\"?><d:multistatus xmlns:d=\"DAV:\" xmlns:c=\"{CAL}\" xmlns:b=\"{CARD}\" \
             xmlns:cs=\"http://calendarserver.org/ns/\" xmlns:a=\"http://apple.com/ns/ical/\">{inner}</d:multistatus>"
        );
        Response { status: 207, headers: Vec::new(), body: body.into_bytes() }
    }

    fn propfind(&self, inside: &Inside, path: &str, deep: bool) -> Response {
        let principal = "<d:current-user-principal><d:href>/dav/pal/me/</d:href></d:current-user-principal>";
        match path {
            "/dav/" => return Fake::multi(&self.found(path, &format!("<d:resourcetype><d:collection/></d:resourcetype>{principal}"))),
            "/dav/pal/me/" => {
                return Fake::multi(&self.found(
                    path,
                    &format!(
                        "<d:resourcetype><d:principal/></d:resourcetype>{principal}<d:displayname>Me</d:displayname>\
                         <b:addressbook-home-set><d:href>/dav/card/me/</d:href></b:addressbook-home-set>\
                         <c:calendar-home-set><d:href>/dav/cal/me/</d:href></c:calendar-home-set>\
                         <c:calendar-user-address-set><d:href>mailto:me@{}</d:href><d:href>/dav/pal/me/</d:href></c:calendar-user-address-set>",
                        self.host
                    ),
                ))
            }
            "/dav/card/me/" | "/dav/cal/me/" => {
                let mut inner = self.found(path, "<d:resourcetype><d:collection/></d:resourcetype>");
                for (at, c) in inside.collections.iter().filter(|(at, _)| at.starts_with(path)) {
                    inner.push_str(&self.about(inside, at, c));
                }
                return Fake::multi(&inner);
            }
            _ => {}
        }
        let Some(c) = inside.collections.get(path) else {
            return Response { status: 404, ..Response::default() };
        };
        let mut inner = self.about(inside, path, c);
        if deep {
            for (name, e) in c.entries.iter().filter(|(_, e)| e.text.is_some()) {
                let _ = write!(inner, "{}", self.found(&format!("{path}{name}"), &format!("<d:getetag>{}</d:getetag><d:resourcetype/>", escape(&self.tag(e.tag)))));
            }
        }
        Fake::multi(&inner)
    }

    fn report(&self, inside: &Inside, path: &str, body: &[u8]) -> Response {
        let status = |status: u16| Response { status, ..Response::default() };
        let (Some(asked), Some(c)) = (element(body), inside.collections.get(path)) else {
            return status(404);
        };
        if asked.name == "sync-collection" && self.ways.sync {
            let token = asked.inner(DAV, "sync-token").map(|t| t.text.trim().to_string()).unwrap_or_default();
            let since = if token.is_empty() { Some(0) } else { token.strip_prefix('t').and_then(|t| t.parse::<u64>().ok()) };
            let Some(since) = since.filter(|s| token.is_empty() || *s >= inside.oldest) else {
                let body = b"<d:error xmlns:d=\"DAV:\"><d:valid-sync-token/></d:error>".to_vec();
                return Response { status: 403, headers: Vec::new(), body };
            };
            let mut all: Vec<(&String, &Entry)> = c.entries.iter().filter(|(_, e)| e.tag > since && (!token.is_empty() || e.text.is_some())).collect();
            all.sort_by_key(|(_, e)| e.tag);
            let cut = all.len() > self.ways.page;
            all.truncate(self.ways.page);
            let mut inner = String::new();
            for (name, e) in &all {
                let href = format!("{path}{name}");
                if e.text.is_some() {
                    inner.push_str(&self.found(&href, &format!("<d:getetag>{}</d:getetag>", escape(&self.tag(e.tag)))));
                }
                if e.text.is_none() || (self.ways.names_twice && since > 0 && e.died > since) {
                    let _ = write!(inner, "<d:response><d:href>{href}</d:href><d:status>HTTP/1.1 404 Not Found</d:status></d:response>");
                }
            }
            let next = if cut {
                let _ = write!(inner, "<d:response><d:href>{path}</d:href><d:status>HTTP/1.1 507 Insufficient Storage</d:status></d:response>");
                all.last().map_or(since, |(_, e)| e.tag)
            } else {
                inside.clock
            };
            let _ = write!(inner, "<d:sync-token>t{next}</d:sync-token>");
            return Fake::multi(&inner);
        }
        if asked.name.ends_with("-multiget") && self.ways.multiget {
            let mut inner = String::new();
            for href in asked.hrefs() {
                let name = href.strip_prefix(path).unwrap_or_default();
                match c.entries.get(name) {
                    Some(Entry { text: Some(text), tag, .. }) => {
                        let data = match c.kind {
                            Kind::Contacts => "b:address-data",
                            Kind::Events => "c:calendar-data",
                        };
                        let text = escape(text).replace('\r', "&#13;");
                        inner.push_str(&self.found(&href, &format!("<d:getetag>{}</d:getetag><{data}>{text}</{data}>", escape(&self.tag(*tag)))));
                    }
                    _ => {
                        let _ = write!(inner, "<d:response><d:href>{}</d:href><d:status>HTTP/1.1 404 Not Found</d:status></d:response>", escape(&href));
                    }
                }
            }
            return Fake::multi(&inner);
        }
        status(501)
    }
}

impl Http for Fake {
    fn send(&self, request: &Request) -> Result<Response, NetError> {
        let offline = || NetError::Offline(String::from("the test says so"));
        if request.url.host() != self.host {
            return Err(offline());
        }
        let fault = {
            let mut inside = self.inside();
            inside.requests.push(format!("{} {}", request.method, request.url.path()));
            inside.faults.pop_front().unwrap_or(Fault::None)
        };
        match fault {
            Fault::None => Ok(self.answer(request)),
            Fault::Before => Err(offline()),
            Fault::After => {
                self.answer(request);
                Err(NetError::Timeout)
            }
            Fault::Status(status) => Ok(Response { status, ..Response::default() }),
        }
    }
}

/// A network in front of another one that fails when it is told to: for a real server.
pub struct Flaky {
    inner: std::sync::Arc<dyn Http>,
    faults: Mutex<VecDeque<Fault>>,
    requests: Mutex<Vec<String>>,
}

impl Flaky {
    /// The network `inner`, without a fault.
    #[must_use]
    pub fn new(inner: std::sync::Arc<dyn Http>) -> Flaky {
        Flaky { inner, faults: Mutex::default(), requests: Mutex::default() }
    }

    /// What goes wrong with the next requests, one after the other.
    pub fn fail(&self, faults: &[Fault]) {
        self.faults.lock().unwrap_or_else(PoisonError::into_inner).extend(faults);
    }

    /// No more faults.
    pub fn heal(&self) {
        self.faults.lock().unwrap_or_else(PoisonError::into_inner).clear();
    }

    /// The requests since the last call.
    #[must_use]
    pub fn requests(&self) -> Vec<String> {
        std::mem::take(&mut self.requests.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

impl Http for Flaky {
    fn send(&self, request: &Request) -> Result<Response, NetError> {
        self.requests.lock().unwrap_or_else(PoisonError::into_inner).push(format!("{} {}", request.method, request.url.path()));
        let fault = self.faults.lock().unwrap_or_else(PoisonError::into_inner).pop_front();
        match fault.unwrap_or(Fault::None) {
            Fault::None => self.inner.send(request),
            Fault::Before => Err(NetError::Offline(String::from("the test says so"))),
            Fault::After => {
                self.inner.send(request)?;
                Err(NetError::Timeout)
            }
            Fault::Status(status) => Ok(Response { status, ..Response::default() }),
        }
    }
}
