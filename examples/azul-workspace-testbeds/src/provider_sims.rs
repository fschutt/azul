//! The DNS APIs of Porkbun, Gandi, Hetzner, GoDaddy, Epik, Hostinger and IONOS on the virtual network (WS-27). One
//! simulator per provider, one store of records, each in the provider's own dialect: the paths,
//! the names of the fields, the way a value is spelled (a TXT value in quotes at Gandi and
//! Hetzner, a host name with the final dot, `priority` apart at Porkbun and GoDaddy), the smallest
//! TTL, the pages, the errors. A record is held as the provider spells it, so a client that
//! forgets a quote or a dot is refused the way the real service would refuse it.
//!
//! Written from the same public documents as the clients in `azul-workspace-core` (the
//! `provider_*` modules cite them). Where the real service may differ:
//!
//! - Porkbun: the real answer to a bad key is a `403` with `INVALID_API_KEYS_001`; a domain with
//!   "API access" off answers `INVALID_DOMAIN`, as a domain that is not in the account does. The
//!   simulator makes no difference between the two.
//! - Gandi: the real service also checks the shape of an address and cuts or refuses long texts;
//!   the simulator checks the quotes, the dots and the length of each text string (255 bytes).
//! - Hetzner: the real service has more fields on a set (labels, protection); the simulator has
//!   the ones the client reads. A change is an action that finishes after a number of polls
//!   (`slow_actions`), and the change is made when the action finishes, so a client that does not
//!   wait does not see it. The zone starts with its `NS` and `SOA` sets, as a real one does.
//! - GoDaddy: the zone starts with the two `NS` records of GoDaddy, which cannot be changed. The
//!   real service answers some keys with `403` and a text that names the right the key lacks.
//!
//! - Hostinger: a TXT, MX and service value is taken in the zone-file spelling, as the client
//!   writes it; the OpenAPI text names no spelling (see the client). `validate` refuses what the
//!   change would refuse. Appending to a set sets the TTL of the whole set, as the text says.
//! - IONOS: the text of the service is behind a login; the simulator follows the open clients
//!   (`libdns/ionos`, `acme.sh`, the Go SDK). A TXT value comes back in quotes whether it was sent
//!   with them or not, as `acme.sh` shows. A zone id that is not the account's answers `401`.
//! - Epik: the v2 OpenAPI text (`usersapiv2.epik.com/v2/openapi.json`). MX and CNAME values gain a
//!   trailing dot, a registry error comes inside a `200`, a failed delete answers the bare text
//!   `Error API`. The deprecated `SIGNATURE` parameter is not accepted. The text names no
//!   smallest TTL and no rate limit; the simulator has none of the first and answers `429` when told.
//!
//! - OVHcloud: a call is signed with the application secret, the consumer key, the method, the
//!   address, the body and the server's time (`/auth/time`, which answers the clock of the
//!   simulator, far from the clock of the test: a client that signs with its own clock is refused).
//!   A change is listed at once but is served only after `POST .../refresh`. The simulator keeps
//!   the zone in the zone-file spelling and refuses a host without its final dot.
//!
//! Knobs: a key that is refused, a rate limit, a failure after a number of writes, a warning that
//! the domain's name servers are not the provider's, slow or failing actions, and errors that
//! repeat the key (to see that the client blanks it). Every call is kept, so a test can see that
//! no key was ever in an address or a body.

use std::sync::{Arc, Mutex, PoisonError};

use azul_crypto::compat::ovh_request_signature;
use azul_storage::transport::{HttpCall, HttpReply, Method};
use azworkspace_core::providers::{number_of, whole_name, ProviderId, Site as ProviderSite, ALL_PROVIDERS};
use serde_json::{json, Value};

use crate::net::{json_reply, query_value, Site, VirtualNet};

/// A name that Epik offers, with what its check says about it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EpikOffer {
    pub domain: String,
    pub available: bool,
    /// Why it is not available (`in use`).
    pub reason: String,
    pub premium: bool,
    pub price_cents: i64,
    pub renewal_cents: i64,
}

/// One record as the provider holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub id: String,
    pub zone: String,
    /// Relative to the zone, `@` for the zone itself.
    pub name: String,
    pub kind: String,
    /// In the provider's own spelling.
    pub value: String,
    pub ttl: u32,
    /// Apart from the value at Porkbun and GoDaddy; inside the value at Gandi and Hetzner.
    pub priority: Option<u16>,
}

/// One call that arrived, as the provider saw it (the headers are not kept: they hold the key).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub method: Method,
    pub path: String,
    pub query: String,
    pub body: String,
}

#[derive(Clone, Debug)]
enum Op {
    Add { name: String, kind: String, values: Vec<String>, ttl: u32 },
    Remove { name: String, kind: String, values: Vec<String> },
}

struct Action {
    id: u64,
    zone: String,
    command: &'static str,
    polls_left: u32,
    op: Op,
    error: Option<String>,
    done: bool,
}

#[derive(Default)]
struct State {
    zones: Vec<String>,
    rows: Vec<Row>,
    next_id: u64,
    denied: bool,
    limit_next: u32,
    retry_after: u64,
    fail_after: Option<usize>,
    writes: usize,
    delegated_elsewhere: bool,
    action_polls: u32,
    action_error: Option<String>,
    leaky: bool,
    registry_error: Option<String>,
    /// Epik's registrar: the names it offers, the balance of the account (in cents), what it charged,
    /// the registrations in the queue (name, polls left) and the names that were asked to be created.
    offers: Vec<EpikOffer>,
    balance_cents: i64,
    charged: Vec<(String, i64)>,
    registering: Vec<(String, u32)>,
    queue_polls: u32,
    creates: Vec<String>,
    create_limited: Option<u64>,
    /// Why the last change was refused (an alias beside another record); the call answers with it.
    refused: Option<String>,
    /// OVHcloud: changes that are not served until the zone is refreshed, and how often it was.
    dirty: bool,
    refreshes: u32,
    actions: Vec<Action>,
    requests: Vec<Request>,
}

impl State {
    fn has_zone(&self, zone: &str) -> bool {
        self.zones.iter().any(|z| z == zone)
    }

    fn take_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    /// A record that may not be made: an alias (CNAME) shares its name with no other record. Every
    /// provider refuses it; the texts differ and the simulators say the same thing.
    fn alias_problem(&self, zone: &str, name: &str, kind: &str) -> Option<String> {
        let here = self.rows.iter().filter(|r| r.zone == zone && r.name == name);
        // the apex always holds the name server records, and an alias there is the user's website: the
        // lines of the apex are made beside it (see the planner)
        let blocked = if kind == "CNAME" { here.clone().any(|r| r.kind != "CNAME") || name == "@" } else { name != "@" && here.clone().any(|r| r.kind == "CNAME") };
        blocked.then(|| format!("a CNAME cannot share the name {name} with another record"))
    }

    /// Adds a record the way a call does: an alias beside another record is refused, and the call
    /// that made it answers with the refusal (see `refused`).
    fn push(&mut self, zone: &str, name: &str, kind: &str, value: &str, ttl: u32, priority: Option<u16>) -> String {
        if let Some(why) = self.alias_problem(zone, name, kind) {
            self.refused.get_or_insert(why);
            return String::new();
        }
        self.push_raw(zone, name, kind, value, ttl, priority)
    }

    /// Adds a record with no check: what a zone starts with, and what a test says the user made.
    fn push_raw(&mut self, zone: &str, name: &str, kind: &str, value: &str, ttl: u32, priority: Option<u16>) -> String {
        let id = self.take_id().to_string();
        self.rows.push(Row { id: id.clone(), zone: zone.to_string(), name: name.to_string(), kind: kind.to_string(), value: value.to_string(), ttl, priority });
        id
    }
}

/// A set of values with one name, one type and one TTL: what Gandi and Hetzner call a record set.
struct Set {
    name: String,
    kind: String,
    ttl: u32,
    values: Vec<String>,
}

fn sets_of(s: &State, zone: &str) -> Vec<Set> {
    let mut out: Vec<Set> = Vec::new();
    for row in s.rows.iter().filter(|r| r.zone == zone) {
        match out.iter_mut().find(|set| set.name == row.name && set.kind == row.kind) {
            Some(set) => set.values.push(row.value.clone()),
            None => out.push(Set { name: row.name.clone(), kind: row.kind.clone(), ttl: row.ttl, values: vec![row.value.clone()] }),
        }
    }
    out.sort_by(|a, b| (a.name.as_str(), a.kind.as_str()).cmp(&(b.name.as_str(), b.kind.as_str())));
    out
}

