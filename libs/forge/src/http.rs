//! What every call needs, whichever door it goes through: the rate state read from the
//! headers, the classification of a failed answer, conditional requests (ETag) and the paging
//! caps. [`Session`] owns the state of one account's calls (no global state).

use std::collections::BTreeMap;

use serde::de::DeserializeOwned;

use crate::{
    error::ForgeError,
    limits::{cap_text, Notes, MAX_MESSAGE_LEN, MAX_PAGES, MAX_REPLY_BYTES},
    link,
    transport::{ApiReply, ApiRequest, ApiRoot, ApiTransport, TransportKind},
};

/// How many cached answers a session keeps before it starts again.
const MAX_CACHE_ENTRIES: usize = 512;
/// How many bytes the cached answers may have together, and one of them.
const MAX_CACHE_BYTES: usize = 32 * 1024 * 1024;
const MAX_CACHED_ANSWER: usize = 4 * 1024 * 1024;

/// What the last answers said about the limits.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RateState {
    pub limit: Option<u64>,
    pub remaining: Option<u64>,
    /// When the window resets, seconds since 1970.
    pub reset_at: Option<i64>,
    /// GitHub's resource (`core`, `graphql`, `search`).
    pub resource: Option<String>,
    /// How long the host asked us to wait.
    pub retry_after_secs: Option<u64>,
}

impl RateState {
    /// The state one answer reports: GitHub's `X-RateLimit-*`, GitLab's `RateLimit-*`,
    /// and `Retry-After`.
    #[must_use]
    pub fn from_reply(reply: &ApiReply) -> RateState {
        let num = |names: [&str; 2]| -> Option<i64> {
            names
                .iter()
                .find_map(|n| reply.header(n))
                .and_then(|v| v.trim().parse::<i64>().ok())
        };
        RateState {
            limit: num(["x-ratelimit-limit", "ratelimit-limit"]).and_then(|v| u64::try_from(v).ok()),
            remaining: num(["x-ratelimit-remaining", "ratelimit-remaining"])
                .and_then(|v| u64::try_from(v).ok()),
            reset_at: num(["x-ratelimit-reset", "ratelimit-reset"]),
            resource: reply.header("x-ratelimit-resource").map(str::to_string),
            retry_after_secs: reply
                .header("retry-after")
                .and_then(|v| v.trim().parse::<u64>().ok()),
        }
    }

    /// `self` with every value `newer` has replaced; a value it lacks stays.
    pub fn absorb(&mut self, newer: RateState) {
        if newer.limit.is_some() {
            self.limit = newer.limit;
        }
        if newer.remaining.is_some() {
            self.remaining = newer.remaining;
        }
        if newer.reset_at.is_some() {
            self.reset_at = newer.reset_at;
        }
        if newer.resource.is_some() {
            self.resource = newer.resource;
        }
        self.retry_after_secs = newer.retry_after_secs;
    }

    /// How many seconds to wait at `now` before the next call, when the window is used up or the
    /// host asked for a wait.
    #[must_use]
    pub fn wait_secs(&self, now: i64) -> Option<u64> {
        if let Some(secs) = self.retry_after_secs {
            return Some(secs);
        }
        match (self.remaining, self.reset_at) {
            (Some(0), Some(reset)) if reset > now => u64::try_from(reset - now).ok(),
            _ => None,
        }
    }
}

/// The host's own `message` (or `error`) of an error body, capped.
#[must_use]
pub fn message_of(body: &[u8]) -> String {
    let value: Result<serde_json::Value, _> = serde_json::from_slice(body);
    let text = value
        .ok()
        .and_then(|v| {
            v.get("message")
                .or_else(|| v.get("error_description"))
                .or_else(|| v.get("error"))
                .and_then(|m| m.as_str().map(str::to_string))
        })
        .unwrap_or_default();
    cap_text(&text, MAX_MESSAGE_LEN).0
}

