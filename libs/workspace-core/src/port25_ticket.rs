//! Sending the port 25 request as a ticket through the provider's own API, for the three providers
//! whose API has the call (Linode, Vultr, OVHcloud). The user presses "Send this ticket for me"
//! after a preview of exactly what will be sent and with whose key.
//!
//! What this module guarantees:
//!
//! - [`preview`] shows the call as it will go: the address, the subject and the text after the
//!   provider's caps. It holds no secret and makes no call.
//! - [`send`] makes ONE call. It never retries: a ticket that may have arrived is told as such, and
//!   the user looks at the list of tickets before sending again.
//! - The key is the user's own, in the key store. It is in the headers of the call and nowhere else:
//!   not in a file, a log line, a problem text or a command line. Every text that comes back from
//!   the provider is blanked of it.
//! - The key an earlier version kept for the servers it ordered is used only while it is still there
//!   (`vm::token::sweep`) and no key was saved for tickets; the sheet says which one is used. The
//!   ticket key has an entry of its own.
//!
//! Where the real services may differ: the calls come from the API pages of the providers (read
//! 2026-12-09, `vm::unblock`): Linode `POST /support/tickets` with `summary` and `description`,
//! Vultr `POST /v2/tickets` with `subject` and `description`, OVHcloud `POST /support/tickets/create`
//! with `subject`, `body` and `category` as a signed request. The answers are read for an id by
//! their field names (`id`, `ticketId`, `ticketNumber`, also under `ticket`); an answer without one
//! is a ticket without a number, not a failure. The tests use a recorded transport and make no real
//! call.

use std::time::Duration;

use azul_crypto::compat::ovh_request_signature;
use azul_storage::{
    keyring::KeyringStore,
    transport::{CallLimits, ExpectedBody, HttpCall, HttpReply, Method, RequestTimeout, Transport},
};
use serde_json::{json, Value};

use crate::{
    limits::{cap_text, Limits},
    providers::{ProviderId as DnsProviderId, SavedKey},
    stalwart_plan::Secret,
    vm::{
        api::{ApiError, ErrorKind, TOKEN_MAX},
        model::ProviderId,
        token::TokenVault,
        unblock::{Ticket, TicketApi, TicketAuth, Unblock},
    },
    words::{redact, redact_hex_runs, Outcome, Words},
};

/// How long the call may take, in seconds.
pub const SEND_SECONDS: u64 = 30;

/// The answer of a ticket call is small; this is the cap, in bytes.
pub const ANSWER_MAX: u64 = 64 * 1024;

/// The most characters of an id the page shows.
pub const ID_CHARS: usize = 32;

/// Which of the three providers a row is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Linode,
    Vultr,
    Ovh,
}

impl Way {
    /// The way of a provider row, or `None` for a provider whose API has no ticket call.
    #[must_use]
    pub fn of(entry: &Unblock) -> Option<Way> {
        entry.ticket_api.value?;
        match entry.id {
            "linode" => Some(Way::Linode),
            "vultr" => Some(Way::Vultr),
            "ovhcloud" => Some(Way::Ovh),
            _ => None,
        }
    }

    /// What kind of key this way takes.
    #[must_use]
    pub fn key_kind(self) -> KeyKind {
        match self {
            Way::Linode | Way::Vultr => KeyKind::Token,
            Way::Ovh => KeyKind::OvhKey,
        }
    }

    /// The key of the words that say where to make the key and what it needs.
    #[must_use]
    pub fn key_words(self) -> &'static str {
        match self {
            Way::Linode => "azworkspace-port25-key-linode",
            Way::Vultr => "azworkspace-port25-key-vultr",
            Way::Ovh => "azworkspace-port25-key-ovh",
        }
    }
}

/// What the key is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyKind {
    /// One token.
    Token,
    /// The three values of OVHcloud (application key, application secret, consumer key) and a region.
    OvhKey,
}

