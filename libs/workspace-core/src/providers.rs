//! The DNS APIs of other providers, with a key the user pasted (WS-27): the one frame they share.
//! Each provider has its own module (`provider_porkbun`, `provider_gandi`, ...) that speaks its
//! API; this module holds what is the same for all of them.
//!
//! - [`ProviderId`]: which providers there are, what the user pastes for each, and what a
//!   provider's smallest TTL is.
//! - [`Link`]: one call. Production accepts https only. The key is in a header (never in a URL, a
//!   log line or a problem). A rate limit that asks for up to 30 seconds is waited for once.
//! - [`ProviderApi`]: what a provider can do: check the key and the domain, read the records,
//!   add one, remove one.
//! - [`ProviderWriter`]: the [`DnsWriter`] of every provider. The rules are those of
//!   Cloudflare ([`crate::cloudflare`]): a record that is right is kept, a missing one is created,
//!   a record of the user that is in the way is left alone unless the user said "replace". A
//!   provider that has no comment on a record never has a record that is "ours", so Azlin never
//!   deletes one without that word.
//! - [`SavedKey`]: the pasted key, in the system's key store behind the role API
//!   ([`KeyringStore`]) under a versioned header; never in a file, a log or a command line.
//!
//! Every module is written from the public documentation of its provider. The simulators in
//! `azlin-workspace-testbeds` follow the same text. Where a real service may differ, the module
//! says so.

use std::time::Duration;

use azul_crypto::SecretText;
use azul_storage::{
    keyring::KeyringStore,
    transport::{CallLimits, ExpectedBody, HttpCall, HttpReply, Method, RequestTimeout, Transport},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    cloudflare::{label_of, plan_records_checking_aliases, CfRecord, Change, Written},
    dns::Kind,
    dns_records::Expected,
    dns_writer::{DnsWriter, Handoff, Wanted, WriteReport, WriterKind},
    limits::{cap_text, Limits},
    record::{Header, Kind as RecordKind, SUITE_PLAIN},
    stalwart_plan::Secret,
    timing::Pace,
    words::{redact_hex_runs, Outcome, Words},
};

/// The most changes one write makes. A longer plan is refused with words, not cut.
pub const MAX_PROVIDER_CHANGES: usize = 200;
/// The longest a rate limit is waited for, in seconds. A longer wait is told to the user.
pub const MAX_RATE_WAIT_SECS: u64 = 30;
/// The longest a pasted key field may be.
pub const MAX_KEY_CHARS: usize = 512;

/// The providers whose DNS the app can write with a pasted key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ProviderId {
    Porkbun,
    Gandi,
    Hetzner,
    GoDaddy,
    Epik,
    Hostinger,
    Ovh,
    Ionos,
}

/// Every provider, in the order the screen lists them.
pub static ALL_PROVIDERS: [ProviderId; 8] = [
    ProviderId::Porkbun,
    ProviderId::Gandi,
    ProviderId::Hetzner,
    ProviderId::GoDaddy,
    ProviderId::Epik,
    ProviderId::Hostinger,
    ProviderId::Ovh,
    ProviderId::Ionos,
];

/// One thing the user pastes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyField {
    /// The name in a saved key (`api_key`).
    pub name: &'static str,
    /// The key of the label (`azworkspace-prov-field-api-key`).
    pub label: &'static str,
    /// Whether it is a secret: blanked in every text, hidden when typed.
    pub secret: bool,
}

static PORKBUN_FIELDS: [KeyField; 2] = [
    KeyField { name: "api_key", label: "azworkspace-prov-field-api-key", secret: false },
    KeyField { name: "secret_key", label: "azworkspace-prov-field-secret-key", secret: true },
];
static TOKEN_FIELDS: [KeyField; 1] = [KeyField { name: "token", label: "azworkspace-prov-field-token", secret: true }];
static OVH_FIELDS: [KeyField; 4] = [
    KeyField { name: "app_key", label: "azworkspace-prov-field-app-key", secret: false },
    KeyField { name: "app_secret", label: "azworkspace-prov-field-app-secret", secret: true },
    KeyField { name: "consumer_key", label: "azworkspace-prov-field-consumer-key", secret: true },
    KeyField { name: "region", label: "azworkspace-prov-field-region", secret: false },
];
static EPIK_FIELDS: [KeyField; 1] = [KeyField { name: "api_key", label: "azworkspace-prov-field-api-key", secret: true }];
static IONOS_FIELDS: [KeyField; 1] = [KeyField { name: "api_key", label: "azworkspace-prov-field-api-key", secret: true }];

