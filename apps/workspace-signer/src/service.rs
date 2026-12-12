//! The signing service: keys, the allow-list, the rate limit, the counters and the HTTP routes.
//!
//! | route | what |
//! |---|---|
//! | `POST /domainconnect/sign` | `{"format":1,"query":"..."}` gives `{"format":1,"signatures":[{"algorithm","key","sig"}]}` |
//! | `GET /domainconnect/done` | the page the provider sends the browser back to |
//! | `GET /logo.svg`, `GET /` | the logo the templates name, a front page |
//! | `GET /healthz` | which keys, how many signed and refused: counts only |
//!
//! The answer lists one signature per key, so that a second key (the next name when one is
//! rotated, another algorithm) is a change of the service and not of the app. The app takes the
//! first signature whose algorithm it knows.
//!
//! What the service keeps: counts (signed, refused by reason, rate limited), and for each client
//! the number of calls of the minute that is running. What it never keeps: the query, the domain
//! name, the address of the server, the signature.

use std::{collections::BTreeMap, sync::Mutex};

use serde_json::json;

use crate::{
    http::{Handler, Request, Response},
    limiter::Limiter,
    policy::{Policy, Refusal},
    rs256::{base64_encode, Algorithm, PrivateKey},
    site,
    throwaway::is_throwaway,
};

/// The name of the first key: the label of its TXT records under `syncPubKeyDomain`, and the
/// `key=` parameter of the apply link.
pub const DEFAULT_KEY_NAME: &str = "_dcpubkeyv1";
/// The format number of the request and the answer.
pub const FORMAT: u64 = 1;
/// The most bytes of a request body the route reads (the query is at most 4 KiB, with JSON around it).
pub const MAX_REQUEST_BYTES: usize = 8 * 1024;

/// One key of the service.
pub struct KeyEntry {
    /// The label of its records: `_dcpubkey` and up to 24 lower-case letters and digits.
    pub name: String,
    pub algorithm: Algorithm,
    pub private: PrivateKey,
}

/// What the service is run for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Real users: a throw-away key is refused.
    Production,
    /// The local stack and the tests: a throw-away key is what is wanted.
    Dev,
}

/// Why a service could not be set up. The text is for the operator.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SetupError {
    NoKey,
    KeyName(String),
    DuplicateKeyName(String),
    /// A key everybody knows (it is in this repository) in a production service.
    ThrowawayKey,
}

impl std::fmt::Display for SetupError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SetupError::NoKey => write!(f, "the service has no key"),
            SetupError::KeyName(name) => write!(f, "{name:?} is not a key name: it is _dcpubkey and up to 24 lower-case letters and digits"),
            SetupError::DuplicateKeyName(name) => write!(f, "two keys are named {name}"),
            SetupError::ThrowawayKey => write!(f, "this is a throw-away test key, written in the open in this repository: a production service does not sign with it"),
        }
    }
}

impl std::error::Error for SetupError {}

/// Whether `name` can be a key name.
#[must_use]
pub fn valid_key_name(name: &str) -> bool {
    name.strip_prefix("_dcpubkey").is_some_and(|rest| !rest.is_empty() && rest.len() <= 24 && rest.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()))
}

/// One signature of an answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedQuery {
    pub algorithm: Algorithm,
    pub key: String,
    /// The base64 of the signature.
    pub sig: String,
}

/// Why a query was not signed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SignError {
    /// The client signed too often: seconds to wait.
    RateLimited(u64),
    /// The query is not one of ours.
    Refused(Refusal),
    /// The RSA call failed.
    Internal,
}

/// The counts of the service. No names, no addresses.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Counters {
    pub signed: u64,
    pub rate_limited: u64,
    /// By the reason word of the refusal.
    pub refused: BTreeMap<&'static str, u64>,
    /// By the id of the template.
    pub by_service: BTreeMap<&'static str, u64>,
}

/// The signing service.
pub struct SignerService {
    keys: Vec<KeyEntry>,
    policy: Policy,
    limiter: Limiter,
    counters: Mutex<Counters>,
}

impl SignerService {
    /// A service with these keys, which lets one client sign `per_minute` times a minute.
    ///
    /// # Errors
    ///
    /// No key; a key name that is not one; two keys with one name; a throw-away key in
    /// [`Mode::Production`].
    pub fn new(keys: Vec<KeyEntry>, per_minute: u32, mode: Mode) -> Result<SignerService, SetupError> {
        if keys.is_empty() {
            return Err(SetupError::NoKey);
        }
        for (index, key) in keys.iter().enumerate() {
            if !valid_key_name(&key.name) {
                return Err(SetupError::KeyName(key.name.chars().take(40).collect()));
            }
            if keys[..index].iter().any(|k| k.name == key.name) {
                return Err(SetupError::DuplicateKeyName(key.name.clone()));
            }
            if mode == Mode::Production && is_throwaway(&key.private.public()) {
                return Err(SetupError::ThrowawayKey);
            }
        }
        Ok(SignerService { keys, policy: Policy::new(), limiter: Limiter::new(per_minute), counters: Mutex::new(Counters::default()) })
    }

    /// The keys' names and algorithms and sizes, for the health answer and the startup message.
    #[must_use]
    pub fn keys(&self) -> Vec<(&str, Algorithm, usize)> {
        self.keys.iter().map(|k| (k.name.as_str(), k.algorithm, k.private.bits())).collect()
    }

