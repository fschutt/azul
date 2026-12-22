//! The requests of CardDAV and CalDAV: what a collection says of itself, what changed in it, its entries,
//! an entry written or deleted under the condition that nobody changed it meanwhile.
//!
//! The password goes to the hosts of the account and to no other: every request, also one a redirect or an
//! address in an answer leads to, is checked against that list ([`DavError::OtherHost`]).

use std::{fmt, sync::Arc, time::Duration};

use base64::{engine::general_purpose::STANDARD, Engine};

use crate::{
    doc::text_of,
    http::{retry_after, Http, NetError, Request, Response},
    limits::{ANSWER_MAX, ETAG_MAX, ITEMS_MAX, NAME_MAX, REDIRECTS_MAX, RESOURCE_MAX, TOKEN_MAX},
    url::Url,
    xml::{self, multistatus, El, Multi, Said, APPLE, CAL, CARD, CS, DAV},
};

/// What a collection holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// An address book: vCards.
    Contacts,
    /// A calendar: iCalendar.
    Events,
}

impl Kind {
    /// The end of an entry's name.
    #[must_use]
    pub const fn suffix(self) -> &'static str {
        match self {
            Kind::Contacts => ".vcf",
            Kind::Events => ".ics",
        }
    }

    const fn content_type(self) -> &'static str {
        match self {
            Kind::Contacts => "text/vcard; charset=utf-8",
            Kind::Events => "text/calendar; charset=utf-8",
        }
    }

    const fn namespace(self) -> &'static str {
        match self {
            Kind::Contacts => CARD,
            Kind::Events => CAL,
        }
    }

    const fn data(self) -> &'static str {
        match self {
            Kind::Contacts => "address-data",
            Kind::Events => "calendar-data",
        }
    }
}

/// Why a request did not do what it was for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DavError {
    /// No answer.
    Net(NetError),
    /// The name or the password is not taken.
    Login,
    /// The server asks for a sign-in this client does not have (its name: `Digest`, `Bearer`).
    LoginKind(String),
    /// The server leads to a host the account does not name.
    OtherHost(String),
    /// Not there (any more).
    Gone,
    /// The entry is another version than the one named (or one is there already).
    Changed,
    /// Another entry of the collection has this UID; its address, when the server says it.
    UidTaken(Option<String>),
    /// The sync token is too old, or none of the server's.
    TokenGone,
    /// The server does not know the request.
    Unsupported,
    /// Refused: no right to it, or the entry is not taken. The status.
    Refused(u16),
    /// The entry is too large for the server, or the storage there is full.
    Full,
    /// Come back later; how much later, when the server says it.
    Busy(Option<Duration>),
    /// A fault of the server. The status.
    Server(u16),
    /// The answer is none of a calendar or contacts server.
    Strange(String),
}

impl fmt::Display for DavError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DavError::Net(e) => e.fmt(f),
            DavError::Login => f.write_str("the name or the password is not right"),
            DavError::LoginKind(kind) => write!(f, "the server asks for the sign-in {kind}"),
            DavError::OtherHost(host) => write!(f, "the server leads to another one: {host}"),
            DavError::Gone => f.write_str("it is not there"),
            DavError::Changed => f.write_str("it was changed meanwhile"),
            DavError::UidTaken(_) => f.write_str("the server has an entry with this UID"),
            DavError::TokenGone => f.write_str("the server wants a full comparison"),
            DavError::Unsupported => f.write_str("the server does not know the request"),
            DavError::Refused(status) => write!(f, "the server refused ({status})"),
            DavError::Full => f.write_str("too large, or the storage is full"),
            DavError::Busy(_) => f.write_str("the server is busy"),
            DavError::Server(status) => write!(f, "the server has a fault ({status})"),
            DavError::Strange(why) => write!(f, "not a contacts or calendar server: {why}"),
        }
    }
}

impl std::error::Error for DavError {}

impl From<NetError> for DavError {
    fn from(e: NetError) -> DavError {
        DavError::Net(e)
    }
}

/// The name and the password of an account.
#[derive(Clone, PartialEq, Eq)]
pub struct Login {
    pub user: String,
    pub password: String,
}

impl fmt::Debug for Login {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Login").field("user", &self.user).finish_non_exhaustive()
    }
}