impl ProviderId {
    /// The short name in files and keys.
    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            ProviderId::Porkbun => "porkbun",
            ProviderId::Gandi => "gandi",
            ProviderId::Hetzner => "hetzner",
            ProviderId::GoDaddy => "godaddy",
            ProviderId::Epik => "epik",
            ProviderId::Hostinger => "hostinger",
            ProviderId::Ovh => "ovh",
            ProviderId::Ionos => "ionos",
        }
    }

    /// The name as the provider writes it. A name is not translated.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            ProviderId::Porkbun => "Porkbun",
            ProviderId::Gandi => "Gandi",
            ProviderId::Hetzner => "Hetzner",
            ProviderId::GoDaddy => "GoDaddy",
            ProviderId::Epik => "Epik",
            ProviderId::Hostinger => "Hostinger",
            ProviderId::Ovh => "OVHcloud",
            ProviderId::Ionos => "IONOS",
        }
    }

    /// The provider with this short name.
    #[must_use]
    pub fn from_slug(slug: &str) -> Option<ProviderId> {
        ALL_PROVIDERS.iter().copied().find(|p| p.slug() == slug)
    }

    /// The address of the real API, without a trailing slash.
    #[must_use]
    pub const fn api_base(self) -> &'static str {
        match self {
            ProviderId::Porkbun => "https://api.porkbun.com/api/json/v3",
            ProviderId::Gandi => "https://api.gandi.net/v5/livedns",
            ProviderId::Hetzner => "https://api.hetzner.cloud/v1",
            ProviderId::GoDaddy => "https://api.godaddy.com/v3/domains",
            ProviderId::Epik => "https://usersapiv2.epik.com/v2",
            ProviderId::Hostinger => "https://developers.hostinger.com/api/dns/v1",
            ProviderId::Ovh => "https://eu.api.ovh.com/1.0",
            ProviderId::Ionos => "https://api.hosting.ionos.com/dns/v1",
        }
    }

    /// The smallest TTL the provider takes, in seconds. A record that asks for less gets this.
    #[must_use]
    pub const fn min_ttl(self) -> u32 {
        match self {
            ProviderId::Porkbun | ProviderId::GoDaddy => 600,
            ProviderId::Gandi => 300,
            ProviderId::Hetzner => 60,
            ProviderId::Epik => 300,
            ProviderId::Hostinger | ProviderId::Ovh | ProviderId::Ionos => 60,
        }
    }

    /// What the user pastes.
    #[must_use]
    pub fn key_fields(self) -> &'static [KeyField] {
        match self {
            ProviderId::Porkbun => &PORKBUN_FIELDS,
            ProviderId::Ovh => &OVH_FIELDS,
            ProviderId::Ionos => &IONOS_FIELDS,
            ProviderId::Epik => &EPIK_FIELDS,
            ProviderId::Gandi | ProviderId::Hetzner | ProviderId::GoDaddy | ProviderId::Hostinger => &TOKEN_FIELDS,
        }
    }

    /// The words that say where to make the key and what it may do.
    #[must_use]
    pub fn help(self) -> Words {
        Words::new(match self {
            ProviderId::Porkbun => "azworkspace-prov-help-porkbun",
            ProviderId::Gandi => "azworkspace-prov-help-gandi",
            ProviderId::Hetzner => "azworkspace-prov-help-hetzner",
            ProviderId::GoDaddy => "azworkspace-prov-help-godaddy",
            ProviderId::Epik => "azworkspace-prov-help-epik",
            ProviderId::Hostinger => "azworkspace-prov-help-hostinger",
            ProviderId::Ovh => "azworkspace-prov-help-ovh",
            ProviderId::Ionos => "azworkspace-prov-help-ionos",
        })
        .arg("provider", self.name())
    }

    /// The name of the entry in the key store.
    #[must_use]
    pub fn entry_name(self) -> String {
        format!("azworkspace.provider.{}", self.slug())
    }
}

/// One record as a provider holds it, in one form for all of them: a TXT value without quotes, a
/// host name without the final dot, the priority of an MX or SRV record apart.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderRecord {
    /// What the provider calls it (a number, or `name/TYPE` where a set of records has no ids).
    pub id: String,
    pub kind: String,
    /// The whole name (`mail.example.org`), lower case, no final dot.
    pub name: String,
    /// The value: for an MX record the host, for a service record `weight port target`.
    pub content: String,
    pub ttl: u32,
    pub priority: Option<u16>,
}

/// The id of value number `index` of a set of lines, for a company that names only the set: `name/KIND#index`. Two values of one set
/// have two ids, so that taking one out leaves the other.
#[must_use]
pub(crate) fn id_in_set(name: &str, kind: &str, index: usize) -> String {
    format!("{name}/{kind}#{index}")
}

/// The name of the set in an id of [`id_in_set`].
#[must_use]
pub(crate) fn set_of_id(record: &ProviderRecord) -> &str {
    record.id.rsplit_once('/').map_or(record.name.as_str(), |(name, _)| name)
}

impl ProviderRecord {
    /// The record in the form the planner of [`crate::cloudflare`] reads. It carries no comment, so
    /// it is never "ours".
    #[must_use]
    pub fn to_cf(&self) -> CfRecord {
        CfRecord { id: self.id.clone(), kind: self.kind.to_ascii_uppercase(), name: self.name.clone(), content: self.content.clone(), ttl: self.ttl, priority: self.priority, proxied: false, comment: None }
    }
}

/// What a provider can do for a domain.
pub trait ProviderApi {
    /// Which provider this is.
    fn id(&self) -> ProviderId;

