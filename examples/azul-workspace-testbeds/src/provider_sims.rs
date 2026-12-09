//! The DNS APIs of Porkbun, Gandi, Hetzner and GoDaddy on the virtual network (WS-27). One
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
//! Knobs: a key that is refused, a rate limit, a failure after a number of writes, a warning that
//! the domain's name servers are not the provider's, slow or failing actions, and errors that
//! repeat the key (to see that the client blanks it). Every call is kept, so a test can see that
//! no key was ever in an address or a body.

use std::sync::{Arc, Mutex, PoisonError};

use azul_storage::transport::{HttpCall, HttpReply, Method};
use azworkspace_core::providers::{number_of, whole_name, ProviderId, Site as ProviderSite, ALL_PROVIDERS};
use serde_json::{json, Value};

use crate::net::{json_reply, query_value, Site, VirtualNet};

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

    fn push(&mut self, zone: &str, name: &str, kind: &str, value: &str, ttl: u32, priority: Option<u16>) -> String {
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
                    s.push(zone, "@", "NS", "ns01.domaincontrol.com", 3600, None);
                    s.push(zone, "@", "NS", "ns02.domaincontrol.com", 3600, None);
                }
                ProviderId::Hetzner => {
                    for host in ["hydrogen.ns.hetzner.com.", "oxygen.ns.hetzner.com.", "helium.ns.hetzner.de."] {
                        s.push(zone, "@", "NS", host, 10_800, None);
                    }
                    s.push(zone, "@", "SOA", "hydrogen.ns.hetzner.com. dns.hetzner.com. 2024010100 86400 10800 3600000 3600", 3600, None);
                }
                _ => {}
            }
        });
    }

    /// A record that the user made, in the provider's own spelling (`value` as the provider shows
    /// it). The id is returned.
    pub fn put_row(&self, zone: &str, name: &str, kind: &str, value: &str, ttl: u32, priority: Option<u16>) -> String {
        self.with(|s| s.push(zone, name, kind, value, ttl, priority))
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
        if s.denied || !self.authorised(call) {
            return self.refuse_key(s);
        }
        let Some(rest) = path.strip_prefix(self.prefix.as_str()) else { return self.not_found(s) };
        let segments: Vec<&str> = rest.trim_matches('/').split('/').collect();
        let body: Value = serde_json::from_slice(&call.body).unwrap_or(Value::Null);
        match self.id {
            ProviderId::Porkbun => self.porkbun(s, call.method, &segments, &body),
            ProviderId::Gandi => self.gandi(s, call.method, &segments, query, &body),
            ProviderId::Hetzner => self.hetzner(s, call.method, &segments, query, &body),
            ProviderId::GoDaddy => self.godaddy(s, call.method, &segments, query, &body),
            _ => self.not_found(s),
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
}

#[cfg(test)]
#[path = "provider_sims_test.rs"]
mod provider_sims_test;
