//! The Cloudflare API, with a token the user pasted: check the token, find the zone of a domain,
//! read its records and write ours in one batch. Written from the public API documentation
//! (`developers.cloudflare.com/api`); the test server in `azlin-workspace-testbeds` follows the same
//! text, and its README lists where it may differ from the real service.
//!
//! What it does and does not do:
//!
//! - The token is a secret ([`Secret`]): it is in the `Authorization` header only, never in a URL,
//!   a log line or a problem.
//! - A record that Azlin writes carries the comment [`COMMENT`]. A record without that comment is
//!   never changed or deleted unless the caller says "replace" for a name that conflicts, and then
//!   the deletes and the new records go in ONE batch.
//! - A TXT value is compared as text: the quotes that Cloudflare puts around a value, and the cut
//!   into strings of 255 bytes, do not matter ([`txt_text`]).
//! - Calls go through the `Transport` seam of the storage crate, so a test (or the local stack of
//!   the testbeds) answers them without a network. The base address is a setting; production
//!   accepts https only ([`Endpoints`]).

use std::time::Duration;

use azul_storage::transport::{CallLimits, ExpectedBody, HttpCall, HttpReply, Method, RequestTimeout, Transport};
use serde_json::{json, Value};

use crate::{
    dns::Kind,
    dns_records::{leaves_the_mail, spf_beside, Expected, Role},
    limits::Limits,
    stalwart_plan::Secret,
    words::{redact_hex_runs, Outcome, Words},
};

/// The address of the API.
pub const API_BASE: &str = "https://api.cloudflare.com/client/v4";
/// The comment of every record Azlin writes (at most 100 characters are allowed on a free plan).
pub const COMMENT: &str = "azlin";
/// Operations of one batch call; a longer plan is sent as several.
pub const BATCH_OPERATIONS: usize = 100;
/// Pages of records that are read (of 100 each): 20, so a zone with more than 2000 records is refused.
pub const MAX_RECORD_PAGES: u32 = 20;
/// Pages of zones that are read (of 50 each).
pub const MAX_ZONE_PAGES: u32 = 4;

/// Where the calls of the app go. Production is https only; a test or the local stack may name
/// another base (plain http on the loopback), and that is a different value, never a flag that
/// production code can reach by a typo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoints {
    /// The base address of the Cloudflare API, without a trailing slash.
    pub cloudflare_api: String,
    plain_loopback: bool,
}

impl Endpoints {
    /// The real services.
    #[must_use]
    pub fn production() -> Endpoints {
        Endpoints { cloudflare_api: API_BASE.to_string(), plain_loopback: false }
    }

    /// A local stack: the base may be `http://127.0.0.1:port/...`. Only for tests and the local
    /// stack of the testbeds.
    #[must_use]
    pub fn local(cloudflare_api: &str) -> Endpoints {
        Endpoints { cloudflare_api: cloudflare_api.trim_end_matches('/').to_string(), plain_loopback: true }
    }

    /// Whether `url` may be called: https, or (only for a local stack) http on the loopback.
    #[must_use]
    pub fn allows(&self, url: &str) -> bool {
        if url.starts_with("https://") {
            return true;
        }
        let Some(rest) = url.strip_prefix("http://") else { return false };
        let host = rest.split(['/', ':']).next().unwrap_or_default();
        self.plain_loopback && matches!(host, "127.0.0.1" | "localhost" | "[::1]")
    }
}

/// What `user/tokens/verify` says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TokenInfo {
    pub id: String,
    /// `active`, `disabled` or `expired`.
    pub status: String,
}

/// One zone of the account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Zone {
    pub id: String,
    pub name: String,
    /// `active` or `pending` (the name servers are not switched yet).
    pub status: String,
    /// The name servers Cloudflare gave this zone.
    pub name_servers: Vec<String>,
    pub account_id: String,
    pub account_name: String,
    /// What the token may do in this zone, in Cloudflare's names (`#zone:read`, `#dns_records:edit`). [`crate::cf_access`] reads them.
    pub permissions: Vec<String>,
}

/// One DNS record as Cloudflare holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CfRecord {
    pub id: String,
    /// `A`, `MX`, `TXT`, ...
    pub kind: String,
    /// The whole name.
    pub name: String,
    pub content: String,
    pub ttl: u32,
    pub priority: Option<u16>,
    pub proxied: bool,
    pub comment: Option<String>,
}

impl CfRecord {
    /// The record was written by Azlin.
    #[must_use]
    pub fn is_ours(&self) -> bool {
        self.comment.as_deref().is_some_and(|c| c.trim_start().starts_with(COMMENT))
    }
}

/// What one wanted record needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    /// The record is there with this value: nothing to do.
    Keep(String),
    /// The record is new.
    Create(Expected),
    /// A record of ours is there with another value: it is replaced.
    Replace(Expected, Vec<String>),
    /// A record that is not ours is in the way. It is left alone unless the caller says replace.
    Conflict(Expected, Vec<String>),
    /// The mail of the domain arrives at somebody else, and this record would change that: it waits until a person says so.
    Held(String),
}

/// What a write does with records of the person that are in the way of ours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InTheWay {
    /// They stay, and the report names them.
    Leave,
    /// They stay, and the report names those too that bring the mail to somebody else: the move was agreed, and they are still there because
    /// the write of it did not get through. The mail moves with the next [`InTheWay::ReplaceAndMoveMail`], in one piece.
    LeaveAndMoveMail,
    /// They are replaced, but none of those that bring the mail to somebody else.
    Replace,
    /// They are replaced, and from now on the mail comes to our server.
    ReplaceAndMoveMail,
}

