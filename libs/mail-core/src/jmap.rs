//! JMAP (RFC 8620 core, RFC 8621 mail) as a client speaks it, over the project's HTTP transport
//! ([`azul_storage::Transport`]): the session, the method calls, the mail objects AzMail needs (mailboxes, emails,
//! blobs, identities, submissions) and the delta calls with their state strings.
//!
//! Blocking, and no state beyond the session: what a sync keeps between two runs (which email has which UID, the
//! state strings) is `azul-mail`'s `jmap_source.rs`.
//!
//! The credentials go only into the `Authorization` header of calls to `https://` URLs (and to `http://` on this
//! computer, for a test server); a session that names another URL scheme is refused. A server is trusted with the
//! hosts its own session names: Fastmail serves downloads from another host than its API.
//!
//! Every list a server sends is bounded: the objects asked for in one call by the limits of the session (and by
//! [`GET_CHUNK`]), the query by [`MAX_EMAILS`], a redirect chain by [`MAX_REDIRECTS`].

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use azul_storage::{CallLimits, HttpCall, HttpReply, Method, Transport};
use base64::Engine as _;
use serde_json::{json, Map, Value};

use crate::account::{is_loopback_host, Secret};

/// The capability of the core objects.
pub const CORE: &str = "urn:ietf:params:jmap:core";
/// The capability of mailboxes and emails.
pub const MAIL: &str = "urn:ietf:params:jmap:mail";
/// The capability of identities and submissions (sending).
pub const SUBMISSION: &str = "urn:ietf:params:jmap:submission";
/// The capability of Sieve scripts (RFC 9661).
pub const SIEVE: &str = "urn:ietf:params:jmap:sieve";

/// The most emails of a call to `Email/get`, whatever the server allows.
pub const GET_CHUNK: usize = 200;
/// The most emails one account may have: a query past it is an error, not a sync that never ends.
pub const MAX_EMAILS: usize = 2_000_000;
/// How many redirects the session's address may go through.
pub const MAX_REDIRECTS: usize = 5;
/// The most bytes of a message AzMail downloads.
pub const MAX_BLOB: u64 = 256 << 20;
/// What a session answer, an API answer or an upload's answer may weigh.
const ANSWER: u64 = 64 << 20;

/// Why a JMAP call did not work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JmapError {
    /// No HTTP answer (DNS, connection, TLS, timeout).
    Http(String),
    /// The server refused the credentials (HTTP 401 or 403).
    Auth(String),
    /// Another HTTP status.
    Status(u16, String),
    /// The server's answer is none a JMAP server gives, or something this client does not accept.
    Protocol(String),
    /// A method call failed: the error type of RFC 8620 §3.6.2 (`cannotCalculateChanges`, `notFound`, ...).
    Method { kind: String, description: String },
    /// The server has no mail (no `urn:ietf:params:jmap:mail`).
    NoMail,
}

impl std::fmt::Display for JmapError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            JmapError::Http(e) => write!(f, "{e}"),
            JmapError::Auth(e) if e.is_empty() => write!(f, "the server refused the sign-in"),
            JmapError::Auth(e) => write!(f, "the server refused the sign-in: {e}"),
            JmapError::Status(code, text) if text.is_empty() => write!(f, "the server answered HTTP {code}"),
            JmapError::Status(code, text) => write!(f, "the server answered HTTP {code}: {text}"),
            JmapError::Protocol(e) => write!(f, "{e}"),
            JmapError::Method { kind, description } if description.is_empty() => write!(f, "the server said {kind}"),
            JmapError::Method { kind, description } => write!(f, "the server said {kind}: {description}"),
            JmapError::NoMail => write!(f, "this server has no JMAP mail"),
        }
    }
}

impl JmapError {
    /// Whether this is the method error `kind`.
    pub fn is_method(&self, wanted: &str) -> bool {
        matches!(self, JmapError::Method { kind, .. } if kind == wanted)
    }
}

/// How the client signs in.
#[derive(Clone)]
pub struct Credentials {
    user: String,
    secret: Secret,
    bearer: bool,
}

impl Credentials {
    /// A user name and a password (HTTP Basic).
    pub fn basic(user: &str, password: Secret) -> Credentials {
        Credentials {
            user: user.to_string(),
            secret: password,
            bearer: false,
        }
    }

    /// An access token or an API token (HTTP Bearer).
    pub fn bearer(token: Secret) -> Credentials {
        Credentials {
            user: String::new(),
            secret: token,
            bearer: true,
        }
    }

    fn header(&self) -> String {
        if self.bearer {
            format!("Bearer {}", self.secret.expose())
        } else {
            let pair = format!("{}:{}", self.user, self.secret.expose());
            format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(pair))
        }
    }
}

impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Credentials")
            .field("user", &self.user)
            .field("bearer", &self.bearer)
            .finish_non_exhaustive()
    }
}

/// What the session resource says (RFC 8620 §2), the parts a mail client uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub api_url: String,
    pub download_url: String,
    pub upload_url: String,
    pub event_source_url: Option<String>,
    pub username: String,
    /// The state of the session: a change says that the capabilities or the accounts changed.
    pub state: String,
    /// The account the mail is in.
    pub mail_account: String,
    /// The account submissions go through; `None`: the server cannot send.
    pub submission_account: Option<String>,
    pub max_objects_in_get: usize,
    pub max_objects_in_set: usize,
    pub max_calls_in_request: usize,
    pub max_upload: u64,
    /// The account Sieve scripts are kept in; `None`: the server has no JMAP Sieve.
    pub sieve_account: Option<String>,
}

fn text(value: &Value, key: &str) -> String {
    value.get(key).and_then(Value::as_str).unwrap_or_default().to_string()
}