/// A key as the call needs it. `Debug` prints no value.
#[derive(Clone)]
pub enum TicketKey {
    Token(Secret),
    Ovh(SavedKey),
}

impl std::fmt::Debug for TicketKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TicketKey::Token(_) => f.write_str("TicketKey::Token(***)"),
            TicketKey::Ovh(_) => f.write_str("TicketKey::Ovh(***)"),
        }
    }
}

impl TicketKey {
    /// The values that must never appear in a text shown to the user.
    fn secrets(&self) -> Vec<String> {
        match self {
            TicketKey::Token(token) => vec![token.expose().to_string()],
            TicketKey::Ovh(saved) => ["app_key", "app_secret", "consumer_key"].iter().filter_map(|name| saved.get(name)).map(str::to_string).collect(),
        }
    }
}

/// Where the key that was found came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// Saved for tickets.
    Ticket,
    /// Saved by an earlier version for the servers it ordered (the page says so).
    Servers,
}

/// What a press on "Send this ticket for me" will do, as the preview shows it. No secret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preview {
    pub provider: &'static str,
    pub method: &'static str,
    /// The whole address of the call (OVHcloud: of the region of the key, EU until a key says other).
    pub url: String,
    /// What the key must be allowed to do, in the provider's words.
    pub scope: &'static str,
    /// The right reaches far into the account: the page advises a key made only for this.
    pub own_key: bool,
    /// The subject and the text after the provider's caps: exactly what is sent.
    pub subject: String,
    pub body: String,
    /// What was cut to fit.
    pub notes: Vec<Words>,
    pub kind: KeyKind,
}

/// The call as it will go, for the user to read first.
///
/// # Errors
///
/// `azworkspace-port25-send-none` for a provider whose API has no ticket call.
pub fn preview(entry: &Unblock, ticket: &Ticket) -> Outcome<Preview> {
    let (way, api) = way_of(entry)?;
    let (subject, body, notes) = fit(api, ticket);
    Ok(Preview {
        provider: entry.name,
        method: api.method,
        url: api.url.to_string(),
        scope: api.scope,
        own_key: api.own_key,
        subject,
        body,
        notes,
        kind: way.key_kind(),
    })
}

fn way_of(entry: &Unblock) -> Outcome<(Way, TicketApi)> {
    match (Way::of(entry), entry.ticket_api.value) {
        (Some(way), Some(api)) => Ok((way, api)),
        _ => Err(Words::new("azworkspace-port25-send-none").arg("provider", entry.name)),
    }
}

/// The subject and the text cut to the provider's caps.
fn fit(api: TicketApi, ticket: &Ticket) -> (String, String, Vec<Words>) {
    let (subject, cut_subject) = cap_text(&ticket.subject, api.summary_max as usize, "azworkspace-port25-send-cut-subject");
    let (body, cut_body) = cap_text(&ticket.body, api.description_max as usize, "azworkspace-port25-send-cut-text");
    let mut notes = ticket.notes.clone();
    notes.extend(cut_subject);
    notes.extend(cut_body);
    (subject, body, notes)
}

/// The JSON of the call, with the field names of the provider.
#[must_use]
pub fn body_json(way: Way, subject: &str, text: &str) -> Value {
    match way {
        Way::Linode => json!({ "summary": subject, "description": text }),
        Way::Vultr => json!({ "subject": subject, "description": text }),
        Way::Ovh => json!({ "subject": subject, "body": text, "category": "assistance" }),
    }
}

// ---- the key store ----

/// The entry of the key made for tickets at one provider.
#[must_use]
pub fn entry_name(entry: &Unblock) -> String {
    format!("azworkspace/ticket-key/{}", entry.id)
}

/// The provider whose token of an earlier version may stand in.
fn servers_token(way: Way) -> Option<ProviderId> {
    match way {
        Way::Linode => Some(ProviderId::Linode),
        Way::Vultr => Some(ProviderId::Vultr),
        Way::Ovh => None,
    }
}