    /// The key works and the account holds `zone`.
    ///
    /// # Errors
    ///
    /// The key is refused (`azworkspace-prov-key-denied`), the account does not hold the domain
    /// (`azworkspace-prov-no-zone`), or the provider cannot be reached.
    fn check(&self, zone: &str) -> Outcome<()>;

    /// Every record of the zone the provider shows (at most the caps of the module).
    ///
    /// # Errors
    ///
    /// As [`ProviderApi::check`].
    fn records(&self, zone: &str) -> Outcome<Vec<ProviderRecord>>;

    /// Adds one record.
    ///
    /// # Errors
    ///
    /// The provider says no, or cannot be reached.
    fn add(&self, zone: &str, record: &Expected) -> Outcome<()>;

    /// Takes one record away.
    ///
    /// # Errors
    ///
    /// The provider says no, or cannot be reached.
    fn remove(&self, zone: &str, record: &ProviderRecord) -> Outcome<()>;

    /// What the provider said besides "done" (a warning that the names of the domain are not its
    /// own), since the last call of this method.
    fn notes(&self) -> Vec<Words> {
        Vec::new()
    }

    /// Called once after the last change of a write, when there was one (OVHcloud serves a zone
    /// only after it is told to refresh it).
    ///
    /// # Errors
    ///
    /// The provider says no, or cannot be reached.
    fn finish(&self, _zone: &str) -> Outcome<()> {
        Ok(())
    }
}

/// The part of a name that lies before the zone: `mail` for `mail.example.org` in `example.org`,
/// and `@` for the zone itself.
#[must_use]
pub fn relative_name(fqdn: &str, zone: &str) -> String {
    let name = fqdn.trim().trim_end_matches('.').to_ascii_lowercase();
    let zone = zone.trim().trim_end_matches('.').to_ascii_lowercase();
    if name == zone {
        "@".to_string()
    } else {
        name.strip_suffix(&format!(".{zone}")).map_or(name.clone(), str::to_string)
    }
}

/// The whole name of a relative one (`@` is the zone).
#[must_use]
pub fn whole_name(relative: &str, zone: &str) -> String {
    let relative = relative.trim().trim_end_matches('.').to_ascii_lowercase();
    let zone = zone.trim().trim_end_matches('.').to_ascii_lowercase();
    if relative.is_empty() || relative == "@" || relative == zone {
        zone
    } else if relative.ends_with(&format!(".{zone}")) {
        relative
    } else {
        format!("{relative}.{zone}")
    }
}

/// A TXT value as the zone-file form wants it: in quotes, cut into strings of 255 bytes.
#[must_use]
pub fn txt_quoted(text: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut piece = String::new();
    for ch in text.chars() {
        if piece.len() + ch.len_utf8() > 255 {
            out.push(std::mem::take(&mut piece));
        }
        piece.push(ch);
    }
    out.push(piece);
    out.iter().map(|p| format!("\"{}\"", p.replace('\\', "\\\\").replace('"', "\\\""))).collect::<Vec<_>>().join(" ")
}

/// The parts of a wanted record that every provider's form asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parts {
    /// `A`, `MX`, ...
    pub kind: &'static str,
    /// The name relative to the zone; `@` for the zone itself.
    pub name: String,
    /// The value in the plain form: an address, a host name without a final dot, the text of a TXT record.
    pub content: String,
    /// The priority of an MX or SRV record.
    pub priority: Option<u16>,
    /// `(weight, port, target)` of a service record.
    pub service: Option<(u16, u16, String)>,
    pub ttl: u32,
}

/// The parts of `record` for the zone `zone`, with the TTL raised to `min_ttl`.
#[must_use]
pub fn parts_of(record: &Expected, zone: &str, min_ttl: u32) -> Parts {
    let ttl = record.ttl.max(min_ttl);
    let name = relative_name(&record.fqdn, zone);
    let host = |text: &str| text.trim().trim_end_matches('.').to_ascii_lowercase();
    match record.kind {
        Kind::Mx => {
            let mut words = record.value.split_whitespace();
            let priority = words.next().and_then(|p| p.parse::<u16>().ok()).unwrap_or(10);
            Parts { kind: "MX", name, content: host(words.next().unwrap_or_default()), priority: Some(priority), service: None, ttl }
        }
        Kind::Srv => {
            let words: Vec<&str> = record.value.split_whitespace().collect();
            if let [priority, weight, port, target] = words.as_slice() {
                let (weight, port) = (weight.parse::<u16>().unwrap_or(0), port.parse::<u16>().unwrap_or(0));
                Parts { kind: "SRV", name, content: format!("{weight} {port} {}", host(target)), priority: priority.parse().ok(), service: Some((weight, port, host(target))), ttl }
            } else {
                Parts { kind: "SRV", name, content: record.value.clone(), priority: None, service: None, ttl }
            }
        }
        Kind::Cname | Kind::Ns | Kind::Ptr => Parts { kind: record.kind.label(), name, content: host(&record.value), priority: None, service: None, ttl },
        Kind::A | Kind::Aaaa | Kind::Txt => Parts { kind: record.kind.label(), name, content: record.value.clone(), priority: None, service: None, ttl },
    }
}