fn number(value: &Value, key: &str, default: u64) -> u64 {
    value.get(key).and_then(Value::as_u64).unwrap_or(default)
}

impl Session {
    /// Reads the session resource.
    ///
    /// # Errors
    ///
    /// [`JmapError::NoMail`] for a server without the mail capability; [`JmapError::Protocol`] for a document that
    /// lacks what a client needs.
    pub fn parse(document: &Value) -> Result<Session, JmapError> {
        let capabilities = document
            .get("capabilities")
            .and_then(Value::as_object)
            .ok_or_else(|| JmapError::Protocol(String::from("the session has no capabilities")))?;
        if !capabilities.contains_key(MAIL) {
            return Err(JmapError::NoMail);
        }
        let core = capabilities.get(CORE).cloned().unwrap_or(Value::Null);
        let accounts = document.get("accounts").and_then(Value::as_object);
        let primary = |capability: &str| -> Option<String> {
            if let Some(id) = document
                .get("primaryAccounts")
                .and_then(|p| p.get(capability))
                .and_then(Value::as_str)
            {
                return Some(id.to_string());
            }
            // No primary account named: the first account that has the capability.
            accounts?
                .iter()
                .find(|(_, account)| {
                    account
                        .get("accountCapabilities")
                        .and_then(Value::as_object)
                        .is_some_and(|caps| caps.contains_key(capability))
                })
                .map(|(id, _)| id.clone())
        };
        let mail_account = primary(MAIL).ok_or(JmapError::NoMail)?;
        let api_url = text(document, "apiUrl");
        if api_url.is_empty() {
            return Err(JmapError::Protocol(String::from("the session has no apiUrl")));
        }
        let at_least = |n: u64, floor: u64| usize::try_from(n.max(floor)).unwrap_or(usize::MAX);
        Ok(Session {
            api_url,
            download_url: text(document, "downloadUrl"),
            upload_url: text(document, "uploadUrl"),
            event_source_url: Some(text(document, "eventSourceUrl")).filter(|u| !u.is_empty()),
            username: text(document, "username"),
            state: text(document, "state"),
            mail_account,
            submission_account: if capabilities.contains_key(SUBMISSION) { primary(SUBMISSION) } else { None },
            max_objects_in_get: at_least(number(&core, "maxObjectsInGet", 500), 1),
            max_objects_in_set: at_least(number(&core, "maxObjectsInSet", 500), 1),
            max_calls_in_request: at_least(number(&core, "maxCallsInRequest", 16), 1),
            max_upload: number(&core, "maxSizeUpload", 50 << 20),
            sieve_account: if capabilities.contains_key(SIEVE) { primary(SIEVE) } else { None },
        })
    }
}

// ==== URLs ====

/// `(scheme, authority, rest)` of an absolute `http(s)` URL; the rest starts with `/`, `?` or is empty.
fn split_url(url: &str) -> Option<(&str, &str, &str)> {
    let (scheme, rest) = url.split_once("://")?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    (!authority.is_empty()).then_some((scheme, authority, tail))
}

/// The host of an authority (`user@host:port`, `[::1]:8080`), in lower case.
fn host_of(authority: &str) -> String {
    let host = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
    let host = match host.strip_prefix('[') {
        Some(inner) => inner.split(']').next().unwrap_or_default(),
        None => host.split(':').next().unwrap_or_default(),
    };
    host.to_ascii_lowercase()
}

/// Whether the credentials may go to `url`: `https`, or `http` to this computer.
fn check_url(url: &str) -> Result<(), JmapError> {
    let Some((scheme, authority, _)) = split_url(url) else {
        return Err(JmapError::Protocol(format!("{url:?} is not an address of a server")));
    };
    match scheme.to_ascii_lowercase().as_str() {
        "https" => Ok(()),
        "http" if is_loopback_host(&host_of(authority)) => Ok(()),
        _ => Err(JmapError::Protocol(String::from(
            "the server names an address that is not encrypted (https): the sign-in is not sent there",
        ))),
    }
}

/// Where a server's stream is: what a client needs to open a connection to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Address {
    /// `https`: the connection is encrypted. `http` is only for this computer.
    pub tls: bool,
    pub host: String,
    pub port: u16,
    /// The path and the query, starting with `/`.
    pub target: String,
}

/// The parts of the absolute address `url`, which is `https`, or `http` to this computer: the sign-in goes nowhere else.
///
/// # Errors
///
/// The address is none, is not `https`, or names a port that is none.
pub fn parse_address(url: &str) -> Result<Address, JmapError> {
    check_url(url)?;
    let (scheme, authority, rest) =
        split_url(url).ok_or_else(|| JmapError::Protocol(format!("{url:?} is not an address of a server")))?;
    let tls = scheme.eq_ignore_ascii_case("https");
    let host = host_of(authority);
    let after_host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let port_text = match after_host.strip_prefix('[') {
        Some(inner) => inner.split_once("]:").map(|(_, p)| p),
        None => after_host.rsplit_once(':').map(|(_, p)| p),
    };
    let port = match port_text {
        Some(text) => text
            .parse::<u16>()
            .ok()
            .filter(|p| *p != 0)
            .ok_or_else(|| JmapError::Protocol(format!("{url:?} names a port that is none")))?,
        None if tls => 443,
        None => 80,
    };
    let rest = rest.split('#').next().unwrap_or_default();
    let target = if rest.starts_with('/') {
        rest.to_string()
    } else {
        format!("/{rest}")
    };
    Ok(Address { tls, host, port, target })
}