/// The `X-GitHub-SSO` header: `required; url=https://...` or `partial-results; organizations=1,2`.
fn sso_of(value: &str) -> ForgeError {
    let mut url = None;
    let mut organisations = Vec::new();
    for part in value.split(';') {
        let part = part.trim();
        if let Some(u) = part.strip_prefix("url=") {
            url = Some(u.trim().to_string());
        } else if let Some(list) = part.strip_prefix("organizations=") {
            organisations = list
                .split(',')
                .map(|o| o.trim().to_string())
                .filter(|o| !o.is_empty())
                .collect();
        }
    }
    ForgeError::SsoRequired { url, organisations }
}

/// The error a failed answer stands for; `None` for a success or a 304.
#[must_use]
pub fn classify(reply: &ApiReply) -> Option<ForgeError> {
    if reply.is_success() || reply.is_not_modified() || reply.status < 400 {
        return None;
    }
    let message = message_of(&reply.body);
    let lower = message.to_ascii_lowercase();
    let rate = RateState::from_reply(reply);
    Some(match reply.status {
        401 => ForgeError::Unauthorized,
        403 | 429 => {
            if let Some(sso) = reply.header("x-github-sso") {
                sso_of(sso)
            } else if reply.status == 429
                || rate.retry_after_secs.is_some()
                || rate.remaining == Some(0)
                || lower.contains("rate limit")
            {
                ForgeError::RateLimited {
                    reset_at: rate.reset_at,
                    retry_after_secs: rate.retry_after_secs,
                    secondary: rate.retry_after_secs.is_some() || lower.contains("secondary"),
                }
            } else {
                ForgeError::Forbidden {
                    needed: reply
                        .header("x-accepted-oauth-scopes")
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty()),
                }
            }
        }
        404 => ForgeError::NotFound,
        status => ForgeError::Status { status, message },
    })
}

struct Cached {
    etag: String,
    reply: ApiReply,
}

/// The items of a followed list.
#[derive(Debug, Clone, PartialEq)]
pub struct Pages {
    pub items: Vec<serde_json::Value>,
    /// The list went on past [`MAX_PAGES`]; the rest was not read.
    pub capped: bool,
}

/// One account's calls through one door: the rate state, the ETag cache, the notes. Owned by
/// the worker that makes the calls; nothing is shared.
pub struct Session {
    transport: Box<dyn ApiTransport>,
    root: ApiRoot,
    rate: RateState,
    cache: BTreeMap<String, Cached>,
    cached_bytes: usize,
    notes: Notes,
}

impl Session {
    /// A session over `transport` for the host `root` describes.
    #[must_use]
    pub fn new(transport: Box<dyn ApiTransport>, root: ApiRoot) -> Self {
        Session {
            transport,
            root,
            rate: RateState::default(),
            cache: BTreeMap::new(),
            cached_bytes: 0,
            notes: Notes::default(),
        }
    }

    /// What the last answers said about the limits.
    #[must_use]
    pub fn rate(&self) -> &RateState {
        &self.rate
    }

    /// The caps applied so far.
    #[must_use]
    pub fn notes(&self) -> &Notes {
        &self.notes
    }

    /// Which door the calls go through.
    #[must_use]
    pub fn kind(&self) -> TransportKind {
        self.transport.kind()
    }

    /// The API root of the host.
    #[must_use]
    pub fn root(&self) -> &ApiRoot {
        &self.root
    }

    /// Sends `request` once: the rate state is updated, a failed answer is an `Err`.
    ///
    /// # Errors
    ///
    /// The door's error, or [`classify`]'s for a 4xx / 5xx.
    pub fn send(&mut self, request: &ApiRequest) -> Result<ApiReply, ForgeError> {
        let reply = self.transport.send(request)?;
        self.rate.absorb(RateState::from_reply(&reply));
        if reply.body.len() > MAX_REPLY_BYTES {
            return Err(ForgeError::Limit(String::from("an answer is bigger than the cap")));
        }
        match classify(&reply) {
            Some(error) => Err(error),
            None => Ok(reply),
        }
    }

