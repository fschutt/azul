//! RDAP: who holds a domain name, read from the registry's own public service.
//!
//! RDAP is the successor of whois: a plain HTTPS call that answers with JSON. Which server to ask
//! comes from the IANA bootstrap file (`data.iana.org/rdap/dns.json`, one entry per ending). Two
//! endings the app cares about are not in that file and are added here (`.de`, `.io`).
//!
//! What an answer means (read on 2026-12-09, planning notes 9.3): `200` is a registered name,
//! `404` is "the registry has no object of this name". That is not a promise that the name is
//! free: a name can be reserved, premium or held. Only the seller's own check is final. The app
//! asks at most once or twice a second ([`Pacer`]) and obeys `429` with `Retry-After`.
//!
//! The calls go through the `Transport` seam of the storage crate, so a test (or the local stack)
//! answers them with no network.

use std::time::Duration;

use azul_storage::transport::{CallLimits, ExpectedBody, HttpCall, HttpReply, Method, RequestTimeout, Transport};
use serde_json::Value;

use crate::{
    cloudflare::Endpoints,
    dns::normalize_name,
    limits::Limits,
    words::{Outcome, Words},
};

/// The bootstrap file of IANA.
pub const BOOTSTRAP_URL: &str = "https://data.iana.org/rdap/dns.json";
/// Entries of the bootstrap file that are read: the file lists about 1200 endings.
pub const MAX_BOOTSTRAP_ENTRIES: usize = 5000;
/// Name servers and states of one answer that are kept.
pub const MAX_LIST: usize = 16;

/// Endings that the bootstrap file does not list but that have a service (measured 2026-12-09).
pub static NOT_IN_BOOTSTRAP: [(&str, &str); 2] = [("de", "https://rdap.denic.de/"), ("io", "https://rdap.identitydigital.services/rdap/")];

/// Used when the bootstrap file cannot be read: the big endings, from the file of 2026-12. The
/// live file always wins.
pub static FALLBACK: [(&str, &str); 5] = [
    ("com", "https://rdap.verisign.com/com/v1/"),
    ("net", "https://rdap.verisign.com/net/v1/"),
    ("org", "https://rdap.publicinterestregistry.org/rdap/"),
    ("app", "https://pubapi.registry.google/rdap/"),
    ("dev", "https://pubapi.registry.google/rdap/"),
];

/// For an ending, the address of its RDAP service.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bootstrap {
    services: Vec<(String, String)>,
}

/// A base address a program may call: `https://`, a host, no credentials, no query. Ends with `/`.
fn clean_base(url: &str) -> Option<String> {
    let trimmed = url.trim();
    let rest = trimmed.strip_prefix("https://")?;
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let fine = !host.is_empty()
        && !host.contains('@')
        && host.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':'))
        && trimmed.bytes().all(|b| b.is_ascii_graphic())
        && !trimmed.contains(['?', '#']);
    if !fine {
        return None;
    }
    Some(if trimmed.ends_with('/') { trimmed.to_string() } else { format!("{trimmed}/") })
}

impl Bootstrap {
    /// The built-in list: the big endings and the two that the file lacks.
    #[must_use]
    pub fn builtin() -> Bootstrap {
        let services = FALLBACK.iter().chain(NOT_IN_BOOTSTRAP.iter()).map(|(t, b)| ((*t).to_string(), (*b).to_string())).collect();
        Bootstrap { services }
    }

    /// With `tld` served at `base`, whatever the list said. For a local stack or a test: the base
    /// is not checked here, the call is ([`Endpoints`]).
    #[must_use]
    pub fn with_service(mut self, tld: &str, base: &str) -> Bootstrap {
        self.services.retain(|(t, _)| t != tld);
        self.services.push((tld.to_ascii_lowercase(), base.to_string()));
        self
    }