/// The key the user saved, and where it came from; `None` when there is none. A blocking call: a
/// worker reads it.
///
/// # Errors
///
/// `azworkspace-port25-key-keyring` when the key store cannot be read,
/// `azworkspace-port25-key-unreadable` when what it holds is not a key of this version.
pub fn load_key(entry: &Unblock, keyring: &dyn KeyringStore) -> Outcome<Option<(TicketKey, Source)>> {
    let (way, _) = way_of(entry)?;
    let keyring_words = || Words::new("azworkspace-port25-key-keyring").arg("provider", entry.name);
    let unreadable = || Words::new("azworkspace-port25-key-unreadable").arg("provider", entry.name);
    if let Some(text) = keyring.get(&entry_name(entry)).map_err(|_| keyring_words())?.filter(|t| !t.is_empty()) {
        return match way.key_kind() {
            KeyKind::Token => Ok(Some((TicketKey::Token(Secret::new(&text)), Source::Ticket))),
            KeyKind::OvhKey => {
                let saved: SavedKey = serde_json::from_str(&text).map_err(|_| unreadable())?;
                if saved.provider != DnsProviderId::Ovh.slug() {
                    return Err(unreadable());
                }
                Ok(Some((TicketKey::Ovh(saved), Source::Ticket)))
            }
        };
    }
    if let Some(provider) = servers_token(way) {
        if let Some(token) = TokenVault::new(keyring).load(provider)? {
            return Ok(Some((TicketKey::Token(token), Source::Servers)));
        }
    }
    Ok(None)
}

/// What the user typed for the key of a token provider, as a secret: no spaces, no control characters, printable ASCII, at most
/// [`TOKEN_MAX`] characters.
///
/// # Errors
///
/// `azworkspace-vm-token-shape`.
pub fn token_key(text: &str) -> Outcome<TicketKey> {
    let text = text.trim();
    let fine = !text.is_empty() && text.len() <= TOKEN_MAX && text.bytes().all(|b| b.is_ascii_graphic());
    if fine {
        Ok(TicketKey::Token(Secret::new(text)))
    } else {
        Err(Words::new("azworkspace-vm-token-shape").arg("max", TOKEN_MAX))
    }
}

/// What the user typed for the key of OVHcloud: the three values and the region (`eu`, `ca`, `us`;
/// empty is `eu`).
///
/// # Errors
///
/// `azworkspace-prov-key-missing` with the field, or `azworkspace-prov-key-invalid`.
pub fn ovh_key(application_key: &str, application_secret: &str, consumer_key: &str, region: &str) -> Outcome<TicketKey> {
    SavedKey::new(DnsProviderId::Ovh, &[("app_key", application_key), ("app_secret", application_secret), ("consumer_key", consumer_key), ("region", region)]).map(TicketKey::Ovh)
}

/// Keeps the key for tickets of this provider, replacing the old one.
///
/// # Errors
///
/// `azworkspace-port25-key-keyring` when the store does not take it: the key is then not kept
/// anywhere, and the user pastes it again next time.
pub fn save_key(entry: &Unblock, key: &TicketKey, keyring: &dyn KeyringStore) -> Outcome<()> {
    let (way, _) = way_of(entry)?;
    let text = match (way.key_kind(), key) {
        (KeyKind::Token, TicketKey::Token(token)) => token.expose().to_string(),
        (KeyKind::OvhKey, TicketKey::Ovh(saved)) => serde_json::to_string(saved).map_err(|_| Words::new("azworkspace-port25-key-keyring").arg("provider", entry.name))?,
        _ => return Err(Words::new("azworkspace-port25-key-wrong").arg("provider", entry.name)),
    };
    keyring.set(&entry_name(entry), &text).map_err(|_| Words::new("azworkspace-port25-key-keyring").arg("provider", entry.name))
}