impl Login {
    fn header(&self) -> String {
        format!("Basic {}", STANDARD.encode(format!("{}:{}", self.user, self.password)))
    }
}

/// What a collection says of itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct About {
    pub url: Option<Url>,
    pub name: String,
    /// `#rrggbb`.
    pub colour: Option<String>,
    /// Whether entries may be written: `false` only when the server says so.
    pub writable: bool,
    /// Whose it is, when it is somebody else's.
    pub shared: bool,
    pub sync_token: Option<String>,
    pub ctag: Option<String>,
    /// The server answers `sync-collection`.
    pub can_sync: bool,
    /// It takes vCard 4.0.
    pub vcard_4: bool,
    /// The most bytes of one entry.
    pub max_size: Option<u64>,
}

/// What changed since a token.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Changes {
    /// New or changed: the address and the entity tag.
    pub changed: Vec<(Url, String)>,
    pub gone: Vec<Url>,
    /// There, but without a version, or with a fault in place of it: their text has to be asked for.
    pub unclear: Vec<Url>,
    pub token: Option<String>,
    /// The server had more to say than one answer holds.
    pub more: bool,
}

/// An entry as it was fetched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fetched {
    Entry { url: Url, etag: String, text: String },
    /// Not there any more.
    Gone(Url),
    /// It is there and cannot be used: too large, no text.
    Unusable(Url),
    /// The server cannot hand this one out now.
    NotNow(Url),
}

/// On which condition an entry is written or deleted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum When<'a> {
    /// There is none of this name.
    New,
    /// It is still this version.
    Still(&'a str),
}

/// `a` with CRLF line ends.
#[must_use]
pub fn crlf(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 64);
    let mut last = '\0';
    for c in text.chars() {
        if c == '\n' && last != '\r' {
            out.push('\r');
        }
        out.push(c);
        last = c;
    }
    out
}

/// An entity tag the client can send back: not empty, not too long, no control character.
fn usable_tag(tag: &str) -> Option<String> {
    let tag = tag.trim();
    (!tag.is_empty() && tag.len() <= ETAG_MAX && !tag.chars().any(char::is_control)).then(|| tag.to_string())
}

/// `#RRGGBBAA`, `#rgb`, `#RRGGBB`: `#rrggbb`.
fn colour_of(text: &str) -> Option<String> {
    let hex = text.trim().strip_prefix('#')?;
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let hex = match hex.len() {
        6 | 8 => hex[..6].to_string(),
        3 | 4 => hex[..3].chars().flat_map(|c| [c, c]).collect(),
        _ => return None,
    };
    Some(format!("#{}", hex.to_ascii_lowercase()))
}

/// A name to show: no control characters, not too long.
fn name_of(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(NAME_MAX).collect::<String>().trim().to_string()
}

/// The properties [`Client::about`] and the listing of a home ask for.
pub(crate) const ABOUT_PROPS: &str = "<d:prop><d:resourcetype/><d:displayname/><d:sync-token/><cs:getctag/><a:calendar-color/>\
    <d:current-user-privilege-set/><d:supported-report-set/><d:owner/><d:current-user-principal/>\
    <c:supported-calendar-component-set/><b:supported-address-data/><b:max-resource-size/><c:max-resource-size/></d:prop>";