impl InTheWay {
    /// Whether a record in the way goes.
    pub(crate) const fn replaces(self) -> bool {
        match self {
            InTheWay::Leave | InTheWay::LeaveAndMoveMail => false,
            InTheWay::Replace | InTheWay::ReplaceAndMoveMail => true,
        }
    }
}

/// What a plan was turned into.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Written {
    /// `TYPE name` of every record that was created.
    pub created: Vec<String>,
    /// Records that were already right.
    pub kept: Vec<String>,
    /// Records of ours (or, with `replace`, of the user) that were taken away for a new value.
    pub replaced: Vec<String>,
    /// Records that are in the way and were left alone.
    pub conflicts: Vec<String>,
    /// Records that would take the mail away from where it arrives today, and wait.
    pub held: Vec<String>,
}

/// Why a call did not do what it asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Fault {
    /// The address may not be called: nothing was sent.
    NotSent,
    /// Nothing came back: the call may or may not have reached Cloudflare.
    NoAnswer,
    /// Too many calls: nothing was done.
    RateLimited { seconds: u64 },
    /// An answer that is not the envelope of the API.
    Unreadable { status: u16 },
    /// The token is not taken, or it lacks the right.
    Denied { code: u64 },
    /// Cloudflare says no, in its own words.
    Refused { status: u16, code: u64, message: String },
}

impl Fault {
    /// Whether a call that writes may have written although this came back.
    pub(crate) fn may_have_written(&self) -> bool {
        match self {
            Fault::NoAnswer => true,
            Fault::Unreadable { status } | Fault::Refused { status, .. } => *status >= 500 || (200..300).contains(status),
            Fault::NotSent | Fault::RateLimited { .. } | Fault::Denied { .. } => false,
        }
    }

    /// The words for a person.
    pub(crate) fn words(self) -> Words {
        match self {
            Fault::NotSent => Words::new("azworkspace-cf-url-refused"),
            Fault::NoAnswer => Words::new("azworkspace-cf-unreachable"),
            Fault::RateLimited { seconds } => Words::new("azworkspace-cf-rate-limited").arg("seconds", seconds),
            Fault::Unreadable { status } => Words::new("azworkspace-cf-answer-unreadable").arg("status", status),
            Fault::Denied { code } => Words::new("azworkspace-cf-token-denied").arg("code", code),
            Fault::Refused { code, message, .. } => Words::new("azworkspace-cf-error").arg("code", code).arg("message", message),
        }
    }
}

/// What an account says about a token of its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AccountSays {
    /// The answer of its `verify`.
    This(Value),
    /// It does not say it. The token lists a zone of the account, so it works.
    Nothing,
}

/// The client: a transport, a token and the base address.
pub struct Cloudflare<'a> {
    transport: &'a dyn Transport,
    token: Secret,
    endpoints: Endpoints,
    limits: Limits,
}