/// A name that goes into a path: letters, digits, dot, hyphen, underscore and `@`, and nothing else.
///
/// # Errors
///
/// `azworkspace-prov-name-refused` for anything else (a slash, a space, a percent sign) and for an empty name.
pub fn safe_segment(text: &str) -> Outcome<&str> {
    if !text.is_empty() && text.len() <= 255 && text.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'@')) {
        Ok(text)
    } else {
        Err(Words::new("azworkspace-prov-name-refused"))
    }
}

/// A number that a provider may write as a number or as a text (`"600"`).
#[must_use]
pub fn number_of(value: &Value) -> Option<u64> {
    match value {
        Value::Number(n) => n.as_u64(),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

/// The value of a record in the zone-file spelling that Gandi, Hetzner and Hostinger take: a TXT
/// value in quotes (cut into strings of 255 bytes), a host name with the final dot, an MX value
/// `priority host.`, a service value `priority weight port target.`.
#[must_use]
pub fn zone_value(parts: &Parts) -> String {
    match parts.kind {
        "MX" => format!("{} {}", parts.priority.unwrap_or(10), with_dot(&parts.content)),
        "CNAME" | "NS" | "PTR" => with_dot(&parts.content),
        "SRV" => match (&parts.service, parts.priority) {
            (Some((weight, port, target)), Some(priority)) => format!("{priority} {weight} {port} {}", with_dot(target)),
            _ => parts.content.clone(),
        },
        "TXT" => txt_quoted(&parts.content),
        _ => parts.content.clone(),
    }
}

/// The plain form of a value in the zone-file spelling: `(content, priority)`. A TXT value loses
/// its quotes (several strings are joined), a host name loses its final dot.
#[must_use]
pub fn zone_plain(kind: &str, value: &str) -> (String, Option<u16>) {
    let host = |text: &str| text.trim().trim_end_matches('.').to_ascii_lowercase();
    match kind.to_ascii_uppercase().as_str() {
        "MX" => {
            let mut words = value.split_whitespace();
            let priority = words.next().and_then(|p| p.parse().ok());
            (host(words.next().unwrap_or_default()), priority)
        }
        "SRV" => {
            let words: Vec<&str> = value.split_whitespace().collect();
            match words.as_slice() {
                [priority, weight, port, target] => (format!("{weight} {port} {}", host(target)), priority.parse().ok()),
                _ => (value.to_string(), None),
            }
        }
        "CNAME" | "NS" | "PTR" => (host(value), None),
        "TXT" => (crate::cloudflare::txt_text(value), None),
        _ => (value.trim().to_string(), None),
    }
}

/// `host` as a zone file wants a host name: with the final dot.
#[must_use]
pub fn with_dot(host: &str) -> String {
    format!("{}.", host.trim().trim_end_matches('.'))
}

impl ProviderId {
    /// The one sentence that says what to look at when the key is refused.
    #[must_use]
    pub fn hint(self) -> Words {
        Words::new(match self {
            ProviderId::Porkbun => "azworkspace-prov-hint-porkbun",
            ProviderId::Gandi => "azworkspace-prov-hint-gandi",
            ProviderId::Hetzner => "azworkspace-prov-hint-hetzner",
            ProviderId::GoDaddy => "azworkspace-prov-hint-godaddy",
            ProviderId::Epik => "azworkspace-prov-hint-epik",
            ProviderId::Hostinger => "azworkspace-prov-hint-hostinger",
            ProviderId::Ovh => "azworkspace-prov-hint-ovh",
            ProviderId::Ionos => "azworkspace-prov-hint-ionos",
        })
        .arg("provider", self.name())
    }
}

/// Where the calls go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Site {
    /// The real service, https only.
    Production,
    /// A simulator: the base may be plain http on the loopback. Only for tests and the local stack.
    Local(String),
}

/// How one answer is read for one provider.
pub struct Rules {
    /// The words of a provider's own error, from its JSON.
    pub message: fn(&Value) -> String,
    /// Whether the JSON of an error says "the key is not good" (some providers say it with a 400).
    pub denied: fn(&Value) -> bool,
}

/// The first of the common places an error text is in.
#[must_use]
pub fn common_message(value: &Value) -> String {
    for key in ["message", "error", "detail", "cause", "description"] {
        match value.get(key) {
            Some(Value::String(text)) if !text.is_empty() => return text.clone(),
            Some(Value::Object(object)) => {
                if let Some(Value::String(text)) = object.get("message") {
                    return text.clone();
                }
            }
            _ => {}
        }
    }
    String::new()
}

/// One call to a provider, with the key in its headers.
pub struct Link<'a> {
    transport: &'a dyn Transport,
    pace: &'a dyn Pace,
    provider: ProviderId,
    base: String,
    plain_loopback: bool,
    limits: Limits,
    secrets: Vec<String>,
}