/// The URL `location` names when the call went to `from`: absolute, or an absolute path on the same server.
fn resolve(from: &str, location: &str) -> Result<String, JmapError> {
    if location.contains("://") {
        return Ok(location.to_string());
    }
    let (scheme, authority, _) = split_url(from)
        .ok_or_else(|| JmapError::Protocol(format!("{from:?} is not an address of a server")))?;
    if location.starts_with('/') {
        return Ok(format!("{scheme}://{authority}{location}"));
    }
    Err(JmapError::Protocol(format!("the redirect to {location:?} is not an address")))
}

/// Percent-encodes a value for a URL template (RFC 6570's simple expansion of the unreserved characters).
fn percent_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Fills a URL template: `{accountId}`, `{blobId}`, `{name}`, `{type}`.
fn expand(template: &str, values: &[(&str, &str)]) -> String {
    let mut url = template.to_string();
    for (name, value) in values {
        url = url.replace(&format!("{{{name}}}"), &percent_encode(value));
    }
    url
}

/// The address of the session resource for a server: `https://host[:port]/.well-known/jmap` (RFC 8620 §2.2).
pub fn well_known_url(host: &str, port: u16, tls: bool) -> String {
    let scheme = if tls { "https" } else { "http" };
    let default = if tls { 443 } else { 80 };
    let host = if host.contains(':') && !host.starts_with('[') { format!("[{host}]") } else { host.to_string() };
    if port == default || port == 0 {
        format!("{scheme}://{host}/.well-known/jmap")
    } else {
        format!("{scheme}://{host}:{port}/.well-known/jmap")
    }
}

// ==== The keywords of mail ====

/// The IMAP flag of a JMAP keyword (`$seen` is `\Seen`); other keywords are the same words.
pub fn flag_of_keyword(keyword: &str) -> String {
    match keyword {
        "$seen" => String::from("\\Seen"),
        "$flagged" => String::from("\\Flagged"),
        "$draft" => String::from("\\Draft"),
        "$answered" => String::from("\\Answered"),
        other => other.to_string(),
    }
}

/// The JMAP keyword of an IMAP flag (`\Seen` is `$seen`; keywords are lower case, RFC 8621 §4.1.1). `None` for
/// flags that stand for nothing in JMAP (`\Recent`, `\Deleted`).
pub fn keyword_of_flag(flag: &str) -> Option<String> {
    match flag.to_ascii_lowercase().as_str() {
        "\\seen" => Some(String::from("$seen")),
        "\\flagged" => Some(String::from("$flagged")),
        "\\draft" => Some(String::from("$draft")),
        "\\answered" => Some(String::from("$answered")),
        "\\recent" | "\\deleted" => None,
        other if other.starts_with('\\') => None,
        other => Some(other.to_string()),
    }
}

// ==== The objects ====

/// A mailbox.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mailbox {
    pub id: String,
    pub name: String,
    pub parent_id: Option<String>,
    /// `inbox`, `sent`, `drafts`, `trash`, `junk`, `archive`, ...
    pub role: Option<String>,
    pub total: u64,
    pub unread: u64,
}

/// An email as the list of mail needs it: where it is, what is set on it, when it came, how big it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmailInfo {
    pub id: String,
    pub blob_id: String,
    pub thread_id: String,
    pub mailboxes: BTreeSet<String>,
    pub keywords: BTreeSet<String>,
    /// `receivedAt`, seconds since 1970.
    pub received: i64,
    pub size: u64,
}

/// What `Email/changes` and `Mailbox/changes` say.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Changes {
    pub created: Vec<String>,
    pub updated: Vec<String>,
    pub destroyed: Vec<String>,
    pub new_state: String,
}

/// A sender identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    pub id: String,
    pub name: String,
    pub email: String,
}

fn parse_mailbox(value: &Value) -> Option<Mailbox> {
    Some(Mailbox {
        id: value.get("id")?.as_str()?.to_string(),
        name: text(value, "name"),
        parent_id: value.get("parentId").and_then(Value::as_str).map(str::to_string),
        role: value.get("role").and_then(Value::as_str).map(str::to_string),
        total: number(value, "totalEmails", 0),
        unread: number(value, "unreadEmails", 0),
    })
}

fn key_set(value: Option<&Value>) -> BTreeSet<String> {
    value
        .and_then(Value::as_object)
        .map(|map| {
            map.iter()
                .filter(|(_, on)| on.as_bool().unwrap_or(false))
                .map(|(key, _)| key.clone())
                .collect()
        })
        .unwrap_or_default()
}

fn parse_email(value: &Value) -> Option<EmailInfo> {
    Some(EmailInfo {
        id: value.get("id")?.as_str()?.to_string(),
        blob_id: text(value, "blobId"),
        thread_id: text(value, "threadId"),
        mailboxes: key_set(value.get("mailboxIds")),
        keywords: key_set(value.get("keywords")),
        received: value
            .get("receivedAt")
            .and_then(Value::as_str)
            .and_then(|date| chrono::DateTime::parse_from_rfc3339(date).ok())
            .map(|date| date.timestamp())
            .unwrap_or_default(),
        size: number(value, "size", 0),
    })
}

/// A JSON object from keys that are computed.
fn map_of<const N: usize>(pairs: [(String, Value); N]) -> Value {
    Value::Object(pairs.into_iter().collect())
}

fn strings(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default()
}

fn parse_changes(args: &Value) -> Changes {
    Changes {
        created: strings(args.get("created")),
        updated: strings(args.get("updated")),
        destroyed: strings(args.get("destroyed")),
        new_state: text(args, "newState"),
    }
}

/// The answers of one request, by call id.
#[derive(Debug, Clone)]
pub struct Responses(Vec<(String, Value, String)>);