    /// The TXT records the owner publishes for every key: the name (the label under the
    /// `syncPubKeyDomain`) and the text of each record.
    ///
    /// # Errors
    ///
    /// A key could not be written (does not happen for a key that was read).
    pub fn dns_records(&self) -> Result<Vec<(String, Vec<String>)>, crate::rs256::KeyError> {
        self.keys.iter().map(|k| crate::dnskey::records(&k.private.public(), k.algorithm).map(|r| (k.name.clone(), r))).collect()
    }

    /// The allow-list (for the tests).
    #[must_use]
    pub fn policy(&self) -> &Policy {
        &self.policy
    }

    /// The counts so far.
    #[must_use]
    pub fn counters(&self) -> Counters {
        self.counters.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    fn count(&self, change: impl FnOnce(&mut Counters)) {
        change(&mut self.counters.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
    }

    /// Signs `query` for `client` at `now` (seconds): the rate limit first, then the allow-list,
    /// then one signature per key.
    ///
    /// # Errors
    ///
    /// See [`SignError`].
    pub fn sign(&self, client: &str, query: &str, now: u64) -> Result<Vec<SignedQuery>, SignError> {
        if let Err(wait) = self.limiter.allow(client, now) {
            self.count(|c| c.rate_limited += 1);
            return Err(SignError::RateLimited(wait.0));
        }
        let checked = match self.policy.check(query) {
            Ok(checked) => checked,
            Err(refusal) => {
                self.count(|c| *c.refused.entry(refusal.reason).or_insert(0) += 1);
                return Err(SignError::Refused(refusal));
            }
        };
        let mut out = Vec::with_capacity(self.keys.len());
        for key in &self.keys {
            let bytes = key.private.sign(query.as_bytes()).map_err(|_| SignError::Internal)?;
            out.push(SignedQuery { algorithm: key.algorithm, key: key.name.clone(), sig: base64_encode(&bytes) });
        }
        self.count(|c| {
            c.signed += 1;
            *c.by_service.entry(checked.service.id()).or_insert(0) += 1;
        });
        Ok(out)
    }

    fn sign_route(&self, request: &Request, now: u64) -> Response {
        let json_type = request.header("content-type").is_some_and(|t| t.trim().to_ascii_lowercase().starts_with("application/json"));
        if !json_type {
            return Response::json(415, &json!({ "error": "content-type" }));
        }
        if request.body.len() > MAX_REQUEST_BYTES {
            return Response::json(413, &json!({ "error": "too-large" }));
        }
        let parsed: Option<serde_json::Value> = serde_json::from_slice(&request.body).ok();
        let Some((format, query)) = parsed.as_ref().and_then(|v| Some((v.get("format")?.as_u64()?, v.get("query")?.as_str()?))) else {
            return Response::json(400, &json!({ "error": "request" }));
        };
        if format != FORMAT {
            return Response::json(400, &json!({ "error": "format", "supported": [FORMAT] }));
        }
        match self.sign(&request.client, query, now) {
            Ok(signatures) => {
                let list: Vec<serde_json::Value> = signatures.iter().map(|s| json!({ "algorithm": s.algorithm.wire_id(), "key": s.key, "sig": s.sig })).collect();
                Response::json(200, &json!({ "format": FORMAT, "signatures": list })).with_header("Cache-Control", "no-store")
            }
            Err(SignError::RateLimited(seconds)) => {
                Response::json(429, &json!({ "error": "rate-limited", "retry_after": seconds })).with_header("Retry-After", &seconds.to_string())
            }
            Err(SignError::Refused(refusal)) => {
                Response::json(400, &json!({ "error": "refused", "reason": refusal.reason, "parameter": refusal.parameter }))
            }
            Err(SignError::Internal) => Response::json(500, &json!({ "error": "internal" })),
        }
    }

    fn health(&self) -> Response {
        let counters = self.counters();
        let keys: Vec<serde_json::Value> = self.keys().iter().map(|(name, algorithm, bits)| json!({ "name": name, "algorithm": algorithm.wire_id(), "bits": bits })).collect();
        let refused: u64 = counters.refused.values().sum();
        Response::json(200, &json!({ "ok": true, "keys": keys, "signed": counters.signed, "refused": refused, "rate_limited": counters.rate_limited }))
            .with_header("Cache-Control", "no-store")
    }
}

fn static_response(file: &site::File) -> Response {
    let mut response = Response::bytes(200, file.content_type, file.body.as_bytes().to_vec()).with_header("Cache-Control", file.cache);
    for (name, value) in &site::SECURITY_HEADERS {
        response = response.with_header(name, value);
    }
    response
}

impl Handler for SignerService {
    fn handle(&self, request: &Request, now_secs: u64) -> Response {
        let path = request.path.as_str();
        let not_found = || Response::bytes(404, "text/plain", Vec::new());
        match (request.method.as_str(), path) {
            ("POST", "/domainconnect/sign") => self.sign_route(request, now_secs),
            (_, "/domainconnect/sign") => Response::bytes(405, "text/plain", Vec::new()).with_header("Allow", "POST"),
            ("GET" | "HEAD", "/healthz") => self.health(),
            (_, "/healthz") => Response::bytes(405, "text/plain", Vec::new()).with_header("Allow", "GET, HEAD"),
            // A HEAD answer has the headers of a GET; the writer sends no body.
            ("GET" | "HEAD", _) => site::file_for(path).map_or_else(not_found, static_response),
            (_, _) if site::file_for(path).is_some() => Response::bytes(405, "text/plain", Vec::new()).with_header("Allow", "GET, HEAD"),
            _ => not_found(),
        }
    }
}
