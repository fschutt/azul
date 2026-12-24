//! The web side the providers share: the base address (https only, a plain loopback address only
//! for a local stack), the token in the `Authorization` header and nowhere else, the caps of an
//! answer, and the one list of things that can go wrong, with the words for each.
//!
//! The providers differ in their JSON, not in how a call is sent or how a failure is told: what
//! reads an answer hands the status and the message to [`ApiError::classify`]. The delete of a
//! server ([`super::remove`]) and the request for port 25 ([`crate::port25_ticket`]) use it.

use std::time::Duration;

use azul_storage::transport::{CallLimits, ExpectedBody, HttpCall, HttpReply, Method, RequestTimeout, Transport};
use serde_json::Value;

use super::model::ProviderId;
use crate::{
    limits::{cap_text, Limits},
    stalwart_plan::Secret,
    words::{redact_hex_runs, Outcome, Words},
};

/// How long one call may take, in seconds.
pub const CALL_SECS: u64 = 30;
/// The longest a wait for a rate limit may be told to the user, in seconds.
pub const MAX_RETRY_AFTER: u64 = 3600;
/// The longest a token may be. Real tokens are 36 to 71 characters.
pub const TOKEN_MAX: usize = 256;

/// Where the calls of one provider go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoint {
    /// The base address, without a trailing slash.
    pub base: String,
    plain_loopback: bool,
}

impl Endpoint {
    /// The real service: https only.
    #[must_use]
    pub fn production(base: &str) -> Endpoint {
        Endpoint { base: base.trim_end_matches('/').to_string(), plain_loopback: false }
    }

    /// A local stack or a test: the base may be plain `http` on the loopback.
    #[must_use]
    pub fn local(base: &str) -> Endpoint {
        Endpoint { base: base.trim_end_matches('/').to_string(), plain_loopback: true }
    }

    /// Whether `url` may be called: https, or (only for a local stack) http on the loopback.
    #[must_use]
    pub fn allows(&self, url: &str) -> bool {
        if url.starts_with("https://") {
            return true;
        }
        let Some(rest) = url.strip_prefix("http://") else { return false };
        // the host ends at the first `/` or `:`, except an IPv6 address, which is in brackets
        let host = match rest.strip_prefix('[') {
            Some(inner) => inner.split_once(']').map_or("", |(address, _)| address),
            None => rest.split(['/', ':']).next().unwrap_or_default(),
        };
        self.plain_loopback && matches!(host, "127.0.0.1" | "localhost" | "::1")
    }
}

/// What kind of trouble a provider reported.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    /// The token is wrong, expired or deleted (401).
    InvalidToken,
    /// The token is good and may not do this (403): it is read only, or lacks the project.
    NoPermission,
    /// The account must first do something at the provider: a payment method, a verification.
    NeedsAccountStep,
    /// The account has no room for another server (a limit of servers, of cores, of money).
    QuotaExceeded,
    /// The size or the place cannot be had now (out of stock, retired, no capacity).
    Unavailable,
    /// Too many calls: wait.
    RateLimited,
    /// The name (or the key) is there already.
    Duplicate,
    /// The request is not valid: a field the provider does not take.
    Invalid,
    /// Nothing of that id.
    NotFound,
    /// The provider failed on its side (5xx): the call may or may not have been handled.
    ServerSide,
    /// Anything else.
    Other,
}

/// One failure, as the provider told it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApiError {
    pub kind: ErrorKind,
    pub status: u16,
    /// The provider's own code word, cut (`resource_unavailable`).
    pub code: String,
    /// The provider's own message, cut and blanked of anything that looks like a secret.
    pub message: String,
    /// Seconds to wait, for a rate limit.
    pub retry_after: Option<u64>,
}