impl Responses {
    /// The arguments of the answer to call `index` (the calls are numbered from 0 in the order sent), or the
    /// method error the server answered instead.
    ///
    /// # Errors
    ///
    /// [`JmapError::Method`] for an error answer, [`JmapError::Protocol`] when there is none.
    pub fn args(&self, index: usize) -> Result<&Value, JmapError> {
        let id = format!("c{index}");
        let (name, args, _) = self
            .0
            .iter()
            .find(|(_, _, call)| *call == id)
            .ok_or_else(|| JmapError::Protocol(format!("the server did not answer call {index}")))?;
        if name == "error" {
            return Err(JmapError::Method {
                kind: text(args, "type"),
                description: text(args, "description"),
            });
        }
        Ok(args)
    }
}

/// A JMAP session with a server.
pub struct Jmap {
    transport: Arc<dyn Transport>,
    authorization: String,
    session_url: String,
    pub session: Session,
}

impl std::fmt::Debug for Jmap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Jmap")
            .field("session_url", &self.session_url)
            .field("session", &self.session)
            .finish_non_exhaustive()
    }
}

fn snippet(reply: &HttpReply) -> String {
    // A problem document (RFC 7807) says what is wrong; anything else is cut short.
    if let Ok(value) = serde_json::from_slice::<Value>(&reply.body) {
        for key in ["detail", "title", "description"] {
            if let Some(text) = value.get(key).and_then(Value::as_str) {
                return text.chars().take(200).collect();
            }
        }
    }
    String::from_utf8_lossy(&reply.body).chars().take(120).collect::<String>().trim().to_string()
}

impl Jmap {
    /// Signs in at `session_url` (the session resource, or `https://host/.well-known/jmap`, which redirects to it)
    /// and reads the session.
    ///
    /// # Errors
    ///
    /// No answer, a refusal of the sign-in, a server without mail, or an answer that is no session.
    pub fn connect(
        transport: Arc<dyn Transport>,
        session_url: &str,
        credentials: &Credentials,
    ) -> Result<Jmap, JmapError> {
        let authorization = credentials.header();
        let mut url = session_url.to_string();
        let mut redirects = 0;
        let reply = loop {
            check_url(&url)?;
            let call = HttpCall {
                method: Method::Get,
                url: url.clone(),
                headers: vec![
                    (String::from("Authorization"), authorization.clone()),
                    (String::from("Accept"), String::from("application/json")),
                ],
                body: Vec::new(),
                content_type: String::new(),
                limits: CallLimits::listing(),
            };
            let reply = transport.send(&call).map_err(JmapError::Http)?;
            if matches!(reply.status, 301 | 302 | 303 | 307 | 308) {
                redirects += 1;
                let location = reply
                    .header("Location")
                    .ok_or_else(|| JmapError::Protocol(String::from("a redirect without a Location")))?
                    .to_string();
                if redirects > MAX_REDIRECTS {
                    return Err(JmapError::Protocol(String::from("too many redirects to the session")));
                }
                url = resolve(&url, &location)?;
                continue;
            }
            break reply;
        };
        match reply.status {
            200 => {}
            401 | 403 => return Err(JmapError::Auth(snippet(&reply))),
            404 => {
                return Err(JmapError::Status(
                    404,
                    String::from("there is no JMAP server at this address (/.well-known/jmap)"),
                ))
            }
            other => return Err(JmapError::Status(other, snippet(&reply))),
        }
        let document: Value = serde_json::from_slice(&reply.body)
            .map_err(|e| JmapError::Protocol(format!("the session is no JSON document: {e}")))?;
        let session = Session::parse(&document)?;
        for address in [&session.api_url, &session.download_url, &session.upload_url] {
            if !address.is_empty() {
                check_url(address)?;
            }
        }
        Ok(Jmap {
            transport,
            authorization,
            session_url: url,
            session,
        })
    }

    /// The address the session was read at (after the redirects).
    pub fn session_url(&self) -> &str {
        &self.session_url
    }

    fn send(
        &self,
        method: Method,
        url: &str,
        content_type: &str,
        body: Vec<u8>,
        accept: &str,
        limits: CallLimits,
    ) -> Result<HttpReply, JmapError> {
        check_url(url)?;
        let call = HttpCall {
            method,
            url: url.to_string(),
            headers: vec![
                (String::from("Authorization"), self.authorization.clone()),
                (String::from("Accept"), accept.to_string()),
            ],
            body,
            content_type: content_type.to_string(),
            limits,
        };
        let reply = self.transport.send(&call).map_err(JmapError::Http)?;
        match reply.status {
            200..=299 => Ok(reply),
            401 | 403 => Err(JmapError::Auth(snippet(&reply))),
            other => Err(JmapError::Status(other, snippet(&reply))),
        }
    }

    /// Sends the method calls in one request. `using` are the capabilities the calls need.
    ///
    /// # Errors
    ///
    /// The request failed; a method error is in the answer ([`Responses::args`]), not here.
    pub fn call(&self, using: &[&str], calls: &[(&str, Value)]) -> Result<Responses, JmapError> {
        if calls.len() > self.session.max_calls_in_request {
            return Err(JmapError::Protocol(format!(
                "{} method calls in one request: the server takes {}",
                calls.len(),
                self.session.max_calls_in_request
            )));
        }
        let method_calls: Vec<Value> = calls
            .iter()
            .enumerate()
            .map(|(i, (name, args))| json!([name, args, format!("c{i}")]))
            .collect();
        let body = json!({ "using": using, "methodCalls": method_calls });
        let reply = self.send(
            Method::Post,
            &self.session.api_url,
            "application/json",
            serde_json::to_vec(&body).map_err(|e| JmapError::Protocol(e.to_string()))?,
            "application/json",
            CallLimits {
                answer: azul_storage::transport::ExpectedBody::Json { max: ANSWER },
                ..CallLimits::listing()
            },
        )?;
        let document: Value = serde_json::from_slice(&reply.body)
            .map_err(|e| JmapError::Protocol(format!("the answer is no JSON document: {e}")))?;
        let answers = document
            .get("methodResponses")
            .and_then(Value::as_array)
            .ok_or_else(|| JmapError::Protocol(String::from("the answer has no methodResponses")))?;
        let mut out = Vec::with_capacity(answers.len());
        for answer in answers {
            let parts = answer.as_array().filter(|p| p.len() == 3);
            let Some(parts) = parts else {
                return Err(JmapError::Protocol(String::from("a method response is no triple")));
            };
            out.push((
                parts.first().and_then(Value::as_str).unwrap_or_default().to_string(),
                parts.get(1).cloned().unwrap_or(Value::Null),
                parts.get(2).and_then(Value::as_str).unwrap_or_default().to_string(),
            ));
        }
        Ok(Responses(out))
    }