impl<'a> Cloudflare<'a> {
    /// A client for `token`.
    #[must_use]
    pub fn new(transport: &'a dyn Transport, token: Secret, endpoints: Endpoints, limits: Limits) -> Cloudflare<'a> {
        Cloudflare { transport, token, endpoints, limits }
    }

    /// One call. Returns the JSON of the answer when Cloudflare says `success`.
    pub(crate) fn call(&self, method: Method, path: &str, query: &[(&str, String)], body: Option<&Value>) -> Outcome<Value> {
        self.call_with(method, path, query, body, &[]).map(|(_, value)| value)
    }

    /// One call with more headers (`Prefer: respond-async`). Returns the status (200, 201, 202) and
    /// the JSON of the answer when Cloudflare says `success`.
    pub(crate) fn call_with(&self, method: Method, path: &str, query: &[(&str, String)], body: Option<&Value>, extra: &[(&str, &str)]) -> Outcome<(u16, Value)> {
        let reply = self.send_raw(method, path, query, body, extra)?;
        let value = self.read(&reply)?;
        Ok((reply.status, value))
    }

    /// One call, sent and not read: the reply as it came. `Err` only when nothing was sent (the
    /// address is refused) or nothing came back (`azworkspace-cf-unreachable`: the call may or may
    /// not have reached Cloudflare). The registrar needs this to tell "refused" from "not known".
    pub(crate) fn send_raw(&self, method: Method, path: &str, query: &[(&str, String)], body: Option<&Value>, extra: &[(&str, &str)]) -> Outcome<HttpReply> {
        self.send(method, path, query, body, extra).map_err(Fault::words)
    }

    /// One call and its JSON, or why there is none.
    pub(crate) fn ask(&self, method: Method, path: &str, query: &[(&str, String)], body: Option<&Value>) -> Result<Value, Fault> {
        let reply = self.send(method, path, query, body, &[])?;
        self.judge(&reply)
    }

    /// Deletes what stands at `path`. The documentation of the DNS records names only `{"result": {"id": ...}}` as the answer, with no
    /// `success`: an answer with status 200 that names `id` is a yes as well.
    pub(crate) fn ask_delete(&self, path: &str, id: &str) -> Result<(), Fault> {
        let reply = self.send(Method::Delete, path, &[], None, &[])?;
        let why = match self.judge(&reply) {
            Ok(_) => return Ok(()),
            Err(why) => why,
        };
        let named = serde_json::from_slice::<Value>(&reply.body).ok().filter(|value| value.get("success").is_none());
        let deleted = named.as_ref().and_then(|value| value.get("result")).and_then(|r| r.get("id")).and_then(Value::as_str) == Some(id);
        if deleted && (200..300).contains(&reply.status) {
            Ok(())
        } else {
            Err(why)
        }
    }

    fn send(&self, method: Method, path: &str, query: &[(&str, String)], body: Option<&Value>, extra: &[(&str, &str)]) -> Result<HttpReply, Fault> {
        let mut url = format!("{}{path}", self.endpoints.cloudflare_api);
        if !self.endpoints.allows(&url) {
            return Err(Fault::NotSent);
        }
        if !query.is_empty() {
            let pairs: Vec<String> = query.iter().map(|(k, v)| format!("{k}={}", crate::domain_connect::percent_encode(v))).collect();
            url.push('?');
            url.push_str(&pairs.join("&"));
        }
        let mut headers = vec![
            ("Authorization".to_string(), format!("Bearer {}", self.token.expose())),
            ("Accept".to_string(), "application/json".to_string()),
        ];
        headers.extend(extra.iter().map(|(name, value)| ((*name).to_string(), (*value).to_string())));
        let call = HttpCall {
            method,
            url,
            headers,
            body: body.map(|b| b.to_string().into_bytes()).unwrap_or_default(),
            content_type: if body.is_some() { "application/json".to_string() } else { String::new() },
            limits: CallLimits { timeout: RequestTimeout::Overall(Duration::from_secs(30)), answer: ExpectedBody::Json { max: self.limits.web_answer_bytes as u64 } },
        };
        self.transport.send(&call).map_err(|_| Fault::NoAnswer)
    }

    /// One call with a body that is not JSON (a form: the import of a zone file). Sent and not
    /// read, as [`Cloudflare::send_raw`].
    pub(crate) fn send_form(&self, method: Method, path: &str, content_type: &str, body: Vec<u8>) -> Outcome<HttpReply> {
        let url = format!("{}{path}", self.endpoints.cloudflare_api);
        if !self.endpoints.allows(&url) {
            return Err(Words::new("azworkspace-cf-url-refused"));
        }
        let call = HttpCall {
            method,
            url,
            headers: vec![("Authorization".to_string(), format!("Bearer {}", self.token.expose())), ("Accept".to_string(), "application/json".to_string())],
            body,
            content_type: content_type.to_string(),
            limits: CallLimits { timeout: RequestTimeout::Overall(Duration::from_secs(60)), answer: ExpectedBody::Json { max: self.limits.web_answer_bytes as u64 } },
        };
        self.transport.send(&call).map_err(|_| Words::new("azworkspace-cf-unreachable"))
    }

    /// `text` with the token blanked, for a message that comes from outside.
    pub(crate) fn redact_secret(&self, text: &str) -> String {
        crate::words::redact(text, &[self.token.expose()])
    }

    /// The caps this client reads with.
    pub(crate) fn limits(&self) -> &Limits {
        &self.limits
    }

    /// Reads an answer: the `success` flag, the first error, and the status codes that mean a
    /// refused token or a rate limit.
    pub(crate) fn read(&self, reply: &HttpReply) -> Outcome<Value> {
        self.judge(reply).map_err(Fault::words)
    }

    /// [`Cloudflare::read`], with the reason of a refusal as a value.
    fn judge(&self, reply: &HttpReply) -> Result<Value, Fault> {
        if reply.status == 429 {
            let seconds = reply.header("retry-after").and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(30).min(3600);
            return Err(Fault::RateLimited { seconds });
        }
        let value: Value = serde_json::from_slice(&reply.body).map_err(|_| Fault::Unreadable { status: reply.status })?;
        if value.get("success").and_then(Value::as_bool) == Some(true) && (200..300).contains(&reply.status) {
            return Ok(value);
        }
        let first = value.get("errors").and_then(Value::as_array).and_then(|e| e.first());
        let code = first.and_then(|e| e.get("code")).and_then(Value::as_u64).unwrap_or(0);
        let message = first.and_then(|e| e.get("message")).and_then(Value::as_str).unwrap_or("");
        if matches!(reply.status, 401 | 403) || matches!(code, 1000 | 9103 | 9109 | 10000) {
            return Err(Fault::Denied { code });
        }
        let (message, _) = crate::limits::cap_text(&redact_hex_runs(message), 160, "azworkspace-limit-name");
        Err(Fault::Refused { status: reply.status, code, message: self.redact_secret(&message) })
    }

    /// Asks Cloudflare whether the token works (`GET /user/tokens/verify`). A token that belongs to an
    /// account and not to a person is not known there: the account of a zone that it lists is asked.
    ///
    /// # Errors
    ///
    /// The token is refused, expired or disabled, or Cloudflare cannot be reached.
    pub fn verify_token(&self) -> Outcome<TokenInfo> {
        let value = match self.ask(Method::Get, "/user/tokens/verify", &[], None) {
            Ok(value) => value,
            Err(why @ Fault::Denied { .. }) => {
                let zones = self.ask(Method::Get, "/zones", &[("per_page", "5".to_string())], None).ok();
                let zone = zones.as_ref().and_then(|v| v.get("result")).and_then(Value::as_array).and_then(|list| list.iter().find_map(zone_of));
                let Some(zone) = zone else { return Err(why.words()) };
                match self.verify_at(&zone.account_id).map_err(Fault::words)? {
                    AccountSays::This(value) => value,
                    AccountSays::Nothing => return Ok(TokenInfo { id: String::new(), status: "active".to_string() }),
                }
            }
            Err(why) => return Err(why.words()),
        };
        let result = value.get("result").cloned().unwrap_or(Value::Null);
        let status = result.get("status").and_then(Value::as_str).unwrap_or_default().to_string();
        if status != "active" {
            return Err(Words::new("azworkspace-cf-token-inactive").arg("status", if status.is_empty() { "unknown" } else { &status }));
        }
        let id = result.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
        Ok(TokenInfo { id, status })
    }

    /// What the account `account` says about a token that has just listed one of its zones.
    ///
    /// # Errors
    ///
    /// Cloudflare cannot be reached, or asks to wait.
    pub(crate) fn verify_at(&self, account: &str) -> Result<AccountSays, Fault> {
        let Ok(account) = safe_id(account) else { return Ok(AccountSays::Nothing) };
        match self.ask(Method::Get, &format!("/accounts/{account}/tokens/verify"), &[], None) {
            Ok(value) => Ok(AccountSays::This(value)),
            Err(Fault::Denied { .. } | Fault::Refused { .. } | Fault::Unreadable { .. }) => Ok(AccountSays::Nothing),
            Err(why @ (Fault::NotSent | Fault::NoAnswer | Fault::RateLimited { .. })) => Err(why),
        }
    }

    /// The zones the token can see, or the one called `name`.
    ///
    /// # Errors
    ///
    /// The token cannot list zones (it needs "Zone: Read"), or Cloudflare cannot be reached.
    pub fn zones(&self, name: Option<&str>) -> Outcome<Vec<Zone>> {
        self.zones_asked(name).map_err(Fault::words)
    }

    fn zones_asked(&self, name: Option<&str>) -> Result<Vec<Zone>, Fault> {
        let mut out = Vec::new();
        for page in 1..=MAX_ZONE_PAGES {
            let mut query = vec![("per_page", "50".to_string()), ("page", page.to_string())];
            if let Some(name) = name {
                query.push(("name", name.to_string()));
            }
            let value = self.ask(Method::Get, "/zones", &query, None)?;
            let items = value.get("result").and_then(Value::as_array).cloned().unwrap_or_default();
            let count = items.len();
            out.extend(items.iter().filter_map(zone_of));
            let total_pages = value.get("result_info").and_then(|i| i.get("total_pages")).and_then(Value::as_u64).unwrap_or(1);
            if count == 0 || u64::from(page) >= total_pages {
                break;
            }
        }
        out.truncate(self.limits.domains.saturating_mul(2));
        Ok(out)
    }

    /// The zone that holds `domain`: the domain itself, or the nearest parent that is a zone
    /// (never a top-level name like `org`).
    ///
    /// # Errors
    ///
    /// As [`Cloudflare::zones`]. `Ok(None)` when no zone of this token holds the name.
    pub fn find_zone(&self, domain: &str) -> Outcome<Option<Zone>> {
        self.zone_holding(domain).map_err(Fault::words)
    }

    /// [`Cloudflare::find_zone`], with the reason of a refusal as a value.
    pub(crate) fn zone_holding(&self, domain: &str) -> Result<Option<Zone>, Fault> {
        let name = domain.trim().trim_end_matches('.').to_ascii_lowercase();
        let labels: Vec<&str> = name.split('.').collect();
        for start in 0..labels.len().saturating_sub(1) {
            let candidate = labels[start..].join(".");
            if let Some(zone) = self.zones_asked(Some(&candidate))?.into_iter().find(|z| z.name == candidate) {
                return Ok(Some(zone));
            }
        }
        Ok(None)
    }

    /// Every record of a zone (at most [`MAX_RECORD_PAGES`] pages of 100).
    ///
    /// # Errors
    ///
    /// The token cannot read the zone's records, the zone has too many (`azworkspace-cf-too-many`),
    /// or Cloudflare cannot be reached.
    pub fn records(&self, zone_id: &str) -> Outcome<Vec<CfRecord>> {
        Ok(self.record_values(zone_id)?.iter().filter_map(record_of).collect())
    }

    /// The records of [`Cloudflare::records`] as Cloudflare answers them.
    pub(crate) fn record_values(&self, zone_id: &str) -> Outcome<Vec<Value>> {
        let mut out = Vec::new();
        for page in 1..=MAX_RECORD_PAGES {
            let query = [("per_page", "100".to_string()), ("page", page.to_string())];
            let value = self.call(Method::Get, &format!("/zones/{}/dns_records", safe_id(zone_id)?), &query, None)?;
            out.extend(value.get("result").and_then(Value::as_array).cloned().unwrap_or_default());
            let total_pages = value.get("result_info").and_then(|i| i.get("total_pages")).and_then(Value::as_u64).unwrap_or(1);
            if u64::from(page) >= total_pages {
                return Ok(out);
            }
        }
        Err(Words::new("azworkspace-cf-too-many").arg("max", u64::from(MAX_RECORD_PAGES) * 100))
    }

    /// What has to be done for `wanted` in a zone that holds `existing`.
    #[must_use]
    pub fn plan(&self, wanted: &[Expected], existing: &[CfRecord]) -> Vec<Change> {
        plan_records(wanted, existing)
    }

    /// Writes what is not there yet, in one batch. Records that are right are kept; a record of
    /// ours with another value is replaced; a record that is not ours is a conflict and is left
    /// alone, unless the person said so for these names ([`InTheWay`]). Mail that arrives at somebody else stays there until they say that too.
    ///
    /// # Errors
    ///
    /// The token cannot edit the zone's DNS ("DNS: Edit"), or Cloudflare cannot be reached. A
    /// refused batch writes nothing.
    pub fn apply(&self, zone_id: &str, wanted: &[Expected], in_the_way: InTheWay) -> Outcome<Written> {
        let existing = self.records(zone_id)?;
        let plan = with_the_mail(self.plan(wanted, &existing), wanted, &existing, in_the_way);
        let mut written = Written::default();
        let mut deletes: Vec<String> = Vec::new();
        let mut posts: Vec<Value> = Vec::new();
        for change in &plan {
            match change {
                Change::Keep(label) => written.kept.push(label.clone()),
                Change::Create(record) => {
                    posts.push(post_body(record));
                    written.created.push(label_of(record));
                }
                Change::Replace(record, ids) => {
                    deletes.extend(ids.iter().cloned());
                    posts.push(post_body(record));
                    written.replaced.push(label_of(record));
                    written.created.push(label_of(record));
                }
                Change::Conflict(record, ids) if in_the_way.replaces() => {
                    deletes.extend(ids.iter().cloned());
                    posts.push(post_body(record));
                    written.replaced.push(label_of(record));
                    written.created.push(label_of(record));
                }
                Change::Conflict(record, _) => written.conflicts.push(label_of(record)),
                Change::Held(label) => written.held.push(label.clone()),
            }
        }
        deletes.sort();
        deletes.dedup();
        self.send_batches(zone_id, &deletes, &posts)?;
        Ok(written)
    }

    /// Takes away the records Azlin wrote (those with the comment [`COMMENT`]): the undo of the
    /// names step. Returns how many.
    ///
    /// # Errors
    ///
    /// As [`Cloudflare::apply`].
    pub fn remove_ours(&self, zone_id: &str) -> Outcome<usize> {
        let ours: Vec<String> = self.records(zone_id)?.into_iter().filter(CfRecord::is_ours).map(|r| r.id).collect();
        self.send_batches(zone_id, &ours, &[])?;
        Ok(ours.len())
    }

    /// Deletes the records `ids` (ids that [`Cloudflare::records`] gave), in as few batch calls as the cap allows. The caller picks
    /// them: this call deletes what it is given, so a caller deletes only records of its own name that carry [`COMMENT`].
    ///
    /// # Errors
    ///
    /// As [`Cloudflare::apply`]. A refused batch deletes nothing.
    pub fn delete_records(&self, zone_id: &str, ids: &[String]) -> Outcome<()> {
        self.send_batches(zone_id, ids, &[])
    }

    /// Adds one TXT record `fqdn` with the text `text` and the comment [`COMMENT`], beside every record that stands at that name: the
    /// proof of a certificate authority (`_acme-challenge.HOST`), where several texts may stand at once. Nothing is read or replaced.
    ///
    /// # Errors
    ///
    /// As [`Cloudflare::apply`].
    pub fn add_txt(&self, zone_id: &str, fqdn: &str, text: &str, ttl: u32) -> Outcome<()> {
        let body = json!({ "type": "TXT", "name": fqdn, "ttl": ttl, "comment": COMMENT, "content": text });
        self.send_batches(zone_id, &[], &[body])
    }

    /// Deletes the records `ids` and creates `wanted` (with the comment [`COMMENT`]) in one batch, so a name is never left without
    /// its records half way. The caller has read the records and picked the ids; nothing is planned here.
    ///
    /// # Errors
    ///
    /// As [`Cloudflare::apply`]. A refused batch changes nothing.
    pub fn swap_records(&self, zone_id: &str, ids: &[String], wanted: &[Expected]) -> Outcome<()> {
        let posts: Vec<Value> = wanted.iter().map(post_body).collect();
        self.send_batches(zone_id, ids, &posts)
    }

    /// Sends the deletes and the creates in as few batch calls as the cap allows: the deletes
    /// first, then the creates (Cloudflare runs a batch in that order). A short plan is ONE call.
    fn send_batches(&self, zone_id: &str, deletes: &[String], posts: &[Value]) -> Outcome<()> {
        let path = format!("/zones/{}/dns_records/batch", safe_id(zone_id)?);
        let mut deletes = deletes.iter();
        let mut posts = posts.iter();
        loop {
            let delete_part: Vec<Value> = deletes.by_ref().take(BATCH_OPERATIONS).map(|id| json!({ "id": id })).collect();
            let room = BATCH_OPERATIONS.saturating_sub(delete_part.len());
            let post_part: Vec<Value> = posts.by_ref().take(room).cloned().collect();
            if delete_part.is_empty() && post_part.is_empty() {
                return Ok(());
            }
            let body = json!({ "deletes": delete_part, "posts": post_part });
            self.call(Method::Post, &path, &[], Some(&body))?;
        }
    }
}

/// An id Cloudflare made (32 hexadecimal digits); nothing else goes into a path.
pub(crate) fn safe_id(id: &str) -> Outcome<&str> {
    if !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric()) {
        Ok(id)
    } else {
        Err(Words::new("azworkspace-cf-answer-unreadable").arg("status", 0))
    }
}