/// Reads [`ABOUT_PROPS`]; `None` when the address is no address book and no calendar with events.
pub(crate) fn about_of(said: &Said, url: Url) -> Option<(Kind, About)> {
    let types = said.prop(DAV, "resourcetype")?;
    let kind = if types.inner(CARD, "addressbook").is_some() {
        Kind::Contacts
    } else if types.inner(CAL, "calendar").is_some() {
        let parts = said.prop(CAL, "supported-calendar-component-set");
        let events = parts.is_none_or(|p| {
            p.children.is_empty() || p.children.iter().any(|c| c.attr("name").is_some_and(|n| n.eq_ignore_ascii_case("VEVENT")))
        });
        if !events {
            return None; // a list of tasks
        }
        Kind::Events
    } else {
        return None;
    };
    let rights = said.prop(DAV, "current-user-privilege-set").filter(|p| !p.children.is_empty());
    let writable = rights.is_none_or(|p| {
        ["all", "write", "write-content", "bind"].iter().any(|name| p.has(DAV, name))
    });
    let owner = said.prop(DAV, "owner").and_then(|o| o.hrefs().first().and_then(|h| url.join(h).ok()));
    let me = said.prop(DAV, "current-user-principal").and_then(|o| o.hrefs().first().and_then(|h| url.join(h).ok()));
    let shared = matches!((&owner, &me), (Some(owner), Some(me)) if owner.key() != me.key())
        || types.inner(CS, "shared").is_some();
    let reports = said.prop(DAV, "supported-report-set");
    let vcard_4 = said.prop(CARD, "supported-address-data").is_some_and(|p| {
        p.children.iter().any(|c| c.attr("version").is_some_and(|v| v.trim() == "4.0"))
    });
    let sync_token = said.text(DAV, "sync-token").filter(|t| t.len() <= TOKEN_MAX);
    let max_size = [CARD, CAL].iter().find_map(|ns| said.text(ns, "max-resource-size")).and_then(|t| t.parse().ok());
    Some((
        kind,
        About {
            name: name_of(&said.text(DAV, "displayname").unwrap_or_default()),
            colour: said.text(APPLE, "calendar-color").and_then(|c| colour_of(&c)),
            writable,
            shared,
            can_sync: reports.map_or(sync_token.is_some(), |r| r.has(DAV, "sync-collection")),
            sync_token,
            ctag: said.text(CS, "getctag").filter(|t| t.len() <= TOKEN_MAX),
            vcard_4,
            max_size,
            url: Some(url),
        },
    ))
}

/// Whether `host` is one `allowed` names: itself, or `*.example.org` and a name below it.
#[must_use]
pub fn is_host_allowed(allowed: &str, host: &str) -> bool {
    match allowed.strip_prefix("*.") {
        Some(domain) => host.strip_suffix(domain).is_some_and(|rest| rest.ends_with('.')),
        None => allowed == host,
    }
}

/// The requests of one account.
#[derive(Clone)]
pub struct Client {
    http: Arc<dyn Http>,
    login: Option<Login>,
    hosts: Vec<String>,
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client").field("login", &self.login).field("hosts", &self.hosts).finish_non_exhaustive()
    }
}

impl Client {
    /// The header of a sign-in: what the server in memory compares.
    #[cfg(any(test, feature = "testing"))]
    pub(crate) fn login_header(user: &str, password: &str) -> String {
        Login { user: user.to_string(), password: password.to_string() }.header()
    }

    /// Requests over `http`, signed in as `login`, to `hosts` only.
    #[must_use]
    pub fn new(http: Arc<dyn Http>, login: Option<Login>, hosts: Vec<String>) -> Client {
        Client { http, login, hosts: hosts.into_iter().map(|h| h.to_ascii_lowercase()).collect() }
    }

    /// Sends one request; redirects are followed for `follow` on the hosts of the account. The answer and
    /// the address it came from.
    fn send(&self, mut request: Request, follow: bool) -> Result<(Url, Response), DavError> {
        if let Some(login) = &self.login {
            request.headers.push(("Authorization", login.header()));
        }
        for _ in 0..=REDIRECTS_MAX {
            if !self.hosts.iter().any(|h| is_host_allowed(h, request.url.host())) {
                return Err(DavError::OtherHost(request.url.host().to_string()));
            }
            let response = self.http.send(&request)?;
            if !(matches!(response.status, 301 | 302 | 303 | 307 | 308) && follow) {
                return Ok((request.url, response));
            }
            let to = response.header("location").ok_or(DavError::Server(response.status))?;
            request.url = request.url.join(to).map_err(|e| DavError::Strange(e.to_string()))?;
        }
        Err(DavError::Strange(String::from("too many redirects")))
    }

    /// What an answer that is none of `2xx` says.
    fn failure(response: &Response) -> DavError {
        let conditions = xml::conditions(&response.body);
        let names = |name: &str| conditions.iter().find(|c| c.name == name);
        if let Some(taken) = names("no-uid-conflict") {
            return DavError::UidTaken(taken.hrefs().first().cloned());
        }
        if names("valid-sync-token").is_some() {
            return DavError::TokenGone;
        }
        let wait = || response.header("retry-after").and_then(|v| retry_after(v, azul_storage::time::now_unix()));
        match response.status {
            401 => {
                let kinds: Vec<&str> = response
                    .headers
                    .iter()
                    .filter(|(name, _)| name.eq_ignore_ascii_case("www-authenticate"))
                    .filter_map(|(_, value)| value.split_whitespace().next())
                    .collect();
                if kinds.is_empty() || kinds.iter().any(|k| k.eq_ignore_ascii_case("basic")) {
                    DavError::Login
                } else {
                    DavError::LoginKind(kinds[0].chars().filter(char::is_ascii_alphanumeric).take(20).collect())
                }
            }
            404 | 410 => DavError::Gone,
            405 | 501 => DavError::Unsupported,
            412 => DavError::Changed,
            413 | 507 => DavError::Full,
            423 | 429 | 503 => DavError::Busy(wait()),
            500..=599 => DavError::Server(response.status),
            other => DavError::Refused(other),
        }
    }