    /// One method call of the mail capability and its answer's arguments.
    fn mail_call(&self, name: &str, args: Value) -> Result<Value, JmapError> {
        let responses = self.call(&[CORE, MAIL], &[(name, args)])?;
        Ok(responses.args(0)?.clone())
    }

    fn account(&self) -> &str {
        &self.session.mail_account
    }

    // ---- mailboxes ----

    /// Every mailbox, and the state they were read in.
    ///
    /// # Errors
    ///
    /// The call failed.
    pub fn mailboxes(&self) -> Result<(Vec<Mailbox>, String), JmapError> {
        let args = self.mail_call(
            "Mailbox/get",
            json!({ "accountId": self.account(), "ids": null,
                    "properties": ["id", "name", "parentId", "role", "totalEmails", "unreadEmails"] }),
        )?;
        let list = args.get("list").and_then(Value::as_array).cloned().unwrap_or_default();
        Ok((list.iter().filter_map(parse_mailbox).collect(), text(&args, "state")))
    }

    /// The address of the server's event stream (RFC 8620 section 7.3) for the object `types` (`Email`, `Mailbox`),
    /// with the server told to send a ping every `ping_seconds` (0: none), and the `Authorization` header to open
    /// it with. `None`: the server has no push.
    #[must_use]
    pub fn event_source(&self, types: &[&str], ping_seconds: u32) -> Option<(String, String)> {
        let template = self.session.event_source_url.as_deref()?;
        let url = template
            .replace("{types}", &types.join(","))
            .replace("{closeafter}", "no")
            .replace("{ping}", &ping_seconds.to_string());
        Some((url, self.authorization.clone()))
    }

    /// What changed in the mailboxes since `state`.
    ///
    /// # Errors
    ///
    /// The method error `cannotCalculateChanges` when the server no longer has that state: read the mailboxes again.
    pub fn mailbox_changes(&self, state: &str) -> Result<Changes, JmapError> {
        self.changes("Mailbox/changes", state)
    }

    /// Makes a mailbox and returns its id.
    ///
    /// # Errors
    ///
    /// The server refused (a name that is taken, a parent that is not there).
    pub fn create_mailbox(&self, name: &str, parent_id: Option<&str>) -> Result<String, JmapError> {
        let args = self.mail_call(
            "Mailbox/set",
            json!({ "accountId": self.account(),
                    "create": { "m1": { "name": name, "parentId": parent_id } } }),
        )?;
        created_id(&args, "m1", "notCreated")
    }

    /// Renames a mailbox and/or moves it under another parent (`Some(None)`: to the top).
    ///
    /// # Errors
    ///
    /// The server refused.
    pub fn update_mailbox(
        &self,
        id: &str,
        name: Option<&str>,
        parent_id: Option<Option<&str>>,
    ) -> Result<(), JmapError> {
        let mut patch = Map::new();
        if let Some(name) = name {
            patch.insert(String::from("name"), json!(name));
        }
        if let Some(parent) = parent_id {
            patch.insert(String::from("parentId"), json!(parent));
        }
        let args = self.mail_call(
            "Mailbox/set",
            json!({ "accountId": self.account(), "update": map_of([(id.to_string(), Value::Object(patch))]) }),
        )?;
        refused(&args, "notUpdated", id)
    }

    /// Deletes a mailbox; with `with_emails` the emails that are only in it go too (otherwise the server refuses a
    /// mailbox that is not empty).
    ///
    /// # Errors
    ///
    /// The server refused (a mailbox with children, one that is not empty).
    pub fn destroy_mailbox(&self, id: &str, with_emails: bool) -> Result<(), JmapError> {
        let args = self.mail_call(
            "Mailbox/set",
            json!({ "accountId": self.account(), "destroy": [id], "onDestroyRemoveEmails": with_emails }),
        )?;
        refused(&args, "notDestroyed", id)
    }

    // ---- emails ----

    /// The ids of every email of the account, the oldest first.
    ///
    /// # Errors
    ///
    /// The call failed, or the account has more than [`MAX_EMAILS`].
    pub fn all_email_ids(&self) -> Result<Vec<String>, JmapError> {
        self.query_all(&Value::Null)
    }

    /// The ids of every email that matches `filter` (`null`: all of them), the oldest first, page after page.
    ///
    /// # Errors
    ///
    /// The call failed, or more than [`MAX_EMAILS`] match.
    pub fn query_all(&self, filter: &Value) -> Result<Vec<String>, JmapError> {
        let mut ids: Vec<String> = Vec::new();
        loop {
            let args = self.mail_call(
                "Email/query",
                json!({ "accountId": self.account(), "filter": filter,
                        "sort": [{ "property": "receivedAt", "isAscending": true }],
                        "position": ids.len(), "limit": 1000, "calculateTotal": false }),
            )?;
            let page = strings(args.get("ids"));
            if page.is_empty() {
                return Ok(ids);
            }
            ids.extend(page);
            if ids.len() > MAX_EMAILS {
                return Err(JmapError::Protocol(format!(
                    "the account has more than {MAX_EMAILS} messages: AzMail does not sync that many"
                )));
            }
        }
    }