pub(crate) fn zone_of(value: &Value) -> Option<Zone> {
    Some(Zone {
        id: value.get("id")?.as_str()?.to_string(),
        name: value.get("name")?.as_str()?.to_ascii_lowercase(),
        status: value.get("status").and_then(Value::as_str).unwrap_or_default().to_string(),
        name_servers: value
            .get("name_servers")
            .and_then(Value::as_array)
            .map(|list| list.iter().filter_map(Value::as_str).map(|s| s.trim_end_matches('.').to_ascii_lowercase()).collect())
            .unwrap_or_default(),
        account_id: value.get("account").and_then(|a| a.get("id")).and_then(Value::as_str).unwrap_or_default().to_string(),
        account_name: value.get("account").and_then(|a| a.get("name")).and_then(Value::as_str).unwrap_or_default().to_string(),
        permissions: value.get("permissions").and_then(Value::as_array).map(|list| list.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default(),
    })
}

/// The text of a service record from its `data` object: `priority weight port target`.
fn srv_content(value: &Value) -> Option<String> {
    let data = value.get("data")?;
    let number = |name: &str| data.get(name).and_then(Value::as_u64);
    let target = data.get("target").and_then(Value::as_str)?;
    Some(format!("{} {} {} {}", number("priority")?, number("weight")?, number("port")?, target))
}

pub(crate) fn record_of(value: &Value) -> Option<CfRecord> {
    let mut content = value.get("content").and_then(Value::as_str).unwrap_or_default().to_string();
    // a service record may come with its fields in `data` and no `content`
    if content.is_empty() && value.get("type").and_then(Value::as_str).is_some_and(|t| t.eq_ignore_ascii_case("SRV")) {
        content = srv_content(value).unwrap_or_default();
    }
    Some(CfRecord {
        id: value.get("id")?.as_str()?.to_string(),
        kind: value.get("type")?.as_str()?.to_ascii_uppercase(),
        name: value.get("name")?.as_str()?.trim_end_matches('.').to_ascii_lowercase(),
        content,
        ttl: value.get("ttl").and_then(Value::as_u64).and_then(|t| u32::try_from(t).ok()).unwrap_or(1),
        priority: value.get("priority").and_then(Value::as_u64).and_then(|p| u16::try_from(p).ok()),
        proxied: value.get("proxied").and_then(Value::as_bool).unwrap_or(false),
        comment: value.get("comment").and_then(Value::as_str).map(str::to_string),
    })
}

/// `TYPE name` of a record, for lists a person reads.
pub(crate) fn label_of(record: &Expected) -> String {
    format!("{} {}", record.kind.label(), record.fqdn)
}

/// A text read as the value of a TXT record in a zone file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TxtForm {
    /// It is not strings in quotes from end to end: it is the text itself.
    Plain,
    /// Strings in quotes with only space between them: their text.
    Strings(String),
    /// Strings in quotes, and a part of them names no text: a byte over 255, a backslash with one or two digits, or bytes that are no UTF-8.
    Unreadable,
}