    /// PROPFIND or REPORT: the answer read.
    pub(crate) fn ask(&self, method: &'static str, url: &Url, depth: &str, body: Vec<u8>) -> Result<(Url, Multi), DavError> {
        let request = Request {
            method,
            url: url.clone(),
            headers: vec![("Depth", depth.to_string())],
            body,
            content_type: "application/xml; charset=utf-8",
            max_answer: ANSWER_MAX,
        };
        let (at, response) = self.send(request, true)?;
        if response.status != 207 {
            return Err(if (200..300).contains(&response.status) {
                DavError::Strange(format!("the answer to {method} is a {}", response.status))
            } else {
                Client::failure(&response)
            });
        }
        let multi = multistatus(&response.body).map_err(DavError::Strange)?;
        if multi.said.len() > ITEMS_MAX {
            return Err(DavError::Strange(String::from("more entries than can be read")));
        }
        Ok((at, multi))
    }

    /// Where `url` leads, asked without the password: the address after its redirects, and whether the
    /// server there wants a sign-in.
    pub(crate) fn leads_to(&self, url: &Url) -> Result<Url, DavError> {
        let request = Request {
            method: "PROPFIND",
            url: url.clone(),
            headers: vec![("Depth", String::from("0"))],
            body: xml::request("d:propfind", "<d:prop><d:current-user-principal/></d:prop>"),
            content_type: "application/xml; charset=utf-8",
            max_answer: ANSWER_MAX,
        };
        let open = Client { login: None, ..self.clone() };
        let (at, response) = open.send(request, true)?;
        match response.status {
            207 | 401 => match Client::failure(&response) {
                kind @ DavError::LoginKind(_) if response.status == 401 => Err(kind),
                _ => Ok(at),
            },
            200..=299 => Err(DavError::Strange(format!("the answer is a {}", response.status))),
            _ => Err(Client::failure(&response)),
        }
    }

    /// PROPFIND of one address: what it says of itself.
    pub(crate) fn props(&self, url: &Url, props: &str) -> Result<(Url, Said), DavError> {
        let (at, multi) = self.ask("PROPFIND", url, "0", xml::request("d:propfind", props))?;
        let said = multi.said.into_iter().find(|s| s.status.is_none_or(|s| s < 300)).ok_or(DavError::Gone)?;
        Ok((at, said))
    }

    /// What the collection at `url` says of itself now.
    ///
    /// # Errors
    ///
    /// [`DavError::Gone`] when it is not there, or is no `kind` of collection any more.
    pub fn about(&self, url: &Url, kind: Kind) -> Result<About, DavError> {
        let (at, said) = self.props(&url.as_folder(), ABOUT_PROPS)?;
        match about_of(&said, at) {
            Some((found, about)) if found == kind => Ok(about),
            _ => Err(DavError::Gone),
        }
    }

    /// The entries of an answer, by what the server says of each; `itself` is the collection. An entry that is
    /// named is there, unless the server says that it is not.
    fn entries(itself: &Url, multi: &Multi) -> Changes {
        let mut out = Changes::default();
        for said in &multi.said {
            let Ok(url) = itself.join(&said.href) else { continue };
            if url.key() == itself.key() {
                // the collection itself: a listing cut short is said with 507
                out.more |= said.status == Some(507);
                continue;
            }
            if !itself.holds(&url) {
                continue;
            }
            let tag = said.text(DAV, "getetag").and_then(|t| usable_tag(&t));
            match (said.status, tag) {
                (Some(404 | 410), _) => out.gone.push(url),
                (None | Some(200..=299), Some(tag)) => out.changed.push((url, tag)),
                _ => out.unclear.push(url),
            }
        }
        // An entry that was deleted and made again since a token is named twice by some servers (Stalwart): it
        // is there.
        let there: std::collections::BTreeSet<String> = out.changed.iter().map(|(url, _)| url.key()).chain(out.unclear.iter().map(Url::key)).collect();
        out.gone.retain(|url| !there.contains(&url.key()));
        out
    }