    /// A GET with the ETag of the last answer for this path: a 304 gives the cached answer.
    ///
    /// # Errors
    ///
    /// As [`Session::send`].
    pub fn get(&mut self, request: &ApiRequest) -> Result<ApiReply, ForgeError> {
        let mut request = request.clone();
        // One path can be asked as JSON and as raw bytes: the cache keeps them apart.
        let accept = request
            .headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case("accept"))
            .map_or("", |(_, v)| v.as_str());
        let key = format!("{}\n{accept}", request.path);
        let has_condition = request
            .headers
            .iter()
            .any(|(n, _)| n.eq_ignore_ascii_case("if-none-match"));
        if !has_condition {
            if let Some(cached) = self.cache.get(&key) {
                request.headers.push((String::from("If-None-Match"), cached.etag.clone()));
            }
        }
        let reply = self.send(&request)?;
        if reply.is_not_modified() {
            return match self.cache.get(&key) {
                Some(cached) => Ok(cached.reply.clone()),
                None => Err(ForgeError::Parse(String::from(
                    "a 304 came for a path that was never cached",
                ))),
            };
        }
        if let Some(old) = self.cache.remove(&key) {
            self.cached_bytes = self.cached_bytes.saturating_sub(old.reply.body.len());
        }
        let size = reply.body.len();
        if let Some(etag) = reply.header("etag").filter(|_| size <= MAX_CACHED_ANSWER) {
            if self.cache.len() >= MAX_CACHE_ENTRIES || self.cached_bytes + size > MAX_CACHE_BYTES {
                self.cache.clear();
                self.cached_bytes = 0;
            }
            self.cached_bytes += size;
            self.cache.insert(
                key,
                Cached {
                    etag: etag.to_string(),
                    reply: reply.clone(),
                },
            );
        }
        Ok(reply)
    }

    /// Follows a list through its `Link: rel="next"` pages (at most [`MAX_PAGES`]), each page a
    /// JSON array. A next link that leaves the API host is an error, never followed.
    ///
    /// # Errors
    ///
    /// As [`Session::get`]; [`ForgeError::Parse`] for a page that is no array or a link that
    /// leaves the host.
    pub fn get_pages(&mut self, first: &ApiRequest) -> Result<Pages, ForgeError> {
        let mut items = Vec::new();
        let mut request = first.clone();
        let mut pages = 0usize;
        loop {
            let reply = self.get(&request)?;
            pages += 1;
            let page: serde_json::Value = serde_json::from_slice(&reply.body)
                .map_err(|_| ForgeError::Parse(String::from("a page is no JSON")))?;
            match page {
                serde_json::Value::Array(list) => items.extend(list),
                _ => return Err(ForgeError::Parse(String::from("a page is no array"))),
            }
            let next = reply.header("link").and_then(|h| link::parse(h).next);
            let Some(next) = next else {
                return Ok(Pages {
                    items,
                    capped: false,
                });
            };
            if pages >= MAX_PAGES {
                self.notes.add("pages", MAX_PAGES as u64, pages as u64 + 1);
                return Ok(Pages {
                    items,
                    capped: true,
                });
            }
            let Some(path) = self.root.relative_of(&next) else {
                return Err(ForgeError::Parse(String::from(
                    "a Link header points to another host",
                )));
            };
            request.path = path;
        }
    }
}

/// The JSON a reply holds, as `T`.
///
/// # Errors
///
/// [`ForgeError::Parse`] for a body that is not a `T`.
pub fn json<T: DeserializeOwned>(reply: &ApiReply) -> Result<T, ForgeError> {
    serde_json::from_slice(&reply.body)
        .map_err(|e| ForgeError::Parse(cap_text(&e.to_string(), MAX_MESSAGE_LEN).0))
}

#[cfg(test)]
#[path = "http_test.rs"]
mod http_test;