    /// Reads the bootstrap file.
    ///
    /// # Errors
    ///
    /// `azworkspace-rdap-bootstrap-unreadable` when the text is no bootstrap file.
    pub fn parse(bytes: &[u8]) -> Outcome<Bootstrap> {
        let unreadable = || Words::new("azworkspace-rdap-bootstrap-unreadable");
        let value: Value = serde_json::from_slice(bytes).map_err(|_| unreadable())?;
        let entries = value.get("services").and_then(Value::as_array).ok_or_else(unreadable)?;
        let mut services: Vec<(String, String)> = Vec::new();
        for entry in entries.iter().take(MAX_BOOTSTRAP_ENTRIES) {
            let Some(pair) = entry.as_array() else { continue };
            let (Some(tlds), Some(urls)) = (pair.first().and_then(Value::as_array), pair.get(1).and_then(Value::as_array)) else { continue };
            let Some(base) = urls.iter().filter_map(Value::as_str).find_map(clean_base) else { continue };
            for tld in tlds.iter().filter_map(Value::as_str) {
                services.push((tld.trim().to_ascii_lowercase(), base.clone()));
            }
        }
        for (tld, base) in &NOT_IN_BOOTSTRAP {
            if !services.iter().any(|(t, _)| t == tld) {
                services.push(((*tld).to_string(), (*base).to_string()));
            }
        }
        Ok(Bootstrap { services })
    }

    /// The service of an ending (`com`, no dot).
    #[must_use]
    pub fn base_for(&self, tld: &str) -> Option<&str> {
        let tld = tld.trim().trim_start_matches('.').to_ascii_lowercase();
        self.services.iter().find(|(t, _)| *t == tld).map(|(_, b)| b.as_str())
    }

    /// How many endings are known.
    #[must_use]
    pub fn len(&self) -> usize {
        self.services.len()
    }

    /// No ending is known.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.services.is_empty()
    }
}

/// The seller of a domain, as the registry names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Registrar {
    pub name: String,
    /// The IANA registrar id (`publicIds`), when the answer has one.
    pub iana_id: Option<u32>,
}

/// What the registry knows about a registered name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Registration {
    pub name: String,
    /// `client transfer prohibited`, `pendingDelete`, ...
    pub statuses: Vec<String>,
    /// The date of the `registration` event as the registry wrote it (`2019-05-02T10:00:00Z`).
    pub registered: Option<String>,
    pub expires: Option<String>,
    pub registrar: Option<Registrar>,
    pub name_servers: Vec<String>,
}

impl Registration {
    /// The year of the registration.
    #[must_use]
    pub fn registered_year(&self) -> Option<i32> {
        let (year, _, _) = date_parts(self.registered.as_deref()?)?;
        Some(year)
    }

    /// The day of the registration, at midnight UTC, in seconds since 1970.
    #[must_use]
    pub fn registered_unix(&self) -> Option<i64> {
        let (year, month, day) = date_parts(self.registered.as_deref()?)?;
        Some(days_from_civil(i64::from(year), i64::from(month), i64::from(day)).saturating_mul(86_400))
    }

    /// Whole days from the registration to `now_unix` (negative: the registry's date lies ahead).
    #[must_use]
    pub fn days_since_registered(&self, now_unix: i64) -> Option<i64> {
        Some((now_unix - self.registered_unix()?).div_euclid(86_400))
    }

    /// The registry marks the name as on its way out or on hold (`pendingDelete`,
    /// `redemptionPeriod`, a hold or a prohibition of the registry itself).
    #[must_use]
    pub fn on_hold_or_leaving(&self) -> bool {
        self.statuses.iter().any(|s| {
            let s = s.to_ascii_lowercase().replace([' ', '-', '_'], "");
            s.contains("pendingdelete") || s.contains("redemption") || s.contains("serverhold") || s.contains("clienthold")
        })
    }
}

/// `YYYY-MM-DD...` as numbers.
fn date_parts(text: &str) -> Option<(i32, u32, u32)> {
    let date = text.trim().get(..10)?;
    let mut parts = date.split('-');
    let year: i32 = parts.next()?.parse().ok()?;
    let month: u32 = parts.next()?.parse().ok()?;
    let day: u32 = parts.next()?.parse().ok()?;
    ((1..=9999).contains(&year) && (1..=12).contains(&month) && (1..=31).contains(&day)).then_some((year, month, day))
}

/// Days from 1970-01-01 to a civil date (proleptic Gregorian).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = (if year >= 0 { year } else { year - 399 }) / 400;
    let year_of_era = year - era * 400;
    let month_from_march = (month + 9) % 12;
    let day_of_year = (153 * month_from_march + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// What the registry said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    /// `200`: the name is registered.
    Registered(Registration),
    /// `404`: the registry has no object of this name. Not a promise that it is free.
    NotRegistered,
    /// The ending has no RDAP service we know of (`.eu`).
    NoService,
}