    /// The ids of the emails that match `filter` (RFC 8621 §4.4.1), the newest first, at most `limit`.
    ///
    /// # Errors
    ///
    /// The call failed.
    pub fn query(&self, filter: &Value, limit: usize) -> Result<Vec<String>, JmapError> {
        let args = self.mail_call(
            "Email/query",
            json!({ "accountId": self.account(), "filter": filter,
                    "sort": [{ "property": "receivedAt", "isAscending": false }],
                    "limit": limit.min(MAX_EMAILS), "calculateTotal": false }),
        )?;
        Ok(strings(args.get("ids")))
    }

    /// The emails with these ids, and the ids the server does not have, and the state they were read in (empty
    /// when `ids` is).
    ///
    /// # Errors
    ///
    /// The call failed.
    pub fn emails(&self, ids: &[String]) -> Result<(Vec<EmailInfo>, Vec<String>, String), JmapError> {
        let (mut found, mut missing, mut state) = (Vec::with_capacity(ids.len()), Vec::new(), String::new());
        let chunk = self.session.max_objects_in_get.min(GET_CHUNK);
        for part in ids.chunks(chunk) {
            let args = self.mail_call(
                "Email/get",
                json!({ "accountId": self.account(), "ids": part,
                        "properties": ["id", "blobId", "threadId", "mailboxIds", "keywords", "receivedAt", "size"] }),
            )?;
            found.extend(
                args.get("list")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(parse_email),
            );
            missing.extend(strings(args.get("notFound")));
            state = text(&args, "state");
        }
        Ok((found, missing, state))
    }

    /// The state of the emails now.
    ///
    /// # Errors
    ///
    /// The call failed.
    pub fn email_state(&self) -> Result<String, JmapError> {
        let args = self.mail_call(
            "Email/get",
            json!({ "accountId": self.account(), "ids": [], "properties": ["id"] }),
        )?;
        Ok(text(&args, "state"))
    }

    /// What changed in the emails since `state`, all of it (the pages `hasMoreChanges` announces are read).
    ///
    /// # Errors
    ///
    /// The method error `cannotCalculateChanges` when the server no longer has that state: read everything again.
    pub fn email_changes(&self, state: &str) -> Result<Changes, JmapError> {
        self.changes("Email/changes", state)
    }

    fn changes(&self, method: &str, state: &str) -> Result<Changes, JmapError> {
        let mut total = Changes {
            new_state: state.to_string(),
            ..Changes::default()
        };
        loop {
            let args = self.mail_call(
                method,
                json!({ "accountId": self.account(), "sinceState": total.new_state, "maxChanges": 500 }),
            )?;
            let page = parse_changes(&args);
            total.created.extend(page.created);
            total.updated.extend(page.updated);
            total.destroyed.extend(page.destroyed);
            let more = args.get("hasMoreChanges").and_then(Value::as_bool).unwrap_or(false);
            if page.new_state.is_empty() || (more && page.new_state == total.new_state) {
                return Err(JmapError::Protocol(format!("{method} does not advance")));
            }
            total.new_state = page.new_state;
            if !more {
                return Ok(total);
            }
        }
    }

    /// Sets (`on`) or takes away a keyword (`$seen`, `$flagged`) of the emails.
    ///
    /// # Errors
    ///
    /// The server refused one of them.
    pub fn set_keyword(&self, ids: &[String], keyword: &str, on: bool) -> Result<(), JmapError> {
        let patch = map_of([(format!("keywords/{keyword}"), if on { json!(true) } else { Value::Null })]);
        self.update_emails(ids, &patch)
    }

    /// Moves the emails out of the mailbox `from` into `to`.
    ///
    /// # Errors
    ///
    /// The server refused one of them.
    pub fn move_emails(&self, ids: &[String], from: &str, to: &str) -> Result<(), JmapError> {
        let patch = map_of([
            (format!("mailboxIds/{from}"), Value::Null),
            (format!("mailboxIds/{to}"), json!(true)),
        ]);
        self.update_emails(ids, &patch)
    }

    /// Puts the emails into the mailbox `to` as well (they are in both: JMAP's copy within an account).
    ///
    /// # Errors
    ///
    /// The server refused one of them.
    pub fn add_to_mailbox(&self, ids: &[String], to: &str) -> Result<(), JmapError> {
        self.update_emails(ids, &map_of([(format!("mailboxIds/{to}"), json!(true))]))
    }

    /// Takes the emails out of the mailbox `from`; an email that is in no other mailbox is deleted by the server (a
    /// JMAP email is always in one) - use [`Jmap::destroy_emails`] for those.
    ///
    /// # Errors
    ///
    /// The server refused one of them.
    pub fn remove_from_mailbox(&self, ids: &[String], from: &str) -> Result<(), JmapError> {
        self.update_emails(ids, &map_of([(format!("mailboxIds/{from}"), Value::Null)]))
    }

    fn update_emails(&self, ids: &[String], patch: &Value) -> Result<(), JmapError> {
        for part in ids.chunks(self.session.max_objects_in_set.min(GET_CHUNK)) {
            let update: Map<String, Value> = part.iter().map(|id| (id.clone(), patch.clone())).collect();
            let args = self.mail_call("Email/set", json!({ "accountId": self.account(), "update": update }))?;
            refused(&args, "notUpdated", "an email")?;
        }
        Ok(())
    }