impl TxtForm {
    /// Reads `text`. A backslash makes the next character part of the text, or names one byte of it with three digits (`\195\188` is one
    /// letter).
    pub(crate) fn of(text: &str) -> TxtForm {
        let mut rest = text.trim().as_bytes();
        if rest.first() != Some(&b'"') {
            return TxtForm::Plain;
        }
        let (mut out, mut inside, mut broken) = (Vec::new(), false, false);
        while let Some((&byte, after)) = rest.split_first() {
            rest = after;
            match (byte, inside) {
                (b'"', _) => inside = !inside,
                (b'\\', true) => {
                    let digits = after.iter().take(3).take_while(|b| b.is_ascii_digit()).count();
                    // a backslash at the very end: the last string is not closed
                    let Some((&next, after_next)) = after.split_first() else { return TxtForm::Plain };
                    if digits == 0 {
                        out.push(next);
                        rest = after_next;
                        continue;
                    }
                    let (named, behind) = after.split_at(digits);
                    rest = behind;
                    let number = named.iter().fold(0_u32, |sum, digit| sum * 10 + u32::from(digit - b'0'));
                    match (digits, u8::try_from(number)) {
                        (3, Ok(byte)) => out.push(byte),
                        _ => broken = true,
                    }
                }
                (b, true) => out.push(b),
                (b, false) if b.is_ascii_whitespace() => {}
                (_, false) => return TxtForm::Plain,
            }
        }
        match (inside, broken, String::from_utf8(out)) {
            (true, _, _) => TxtForm::Plain,
            (false, false, Ok(text)) => TxtForm::Strings(text),
            (false, _, _) => TxtForm::Unreadable,
        }
    }
}