/// What is wrong with a value in the zone-file spelling of Gandi and Hetzner, or `None`.
fn spelling_problem(kind: &str, value: &str) -> Option<String> {
    let dotted = |host: &str| host.ends_with('.');
    let words: Vec<&str> = value.split_whitespace().collect();
    match kind {
        "TXT" => {
            if value.len() < 2 || !value.starts_with('"') || !value.ends_with('"') {
                Some("a TXT value must be in quotes".to_string())
            } else if value.split("\" \"").any(|piece| piece.trim_matches('"').len() > 255) {
                Some("a TXT string is at most 255 bytes: cut the text into several strings".to_string())
            } else {
                None
            }
        }
        "CNAME" | "NS" | "PTR" => (!dotted(value)).then(|| "a host name ends with a dot".to_string()),
        "MX" => match words.as_slice() {
            [priority, host] if priority.parse::<u16>().is_ok() && dotted(host) => None,
            _ => Some("an MX value is `priority host.`".to_string()),
        },
        "SRV" => match words.as_slice() {
            [priority, weight, port, host] if [priority, weight, port].iter().all(|n| n.parse::<u16>().is_ok()) && dotted(host) => None,
            _ => Some("an SRV value is `priority weight port host.`".to_string()),
        },
        "A" => value.parse::<std::net::Ipv4Addr>().err().map(|_| "not an IPv4 address".to_string()),
        "AAAA" => value.parse::<std::net::Ipv6Addr>().err().map(|_| "not an IPv6 address".to_string()),
        "SOA" => None,
        other => Some(format!("unknown type {other}")),
    }
}