    /// Deletes the emails for good, from every mailbox.
    ///
    /// # Errors
    ///
    /// The server refused one of them.
    pub fn destroy_emails(&self, ids: &[String]) -> Result<(), JmapError> {
        for part in ids.chunks(self.session.max_objects_in_set.min(GET_CHUNK)) {
            let args = self.mail_call("Email/set", json!({ "accountId": self.account(), "destroy": part }))?;
            refused(&args, "notDestroyed", "an email")?;
        }
        Ok(())
    }

    // ---- blobs ----

    /// Uploads bytes and returns their blob id.
    ///
    /// # Errors
    ///
    /// The server refused (too big, no room) or the call failed.
    pub fn upload(&self, bytes: &[u8], content_type: &str) -> Result<String, JmapError> {
        if self.session.upload_url.is_empty() {
            return Err(JmapError::Protocol(String::from("the server has no uploadUrl")));
        }
        if bytes.len() as u64 > self.session.max_upload {
            return Err(JmapError::Protocol(format!(
                "a message of {} bytes is bigger than the {} bytes this server takes",
                bytes.len(),
                self.session.max_upload
            )));
        }
        let url = expand(&self.session.upload_url, &[("accountId", self.account())]);
        let reply = self.send(
            Method::Post,
            &url,
            content_type,
            bytes.to_vec(),
            "application/json",
            CallLimits::upload(),
        )?;
        let document: Value = serde_json::from_slice(&reply.body)
            .map_err(|e| JmapError::Protocol(format!("the upload's answer is no JSON document: {e}")))?;
        Some(text(&document, "blobId"))
            .filter(|id| !id.is_empty())
            .ok_or_else(|| JmapError::Protocol(String::from("the upload's answer has no blobId")))
    }

    /// Downloads a blob (a message as the server has it, RFC 5322 bytes); at most `max` bytes.
    ///
    /// # Errors
    ///
    /// The server has no such blob, or it is bigger than `max`.
    pub fn download(&self, blob_id: &str, max: u64) -> Result<Vec<u8>, JmapError> {
        if self.session.download_url.is_empty() {
            return Err(JmapError::Protocol(String::from("the server has no downloadUrl")));
        }
        let url = expand(
            &self.session.download_url,
            &[
                ("accountId", self.account()),
                ("blobId", blob_id),
                ("type", "message/rfc822"),
                ("name", "message.eml"),
            ],
        );
        Ok(self
            .send(Method::Get, &url, "", Vec::new(), "message/rfc822", CallLimits::object(max.min(MAX_BLOB)))?
            .body)
    }

    /// Files an uploaded message as a new email in these mailboxes with these keywords; returns the email's id.
    ///
    /// # Errors
    ///
    /// The server refused it.
    pub fn import(
        &self,
        blob_id: &str,
        mailbox_ids: &[&str],
        keywords: &[String],
        received: Option<i64>,
    ) -> Result<String, JmapError> {
        let mut email = Map::new();
        email.insert(String::from("blobId"), json!(blob_id));
        email.insert(
            String::from("mailboxIds"),
            Value::Object(mailbox_ids.iter().map(|m| (m.to_string(), json!(true))).collect()),
        );
        email.insert(
            String::from("keywords"),
            Value::Object(keywords.iter().map(|k| (k.clone(), json!(true))).collect()),
        );
        if let Some(at) = received.and_then(|secs| chrono::DateTime::from_timestamp(secs, 0)) {
            email.insert(
                String::from("receivedAt"),
                json!(at.format("%Y-%m-%dT%H:%M:%SZ").to_string()),
            );
        }
        let args = self.mail_call(
            "Email/import",
            json!({ "accountId": self.account(), "emails": { "i1": email } }),
        )?;
        created_id(&args, "i1", "notCreated")
    }

    // ---- sending ----

    /// The sender identities of the account. An empty list: the server cannot send.
    ///
    /// # Errors
    ///
    /// The call failed.
    pub fn identities(&self) -> Result<Vec<Identity>, JmapError> {
        let Some(account) = self.session.submission_account.as_deref() else {
            return Ok(Vec::new());
        };
        let responses = self.call(
            &[CORE, SUBMISSION],
            &[("Identity/get", json!({ "accountId": account, "ids": null }))],
        )?;
        let args = responses.args(0)?;
        Ok(args
            .get("list")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|v| {
                Some(Identity {
                    id: v.get("id")?.as_str()?.to_string(),
                    name: text(v, "name"),
                    email: text(v, "email"),
                })
            })
            .collect())
    }

    /// Sends a message: it is uploaded, filed as a draft in `drafts` (any mailbox when the server has no Drafts),
    /// submitted by `identity_id` to `recipients` from `from` (the envelope, not the headers: Bcc is only here),
    /// and, once sent, moved to `sent`. Returns the email's id.
    ///
    /// # Errors
    ///
    /// The upload or the submission was refused: nothing was sent then.
    pub fn send_message(
        &self,
        raw: &[u8],
        identity_id: &str,
        from: &str,
        recipients: &[String],
        drafts: &str,
        sent: Option<&str>,
    ) -> Result<String, JmapError> {
        let account = self
            .session
            .submission_account
            .clone()
            .ok_or_else(|| JmapError::Protocol(String::from("this server does not send mail by JMAP")))?;
        let blob = self.upload(raw, "message/rfc822")?;
        let mut on_success = Map::new();
        on_success.insert(String::from("keywords/$draft"), Value::Null);
        on_success.insert(format!("mailboxIds/{drafts}"), Value::Null);
        if let Some(sent) = sent {
            on_success.insert(format!("mailboxIds/{sent}"), json!(true));
        }
        let rcpt: Vec<Value> = recipients.iter().map(|r| json!({ "email": r })).collect();
        let responses = self.call(
            &[CORE, MAIL, SUBMISSION],
            &[
                (
                    "Email/import",
                    json!({ "accountId": self.account(),
                            "emails": { "d1": { "blobId": blob,
                                                "mailboxIds": map_of([(drafts.to_string(), json!(true))]),
                                                "keywords": { "$draft": true, "$seen": true } } } }),
                ),
                (
                    "EmailSubmission/set",
                    json!({ "accountId": account,
                            "create": { "s1": { "identityId": identity_id, "emailId": "#d1",
                                                "envelope": { "mailFrom": { "email": from }, "rcptTo": rcpt } } },
                            "onSuccessUpdateEmail": { "#s1": Value::Object(on_success) } }),
                ),
            ],
        )?;
        let email = created_id(responses.args(0)?, "d1", "notCreated")?;
        let submission = responses.args(1)?;
        created_id(submission, "s1", "notCreated")?;
        Ok(email)
    }
}