/// The text of a TXT value as Cloudflare answers it: with quotes around it, or around each string
/// of 255 bytes, or with none. Quotes and the cut into strings are not part of the value. A text
/// that has quotes only around a part of it, or that cannot be read, is taken as it stands: nothing
/// of it is lost.
#[must_use]
pub fn txt_text(content: &str) -> String {
    match TxtForm::of(content) {
        TxtForm::Strings(text) => text,
        TxtForm::Plain | TxtForm::Unreadable => content.trim().to_string(),
    }
}

/// Whether the record `existing` already holds what `wanted` says.
fn same_value(wanted: &Expected, existing: &CfRecord) -> bool {
    match wanted.kind {
        Kind::Txt => txt_text(&existing.content) == wanted.value,
        Kind::Mx => {
            let mut parts = wanted.value.split_whitespace();
            let priority = parts.next().and_then(|p| p.parse::<u16>().ok());
            let host = parts.next().unwrap_or_default().trim_end_matches('.').to_ascii_lowercase();
            existing.priority == priority && existing.content.trim_end_matches('.').to_ascii_lowercase() == host
        }
        Kind::A | Kind::Aaaa => existing.content.trim().eq_ignore_ascii_case(wanted.value.trim()),
        Kind::Srv => {
            // `priority weight port target` or `weight port target` with the priority apart
            let fields = |text: &str| -> Option<[String; 4]> {
                let parts: Vec<&str> = text.split_whitespace().collect();
                match parts.as_slice() {
                    [p, w, port, target] => Some([(*p).to_string(), (*w).to_string(), (*port).to_string(), target.trim_end_matches('.').to_ascii_lowercase()]),
                    [w, port, target] => Some([existing.priority.map_or_else(String::new, |p| p.to_string()), (*w).to_string(), (*port).to_string(), target.trim_end_matches('.').to_ascii_lowercase()]),
                    _ => None,
                }
            };
            fields(&existing.content).is_some() && fields(&existing.content) == fields(&wanted.value)
        }
        _ => existing.content.trim_end_matches('.').eq_ignore_ascii_case(wanted.value.trim_end_matches('.')),
    }
}