impl<'a> Link<'a> {
    /// A link to `provider` at `site`. `secrets` are blanked in every text that comes from outside.
    #[must_use]
    pub fn new(provider: ProviderId, site: &Site, transport: &'a dyn Transport, pace: &'a dyn Pace, limits: Limits, secrets: &[&Secret]) -> Link<'a> {
        let (base, plain_loopback) = match site {
            Site::Production => (provider.api_base().to_string(), false),
            Site::Local(base) => (base.trim_end_matches('/').to_string(), true),
        };
        Link { transport, pace, provider, base, plain_loopback, limits, secrets: secrets.iter().map(|s| s.expose().to_string()).collect() }
    }

    /// Which provider this link is to.
    #[must_use]
    pub fn provider(&self) -> ProviderId {
        self.provider
    }

    /// The caps this link reads with.
    #[must_use]
    pub fn limits(&self) -> &Limits {
        &self.limits
    }

    /// The pace this link waits with.
    #[must_use]
    pub fn pace(&self) -> &dyn Pace {
        self.pace
    }

    fn allows(&self, url: &str) -> bool {
        if url.starts_with("https://") {
            return true;
        }
        let Some(rest) = url.strip_prefix("http://") else { return false };
        let host = rest.split(['/', ':']).next().unwrap_or_default();
        self.plain_loopback && matches!(host, "127.0.0.1" | "localhost" | "[::1]")
    }

    /// `text` with every secret blanked and the shape of a secret blanked.
    #[must_use]
    pub fn redact(&self, text: &str) -> String {
        let secrets: Vec<&str> = self.secrets.iter().map(String::as_str).collect();
        redact_hex_runs(&crate::words::redact(text, &secrets))
    }

    /// The whole address of a call: the base of the provider, the path and the query. A provider that
    /// signs the address (OVHcloud) signs exactly this text.
    #[must_use]
    pub fn url(&self, path: &str, query: &[(&str, String)]) -> String {
        let mut url = format!("{}{path}", self.base);
        if !query.is_empty() {
            let pairs: Vec<String> = query.iter().map(|(k, v)| format!("{k}={}", crate::domain_connect::percent_encode(v))).collect();
            url.push('?');
            url.push_str(&pairs.join("&"));
        }
        url
    }

    /// The link to the API of an OVHcloud region (`eu`, `ca` or `us`; the address is one of three
    /// that are known, never one the user typed). A link to a simulator is left as it is.
    #[must_use]
    pub fn in_region(mut self, region: &str) -> Link<'a> {
        if !self.plain_loopback {
            self.base = match region.trim().to_ascii_lowercase().as_str() {
                "ca" => "https://ca.api.ovh.com/1.0",
                "us" => "https://api.us.ovhcloud.com/1.0",
                _ => "https://eu.api.ovh.com/1.0",
            }
            .to_string();
        }
        self
    }

    fn once(&self, method: Method, path: &str, query: &[(&str, String)], headers: &[(&str, String)], body: Option<&Value>) -> Outcome<HttpReply> {
        let url = self.url(path, query);
        if !self.allows(&url) {
            return Err(Words::new("azworkspace-prov-url-refused").arg("provider", self.provider.name()));
        }
        let mut all: Vec<(String, String)> = vec![("Accept".to_string(), "application/json".to_string())];
        all.extend(headers.iter().map(|(k, v)| ((*k).to_string(), v.clone())));
        let call = HttpCall {
            method,
            url,
            headers: all,
            body: body.map(|b| b.to_string().into_bytes()).unwrap_or_default(),
            content_type: if body.is_some() { "application/json".to_string() } else { String::new() },
            limits: CallLimits { timeout: RequestTimeout::Overall(Duration::from_secs(30)), answer: ExpectedBody::Json { max: self.limits.web_answer_bytes as u64 } },
        };
        self.transport.send(&call).map_err(|_| Words::new("azworkspace-prov-unreachable").arg("provider", self.provider.name()))
    }

    /// One call. A rate limit that asks for at most [`MAX_RATE_WAIT_SECS`] seconds is waited for, and
    /// the call is made once more (a call that was limited was not done). The reply comes back
    /// as it is: read it with [`Link::expect`].
    ///
    /// # Errors
    ///
    /// The address is refused, or nothing came back.
    pub fn send(&self, method: Method, path: &str, query: &[(&str, String)], headers: &[(&str, String)], body: Option<&Value>) -> Outcome<HttpReply> {
        let reply = self.once(method, path, query, headers, body)?;
        if reply.status == 429 {
            let wait = retry_after(&reply);
            if wait <= MAX_RATE_WAIT_SECS {
                self.pace.sleep(wait);
                return self.once(method, path, query, headers, body);
            }
        }
        Ok(reply)
    }

    /// One call, made once: a `429` is not waited for and the call is not repeated. For a call that
    /// spends money, which is never sent twice by the app.
    ///
    /// # Errors
    ///
    /// The address is refused, or nothing came back.
    pub fn send_once(&self, method: Method, path: &str, query: &[(&str, String)], headers: &[(&str, String)], body: Option<&Value>) -> Outcome<HttpReply> {
        self.once(method, path, query, headers, body)
    }

    /// Reads a reply: the JSON of a good one (`Null` when it has no body), the words of a bad one.
    ///
    /// # Errors
    ///
    /// A key that is refused, a rate limit, an error of the provider, or an answer that is not JSON.
    pub fn expect(&self, reply: &HttpReply, rules: &Rules) -> Outcome<Value> {
        let name = self.provider.name();
        if reply.status == 429 {
            return Err(Words::new("azworkspace-prov-rate-limited").arg("provider", name).arg("seconds", retry_after(reply)));
        }
        let value: Value = if reply.body.iter().all(u8::is_ascii_whitespace) { Value::Null } else { serde_json::from_slice(&reply.body).unwrap_or(Value::Null) };
        if matches!(reply.status, 401 | 403) || (!(200..300).contains(&reply.status) && (rules.denied)(&value)) {
            return Err(Words::new("azworkspace-prov-key-denied").arg("provider", name));
        }
        if (200..300).contains(&reply.status) {
            return Ok(value);
        }
        let message = self.redact(&(rules.message)(&value));
        let (message, _) = cap_text(&message, 160, "azworkspace-limit-name");
        Err(Words::new("azworkspace-prov-error").arg("provider", name).arg("status", reply.status).arg("message", message))
    }
}