/// The client: a transport and the list of services.
pub struct Rdap<'a> {
    transport: &'a dyn Transport,
    bootstrap: &'a Bootstrap,
    endpoints: Endpoints,
    limits: Limits,
}

impl<'a> Rdap<'a> {
    /// A client that calls https only.
    #[must_use]
    pub fn new(transport: &'a dyn Transport, bootstrap: &'a Bootstrap, limits: Limits) -> Rdap<'a> {
        Rdap { transport, bootstrap, endpoints: Endpoints::production(), limits }
    }

    /// The same, with other rules for the addresses it may call (a local stack on the loopback).
    #[must_use]
    pub fn with_endpoints(mut self, endpoints: Endpoints) -> Rdap<'a> {
        self.endpoints = endpoints;
        self
    }

    fn get(&self, url: &str) -> Outcome<HttpReply> {
        if !self.endpoints.allows(url) {
            return Err(Words::new("azworkspace-rdap-url-refused"));
        }
        let call = HttpCall {
            method: Method::Get,
            url: url.to_string(),
            headers: vec![("Accept".to_string(), "application/rdap+json, application/json".to_string())],
            body: Vec::new(),
            content_type: String::new(),
            limits: CallLimits {
                timeout: RequestTimeout::Overall(Duration::from_secs(15)),
                answer: ExpectedBody::Json { max: self.limits.web_answer_bytes as u64 },
            },
        };
        self.transport.send(&call).map_err(|_| Words::new("azworkspace-rdap-unreachable"))
    }

    /// Asks for the bootstrap file of IANA and reads it.
    ///
    /// # Errors
    ///
    /// The file cannot be fetched or read.
    pub fn fetch_bootstrap(transport: &dyn Transport, limits: &Limits) -> Outcome<Bootstrap> {
        let call = HttpCall {
            method: Method::Get,
            url: BOOTSTRAP_URL.to_string(),
            headers: vec![("Accept".to_string(), "application/json".to_string())],
            body: Vec::new(),
            content_type: String::new(),
            limits: CallLimits {
                timeout: RequestTimeout::Overall(Duration::from_secs(15)),
                answer: ExpectedBody::Json { max: limits.web_answer_bytes as u64 },
            },
        };
        let reply = transport.send(&call).map_err(|_| Words::new("azworkspace-rdap-unreachable"))?;
        if !reply.is_success() {
            return Err(Words::new("azworkspace-rdap-status").arg("status", reply.status));
        }
        Bootstrap::parse(&reply.body)
    }

    /// What the registry of the ending says about `name`.
    ///
    /// # Errors
    ///
    /// The name is no domain name, the service cannot be reached, it asks to wait (`429`), it
    /// answers with another status, or its answer cannot be read.
    pub fn domain(&self, name: &str) -> Outcome<Answer> {
        let name = normalize_name(name, &self.limits)?;
        // A name that can be registered: two labels or more, each of letters, digits and inner hyphens.
        let registrable = name.contains('.')
            && name.split('.').all(|label| !label.starts_with('-') && !label.ends_with('-') && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'));
        if !registrable {
            return Err(Words::new("azworkspace-dns-name-invalid").arg("name", name));
        }
        let tld = name.rsplit('.').next().unwrap_or_default();
        let Some(base) = self.bootstrap.base_for(tld) else { return Ok(Answer::NoService) };
        let reply = self.get(&format!("{base}domain/{name}"))?;
        match reply.status {
            200 => {
                let value: Value = serde_json::from_slice(&reply.body).map_err(|_| Words::new("azworkspace-rdap-answer-unreadable"))?;
                Ok(Answer::Registered(read_registration(&value, &name, &self.limits)))
            }
            404 => Ok(Answer::NotRegistered),
            429 => {
                let wait = reply.header("retry-after").and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(30).min(3600);
                Err(Words::new("azworkspace-rdap-rate-limited").arg("seconds", wait))
            }
            status => Err(Words::new("azworkspace-rdap-status").arg("status", status)),
        }
    }
}