/// Takes the key made for tickets out of the key store (the one kept for servers stays).
///
/// # Errors
///
/// `azworkspace-port25-key-keyring`.
pub fn forget_key(entry: &Unblock, keyring: &dyn KeyringStore) -> Outcome<()> {
    keyring.delete(&entry_name(entry)).map_err(|_| Words::new("azworkspace-port25-key-keyring").arg("provider", entry.name))
}

// ---- the call ----

/// A ticket that was opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sent {
    /// The number the provider gave it; empty when the answer had none.
    pub id: String,
}

/// The id in an answer, as short text.
fn id_of(value: &Value) -> String {
    for holder in [value, &value["ticket"]] {
        for name in ["ticketNumber", "ticketId", "id"] {
            let text = match &holder[name] {
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                _ => continue,
            };
            let plain: String = text.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')).take(ID_CHARS).collect();
            if !plain.is_empty() {
                return plain;
            }
        }
    }
    String::new()
}

/// What the provider said was wrong, in a few words: its code word and its message.
fn said(reply: &HttpReply) -> (String, String) {
    let value: Value = serde_json::from_slice(&reply.body).unwrap_or(Value::Null);
    let code = value["class"].as_str().or_else(|| value["errors"][0]["field"].as_str()).unwrap_or_default().to_string();
    let message = value["errors"][0]["reason"].as_str().or_else(|| value["message"].as_str()).or_else(|| value["error"].as_str()).unwrap_or_default().to_string();
    (code, message)
}

/// The words of a failure of the call.
fn failure_words(provider: &str, api: TicketApi, reply: &HttpReply, secrets: &[String]) -> Words {
    let (code, message) = said(reply);
    let retry = reply.header("retry-after").and_then(|v| v.trim().parse::<u64>().ok());
    let error = ApiError::classify(reply.status, &code, &message, retry);
    let key = match error.kind {
        ErrorKind::InvalidToken => "azworkspace-port25-send-err-key",
        ErrorKind::NoPermission => "azworkspace-port25-send-err-permission",
        ErrorKind::RateLimited => "azworkspace-port25-send-err-rate",
        ErrorKind::ServerSide => "azworkspace-port25-send-err-maybe",
        _ => "azworkspace-port25-send-err-other",
    };
    let refs: Vec<&str> = secrets.iter().map(String::as_str).collect();
    let (message, _) = cap_text(&redact_hex_runs(&redact(&error.message, &refs)), 160, "azworkspace-limit-name");
    Words::new(key)
        .arg("provider", provider)
        .arg("status", error.status)
        .arg("message", message)
        .arg("scope", api.scope)
        .arg("seconds", error.retry_after.unwrap_or(30))
}

fn call(method: Method, url: &str, headers: Vec<(String, String)>, body: Option<&Value>, limits: &Limits) -> HttpCall {
    HttpCall {
        method,
        url: url.to_string(),
        headers,
        body: body.map(|b| b.to_string().into_bytes()).unwrap_or_default(),
        content_type: if body.is_some() { "application/json".to_string() } else { String::new() },
        limits: CallLimits { timeout: RequestTimeout::Overall(Duration::from_secs(SEND_SECONDS)), answer: ExpectedBody::Json { max: ANSWER_MAX.min(limits.web_answer_bytes as u64) } },
    }
}

fn plain_headers() -> Vec<(String, String)> {
    vec![("Accept".to_string(), "application/json".to_string()), ("User-Agent".to_string(), concat!("AzWorkspace/", env!("CARGO_PKG_VERSION")).to_string())]
}

/// The address of OVHcloud's API for the region of a key (one of three that are known).
fn ovh_base(region: &str) -> &'static str {
    match region.trim().to_ascii_lowercase().as_str() {
        "ca" => "https://ca.api.ovh.com/v1",
        "us" => "https://api.us.ovhcloud.com/v1",
        _ => "https://eu.api.ovh.com/v1",
    }
}