/// The seconds a `Retry-After` header asks for (30 when it says nothing readable, at most an hour).
#[must_use]
pub fn retry_after(reply: &HttpReply) -> u64 {
    reply.header("retry-after").and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(MAX_RATE_WAIT_SECS).min(3600)
}

/// The key a user pasted for one provider. It holds which one, and [`connect`] asks that one: nobody can name another company beside it.
///
/// ```compile_fail,E0061
/// use azworkspace_core::{limits::Limits, providers::{connect, ProviderId, SavedKey, Site}, timing::SystemPace};
/// fn asks(key: &SavedKey, http: &dyn azul_storage::transport::Transport) {
///     let _ = connect(ProviderId::Gandi, key, &Site::Production, http, &SystemPace, Limits::default());
/// }
/// ```
///
/// The same without it does:
///
/// ```
/// use azworkspace_core::{limits::Limits, providers::{connect, ProviderId, SavedKey, Site}, timing::SystemPace};
/// fn asks(key: &SavedKey, http: &dyn azul_storage::transport::Transport) {
///     let _ = connect(key, &Site::Production, http, &SystemPace, Limits::default());
/// }
/// ```
///
/// Its values are not printed, and there is no silent copy of it.
#[derive(Debug, PartialEq, Eq)]
pub struct SavedKey {
    provider: ProviderId,
    /// The value of every field the provider asks for.
    fields: Vec<(&'static str, SecretText)>,
}

/// [`SavedKey`] in the key store.
#[derive(Serialize)]
struct KeyOut<'a> {
    header: Header,
    provider: &'static str,
    fields: Vec<(&'static str, &'a str)>,
}

#[derive(Deserialize)]
struct KeyIn {
    header: Header,
    provider: String,
    fields: Vec<(String, SecretIn)>,
}

/// A text of the key store on its way into its secret: it is wiped also when the rest cannot be read.
struct SecretIn(SecretText);

impl<'de> Deserialize<'de> for SecretIn {
    fn deserialize<D: serde::Deserializer<'de>>(from: D) -> Result<SecretIn, D::Error> {
        String::deserialize(from).map(|text| SecretIn(SecretText::new(text)))
    }
}

/// The layout of [`SavedKey`].
pub const SAVED_KEY_VERSION: u8 = 1;

impl SavedKey {
    /// The key of `provider` from the pasted `fields`. Every field the provider asks for must be there
    /// and not empty (the region of OVHcloud has a default), and no field may be longer than
    /// [`MAX_KEY_CHARS`] or hold a control character. Spaces around a value are not part of it.
    ///
    /// # Errors
    ///
    /// `azworkspace-prov-key-missing` with the field, or `azworkspace-prov-key-invalid`.
    pub fn new(provider: ProviderId, fields: &[(&str, &str)]) -> Outcome<SavedKey> {
        let mut out = Vec::new();
        for field in provider.key_fields() {
            let given = fields.iter().find(|(name, _)| *name == field.name).map_or("", |(_, value)| value.trim());
            let value = if given.is_empty() && field.name == "region" { "eu" } else { given };
            if value.is_empty() {
                return Err(Words::new("azworkspace-prov-key-missing").arg("field", field.name));
            }
            // the region names one of three addresses that the app knows
            if field.name == "region" && !matches!(value.to_ascii_lowercase().as_str(), "eu" | "ca" | "us") {
                return Err(Words::new("azworkspace-prov-key-invalid").arg("field", field.name));
            }
            if value.chars().count() > MAX_KEY_CHARS || value.chars().any(char::is_control) {
                return Err(Words::new("azworkspace-prov-key-invalid").arg("field", field.name));
            }
            out.push((field.name, SecretText::new(if field.name == "region" { value.to_ascii_lowercase() } else { value.to_string() })));
        }
        Ok(SavedKey { provider, fields: out })
    }

    /// The company it is for.
    #[must_use]
    pub fn provider(&self) -> ProviderId {
        self.provider
    }