/// A text of an answer, cut to a sane length.
fn text(value: Option<&Value>, max: usize) -> Option<String> {
    let s = value?.as_str()?.trim();
    if s.is_empty() {
        return None;
    }
    Some(s.chars().take(max).collect())
}

/// The registration of an RDAP domain object. Every field is optional in the standard, so every
/// field is read with care: an answer that lacks one still gives the others.
fn read_registration(value: &Value, asked: &str, limits: &Limits) -> Registration {
    let name = text(value.get("ldhName"), limits.domain_chars).unwrap_or_else(|| asked.to_string()).to_ascii_lowercase();
    let statuses = value
        .get("status")
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(|s| text(Some(s), 80)).take(MAX_LIST).collect())
        .unwrap_or_default();
    let event = |action: &str| -> Option<String> {
        value.get("events")?.as_array()?.iter().find(|e| e.get("eventAction").and_then(Value::as_str).is_some_and(|a| a.eq_ignore_ascii_case(action))).and_then(|e| text(e.get("eventDate"), 40))
    };
    let name_servers = value
        .get("nameservers")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|n| text(n.get("ldhName"), limits.domain_chars))
                .map(|n| n.trim_end_matches('.').to_ascii_lowercase())
                .take(MAX_LIST)
                .collect()
        })
        .unwrap_or_default();
    Registration {
        name,
        statuses,
        registered: event("registration"),
        expires: event("expiration"),
        registrar: value.get("entities").and_then(|e| registrar_of(e, 0)),
        name_servers,
    }
}

/// The entity with the role `registrar`; entities may be nested one in another.
fn registrar_of(entities: &Value, depth: usize) -> Option<Registrar> {
    if depth > 3 {
        return None;
    }
    for entity in entities.as_array()? {
        let is_registrar = entity.get("roles").and_then(Value::as_array).is_some_and(|roles| roles.iter().filter_map(Value::as_str).any(|r| r.eq_ignore_ascii_case("registrar")));
        if is_registrar {
            let iana_id = entity
                .get("publicIds")
                .and_then(Value::as_array)
                .and_then(|ids| {
                    ids.iter()
                        .find(|id| id.get("type").and_then(Value::as_str).is_some_and(|t| t.to_ascii_lowercase().contains("iana")))
                        .and_then(|id| id.get("identifier"))
                        .and_then(|i| i.as_str().map(str::to_string).or_else(|| i.as_u64().map(|n| n.to_string())))
                })
                .and_then(|s| s.trim().parse::<u32>().ok());
            let name = vcard_name(entity).unwrap_or_default();
            if !name.is_empty() || iana_id.is_some() {
                return Some(Registrar { name, iana_id });
            }
        }
        if let Some(found) = entity.get("entities").and_then(|e| registrar_of(e, depth + 1)) {
            return Some(found);
        }
    }
    None
}

/// The `fn` (formatted name) of the vCard of an entity.
fn vcard_name(entity: &Value) -> Option<String> {
    let fields = entity.get("vcardArray")?.as_array()?.get(1)?.as_array()?;
    fields.iter().find_map(|field| {
        let field = field.as_array()?;
        if field.first()?.as_str()? != "fn" {
            return None;
        }
        text(field.get(3), 120)
    })
}

/// Keeps requests apart: at most one in `min_gap_ms`, and a stop after `429`. The owner of the page
/// holds one and passes the clock in; there is no global state.
#[derive(Clone, Debug)]
pub struct Pacer {
    min_gap_ms: u64,
    next_at_ms: u64,
}

impl Pacer {
    /// A pacer that lets one request through in `min_gap_ms` (the app uses 600).
    #[must_use]
    pub fn new(min_gap_ms: u64) -> Pacer {
        Pacer { min_gap_ms, next_at_ms: 0 }
    }

    /// How long to wait before the next request. The slot is taken: call it once per request.
    pub fn wait_ms(&mut self, now_ms: u64) -> u64 {
        let start = self.next_at_ms.max(now_ms);
        self.next_at_ms = start.saturating_add(self.min_gap_ms);
        start - now_ms
    }

    /// The service said `429` and `Retry-After: seconds`: nothing is sent before that.
    pub fn back_off(&mut self, now_ms: u64, seconds: u64) {
        let until = now_ms.saturating_add(seconds.min(3600).saturating_mul(1000));
        self.next_at_ms = self.next_at_ms.max(until);
    }
}