    /// What changed in the collection since `token`; without one, all it has.
    ///
    /// # Errors
    ///
    /// [`DavError::TokenGone`] when the server wants a full comparison, [`DavError::Unsupported`] (or
    /// another refusal) when it has no such report.
    pub fn changes(&self, collection: &Url, token: Option<&str>) -> Result<Changes, DavError> {
        let itself = collection.as_folder();
        let body = xml::request(
            "d:sync-collection",
            &format!(
                "<d:sync-token>{}</d:sync-token><d:sync-level>1</d:sync-level><d:prop><d:getetag/></d:prop>",
                xml::escape(token.unwrap_or_default())
            ),
        );
        let (at, multi) = self.ask("REPORT", &itself, "0", body).map_err(|e| match e {
            // servers say a token is old in many ways
            DavError::Refused(_) | DavError::Changed | DavError::Gone if token.is_some() => DavError::TokenGone,
            e => e,
        })?;
        let token = multi.sync_token.clone().filter(|t| t.len() <= TOKEN_MAX);
        Ok(Changes { token, ..Client::entries(&at.as_folder(), &multi) })
    }

    /// Every entry of the collection with its entity tag.
    ///
    /// # Errors
    ///
    /// As every request.
    pub fn listing(&self, collection: &Url) -> Result<Changes, DavError> {
        let itself = collection.as_folder();
        let body = xml::request("d:propfind", "<d:prop><d:getetag/><d:resourcetype/></d:prop>");
        let (at, multi) = self.ask("PROPFIND", &itself, "1", body)?;
        let all = Client::entries(&at.as_folder(), &multi);
        if all.more {
            return Err(DavError::Strange(String::from("the server cut its list short")));
        }
        Ok(all)
    }

    /// The entries at `urls` of the collection, in one request; one address after the other when the
    /// server has no such report. An address the server says nothing about is not in the answer.
    ///
    /// # Errors
    ///
    /// As every request.
    pub fn fetch(&self, collection: &Url, kind: Kind, urls: &[Url]) -> Result<Vec<Fetched>, DavError> {
        let itself = collection.as_folder();
        let (root, data) = match kind {
            Kind::Contacts => ("b:addressbook-multiget", "<b:address-data/>"),
            Kind::Events => ("c:calendar-multiget", "<c:calendar-data/>"),
        };
        let hrefs: String = urls.iter().map(|u| format!("<d:href>{}</d:href>", xml::escape(u.path()))).collect();
        let body = xml::request(root, &format!("<d:prop><d:getetag/>{data}</d:prop>{hrefs}"));
        let answer = match self.ask("REPORT", &itself, "0", body) {
            Ok((at, multi)) => (at.as_folder(), multi),
            Err(DavError::Net(NetError::TooLarge) | DavError::Strange(_)) if urls.len() > 1 => {
                // pictures, or one entry the server's answer breaks at: ask for half as many
                let (a, b) = urls.split_at(urls.len() / 2);
                let mut all = self.fetch(collection, kind, a)?;
                all.extend(self.fetch(collection, kind, b)?);
                return Ok(all);
            }
            Err(DavError::Net(NetError::TooLarge)) => return Ok(urls.iter().cloned().map(Fetched::Unusable).collect()),
            Err(DavError::Unsupported | DavError::Refused(_) | DavError::Gone | DavError::Server(500 | 501) | DavError::Strange(_)) => {
                return urls.iter().map(|u| self.get_or_not(u)).collect();
            }
            Err(e) => return Err(e),
        };
        let (at, multi) = answer;
        let mut out = Vec::new();
        for said in &multi.said {
            let Ok(url) = at.join(&said.href) else { continue };
            let Some(asked) = urls.iter().find(|u| u.key() == url.key()) else { continue };
            if matches!(said.status, Some(404 | 410)) {
                out.push(Fetched::Gone(asked.clone()));
                continue;
            }
            let etag = said.text(DAV, "getetag").and_then(|t| usable_tag(&t));
            let data = said.prop(kind.namespace(), kind.data()).map(|d: &El| d.text.as_str()).filter(|t| !t.trim().is_empty());
            match (etag, data) {
                (Some(_), Some(text)) if text.len() > RESOURCE_MAX => out.push(Fetched::Unusable(asked.clone())),
                (Some(etag), Some(text)) => out.push(Fetched::Entry { url: asked.clone(), etag, text: crlf(text.trim_start()) }),
                // some servers leave the text of an entry out: asked for alone it comes
                (_, _) => out.push(self.get_or_not(asked)?),
            }
        }
        // named as there and as gone in one answer: it is there
        let there: std::collections::BTreeSet<String> = out.iter().filter_map(|got| if let Fetched::Entry { url, .. } = got { Some(url.key()) } else { None }).collect();
        out.retain(|got| !matches!(got, Fetched::Gone(url) if there.contains(&url.key())));
        Ok(out)
    }