/// What has to be done for `wanted` in a zone that holds `existing`: the same rules for every
/// provider. A record that carries no comment of ours is never "ours", so a provider that has no
/// comments (every one but Cloudflare) only ever says Keep, Create or Conflict.
#[must_use]
pub(crate) fn plan_records(wanted: &[Expected], existing: &[CfRecord]) -> Vec<Change> {
    wanted.iter().map(|record| plan_one(record, existing, wanted, false)).collect()
}

/// [`plan_records`], and a record of the user that is an alias at a name (or a record at the name of
/// a wanted alias) is in the way too.
///
/// Cloudflare takes the changes as one batch and refuses the whole batch when one record is not
/// allowed, so nothing is half written and the user reads Cloudflare's own words. Every other
/// provider takes one call per record: a refusal in the middle leaves a half written zone. So for
/// them the app looks first and lists the alias as a conflict.
#[must_use]
pub(crate) fn plan_records_checking_aliases(wanted: &[Expected], existing: &[CfRecord]) -> Vec<Change> {
    wanted.iter().map(|record| plan_one(record, existing, wanted, true)).collect()
}

/// `plan` for `wanted`, with the mail of the domain left where it is or moved. The zone itself says where the mail arrives today: another mail
/// exchanger, or the name of our mail host in use for another machine. Every provider goes through here, so no way of writing moves the mail
/// along with other records.
#[must_use]
pub(crate) fn with_the_mail(plan: Vec<Change>, wanted: &[Expected], existing: &[CfRecord], in_the_way: InTheWay) -> Vec<Change> {
    let changes = || wanted.iter().zip(&plan);
    let at_somebody_else = changes().any(|(record, change)| record.role == Role::MailExchanger && matches!(change, Change::Conflict(..)));
    let host_is_used = changes().any(|(record, change)| record.role == Role::MailExchanger && matches!(change, Change::Keep(_)))
        && changes().any(|(record, change)| record.role == Role::Address && matches!(change, Change::Conflict(..)));
    match in_the_way {
        InTheWay::Leave | InTheWay::LeaveAndMoveMail | InTheWay::Replace if at_somebody_else || host_is_used => wanted
            .iter()
            .zip(plan)
            .map(|(record, change)| match change {
                Change::Keep(label) => Change::Keep(label),
                // named as in the way, so that the window offers to replace them; the new ones wait for that and go out in the same write
                change @ Change::Conflict(..) if in_the_way == InTheWay::LeaveAndMoveMail => change,
                Change::Conflict(..) if record.role == Role::Address => Change::Held(label_of(record)),
                change if leaves_the_mail(record.role) => change,
                Change::Create(_) | Change::Replace(..) | Change::Conflict(..) | Change::Held(_) => Change::Held(label_of(record)),
            })
            .collect(),
        InTheWay::Leave | InTheWay::LeaveAndMoveMail | InTheWay::Replace => plan,
        InTheWay::ReplaceAndMoveMail => plan
            .into_iter()
            .map(|change| match change {
                // who else sends for the domain today goes on sending
                Change::Conflict(record, ids) if record.role == Role::Spf => {
                    let there: Vec<String> = existing.iter().filter(|one| ids.contains(&one.id)).map(|one| txt_text(&one.content)).collect();
                    let value = spf_beside(&record.value, &there).unwrap_or_else(|| record.value.clone());
                    Change::Conflict(Expected { value, ..record }, ids)
                }
                change @ (Change::Keep(_) | Change::Create(_) | Change::Replace(..) | Change::Conflict(..) | Change::Held(_)) => change,
            })
            .collect(),
    }
}

/// The kinds of record that make a name an alias: nothing else may sit at that name.
fn is_alias_kind(kind: &str) -> bool {
    kind.eq_ignore_ascii_case("CNAME")
}

/// The host of an MX value (`10 mail.example.org`), lower case, without the final dot.
fn mx_host(value: &str) -> String {
    value.split_whitespace().last().unwrap_or_default().trim_end_matches('.').to_ascii_lowercase()
}