impl ApiError {
    /// The failure behind a status, a code word and a message. The word lists are the documented
    /// codes of the four providers; an unknown word falls back to the status.
    #[must_use]
    pub fn classify(status: u16, code: &str, message: &str, retry_after: Option<u64>) -> ApiError {
        let wanted = format!("{code} {message}").to_ascii_lowercase();
        let has = |words: &[&str]| words.iter().any(|w| wanted.contains(w));
        let kind = if status == 401 {
            ErrorKind::InvalidToken
        } else if (500..600).contains(&status) {
            // a failure on the provider's side says nothing about the work, whatever its words are
            ErrorKind::ServerSide
        } else if status == 429 || has(&["rate_limit", "rate limit", "too many requests"]) {
            ErrorKind::RateLimited
        } else if status == 402 || has(&["payment", "billing", "verify your account", "account is not verified", "unverified", "identity"]) {
            ErrorKind::NeedsAccountStep
        } else if has(&["resource_limit", "limit_reached", "limit reached", "quota", "exceed", "maximum number", "server limit", "droplet limit", "too many servers"]) {
            ErrorKind::QuotaExceeded
        } else if has(&["resource_unavailable", "unavailable", "out of stock", "sold out", "no capacity", "not available", "capacity", "unsupported_location", "location disabled", "deprecated"]) {
            ErrorKind::Unavailable
        } else if status == 403 {
            ErrorKind::NoPermission
        } else if status == 404 {
            ErrorKind::NotFound
        } else if status == 409 || has(&["uniqueness", "already exists", "already used", "already in use", "already taken", "must be unique", "duplicate", "name is already"]) {
            ErrorKind::Duplicate
        } else if (400..500).contains(&status) {
            ErrorKind::Invalid
        } else {
            ErrorKind::Other
        };
        let (code, _) = cap_text(&short_word(code), 48, "azworkspace-limit-name");
        let (message, _) = cap_text(&redact_hex_runs(message), 160, "azworkspace-limit-name");
        ApiError { kind, status, code, message, retry_after: retry_after.map(|s| s.min(MAX_RETRY_AFTER)) }
    }

    /// The words of this failure for the user.
    #[must_use]
    pub fn words(&self, provider: ProviderId) -> Words {
        let key = match self.kind {
            ErrorKind::InvalidToken => "azworkspace-vm-err-token",
            ErrorKind::NoPermission => "azworkspace-vm-err-permission",
            ErrorKind::NeedsAccountStep => "azworkspace-vm-err-account-step",
            ErrorKind::QuotaExceeded => "azworkspace-vm-err-quota",
            ErrorKind::Unavailable => "azworkspace-vm-err-unavailable",
            ErrorKind::RateLimited => "azworkspace-vm-err-rate",
            ErrorKind::Duplicate => "azworkspace-vm-err-duplicate",
            ErrorKind::Invalid => "azworkspace-vm-err-invalid",
            ErrorKind::NotFound => "azworkspace-vm-err-not-found",
            ErrorKind::ServerSide => "azworkspace-vm-err-server",
            ErrorKind::Other => "azworkspace-vm-err-other",
        };
        let words = Words::new(key).arg("provider", provider.display()).arg("status", self.status).arg("code", &self.code).arg("message", &self.message);
        match self.retry_after {
            Some(seconds) => words.arg("seconds", seconds),
            None => words.arg("seconds", 30),
        }
    }
}

/// `text` cut to the letters, digits and a few signs of a code word.
fn short_word(text: &str) -> String {
    text.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')).take(48).collect()
}

/// Why a call has no answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Lost {
    /// The address is not allowed: nothing left this computer.
    NotSent(Words),
    /// The call may or may not have arrived: no answer came back.
    NoAnswer(Words),
}

impl Lost {
    /// The words of it.
    #[must_use]
    pub fn words(&self) -> Words {
        match self {
            Lost::NotSent(words) | Lost::NoAnswer(words) => words.clone(),
        }
    }
}

/// The client of one provider: a transport, a token and a base address.
pub struct Api<'a> {
    transport: &'a dyn Transport,
    token: Secret,
    endpoint: Endpoint,
    limits: Limits,
    provider: ProviderId,
}