    /// One entry of several: a fault with this one is no reason to leave out the others.
    pub(crate) fn get_or_not(&self, url: &Url) -> Result<Fetched, DavError> {
        match self.get(url) {
            Err(DavError::Refused(_) | DavError::Server(500 | 501) | DavError::Unsupported | DavError::Changed | DavError::Full | DavError::Strange(_)) => {
                Ok(Fetched::NotNow(url.clone()))
            }
            got => got,
        }
    }

    /// One entry.
    ///
    /// # Errors
    ///
    /// As every request; an entry that is not there is [`Fetched::Gone`].
    pub fn get(&self, url: &Url) -> Result<Fetched, DavError> {
        let request = Request {
            method: "GET",
            url: url.clone(),
            headers: Vec::new(),
            body: Vec::new(),
            content_type: "",
            max_answer: RESOURCE_MAX as u64,
        };
        let response = match self.send(request, true) {
            Ok((_, response)) => response,
            Err(DavError::Net(NetError::TooLarge)) => return Ok(Fetched::Unusable(url.clone())),
            Err(e) => return Err(e),
        };
        match response.status {
            200 => {
                let etag = response.header("etag").and_then(usable_tag);
                match (etag, text_of(&response.body)) {
                    (Some(etag), Ok(text)) => Ok(Fetched::Entry { url: url.clone(), etag, text: crlf(&text) }),
                    _ => Ok(Fetched::Unusable(url.clone())),
                }
            }
            404 | 410 => Ok(Fetched::Gone(url.clone())),
            _ => Err(Client::failure(&response)),
        }
    }

    /// Writes an entry; its new entity tag when the server kept the text as it was sent (`None`: it has to
    /// be fetched again).
    ///
    /// # Errors
    ///
    /// [`DavError::Changed`] when the condition does not hold.
    pub fn put(&self, url: &Url, kind: Kind, text: &str, when: &When<'_>) -> Result<Option<String>, DavError> {
        let condition = match when {
            When::New => ("If-None-Match", String::from("*")),
            When::Still(tag) => ("If-Match", (*tag).to_string()),
        };
        let request = Request {
            method: "PUT",
            url: url.clone(),
            headers: vec![condition],
            body: crlf(text).into_bytes(),
            content_type: kind.content_type(),
            max_answer: 1024 * 1024,
        };
        let (_, response) = self.send(request, false)?;
        if !(200..300).contains(&response.status) {
            return Err(Client::failure(&response));
        }
        Ok(response.header("etag").and_then(usable_tag).filter(|tag| !tag.starts_with("W/")))
    }

    /// Deletes an entry that is still the version `tag`; one that is gone already is deleted. The server is
    /// asked to write no mail about it.
    ///
    /// # Errors
    ///
    /// [`DavError::Changed`] when it is another version.
    pub fn delete(&self, url: &Url, tag: &str) -> Result<(), DavError> {
        let request = Request {
            method: "DELETE",
            url: url.clone(),
            headers: vec![("If-Match", tag.to_string()), ("Schedule-Reply", String::from("F"))],
            body: Vec::new(),
            content_type: "",
            max_answer: 1024 * 1024,
        };
        let (_, response) = self.send(request, false)?;
        match response.status {
            200..=299 | 404 | 410 => Ok(()),
            _ => Err(Client::failure(&response)),
        }
    }
}

#[cfg(test)]
#[path = "client_test.rs"]
mod client_test;