    /// Whether the field `name` holds `text`.
    #[must_use]
    pub fn holds(&self, name: &str, text: &str) -> bool {
        self.fields.iter().any(|(field, value)| *field == name && value.with(|value| value == text))
    }

    /// The region of OVHcloud: no secret, and one of the three that [`SavedKey::new`] takes.
    #[must_use]
    pub fn region(&self) -> &'static str {
        ["ca", "us"].into_iter().find(|region| self.holds("region", region)).unwrap_or("eu")
    }

    /// The value of a field as a secret.
    ///
    /// # Errors
    ///
    /// `azworkspace-prov-key-missing` when the saved key has no such field.
    pub fn secret(&self, name: &str) -> Outcome<Secret> {
        let value = self.fields.iter().find(|(field, _)| *field == name).map(|(_, value)| value.with(Secret::new));
        value.ok_or_else(|| Words::new("azworkspace-prov-key-missing").arg("field", name))
    }

    /// Every value of it that must stand in no text: all but the region.
    #[must_use]
    pub fn secrets(&self) -> Vec<Secret> {
        self.fields.iter().filter(|(name, _)| *name != "region").map(|(_, value)| value.with(Secret::new)).collect()
    }

    /// What the key store keeps. The store protects it; the record only carries the version.
    ///
    /// # Errors
    ///
    /// `azworkspace-prov-keyring`.
    pub fn to_record(&self) -> Outcome<SecretText> {
        fn lend<'a>(rest: &'a [(&'static str, SecretText)], lent: &[(&'static str, &str)], provider: ProviderId) -> serde_json::Result<String> {
            match rest.split_first() {
                None => serde_json::to_string(&KeyOut { header: Header::plain(RecordKind::Token, SAVED_KEY_VERSION), provider: provider.slug(), fields: lent.to_vec() }),
                Some(((name, value), rest)) => value.with(|value| lend(rest, &[lent, &[(*name, value)]].concat(), provider)),
            }
        }
        lend(&self.fields, &[], self.provider).map(SecretText::new).map_err(|_| Words::new("azworkspace-prov-keyring"))
    }

    /// Reads [`SavedKey::to_record`] of a key for `provider`.
    ///
    /// # Errors
    ///
    /// `azworkspace-prov-key-unreadable` for a text that is no key of this version, or one for another provider.
    pub fn of_record(provider: ProviderId, text: &str) -> Outcome<SavedKey> {
        let unreadable = || Words::new("azworkspace-prov-key-unreadable").arg("provider", provider.name());
        let read: KeyIn = serde_json::from_str(text).map_err(|_| unreadable())?;
        read.header.accepted(RecordKind::Token, SAVED_KEY_VERSION, &[SUITE_PLAIN]).map_err(|_| unreadable())?;
        if read.provider != provider.slug() {
            return Err(unreadable());
        }
        let known = |name: &str| provider.key_fields().iter().map(|field| field.name).find(|field| *field == name);
        let fields = read.fields.into_iter().filter_map(|(name, value)| known(&name).map(|name| (name, value.0))).collect();
        Ok(SavedKey { provider, fields })
    }

    /// Keeps the key in the key store.
    ///
    /// # Errors
    ///
    /// `azworkspace-prov-keyring` when the store does not take it.
    pub fn save(&self, keyring: &dyn KeyringStore) -> Outcome<()> {
        self.to_record()?.with(|text| keyring.set(&self.provider.entry_name(), text)).map_err(|_| Words::new("azworkspace-prov-keyring"))
    }

    /// The key kept for `provider`, or `None`.
    ///
    /// # Errors
    ///
    /// `azworkspace-prov-keyring` when the store cannot be read, `azworkspace-prov-key-unreadable`
    /// when what it holds is not a key of this version.
    pub fn load(provider: ProviderId, keyring: &dyn KeyringStore) -> Outcome<Option<SavedKey>> {
        let Some(text) = keyring.get(&provider.entry_name()).map_err(|_| Words::new("azworkspace-prov-keyring"))?.map(SecretText::new) else { return Ok(None) };
        text.with(|text| SavedKey::of_record(provider, text)).map(Some)
    }

    /// Takes the key out of the key store.
    ///
    /// # Errors
    ///
    /// `azworkspace-prov-keyring` when the store does not remove it.
    pub fn forget(provider: ProviderId, keyring: &dyn KeyringStore) -> Outcome<()> {
        keyring.delete(&provider.entry_name()).map_err(|_| Words::new("azworkspace-prov-keyring"))
    }
}

/// The app writes into a provider's zone with the key the user pasted.
pub struct ProviderWriter<'a> {
    pub api: &'a dyn ProviderApi,
    /// Replace records of the user that are in the way of ours (the user said so).
    pub replace_conflicts: bool,
}

impl ProviderWriter<'_> {
    /// What would be written, and nothing is: the records that are right, the ones to create and
    /// the ones in the way.
    ///
    /// # Errors
    ///
    /// The key or the domain is refused, or the provider cannot be reached.
    pub fn plan(&self, wanted: &Wanted) -> Outcome<(Vec<ProviderRecord>, Vec<Change>)> {
        self.api.check(&wanted.zone)?;
        let existing = self.api.records(&wanted.zone)?;
        let cf: Vec<CfRecord> = existing.iter().map(ProviderRecord::to_cf).collect();
        let plan = plan_records_checking_aliases(&wanted.records, &cf);
        Ok((existing, plan))
    }
}