/// Whether `wanted` is a name that mail programs and mail servers connect to: the address of the
/// host an MX record names, or an alias of the autoconfiguration. Such a name must answer with the
/// address in the record, so a record behind Cloudflare's proxy (the orange cloud) is no match.
fn is_mail_name(wanted: &Expected, all: &[Expected]) -> bool {
    match wanted.role {
        Role::Alias => true,
        Role::Address => all.iter().any(|w| w.kind == Kind::Mx && mx_host(&w.value) == wanted.fqdn.trim_end_matches('.').to_ascii_lowercase()),
        _ => false,
    }
}

/// Records of a name that stand in the way of a wanted one. Roles that may exist only once
/// (MX at the apex, DMARC, TLS reports, the SPF record, a DKIM selector) conflict with any other
/// record of that type at that name; an address conflicts with another address of its own type
/// only when the name is the mail host.
///
/// Two more things stand in the way. With `aliases` (see [`plan_records_checking_aliases`]) an alias (CNAME) shares its name with no
/// other record, so one at the name blocks the wanted record, and a wanted alias is blocked by any
/// record at its name. (The apex is the exception: an alias there is flattened or an ALIAS record,
/// and the lines of the apex are made beside it.) And a record with the right value that sits
/// behind Cloudflare's proxy is no match for a mail name: the name servers would answer with an
/// address of Cloudflare.
fn plan_one(wanted: &Expected, existing: &[CfRecord], all: &[Expected], aliases: bool) -> Change {
    let name = wanted.fqdn.to_ascii_lowercase();
    let here: Vec<&CfRecord> = existing.iter().filter(|r| r.kind == wanted.kind.label() && r.name == name).collect();
    let mail_name = is_mail_name(wanted, all);
    if here.iter().any(|r| same_value(wanted, r) && !(mail_name && r.proxied)) {
        return Change::Keep(label_of(wanted));
    }
    let mut competing: Vec<&CfRecord> = match wanted.role {
        // an SPF record is the one TXT record that starts with v=spf1; the other TXT records of the apex are not in the way
        Role::Spf => here.iter().copied().filter(|r| txt_text(&r.content).trim_start().to_ascii_lowercase().starts_with("v=spf1")).collect(),
        Role::Dmarc => here.iter().copied().filter(|r| txt_text(&r.content).trim_start().to_ascii_uppercase().starts_with("V=DMARC1")).collect(),
        Role::TlsReport => here.iter().copied().filter(|r| txt_text(&r.content).trim_start().to_ascii_uppercase().starts_with("V=TLSRPTV1")).collect(),
        Role::Dkim => here.iter().copied().filter(|r| txt_text(&r.content).trim_start().to_ascii_uppercase().starts_with("V=DKIM1")).collect(),
        Role::MailExchanger | Role::Alias | Role::Service => here.clone(),
        // the address of the mail host is one record, and another address there is in the way; the
        // addresses of a page on two servers are a set, and each one is added next to the other
        Role::Address if all.iter().filter(|w| w.role == Role::Address && w.fqdn == wanted.fqdn && w.kind == wanted.kind).count() > 1 => Vec::new(),
        Role::Address => here.clone(),
    };
    // At the apex an alias is flattened (Cloudflare) or is an ALIAS record (the others): it sits
    // beside the lines of the apex and is never in their way. A record of the user is not touched.
    let apex = wanted.name == "@";
    for other in existing.iter().filter(|r| aliases && r.name == name) {
        let blocks = if wanted.kind == Kind::Cname { !is_alias_kind(&other.kind) } else { is_alias_kind(&other.kind) && !apex };
        if blocks && !competing.iter().any(|c| c.id == other.id) {
            competing.push(other);
        }
    }
    if competing.is_empty() {
        return Change::Create(wanted.clone());
    }
    let ids: Vec<String> = competing.iter().map(|r| r.id.clone()).collect();
    if competing.iter().all(|r| r.is_ours()) {
        Change::Replace(wanted.clone(), ids)
    } else {
        Change::Conflict(wanted.clone(), ids)
    }
}

/// The body of one record to create.
fn post_body(record: &Expected) -> Value {
    let mut body = json!({
        "type": record.kind.label(),
        "name": record.fqdn,
        "ttl": record.ttl,
        "comment": COMMENT,
    });
    match record.kind {
        Kind::Mx => {
            let mut parts = record.value.split_whitespace();
            let priority = parts.next().and_then(|p| p.parse::<u16>().ok()).unwrap_or(10);
            body["priority"] = json!(priority);
            body["content"] = json!(parts.next().unwrap_or_default());
        }
        Kind::Srv => {
            // the name is the whole `_service._proto.name`; the fields go in `data`
            let parts: Vec<&str> = record.value.split_whitespace().collect();
            if let [priority, weight, port, target] = parts.as_slice() {
                body["data"] = json!({
                    "priority": priority.parse::<u16>().unwrap_or(0),
                    "weight": weight.parse::<u16>().unwrap_or(0),
                    "port": port.parse::<u16>().unwrap_or(0),
                    "target": target,
                });
            } else {
                body["content"] = json!(record.value);
            }
        }
        Kind::A | Kind::Aaaa => {
            // the mail host must answer with the server's own address, never through the proxy
            body["content"] = json!(record.value);
            body["proxied"] = json!(false);
        }
        _ => body["content"] = json!(record.value),
    }
    body
}

#[cfg(test)]
#[path = "cloudflare_plan_test.rs"]
mod cloudflare_plan_test;