impl<'a> Api<'a> {
    /// A client for `token`.
    #[must_use]
    pub fn new(provider: ProviderId, transport: &'a dyn Transport, token: Secret, endpoint: Endpoint, limits: Limits) -> Api<'a> {
        Api { transport, token, endpoint, limits, provider }
    }

    /// The delete call of `path`, sent and not read. `Err` only when nothing was sent or nothing came back.
    ///
    /// # Errors
    ///
    /// [`Lost::NotSent`] for an address that is not allowed, [`Lost::NoAnswer`] when the transport
    /// gave no answer: the call may have been handled.
    pub fn delete(&self, path: &str) -> Result<HttpReply, Lost> {
        let url = format!("{}{path}", self.endpoint.base);
        if !self.endpoint.allows(&url) {
            return Err(Lost::NotSent(Words::new("azworkspace-vm-url-refused").arg("provider", self.provider.display())));
        }
        let call = HttpCall {
            method: Method::Delete,
            url,
            headers: vec![
                ("Authorization".to_string(), format!("Bearer {}", self.token.expose())),
                ("Accept".to_string(), "application/json".to_string()),
                ("User-Agent".to_string(), concat!("AzWorkspace/", env!("CARGO_PKG_VERSION")).to_string()),
            ],
            body: Vec::new(),
            content_type: String::new(),
            limits: CallLimits { timeout: RequestTimeout::Overall(Duration::from_secs(CALL_SECS)), answer: ExpectedBody::Json { max: self.limits.web_answer_bytes as u64 } },
        };
        self.transport.send(&call).map_err(|_| Lost::NoAnswer(Words::new("azworkspace-vm-unreachable").arg("provider", self.provider.display())))
    }

    /// The words of a failure, with the token blanked in what the provider said.
    #[must_use]
    pub fn failure_words(&self, error: ApiError) -> Words {
        error.words(self.provider).redacted(&[self.token.expose()])
    }
}

/// The retry wait of a reply, in seconds, from `Retry-After`. The reset headers of the providers
/// (`RateLimit-Reset`, `X-RateLimit-Reset`) are points in time, not waits, and are not read.
#[must_use]
pub fn retry_after(reply: &HttpReply) -> Option<u64> {
    reply.header("retry-after").and_then(|v| v.trim().parse::<u64>().ok())
}

/// Whether `id` can be an id of a provider: letters, digits, `-`, `_` and `.`, at most 64, and no
/// dot at the start (so never `.` or `..`).
fn plain_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && !id.starts_with('.') && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// An id of the provider as it goes into a path: letters, digits, `-`, `_` and `.`, at most 64.
/// A journal that was edited by hand must not be able to bend a path.
///
/// # Errors
///
/// `azworkspace-vm-id-bad`.
pub fn path_id(id: &str) -> Outcome<&str> {
    if plain_id(id) {
        Ok(id)
    } else {
        Err(Words::new("azworkspace-vm-id-bad"))
    }
}

/// The reverse name as the providers take it: lower case, dots and labels of letters, digits and
/// hyphens, at least two labels, at most 253 characters, a trailing dot dropped.
///
/// # Errors
///
/// `azworkspace-vm-rdns-name-bad`.
pub fn reverse_name(name: &str) -> Outcome<String> {
    let name = name.trim().trim_end_matches('.').to_ascii_lowercase();
    let fine_label = |label: &str| !label.is_empty() && label.len() <= 63 && !label.starts_with('-') && !label.ends_with('-') && label.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if name.len() <= 253 && name.split('.').count() >= 2 && name.split('.').all(fine_label) {
        Ok(name)
    } else {
        Err(Words::new("azworkspace-vm-rdns-name-bad"))
    }
}

/// The first string at one of the paths in a JSON value, for a provider's error text.
#[must_use]
pub fn text_at<'v>(value: &'v Value, paths: &[&[&str]]) -> Option<&'v str> {
    for path in paths {
        let mut at = value;
        let mut found = true;
        for key in *path {
            match at.get(*key) {
                Some(next) => at = next,
                None => {
                    found = false;
                    break;
                }
            }
        }
        if found {
            if let Some(text) = at.as_str() {
                return Some(text);
            }
        }
    }
    None
}