impl DnsWriter for ProviderWriter<'_> {
    fn kind(&self) -> WriterKind {
        WriterKind::Provider
    }

    fn write(&self, wanted: &Wanted) -> Outcome<WriteReport> {
        let (existing, plan) = self.plan(wanted)?;
        let mut written = Written::default();
        let mut removals: Vec<&ProviderRecord> = Vec::new();
        let mut creates: Vec<&Expected> = Vec::new();
        for change in &plan {
            match change {
                Change::Keep(label) => written.kept.push(label.clone()),
                Change::Create(record) => {
                    creates.push(record);
                    written.created.push(label_of(record));
                }
                Change::Replace(record, ids) | Change::Conflict(record, ids) if self.replace_conflicts || matches!(change, Change::Replace(..)) => {
                    removals.extend(existing.iter().filter(|e| ids.contains(&e.id)));
                    creates.push(record);
                    written.replaced.push(label_of(record));
                    written.created.push(label_of(record));
                }
                Change::Replace(record, _) | Change::Conflict(record, _) => written.conflicts.push(label_of(record)),
            }
        }
        swap(self.api, &wanted.zone, removals, creates)?;
        Ok(WriteReport { kind: WriterKind::Provider, written, handoff: Handoff::Nothing, notes: self.api.notes() })
    }
}

/// Deletes `removals` and creates `creates` at the provider. The caller has read the records and picked them; nothing is planned here.
/// A provider has no batch: when a change fails, the ones before it stay, and the words say how many.
///
/// # Errors
///
/// More changes than [`MAX_PROVIDER_CHANGES`] (nothing is written), or the provider refused one.
pub(crate) fn swap<'r>(api: &dyn ProviderApi, zone: &str, mut removals: Vec<&ProviderRecord>, creates: impl IntoIterator<Item = &'r Expected>) -> Outcome<()> {
    let creates: Vec<&Expected> = creates.into_iter().collect();
    let total = removals.len() + creates.len();
    if total > MAX_PROVIDER_CHANGES {
        return Err(Words::new("azworkspace-prov-too-many").arg("provider", api.id().name()).arg("count", total).arg("max", MAX_PROVIDER_CHANGES));
    }
    let mut done = 0usize;
    let partial = |error: Words, done: usize| {
        if done == 0 {
            error
        } else {
            Words::new("azworkspace-prov-partial").arg("provider", api.id().name()).arg("done", done).arg("total", total).arg("why", error.to_string())
        }
    };
    // the records that are in the way go first, one by one: a provider has no batch
    removals.sort_by(|a, b| a.id.cmp(&b.id));
    removals.dedup_by(|a, b| a.id == b.id);
    let mut failure: Option<Words> = None;
    'work: {
        for record in removals {
            if let Err(error) = api.remove(zone, record) {
                failure = Some(error);
                break 'work;
            }
            done += 1;
        }
        for record in creates {
            if let Err(error) = api.add(zone, record) {
                failure = Some(error);
                break 'work;
            }
            done += 1;
        }
    }
    // what was changed is put into force even when a later change failed
    if done > 0 {
        if let Err(error) = api.finish(zone) {
            failure.get_or_insert(error);
        }
    }
    if let Some(error) = failure {
        return Err(partial(error, done));
    }
    Ok(())
}

/// The client of the company that `key` is for, calling `site`. Every value of the key (except the region
/// of OVHcloud) is blanked in every text that comes from outside.
///
/// # Errors
///
/// The saved key lacks a field the provider needs.
pub fn connect<'a>(key: &SavedKey, site: &Site, transport: &'a dyn Transport, pace: &'a dyn Pace, limits: Limits) -> Outcome<Box<dyn ProviderApi + 'a>> {
    let id = key.provider;
    let secrets = key.secrets();
    let refs: Vec<&Secret> = secrets.iter().collect();
    let link = Link::new(id, site, transport, pace, limits, &refs);
    Ok(match id {
        ProviderId::Porkbun => Box::new(crate::provider_porkbun::Porkbun::new(link, key)?),
        ProviderId::Gandi => Box::new(crate::provider_gandi::Gandi::new(link, key)?),
        ProviderId::Hetzner => Box::new(crate::provider_hetzner::Hetzner::new(link, key)?),
        ProviderId::GoDaddy => Box::new(crate::provider_godaddy::GoDaddy::new(link, key)?),
        ProviderId::Epik => Box::new(crate::provider_epik::Epik::new(link, key)?),
        ProviderId::Hostinger => Box::new(crate::provider_hostinger::Hostinger::new(link, key)?),
        ProviderId::Ionos => Box::new(crate::provider_ionos::Ionos::new(link, key)?),
        ProviderId::Ovh => Box::new(crate::provider_ovh::Ovh::new(link, key)?),
    })
}

#[cfg(test)]
#[path = "providers_test.rs"]
mod providers_test;