/// A Sieve script of the account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SieveScript {
    pub id: String,
    pub name: String,
    pub active: bool,
    pub blob_id: String,
}

impl Jmap {
    /// The Sieve scripts of the account. Empty without Sieve.
    ///
    /// # Errors
    ///
    /// The call failed.
    pub fn sieve_scripts(&self) -> Result<Vec<SieveScript>, JmapError> {
        let Some(account) = self.session.sieve_account.as_deref() else {
            return Ok(Vec::new());
        };
        let responses = self.call(&[CORE, SIEVE], &[("SieveScript/get", json!({ "accountId": account, "ids": null }))])?;
        let args = responses.args(0)?;
        Ok(args
            .get("list")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|v| {
                Some(SieveScript {
                    id: v.get("id")?.as_str()?.to_string(),
                    name: text(v, "name"),
                    active: v.get("isActive").and_then(Value::as_bool).unwrap_or(false),
                    blob_id: text(v, "blobId"),
                })
            })
            .collect())
    }

    /// Puts the script `name` on the server and makes it the active one (RFC 9661 §2.2): an existing script of the
    /// name is replaced, a new one is made. The server checks the script; a script it refuses is an error with its
    /// reason, and the old one stays.
    ///
    /// # Errors
    ///
    /// The server has no Sieve, refused the script, or the call failed.
    pub fn put_sieve_script(&self, name: &str, script: &str) -> Result<String, JmapError> {
        let account = self
            .session
            .sieve_account
            .clone()
            .ok_or_else(|| JmapError::Protocol(String::from("this server has no Sieve over JMAP")))?;
        let blob = self.upload(script.as_bytes(), "application/sieve")?;
        let existing = self.sieve_scripts()?.into_iter().find(|s| s.name == name);
        let (change, key) = match &existing {
            Some(old) => (json!({ "update": map_of([(old.id.clone(), json!({ "blobId": blob }))]) }), old.id.clone()),
            None => (json!({ "create": { "s1": { "name": name, "blobId": blob } } }), String::from("#s1")),
        };
        let mut args = serde_json::Map::new();
        args.insert(String::from("accountId"), json!(account));
        for (k, v) in change.as_object().cloned().unwrap_or_default() {
            args.insert(k, v);
        }
        args.insert(String::from("onSuccessActivateScript"), json!(key));
        let responses = self.call(&[CORE, SIEVE], &[("SieveScript/set", Value::Object(args))])?;
        let reply = responses.args(0)?;
        match &existing {
            Some(old) => {
                refused(reply, "notUpdated", &old.id)?;
                Ok(old.id.clone())
            }
            None => created_id(reply, "s1", "notCreated"),
        }
    }
}

/// The id of the object a `/set` or `/import` call created under `creation`, or why it was not.
fn created_id(args: &Value, creation: &str, not_created: &str) -> Result<String, JmapError> {
    if let Some(id) = args
        .get("created")
        .and_then(|c| c.get(creation))
        .and_then(|o| o.get("id"))
        .and_then(Value::as_str)
    {
        return Ok(id.to_string());
    }
    Err(set_error(args, not_created, creation))
}

/// Ok, or the error of a `/set` that refused `what`.
fn refused(args: &Value, not_done: &str, what: &str) -> Result<(), JmapError> {
    let refusals = args.get(not_done).and_then(Value::as_object);
    match refusals.and_then(|map| map.iter().next()) {
        None => Ok(()),
        Some((_, error)) => Err(JmapError::Method {
            kind: text(error, "type"),
            description: if text(error, "description").is_empty() {
                format!("({what})")
            } else {
                text(error, "description")
            },
        }),
    }
}

fn set_error(args: &Value, not_done: &str, creation: &str) -> JmapError {
    match args.get(not_done).and_then(|m| m.get(creation)) {
        Some(error) => JmapError::Method {
            kind: text(error, "type"),
            description: text(error, "description"),
        },
        None => JmapError::Protocol(format!("the server created nothing for {creation}")),
    }
}

/// The mailboxes as a tree path: the names from the top, joined with `/`; a `/` inside a name is written `∕`.
pub fn mailbox_path(mailboxes: &[Mailbox], id: &str) -> Option<String> {
    let by_id: BTreeMap<&str, &Mailbox> = mailboxes.iter().map(|m| (m.id.as_str(), m)).collect();
    let mut names = Vec::new();
    let mut at = by_id.get(id).copied()?;
    // The chain of parents ends at the top; a loop (a broken server) ends it too.
    for _ in 0..64 {
        names.push(at.name.replace('/', "\u{2215}"));
        match at.parent_id.as_deref().and_then(|parent| by_id.get(parent).copied()) {
            Some(parent) => at = parent,
            None => {
                names.reverse();
                return Some(names.join("/"));
            }
        }
    }
    None
}

#[cfg(test)]
#[path = "jmap_test.rs"]
mod jmap_test;