/// The whole address the ticket goes to for `key` (the region of an OVHcloud key picks the host).
#[must_use]
pub fn url_for(entry: &Unblock, key: &TicketKey) -> Option<String> {
    let (way, api) = way_of(entry).ok()?;
    Some(match (way, key) {
        (Way::Ovh, TicketKey::Ovh(saved)) => format!("{}/support/tickets/create", ovh_base(saved.get("region").unwrap_or("eu"))),
        _ => api.url.to_string(),
    })
}

/// Opens the ticket. ONE call, never repeated. `preview` is what the user saw and confirmed.
///
/// # Errors
///
/// The words of what went wrong: the key does not fit the provider, the address is not https, the
/// provider cannot be reached (`azworkspace-port25-send-lost`: the ticket may have arrived), or the
/// provider said no (`azworkspace-port25-send-err-*`, with its message blanked of the key).
pub fn send(entry: &Unblock, ticket: &Ticket, key: &TicketKey, transport: &dyn Transport, limits: &Limits) -> Outcome<Sent> {
    let (way, api) = way_of(entry)?;
    let (subject, text, _) = fit(api, ticket);
    let body = body_json(way, &subject, &text);
    let secrets = key.secrets();
    let url = url_for(entry, key).ok_or_else(|| Words::new("azworkspace-port25-send-none").arg("provider", entry.name))?;
    if !url.starts_with("https://") {
        return Err(Words::new("azworkspace-port25-send-refused").arg("provider", entry.name));
    }
    let mut headers = plain_headers();
    match (api.auth, key) {
        (TicketAuth::Bearer, TicketKey::Token(token)) => {
            if token.expose().len() > TOKEN_MAX {
                return Err(Words::new("azworkspace-vm-token-shape").arg("max", TOKEN_MAX));
            }
            headers.push(("Authorization".to_string(), format!("Bearer {}", token.expose())));
        }
        (TicketAuth::SignedRequest, TicketKey::Ovh(saved)) => {
            let application = saved.get("app_key").ok_or_else(|| Words::new("azworkspace-prov-key-missing").arg("field", "app_key"))?;
            let secret = saved.secret("app_secret")?;
            let consumer = saved.secret("consumer_key")?;
            let base = ovh_base(saved.get("region").unwrap_or("eu"));
            // the signature holds the time of the server: its clock, not ours
            let asked = transport.send(&call(Method::Get, &format!("{base}/auth/time"), plain_headers(), None, limits)).map_err(|_| Words::new("azworkspace-port25-send-not-sent").arg("provider", entry.name))?;
            let timestamp = serde_json::from_slice::<Value>(&asked.body).ok().and_then(|v| v.as_i64()).filter(|_| asked.is_success()).ok_or_else(|| Words::new("azworkspace-port25-send-not-sent").arg("provider", entry.name))?;
            let signature = ovh_request_signature(secret.expose(), consumer.expose(), "POST", &url, &body.to_string(), timestamp);
            headers.push(("X-Ovh-Application".to_string(), application.to_string()));
            headers.push(("X-Ovh-Consumer".to_string(), consumer.expose().to_string()));
            headers.push(("X-Ovh-Timestamp".to_string(), timestamp.to_string()));
            headers.push(("X-Ovh-Signature".to_string(), signature));
        }
        _ => return Err(Words::new("azworkspace-port25-key-wrong").arg("provider", entry.name)),
    }
    let reply = transport.send(&call(Method::Post, &url, headers, Some(&body), limits)).map_err(|_| Words::new("azworkspace-port25-send-lost").arg("provider", entry.name))?;
    if reply.is_success() {
        let value: Value = serde_json::from_slice(&reply.body).unwrap_or(Value::Null);
        return Ok(Sent { id: id_of(&value) });
    }
    Err(failure_words(entry.name, api, &reply, &secrets))
}

#[cfg(test)]
#[path = "port25_ticket_test.rs"]
mod port25_ticket_test;