/// What is wrong with a set of values (the TTL, no value, or a spelling), or `None`.
fn set_problem(min_ttl: u32, kind: &str, ttl: u64, values: &[String]) -> Option<String> {
    if ttl < u64::from(min_ttl) {
        return Some(format!("the TTL must be at least {min_ttl}"));
    }
    if values.is_empty() {
        return Some("a set needs at least one value".to_string());
    }
    values.iter().find_map(|v| spelling_problem(kind, v))
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn strings(value: Option<&Value>) -> Vec<String> {
    value.and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default()
}

fn ttl_of(value: u64) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

fn page_of(query: &str, page_key: &str, per_key: &str, per_default: usize) -> (usize, usize) {
    let per = query_value(query, per_key).and_then(|p| p.parse().ok()).unwrap_or(per_default).clamp(1, 500);
    let page = query_value(query, page_key).and_then(|p| p.parse().ok()).unwrap_or(1usize).max(1);
    (page, per)
}

/// The clock of the simulated OVHcloud server: far from the clock of any test.
const OVH_CLOCK: i64 = 1_700_000_000;

/// One provider's API.
pub struct ProviderSim {
    id: ProviderId,
    host: String,
    prefix: String,
    creds: Vec<(String, String)>,
    state: Mutex<State>,
}

impl ProviderSim {
    /// A provider that takes the key `fields` (`api_key` and `secret_key` at Porkbun, `token` at
    /// the others), holding no domain yet. The path is the one of the real API.
    #[must_use]
    pub fn new(id: ProviderId, fields: &[(&str, &str)]) -> Arc<ProviderSim> {
        let base = id.api_base();
        let after = base.split_once("://").map_or(base, |(_, rest)| rest);
        let prefix = after.find('/').map_or(String::new(), |at| after[at..].to_string());
        let index = ALL_PROVIDERS.iter().position(|p| *p == id).unwrap_or(0);
        let sim = ProviderSim {
            id,
            host: format!("127.0.0.1:{}", 9201 + index),
            prefix,
            creds: fields.iter().map(|(k, v)| ((*k).to_string(), (*v).to_string())).collect(),
            state: Mutex::new(State { next_id: 1000, retry_after: 1, ..State::default() }),
        };
        Arc::new(sim)
    }

    /// The host on the virtual network (`127.0.0.1:9201`).
    #[must_use]
    pub fn host(&self) -> &str {
        &self.host
    }

    /// Where the client is to call: the address of the real API, with the loopback host.
    #[must_use]
    pub fn site(&self) -> ProviderSite {
        ProviderSite::Local(format!("http://{}{}", self.host, self.prefix))
    }

    /// Puts the simulator on `net` under its host.
    pub fn mount(self: &Arc<Self>, net: &VirtualNet) {
        net.add(&self.host, self.clone());
    }

    fn with<T>(&self, f: impl FnOnce(&mut State) -> T) -> T {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        f(&mut guard)
    }

    /// The account holds `zone`, with what the provider puts in a new zone.
    pub fn add_zone(&self, zone: &str) {
        self.with(|s| {
            if s.has_zone(zone) {
                return;
            }
            s.zones.push(zone.to_string());
            match self.id {
                ProviderId::GoDaddy => {
                    s.push_raw(zone, "@", "NS", "ns01.domaincontrol.com", 3600, None);
                    s.push_raw(zone, "@", "NS", "ns02.domaincontrol.com", 3600, None);
                }
                ProviderId::Hetzner => {
                    for host in ["hydrogen.ns.hetzner.com.", "oxygen.ns.hetzner.com.", "helium.ns.hetzner.de."] {
                        s.push_raw(zone, "@", "NS", host, 10_800, None);
                    }
                    s.push_raw(zone, "@", "SOA", "hydrogen.ns.hetzner.com. dns.hetzner.com. 2024010100 86400 10800 3600000 3600", 3600, None);
                }
                _ => {}
            }
        });
    }

    /// A record that the user made, in the provider's own spelling (`value` as the provider shows
    /// it). The id is returned.
    pub fn put_row(&self, zone: &str, name: &str, kind: &str, value: &str, ttl: u32, priority: Option<u16>) -> String {
        self.with(|s| s.push_raw(zone, name, kind, value, ttl, priority))
    }

    /// The records of `zone` as the provider holds them.
    #[must_use]
    pub fn rows(&self, zone: &str) -> Vec<Row> {
        self.with(|s| s.rows.iter().filter(|r| r.zone == zone).cloned().collect())
    }

    /// The calls that arrived, in order.
    #[must_use]
    pub fn requests(&self) -> Vec<Request> {
        self.with(|s| s.requests.clone())
    }

    /// How many writes were made (a create, a replace, a delete, an action).
    #[must_use]
    pub fn writes(&self) -> usize {
        self.with(|s| s.writes)
    }

    /// Whether `secret` is in the address or the body of any call.
    #[must_use]
    pub fn leaked(&self, secret: &str) -> bool {
        self.with(|s| s.requests.iter().any(|r| r.path.contains(secret) || r.query.contains(secret) || r.body.contains(secret)))
    }

    /// The key is refused from now on (`true`) or accepted again (`false`).
    pub fn deny_key(&self, denied: bool) {
        self.with(|s| s.denied = denied);
    }

    /// The next `calls` calls are answered with `429` and `Retry-After: retry_after`.
    pub fn rate_limit_next(&self, calls: u32, retry_after: u64) {
        self.with(|s| {
            s.limit_next = calls;
            s.retry_after = retry_after;
        });
    }

    /// Writes work `ok_writes` more times, then fail with a `500`.
    pub fn fail_writes_after(&self, ok_writes: usize) {
        self.with(|s| s.fail_after = Some(s.writes + ok_writes));
    }

    /// Writes work again after [`ProviderSim::fail_writes_after`].
    pub fn heal(&self) {
        self.with(|s| s.fail_after = None);
    }

    /// Porkbun: the domain's name servers are not Porkbun's, so a new record comes with a warning.
    pub fn delegate_elsewhere(&self) {
        self.with(|s| s.delegated_elsewhere = true);
    }

    /// Hetzner: an action runs for `polls` polls before it is done.
    pub fn slow_actions(&self, polls: u32) {
        self.with(|s| s.action_polls = polls);
    }

    /// Hetzner: every action ends with this error and changes nothing.
    pub fn failing_actions(&self, message: &str) {
        self.with(|s| s.action_error = Some(message.to_string()));
    }

    /// OVHcloud: how often the zone was refreshed.
    #[must_use]
    pub fn refreshes(&self) -> u32 {
        self.with(|s| s.refreshes)
    }

    /// OVHcloud: whether there are changes that the zone does not serve yet.
    #[must_use]
    pub fn has_unserved_changes(&self) -> bool {
        self.with(|s| s.dirty)
    }

    /// Epik's registrar: the name is offered as described.
    pub fn epik_offer(&self, offer: EpikOffer) {
        self.with(|s| {
            s.offers.retain(|o| o.domain != offer.domain);
            s.offers.push(offer);
        });
    }

    /// Epik's registrar: the balance of the account, as Epik writes it (`20.00`).
    pub fn epik_balance(&self, dollars: &str) {
        let (whole, cents) = dollars.split_once('.').unwrap_or((dollars, "0"));
        let cents = format!("{cents:0<2}");
        self.with(|s| s.balance_cents = whole.parse::<i64>().unwrap_or(0) * 100 + cents[..2].parse::<i64>().unwrap_or(0));
    }

    /// Epik's registrar: a registration is queued for `polls` asks of the domain's info before it is done.
    pub fn epik_queue_polls(&self, polls: u32) {
        self.with(|s| s.queue_polls = polls);
    }

    /// Epik's registrar: the next create call answers `429` with this `Retry-After`.
    pub fn epik_limit_next_create(&self, retry_after: u64) {
        self.with(|s| s.create_limited = Some(retry_after));
    }

    /// Epik's registrar: what the simulator took from the balance, name and cents. The one place
    /// where anything "spends".
    #[must_use]
    pub fn epik_ledger(&self) -> Vec<(String, i64)> {
        self.with(|s| s.charged.clone())
    }

    /// Epik's registrar: the balance in cents.
    #[must_use]
    pub fn epik_balance_cents(&self) -> i64 {
        self.with(|s| s.balance_cents)
    }

    /// Epik's registrar: the names that create calls were made for, in order (also those that were refused).
    #[must_use]
    pub fn epik_create_calls(&self) -> Vec<String> {
        self.with(|s| s.creates.clone())
    }

    /// Whether the account holds the domain.
    #[must_use]
    pub fn owns(&self, domain: &str) -> bool {
        self.with(|s| s.has_zone(domain))
    }

    /// Epik: reading the records answers a registry error inside a good answer.
    pub fn registry_error(&self, reason: &str) {
        self.with(|s| s.registry_error = Some(reason.to_string()));
    }

    /// The text of every error repeats the key, as a careless service might.
    pub fn leak_keys_in_errors(&self) {
        self.with(|s| s.leaky = true);
    }

    fn cred(&self, name: &str) -> Option<&str> {
        self.creds.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    fn authorised(&self, call: &HttpCall) -> bool {
        let header = |name: &str| call.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str());
        match self.id {
            ProviderId::Porkbun => header("x-api-key").is_some() && header("x-api-key") == self.cred("api_key") && header("x-secret-api-key") == self.cred("secret_key"),
            ProviderId::Ionos => header("x-api-key").is_some() && header("x-api-key") == self.cred("api_key"),
            ProviderId::Ovh => {
                let (Some(app), Some(consumer), Some(stamp), Some(signature)) = (header("x-ovh-application"), header("x-ovh-consumer"), header("x-ovh-timestamp"), header("x-ovh-signature")) else { return false };
                let Ok(stamp_number) = stamp.parse::<i64>() else { return false };
                let body = String::from_utf8_lossy(&call.body);
                let method = match call.method {
                    Method::Get => "GET",
                    Method::Post => "POST",
                    Method::Put => "PUT",
                    _ => "DELETE",
                };
                let expected = ovh_request_signature(self.cred("app_secret").unwrap_or_default(), self.cred("consumer_key").unwrap_or_default(), method, &call.url, &body, stamp_number);
                Some(app) == self.cred("app_key") && Some(consumer) == self.cred("consumer_key") && (stamp_number - OVH_CLOCK).abs() <= 300 && signature == expected
            }
            ProviderId::Epik => header("authorization").and_then(|v| v.strip_prefix("Bearer ")).is_some_and(|token| Some(token) == self.cred("api_key")),
            _ => header("authorization").and_then(|v| v.strip_prefix("Bearer ")).is_some_and(|token| Some(token) == self.cred("token")),
        }
    }

    /// An error in the provider's own shape.
    fn fail(&self, s: &State, status: u16, code: &str, message: &str) -> HttpReply {
        let message = if s.leaky { format!("{message} (key {})", self.creds.iter().map(|(_, v)| v.as_str()).collect::<Vec<_>>().join(" ")) } else { message.to_string() };
        let body = match self.id {
            ProviderId::Porkbun => json!({ "status": "ERROR", "code": code, "message": message }),
            ProviderId::Gandi => json!({ "cause": code, "code": status, "message": message, "object": "Request" }),
            ProviderId::Hetzner => json!({ "error": { "code": code, "message": message, "details": null } }),
            ProviderId::Hostinger => json!({ "message": message, "correlation_id": "0000-sim" }),
            ProviderId::Ionos => json!([{ "code": code, "message": message }]),
            ProviderId::Ovh => json!({ "class": code, "message": message }),
            ProviderId::Epik => {
                let (number, title) = match status {
                    401 => (1, "Unauthorized"),
                    400 if code == "4" => (4, "Registry error"),
                    400 if code == "2" => (2, "Invalid parameter"),
                    _ => (3, "Unable to perform this operation"),
                };
                json!({ "errors": [{ "code": number, "message": title, "description": message }] })
            }
            _ => json!({ "name": code, "message": message, "correlationId": "0000-sim" }),
        };
        json_reply(status, &body)
    }

    fn not_found(&self, s: &State) -> HttpReply {
        self.fail(s, 404, "NOT_FOUND", "not found")
    }

    /// A write is counted, or refused when the knob says the provider has failed by now.
    fn gate_write(&self, s: &mut State) -> Option<HttpReply> {
        if s.fail_after.is_some_and(|limit| s.writes >= limit) {
            return Some(self.fail(s, 500, "INTERNAL_ERROR", "the service failed"));
        }
        s.writes += 1;
        None
    }

    fn refuse_key(&self, s: &State) -> HttpReply {
        match self.id {
            ProviderId::Porkbun => self.fail(s, 403, "INVALID_API_KEYS_001", "Invalid API key. (001)"),
            ProviderId::Gandi => self.fail(s, 401, "Unauthorized", "Access to this resource requires a valid token"),
            ProviderId::Hetzner => self.fail(s, 401, "unauthorized", "unable to authenticate"),
            ProviderId::Hostinger => self.fail(s, 401, "unauthenticated", "Unauthenticated"),
            ProviderId::Ionos => json_reply(401, &json!({ "message": "Missing or invalid credentials." })),
            ProviderId::Epik => self.fail(s, 401, "1", "Unauthorized: Signature was not provided or was invalid"),
            ProviderId::Ovh => json_reply(403, &json!({ "class": "Client::Forbidden", "message": "Invalid signature" })),
            _ => self.fail(s, 401, "UNABLE_TO_AUTHENTICATE", "Authenticated user is not allowed access"),
        }
    }
}

impl Site for ProviderSim {
    fn handle(&self, call: &HttpCall, path: &str, query: &str) -> HttpReply {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let s = &mut *guard;
        s.requests.push(Request { method: call.method, path: path.to_string(), query: query.to_string(), body: String::from_utf8_lossy(&call.body).into_owned() });
        if s.limit_next > 0 {
            s.limit_next -= 1;
            return HttpReply { status: 429, headers: vec![("Retry-After".to_string(), s.retry_after.to_string())], body: b"{}".to_vec() };
        }
        if self.id == ProviderId::Ovh && path.ends_with("/auth/time") {
            return json_reply(200, &json!(OVH_CLOCK));
        }
        if s.denied || !self.authorised(call) {
            return self.refuse_key(s);
        }
        let Some(rest) = path.strip_prefix(self.prefix.as_str()) else { return self.not_found(s) };
        let segments: Vec<&str> = rest.trim_matches('/').split('/').collect();
        let body: Value = serde_json::from_slice(&call.body).unwrap_or(Value::Null);
        let reply = match self.id {
            ProviderId::Porkbun => self.porkbun(s, call.method, &segments, &body),
            ProviderId::Gandi => self.gandi(s, call.method, &segments, query, &body),
            ProviderId::Hetzner => self.hetzner(s, call.method, &segments, query, &body),
            ProviderId::GoDaddy => self.godaddy(s, call.method, &segments, query, &body),
            ProviderId::Hostinger => self.hostinger(s, call.method, &segments, &body),
            ProviderId::Ionos => self.ionos(s, call.method, &segments, &body),
            ProviderId::Epik => self.epik(s, call.method, &segments, query, &body),
            ProviderId::Ovh => self.ovh(s, call.method, &segments, query, &body),
        };
        match s.refused.take() {
            Some(why) => self.fail(s, 400, if self.id == ProviderId::Epik { "4" } else { "INVALID_RECORD" }, &why),
            None => reply,
        }
    }
}

impl ProviderSim {
    // ---- Porkbun -------------------------------------------------------------------------------

    fn porkbun(&self, s: &mut State, method: Method, segments: &[&str], body: &Value) -> HttpReply {
        match (method, segments) {
            (Method::Post, ["dns", "retrieve", zone]) => {
                if !s.has_zone(zone) {
                    return self.fail(s, 400, "INVALID_DOMAIN", "Invalid domain.");
                }
                let records: Vec<Value> = s
                    .rows
                    .iter()
                    .filter(|r| r.zone == *zone)
                    .map(|r| {
                        json!({
                            "id": r.id,
                            "name": whole_name(&r.name, zone),
                            "type": r.kind,
                            "content": r.value,
                            "ttl": r.ttl.to_string(),
                            "prio": r.priority.map_or_else(|| "0".to_string(), |p| p.to_string()),
                            "notes": "",
                        })
                    })
                    .collect();
                json_reply(200, &json!({ "status": "SUCCESS", "records": records }))
            }
            (Method::Post, ["dns", "create", zone]) => {
                if !s.has_zone(zone) {
                    return self.fail(s, 400, "INVALID_DOMAIN", "Invalid domain.");
                }
                let kind = text(body, "type").to_ascii_uppercase();
                let name = text(body, "name").to_ascii_lowercase();
                let content = text(body, "content");
                let ttl = body.get("ttl").and_then(number_of).unwrap_or(600);
                let priority = body.get("prio").and_then(number_of).and_then(|p| u16::try_from(p).ok());
                if ttl < 600 {
                    return self.fail(s, 400, "INVALID_TTL", "TTL must be at least 600.");
                }
                if !["A", "AAAA", "MX", "CNAME", "TXT", "NS", "SRV"].contains(&kind.as_str()) || content.is_empty() {
                    return self.fail(s, 400, "INVALID_RECORD", "Invalid type or content.");
                }
                if kind == "MX" && priority.is_none() {
                    return self.fail(s, 400, "INVALID_RECORD", "An MX record needs a priority.");
                }
                let relative = if name.is_empty() { "@".to_string() } else { name };
                if s.rows.iter().any(|r| r.zone == *zone && r.name == relative && r.kind == kind && r.value == content) {
                    return self.fail(s, 400, "DUPLICATE_RECORD", "Create error: We were unable to create the DNS record as it already exists.");
                }
                if let Some(reply) = self.gate_write(s) {
                    return reply;
                }
                let id = s.push(zone, &relative, &kind, content, ttl_of(ttl), if matches!(kind.as_str(), "MX" | "SRV") { priority } else { None });
                let mut answer = json!({ "status": "SUCCESS", "id": id.parse::<u64>().unwrap_or(0) });
                if s.delegated_elsewhere {
                    answer["warnings"] = json!(["The name servers of this domain are not those of Porkbun, so the record will not be used."]);
                }
                json_reply(200, &answer)
            }
            (Method::Post, ["dns", "delete", zone, id]) => {
                if !s.has_zone(zone) {
                    return self.fail(s, 400, "INVALID_DOMAIN", "Invalid domain.");
                }
                if !s.rows.iter().any(|r| r.zone == *zone && r.id == *id) {
                    return self.fail(s, 400, "INVALID_RECORD", "Invalid record ID.");
                }
                if let Some(reply) = self.gate_write(s) {
                    return reply;
                }
                s.rows.retain(|r| !(r.zone == *zone && r.id == *id));
                json_reply(200, &json!({ "status": "SUCCESS" }))
            }
            _ => self.not_found(s),
        }
    }

    // ---- Gandi ---------------------------------------------------------------------------------

    fn gandi_set_json(set: &Set) -> Value {
        json!({ "rrset_name": set.name, "rrset_type": set.kind, "rrset_ttl": set.ttl, "rrset_values": set.values, "rrset_href": "https://api.gandi.net/v5/livedns/sim" })
    }

    fn gandi(&self, s: &mut State, method: Method, segments: &[&str], query: &str, body: &Value) -> HttpReply {
        const MIN_TTL: u32 = 300;
        match (method, segments) {
            (Method::Get, ["domains", zone]) => {
                if s.has_zone(zone) {
                    json_reply(200, &json!({ "fqdn": zone, "automatic_snapshots": true }))
                } else {
                    self.fail(s, 404, "Not Found", "The domain is not in your account.")
                }
            }
            (Method::Get, ["domains", zone, "records"]) => {
                if !s.has_zone(zone) {
                    return self.fail(s, 404, "Not Found", "The domain is not in your account.");
                }
                let (page, per) = page_of(query, "page", "per_page", 100);
                let items: Vec<Value> = sets_of(s, zone).iter().skip((page - 1) * per).take(per).map(Self::gandi_set_json).collect();
                json_reply(200, &Value::Array(items))
            }
            (Method::Get, ["domains", zone, "records", name, kind]) => match sets_of(s, zone).iter().find(|set| set.name == *name && set.kind == *kind) {
                Some(set) => json_reply(200, &Self::gandi_set_json(set)),
                None => self.fail(s, 404, "Not Found", "The record set is not there."),
            },
            (Method::Post, ["domains", zone, "records"]) => {
                if !s.has_zone(zone) {
                    return self.fail(s, 404, "Not Found", "The domain is not in your account.");
                }
                let name = text(body, "rrset_name").to_ascii_lowercase();
                let kind = text(body, "rrset_type").to_ascii_uppercase();
                let values = strings(body.get("rrset_values"));
                let ttl = body.get("rrset_ttl").and_then(number_of).unwrap_or(0);
                if name.is_empty() {
                    return self.fail(s, 400, "Bad Request", "The record needs a name.");
                }
                if let Some(problem) = set_problem(MIN_TTL, &kind, ttl, &values) {
                    return self.fail(s, 400, "Bad Request", &problem);
                }
                if sets_of(s, zone).iter().any(|set| set.name == name && set.kind == kind) {
                    return self.fail(s, 409, "Conflict", "The record set is there already; replace it with a PUT.");
                }
                if let Some(reply) = self.gate_write(s) {
                    return reply;
                }
                for value in &values {
                    s.push(zone, &name, &kind, value, ttl_of(ttl), None);
                }
                json_reply(201, &json!({ "message": "DNS Record Created" }))
            }
            (Method::Put, ["domains", zone, "records", name, kind]) => {
                if !s.has_zone(zone) {
                    return self.fail(s, 404, "Not Found", "The domain is not in your account.");
                }
                let kind = kind.to_ascii_uppercase();
                let values = strings(body.get("rrset_values"));
                let ttl = body.get("rrset_ttl").and_then(number_of).unwrap_or(0);
                if let Some(problem) = set_problem(MIN_TTL, &kind, ttl, &values) {
                    return self.fail(s, 400, "Bad Request", &problem);
                }
                if let Some(reply) = self.gate_write(s) {
                    return reply;
                }
                s.rows.retain(|r| !(r.zone == *zone && r.name == *name && r.kind == kind));
                for value in &values {
                    s.push(zone, name, &kind, value, ttl_of(ttl), None);
                }
                json_reply(201, &json!({ "message": "DNS Record Created" }))
            }
            (Method::Delete, ["domains", zone, "records", name, kind]) => {
                if !s.has_zone(zone) || !s.rows.iter().any(|r| r.zone == *zone && r.name == *name && r.kind == *kind) {
                    return self.fail(s, 404, "Not Found", "The record set is not there.");
                }
                if let Some(reply) = self.gate_write(s) {
                    return reply;
                }
                s.rows.retain(|r| !(r.zone == *zone && r.name == *name && r.kind == *kind));
                HttpReply { status: 204, headers: Vec::new(), body: Vec::new() }
            }
            _ => self.not_found(s),
        }
    }

    // ---- Hetzner -------------------------------------------------------------------------------

    fn hetzner_set_json(zone: &str, set: &Set) -> Value {
        let records: Vec<Value> = set.values.iter().map(|v| json!({ "value": v, "comment": "" })).collect();
        json!({ "id": format!("{zone}/{}/{}", set.name, set.kind), "name": set.name, "type": set.kind, "ttl": set.ttl, "records": records })
    }

    fn action_json(action: &Action) -> Value {
        let status = if !action.done {
            "running"
        } else if action.error.is_some() {
            "error"
        } else {
            "success"
        };
        let error = action.error.as_ref().map(|message| json!({ "code": "action_failed", "message": message }));
        json!({ "action": { "id": action.id, "command": action.command, "status": status, "error": error } })
    }

    /// An action is done: its change is made, unless it failed.
    fn finish_action(s: &mut State, index: usize) {
        let action = &mut s.actions[index];
        action.done = true;
        if action.error.is_some() {
            return;
        }
        let (zone, op) = (action.zone.clone(), action.op.clone());
        match op {
            Op::Add { name, kind, values, ttl } => {
                for value in values {
                    if s.rows.iter().any(|r| r.zone == zone && r.name == name && r.kind == kind && r.value == value) {
                        continue;
                    }
                    s.push(&zone, &name, &kind, &value, ttl, None);
                }
            }
            Op::Remove { name, kind, values } => s.rows.retain(|r| !(r.zone == zone && r.name == name && r.kind == kind && values.contains(&r.value))),
        }
    }

    fn hetzner(&self, s: &mut State, method: Method, segments: &[&str], query: &str, body: &Value) -> HttpReply {
        const MIN_TTL: u32 = 60;
        match (method, segments) {
            (Method::Get, ["zones"]) => {
                let wanted = query_value(query, "name");
                let zones: Vec<Value> = s
                    .zones
                    .iter()
                    .filter(|z| wanted.as_deref().map_or(true, |n| n.eq_ignore_ascii_case(z)))
                    .map(|z| json!({ "id": z, "name": z, "ttl": 3600 }))
                    .collect();
                let total = zones.len();
                json_reply(200, &json!({ "zones": zones, "meta": { "pagination": { "page": 1, "per_page": 25, "previous_page": null, "next_page": null, "last_page": 1, "total_entries": total } } }))
            }
            (Method::Get, ["zones", zone, "rrsets"]) => {
                if !s.has_zone(zone) {
                    return self.fail(s, 404, "not_found", "zone not found");
                }
                let (page, per) = page_of(query, "page", "per_page", 25);
                let sets = sets_of(s, zone);
                let last = sets.len().div_ceil(per).max(1);
                let items: Vec<Value> = sets.iter().skip((page - 1) * per).take(per).map(|set| Self::hetzner_set_json(zone, set)).collect();
                let next = if page < last { json!(page + 1) } else { Value::Null };
                let previous = if page > 1 { json!(page - 1) } else { Value::Null };
                json_reply(
                    200,
                    &json!({ "rrsets": items, "meta": { "pagination": { "page": page, "per_page": per, "previous_page": previous, "next_page": next, "last_page": last, "total_entries": sets.len() } } }),
                )
            }
            (Method::Get, ["zones", zone, "rrsets", name, kind]) => {
                if !s.has_zone(zone) {
                    return self.fail(s, 404, "not_found", "zone not found");
                }
                match sets_of(s, zone).iter().find(|set| set.name == *name && set.kind == *kind) {
                    Some(set) => json_reply(200, &json!({ "rrset": Self::hetzner_set_json(zone, set) })),
                    None => self.fail(s, 404, "not_found", "rrset not found"),
                }
            }
            (Method::Post, ["zones", zone, "rrsets", name, kind, "actions", verb]) => {
                if !s.has_zone(zone) {
                    return self.fail(s, 404, "not_found", "zone not found");
                }
                let kind = kind.to_ascii_uppercase();
                let values: Vec<String> = body.get("records").and_then(Value::as_array).map(|a| a.iter().filter_map(|r| r.get("value").and_then(Value::as_str)).map(str::to_string).collect()).unwrap_or_default();
                let held = sets_of(s, zone).iter().find(|set| set.name == *name && set.kind == kind).map(|set| set.ttl);
                let sent = body.get("ttl").and_then(number_of);
                let (op, command) = match *verb {
                    "add_records" => {
                        if let (Some(held), Some(sent)) = (held, sent) {
                            if u64::from(held) != sent {
                                return self.fail(s, 422, "invalid_input", "the ttl of an existing set cannot be changed with add_records");
                            }
                        }
                        let ttl = held.unwrap_or_else(|| sent.map_or(3600, ttl_of));
                        if let Some(problem) = set_problem(MIN_TTL, &kind, u64::from(ttl), &values) {
                            return self.fail(s, 422, "invalid_input", &problem);
                        }
                        (Op::Add { name: (*name).to_string(), kind, values, ttl }, "add_rrset_records")
                    }
                    "remove_records" => (Op::Remove { name: (*name).to_string(), kind, values }, "remove_rrset_records"),
                    _ => return self.not_found(s),
                };
                if let Some(reply) = self.gate_write(s) {
                    return reply;
                }
                let id = s.take_id();
                let (polls_left, error) = (s.action_polls, s.action_error.clone());
                s.actions.push(Action { id, zone: (*zone).to_string(), command, polls_left, op, error, done: false });
                let index = s.actions.len() - 1;
                if polls_left == 0 {
                    Self::finish_action(s, index);
                }
                json_reply(201, &Self::action_json(&s.actions[index]))
            }
            (Method::Get, ["zones", zone, "actions", id]) => {
                let Some(index) = s.actions.iter().position(|a| a.zone == *zone && a.id.to_string() == *id) else { return self.fail(s, 404, "not_found", "action not found") };
                if !s.actions[index].done {
                    s.actions[index].polls_left = s.actions[index].polls_left.saturating_sub(1);
                    if s.actions[index].polls_left == 0 {
                        Self::finish_action(s, index);
                    }
                }
                json_reply(200, &Self::action_json(&s.actions[index]))
            }
            _ => self.not_found(s),
        }
    }

    // ---- GoDaddy -------------------------------------------------------------------------------

    fn godaddy_item(row: &Row) -> Value {
        match row.kind.as_str() {
            "SRV" => {
                let mut labels = row.name.splitn(3, '.');
                let (service, protocol) = (labels.next().unwrap_or_default(), labels.next().unwrap_or_default());
                let name = labels.next().unwrap_or("@");
                let words: Vec<&str> = row.value.split_whitespace().collect();
                let (weight, port, target) = match words.as_slice() {
                    [weight, port, target] => (weight.parse::<u64>().unwrap_or(0), port.parse::<u64>().unwrap_or(0), (*target).to_string()),
                    _ => (0, 0, row.value.clone()),
                };
                json!({ "recordId": row.id, "name": name, "type": "SRV", "data": target, "ttl": row.ttl, "priority": row.priority.unwrap_or(0), "service": service, "protocol": protocol, "port": port, "weight": weight })
            }
            "MX" => json!({ "recordId": row.id, "name": row.name, "type": "MX", "data": row.value, "ttl": row.ttl, "priority": row.priority.unwrap_or(0) }),
            _ => json!({ "recordId": row.id, "name": row.name, "type": row.kind, "data": row.value, "ttl": row.ttl }),
        }
    }

    fn godaddy(&self, s: &mut State, method: Method, segments: &[&str], query: &str, body: &Value) -> HttpReply {
        match (method, segments) {
            (Method::Get, ["zones", zone, "dns-records"]) => {
                if !s.has_zone(zone) {
                    return self.fail(s, 404, "NOT_FOUND", "The zone is not in your account.");
                }
                let (page, per) = page_of(query, "page", "pageSize", 100);
                let rows: Vec<&Row> = s.rows.iter().filter(|r| r.zone == *zone).collect();
                let items: Vec<Value> = rows.iter().skip((page - 1) * per).take(per).map(|r| Self::godaddy_item(r)).collect();
                json_reply(200, &json!({ "items": items, "links": { "self": "https://api.godaddy.com/v3/domains/sim" }, "totalItems": rows.len() }))
            }
            (Method::Post, ["zones", zone, "dns-records"]) => {
                if !s.has_zone(zone) {
                    return self.fail(s, 404, "NOT_FOUND", "The zone is not in your account.");
                }
                let kind = text(body, "type").to_ascii_uppercase();
                let name = text(body, "name").to_ascii_lowercase();
                let data = text(body, "data");
                let ttl = body.get("ttl").and_then(number_of).unwrap_or(3600);
                let priority = body.get("priority").and_then(number_of).and_then(|p| u16::try_from(p).ok());
                if !(600..=86_400).contains(&ttl) {
                    return self.fail(s, 422, "INVALID_BODY", "ttl must be between 600 and 86400");
                }
                if name.is_empty() || data.is_empty() || !["A", "AAAA", "MX", "CNAME", "TXT", "NS", "SRV"].contains(&kind.as_str()) {
                    return self.fail(s, 422, "INVALID_BODY", "name, type and data are needed");
                }
                let (stored_name, stored_value) = match kind.as_str() {
                    "SRV" => {
                        let (service, protocol) = (text(body, "service"), text(body, "protocol"));
                        let (port, weight) = (body.get("port").and_then(number_of), body.get("weight").and_then(number_of));
                        let (Some(port), Some(weight), true, true, true) = (port, weight, !service.is_empty(), !protocol.is_empty(), priority.is_some()) else {
                            return self.fail(s, 422, "INVALID_BODY", "an SRV record needs service, protocol, port, weight and priority");
                        };
                        let whole = if name == "@" { format!("{service}.{protocol}") } else { format!("{service}.{protocol}.{name}") };
                        (whole, format!("{weight} {port} {data}"))
                    }
                    "MX" if priority.is_none() => return self.fail(s, 422, "INVALID_BODY", "an MX record needs a priority"),
                    _ => (name, data.to_string()),
                };
                if s.rows.iter().any(|r| r.zone == *zone && r.name == stored_name && r.kind == kind && r.value == stored_value) {
                    return self.fail(s, 409, "DUPLICATE_RECORD", "The record is there already.");
                }
                if let Some(reply) = self.gate_write(s) {
                    return reply;
                }
                s.push(zone, &stored_name, &kind, &stored_value, ttl_of(ttl), if matches!(kind.as_str(), "MX" | "SRV") { priority } else { None });
                json_reply(201, &json!({}))
            }
            (Method::Delete, ["zones", zone, "dns-records", id]) => {
                let Some(row) = s.rows.iter().find(|r| r.zone == *zone && r.id == *id).cloned() else { return self.fail(s, 404, "NOT_FOUND", "The record is not there.") };
                if row.kind == "NS" && row.name == "@" {
                    return self.fail(s, 409, "CANNOT_MODIFY", "The name servers of GoDaddy cannot be changed.");
                }
                if let Some(reply) = self.gate_write(s) {
                    return reply;
                }
                s.rows.retain(|r| !(r.zone == *zone && r.id == *id));
                HttpReply { status: 204, headers: Vec::new(), body: Vec::new() }
            }
            _ => self.not_found(s),
        }
    }

    // ---- Hostinger -----------------------------------------------------------------------------

    /// The sets of a `PUT` or `validate` body as `(name, type, ttl, values)`, or the reason it is refused.
    fn hostinger_body(body: &Value) -> Result<Vec<(String, String, u32, Vec<String>)>, String> {
        let zone = body.get("zone").and_then(Value::as_array).ok_or_else(|| "The zone field is required.".to_string())?;
        let mut out = Vec::new();
        for item in zone {
            let name = text(item, "name").to_ascii_lowercase();
            let kind = text(item, "type").to_ascii_uppercase();
            let ttl = item.get("ttl").and_then(number_of).unwrap_or(14_400);
            let values: Vec<String> = item.get("records").and_then(Value::as_array).map(|a| a.iter().filter_map(|r| r.get("content").and_then(Value::as_str)).map(str::to_string).collect()).unwrap_or_default();
            if name.is_empty() {
                return Err("The name field is required.".to_string());
            }
            if let Some(problem) = set_problem(60, &kind, ttl, &values) {
                return Err(problem);
            }
            out.push((name, kind, ttl_of(ttl), values));
        }
        Ok(out)
    }

    fn hostinger(&self, s: &mut State, method: Method, segments: &[&str], body: &Value) -> HttpReply {
        match (method, segments) {
            (Method::Get, ["zones", zone]) => {
                if !s.has_zone(zone) {
                    return self.fail(s, 404, "not_found", "Domain not found.");
                }
                let items: Vec<Value> = sets_of(s, zone)
                    .iter()
                    .map(|set| {
                        let records: Vec<Value> = set.values.iter().map(|v| json!({ "content": v, "is_disabled": false })).collect();
                        json!({ "name": set.name, "type": set.kind, "ttl": set.ttl, "records": records })
                    })
                    .collect();
                json_reply(200, &Value::Array(items))
            }
            (Method::Post, ["zones", zone, "validate"]) => {
                if !s.has_zone(zone) {
                    return self.fail(s, 404, "not_found", "Domain not found.");
                }
                match Self::hostinger_body(body) {
                    Ok(_) => json_reply(200, &json!({ "message": "Request accepted" })),
                    Err(problem) => self.fail(s, 422, "invalid", &problem),
                }
            }
            (Method::Put, ["zones", zone]) => {
                if !s.has_zone(zone) {
                    return self.fail(s, 404, "not_found", "Domain not found.");
                }
                let sets = match Self::hostinger_body(body) {
                    Ok(sets) => sets,
                    Err(problem) => return self.fail(s, 422, "invalid", &problem),
                };
                if let Some(reply) = self.gate_write(s) {
                    return reply;
                }
                let overwrite = body.get("overwrite").and_then(Value::as_bool).unwrap_or(true);
                for (name, kind, ttl, values) in sets {
                    if overwrite {
                        s.rows.retain(|r| !(r.zone == *zone && r.name == name && r.kind == kind));
                    } else {
                        // "resource records' ttl's are updated and new records are appended"
                        for row in s.rows.iter_mut().filter(|r| r.zone == *zone && r.name == name && r.kind == kind) {
                            row.ttl = ttl;
                        }
                    }
                    for value in values {
                        if s.rows.iter().any(|r| r.zone == *zone && r.name == name && r.kind == kind && r.value == value) {
                            continue;
                        }
                        s.push(zone, &name, &kind, &value, ttl, None);
                    }
                }
                json_reply(200, &json!({ "message": "Request accepted" }))
            }
            (Method::Delete, ["zones", zone]) => {
                if !s.has_zone(zone) {
                    return self.fail(s, 404, "not_found", "Domain not found.");
                }
                if let Some(reply) = self.gate_write(s) {
                    return reply;
                }
                for filter in body.get("filters").and_then(Value::as_array).into_iter().flatten() {
                    let (name, kind) = (text(filter, "name").to_ascii_lowercase(), text(filter, "type").to_ascii_uppercase());
                    s.rows.retain(|r| !(r.zone == *zone && r.name == name && r.kind == kind));
                }
                json_reply(200, &json!({ "message": "Request accepted" }))
            }
            _ => self.not_found(s),
        }
    }

    // ---- IONOS ---------------------------------------------------------------------------------

    fn ionos_id(s: &State, zone: &str) -> String {
        let index = s.zones.iter().position(|z| z == zone).unwrap_or(0);
        format!("0b5e{index:04x}-3c1d-4f6a-9d2e-{index:012x}")
    }

    fn ionos_record(zone: &str, row: &Row) -> Value {
        let name = if row.name == "@" { zone.to_string() } else { format!("{}.{zone}", row.name) };
        // the service shows a TXT value in quotes whether it was sent with them or not
        let content = if row.kind == "TXT" && !row.value.starts_with('"') { format!("\"{}\"", row.value) } else { row.value.clone() };
        json!({ "id": row.id, "name": name, "rootName": zone, "type": row.kind, "content": content, "changeDate": "2026-12-09T10:00:00Z", "ttl": row.ttl, "prio": row.priority.unwrap_or(0), "disabled": false })
    }

    fn ionos(&self, s: &mut State, method: Method, segments: &[&str], body: &Value) -> HttpReply {
        let unknown = || json_reply(401, &json!({ "message": "Missing or invalid credentials." }));
        match (method, segments) {
            (Method::Get, ["zones"]) => {
                let zones: Vec<Value> = s.zones.iter().map(|z| json!({ "id": Self::ionos_id(s, z), "name": z, "type": "NATIVE" })).collect();
                json_reply(200, &Value::Array(zones))
            }
            (Method::Get, ["zones", id]) => {
                let Some(zone) = s.zones.iter().find(|z| Self::ionos_id(s, z) == *id).cloned() else { return unknown() };
                let records: Vec<Value> = s.rows.iter().filter(|r| r.zone == zone).map(|r| Self::ionos_record(&zone, r)).collect();
                json_reply(200, &json!({ "id": id, "name": zone, "type": "NATIVE", "records": records }))
            }
            (Method::Post, ["zones", id, "records"]) => {
                let Some(zone) = s.zones.iter().find(|z| Self::ionos_id(s, z) == *id).cloned() else { return unknown() };
                let Some(items) = body.as_array() else { return self.fail(s, 400, "INVALID_BODY", "The body is a list of records.") };
                let mut staged: Vec<(String, String, String, u32, Option<u16>)> = Vec::new();
                for item in items {
                    let kind = text(item, "type").to_ascii_uppercase();
                    let name = text(item, "name").to_ascii_lowercase();
                    let content = text(item, "content");
                    let ttl = item.get("ttl").and_then(number_of).unwrap_or(3600);
                    let relative = if name == zone {
                        "@".to_string()
                    } else if let Some(rest) = name.strip_suffix(&format!(".{zone}")) {
                        rest.to_string()
                    } else {
                        return self.fail(s, 400, "INVALID_NAME", "The name is not in the zone.");
                    };
                    if ttl < 60 {
                        return self.fail(s, 400, "INVALID_TTL", "ttl must be at least 60");
                    }
                    if !["A", "AAAA", "MX", "CNAME", "TXT", "NS", "SRV"].contains(&kind.as_str()) || content.is_empty() {
                        return self.fail(s, 400, "INVALID_RECORD", "Invalid type or content.");
                    }
                    if matches!(kind.as_str(), "MX" | "SRV") && item.get("prio").and_then(number_of).is_none() {
                        return self.fail(s, 400, "INVALID_RECORD", "An MX or SRV record needs prio.");
                    }
                    let prio = item.get("prio").and_then(number_of).and_then(|p| u16::try_from(p).ok());
                    staged.push((relative, kind.clone(), content.to_string(), ttl_of(ttl), if matches!(kind.as_str(), "MX" | "SRV") { prio } else { None }));
                }
                if let Some(reply) = self.gate_write(s) {
                    return reply;
                }
                let mut created = Vec::new();
                for (name, kind, content, ttl, prio) in staged {
                    s.push(&zone, &name, &kind, &content, ttl, prio);
                    if let Some(row) = s.rows.last() {
                        created.push(Self::ionos_record(&zone, row));
                    }
                }
                json_reply(201, &Value::Array(created))
            }
            (Method::Delete, ["zones", id, "records", record]) => {
                let Some(zone) = s.zones.iter().find(|z| Self::ionos_id(s, z) == *id).cloned() else { return unknown() };
                if !s.rows.iter().any(|r| r.zone == zone && r.id == *record) {
                    return self.fail(s, 404, "NOT_FOUND", "The record is not there.");
                }
                if let Some(reply) = self.gate_write(s) {
                    return reply;
                }
                s.rows.retain(|r| !(r.zone == zone && r.id == *record));
                json_reply(200, &json!({}))
            }
            _ => self.not_found(s),
        }
    }

    // ---- Epik ----------------------------------------------------------------------------------

    fn epik_record(zone: &str, row: &Row) -> Value {
        let name = if row.name == "@" { zone.to_string() } else { format!("{}.{zone}", row.name) };
        json!({ "id": row.id, "name": name, "type": row.kind, "data": row.value, "aux": row.priority.unwrap_or(0), "ttl": row.ttl })
    }

    fn epik_ok() -> HttpReply {
        json_reply(200, &json!({ "code": 1000, "message": "Command completed successfully", "description": null }))
    }

    fn epik(&self, s: &mut State, method: Method, segments: &[&str], query: &str, body: &Value) -> HttpReply {
        let dollars = |cents: i64| serde_json::Number::from_f64(cents as f64 / 100.0).map_or(Value::Null, Value::Number);
        match (method, segments) {
            (Method::Get, ["domains", "check"]) => {
                let asked = query_value(query, "DOMAINS").unwrap_or_default();
                let mut data = serde_json::Map::new();
                for name in asked.split(',').map(str::trim).filter(|n| !n.is_empty()) {
                    let item = match s.offers.iter().find(|o| o.domain == name) {
                        Some(o) => json!({
                            "domain": name,
                            "supported": 1,
                            "available": i32::from(o.available),
                            "available_reason": if o.available { Value::Null } else { json!(o.reason) },
                            "premium": i32::from(o.premium),
                            "price": dollars(o.price_cents),
                            "renewal_price": dollars(o.renewal_cents),
                        }),
                        None => json!({ "domain": name, "supported": 0 }),
                    };
                    data.insert(name.to_string(), item);
                }
                json_reply(200, &json!({ "code": 1000, "message": "Command completed successfully", "data": data }))
            }
            (Method::Get, ["users", "balance"]) => {
                let text = format!("{}.{:02}", s.balance_cents / 100, s.balance_cents % 100);
                json_reply(200, &json!({ "code": 1000, "message": "Command completed successfully", "balance": { "in-store": text } }))
            }
            (Method::Post, ["domains", name, "create"]) => {
                s.creates.push((*name).to_string());
                if let Some(wait) = s.create_limited.take() {
                    return HttpReply { status: 429, headers: vec![("Retry-After".to_string(), wait.to_string())], body: b"{}".to_vec() };
                }
                let Some(offer) = s.offers.iter().find(|o| o.domain == *name).cloned() else { return self.fail(s, 400, "3", "The domain is not in a TLD open for registration") };
                if !offer.available || s.has_zone(name) {
                    return self.fail(s, 400, "3", "The domain is not available");
                }
                if offer.premium {
                    return self.fail(s, 400, "3", "Premium domains can't be registered through the API");
                }
                let years = body.get("PERIOD").and_then(number_of).unwrap_or(1).clamp(1, 10);
                let price = offer.price_cents * i64::try_from(years).unwrap_or(1);
                if s.balance_cents < price {
                    return self.fail(s, 400, "3", "Error API - Payment error (e.g. not enough money on balance)");
                }
                if let Some(reply) = self.gate_write(s) {
                    return reply;
                }
                s.balance_cents -= price;
                s.charged.push(((*name).to_string(), price));
                if s.queue_polls == 0 {
                    s.zones.push((*name).to_string());
                } else {
                    let polls = s.queue_polls;
                    s.registering.push(((*name).to_string(), polls));
                }
                let one = json!({ "paymentStatus": true, "error": 0, "paymentValue": dollars(price), "pricePerPeriod": dollars(offer.price_cents), "period": years });
                json_reply(
                    200,
                    &json!({
                        "code": 1000,
                        "message": "Command completed successfully",
                        "data": { (name.to_string()): { "paymentStatus": true, "error": 0, "paymentValue": dollars(price), "pricePerPeriod": dollars(offer.price_cents), "period": years, "message": "Domain registered", "payment": one } },
                        "total": { "success": true, "method": "balance", "amount": dollars(price), "message": "Success" },
                        "period": years,
                    }),
                )
            }
            (Method::Get, ["domains", name, "info"]) => {
                if let Some(at) = s.registering.iter().position(|(n, _)| n == name) {
                    s.registering[at].1 = s.registering[at].1.saturating_sub(1);
                    if s.registering[at].1 == 0 {
                        let (done, _) = s.registering.remove(at);
                        s.zones.push(done);
                    }
                }
                if !s.has_zone(name) {
                    return self.fail(s, 400, "3", "You are not owner of this domain");
                }
                json_reply(
                    200,
                    &json!({ "data": { "domain": name, "auto_renew": false, "locked": true, "registration_date": "2026-12-09 10:00:00", "expiration_date": "2027-12-09 10:00:00", "name_servers": "ns1.epik.com,ns2.epik.com" } }),
                )
            }
            (Method::Get, ["domains", zone, "records"]) => {
                if !s.has_zone(zone) {
                    return self.fail(s, 400, "3", "You are not owner of this domain");
                }
                if let Some(reason) = s.registry_error.clone() {
                    return json_reply(200, &json!({ "data": { "name": zone, "code": 2400, "description": reason } }));
                }
                let records: Vec<Value> = s.rows.iter().filter(|r| r.zone == *zone && r.kind != "NS").map(|r| Self::epik_record(zone, r)).collect();
                json_reply(200, &json!({ "data": { "name": zone, "code": 1000, "records": records, "description": null } }))
            }
            (Method::Post, ["domains", zone, "records"]) => {
                if !s.has_zone(zone) {
                    return self.fail(s, 400, "3", "You are not owner of this domain");
                }
                let Some(payload) = body.get("create_host_records_payload") else { return self.fail(s, 400, "2", "Wrong param create_host_records_payload") };
                let host = text(payload, "HOST").to_ascii_lowercase();
                let kind = text(payload, "TYPE").to_ascii_uppercase();
                let data = text(payload, "DATA");
                let aux = payload.get("AUX").and_then(number_of).and_then(|a| u16::try_from(a).ok());
                let ttl = payload.get("TTL").and_then(number_of).unwrap_or(3600);
                if !["A", "AAAA", "MX", "CNAME", "TXT", "SRV", "CAA", "ALIAS"].contains(&kind.as_str()) || data.is_empty() {
                    return self.fail(s, 400, "2", "Wrong param TYPE or DATA");
                }
                // "MX and CNAME values gain a trailing dot"
                let data = if matches!(kind.as_str(), "MX" | "CNAME") && !data.ends_with('.') { format!("{data}.") } else { data.to_string() };
                if let Some(reply) = self.gate_write(s) {
                    return reply;
                }
                let name = if host.is_empty() || host == "@" { "@".to_string() } else { host };
                s.push(zone, &name, &kind, &data, ttl_of(ttl), if matches!(kind.as_str(), "MX" | "SRV") { aux } else { None });
                Self::epik_ok()
            }
            (Method::Delete, ["domains", zone, "records"]) => {
                let id = query_value(query, "ID").or_else(|| body.get("ID").and_then(Value::as_str).map(str::to_string)).unwrap_or_default();
                if !s.has_zone(zone) || !s.rows.iter().any(|r| r.zone == *zone && r.id == id) {
                    // any failure, a missing ID included, answers the bare text
                    return HttpReply { status: 400, headers: Vec::new(), body: b"Error API".to_vec() };
                }
                if let Some(reply) = self.gate_write(s) {
                    return reply;
                }
                s.rows.retain(|r| !(r.zone == *zone && r.id == id));
                Self::epik_ok()
            }
            (Method::Put, ["domains", zone, "records"]) => {
                // "Replaces the whole zone with the given records": the client must never call this
                if !s.has_zone(zone) {
                    return self.fail(s, 400, "3", "You are not owner of this domain");
                }
                if let Some(reply) = self.gate_write(s) {
                    return reply;
                }
                s.rows.retain(|r| !(r.zone == *zone && r.kind != "NS"));
                for item in body.get("set_host_records_payload").and_then(Value::as_array).into_iter().flatten() {
                    let host = text(item, "HOST").to_ascii_lowercase();
                    let name = if host.is_empty() || host == "@" { "@".to_string() } else { host };
                    let ttl = item.get("TTL").and_then(number_of).unwrap_or(3600);
                    let aux = item.get("AUX").and_then(number_of).and_then(|a| u16::try_from(a).ok());
                    s.push(zone, &name, &text(item, "TYPE").to_ascii_uppercase(), text(item, "DATA"), ttl_of(ttl), aux);
                }
                json_reply(200, &json!({ "name": zone, "code": 1000, "message": "Command completed successfully" }))
            }
            _ => self.not_found(s),
        }
    }

    // ---- OVHcloud ------------------------------------------------------------------------------

    fn ovh_record(zone: &str, row: &Row) -> Value {
        let sub = if row.name == "@" { String::new() } else { row.name.clone() };
        json!({ "id": row.id.parse::<u64>().unwrap_or(0), "zone": zone, "fieldType": row.kind, "subDomain": sub, "target": row.value, "ttl": row.ttl })
    }

    fn ovh(&self, s: &mut State, method: Method, segments: &[&str], query: &str, body: &Value) -> HttpReply {
        let missing = |what: &str| json_reply(404, &json!({ "class": "Client::NotFound", "message": format!("The requested object ({what}) does not exist") }));
        match (method, segments) {
            (Method::Get, ["domain", "zone", zone]) => {
                if !s.has_zone(zone) {
                    return missing(&format!("zoneName = {zone}"));
                }
                json_reply(200, &json!({ "name": zone, "hasDnsAnycast": false, "nameServers": ["dns200.anycast.me", "ns200.anycast.me"] }))
            }
            (Method::Get, ["domain", "zone", zone, "record"]) => {
                if !s.has_zone(zone) {
                    return missing(&format!("zoneName = {zone}"));
                }
                let kind = query_value(query, "fieldType");
                let sub = query_value(query, "subDomain");
                let ids: Vec<u64> = s
                    .rows
                    .iter()
                    .filter(|r| r.zone == *zone && kind.as_deref().map_or(true, |k| k == r.kind) && sub.as_deref().map_or(true, |d| d == if r.name == "@" { "" } else { r.name.as_str() }))
                    .filter_map(|r| r.id.parse().ok())
                    .collect();
                json_reply(200, &json!(ids))
            }
            (Method::Get, ["domain", "zone", zone, "record", id]) => match s.rows.iter().find(|r| r.zone == *zone && r.id == *id) {
                Some(row) => json_reply(200, &Self::ovh_record(zone, row)),
                None => missing(&format!("zoneName = {zone}, id = {id}")),
            },
            (Method::Post, ["domain", "zone", zone, "record"]) => {
                if !s.has_zone(zone) {
                    return missing(&format!("zoneName = {zone}"));
                }
                let kind = text(body, "fieldType").to_ascii_uppercase();
                let sub = text(body, "subDomain").to_ascii_lowercase();
                let target = text(body, "target");
                let ttl = body.get("ttl").and_then(number_of).unwrap_or(3600);
                if ttl < 60 {
                    return self.fail(s, 400, "Client::BadRequest", "Invalid parameter: ttl must be at least 60");
                }
                if !["A", "AAAA", "CNAME", "MX", "NS", "SRV", "TXT"].contains(&kind.as_str()) {
                    return self.fail(s, 400, "Client::BadRequest", "Invalid parameter: fieldType");
                }
                // a TXT target is the text, or quoted strings; every other type is in the zone-file spelling
                let problem = if kind == "TXT" {
                    (target.is_empty()).then(|| "an empty target".to_string())
                } else {
                    spelling_problem(&kind, target)
                };
                if let Some(problem) = problem {
                    return self.fail(s, 400, "Client::BadRequest", &format!("Invalid parameter: target: {problem}"));
                }
                if let Some(reply) = self.gate_write(s) {
                    return reply;
                }
                let name = if sub.is_empty() { "@".to_string() } else { sub };
                s.push(zone, &name, &kind, target, ttl_of(ttl), None);
                s.dirty = true;
                match s.rows.last() {
                    Some(row) => json_reply(200, &Self::ovh_record(zone, row)),
                    None => self.not_found(s),
                }
            }
            (Method::Delete, ["domain", "zone", zone, "record", id]) => {
                if !s.rows.iter().any(|r| r.zone == *zone && r.id == *id) {
                    return missing(&format!("zoneName = {zone}, id = {id}"));
                }
                if let Some(reply) = self.gate_write(s) {
                    return reply;
                }
                s.rows.retain(|r| !(r.zone == *zone && r.id == *id));
                s.dirty = true;
                json_reply(200, &Value::Null)
            }
            (Method::Post, ["domain", "zone", zone, "refresh"]) => {
                if !s.has_zone(zone) {
                    return missing(&format!("zoneName = {zone}"));
                }
                s.dirty = false;
                s.refreshes += 1;
                json_reply(200, &Value::Null)
            }
            _ => self.not_found(s),
        }
    }
}

#[cfg(test)]
#[path = "provider_sims_test.rs"]
mod provider_sims_test;

#[cfg(test)]
#[path = "epik_registrar_test.rs"]
mod epik_registrar_test;

#[cfg(test)]
#[path = "awkward_dns_test.rs"]
mod awkward_dns_test;
