//! What the move of a domain's DNS to Cloudflare talks to, on the loopback and the virtual network.
//!
//! - [`ZoneDesk`]: the zone calls of Cloudflare's API that the move needs, written from the public
//!   documentation (`developers.cloudflare.com/api`, Zones, DNS records import): make a zone
//!   (`POST /zones`, status `pending`, two name servers, error 1061 when it exists), read a zone,
//!   `PUT /zones/{id}/activation_check`, and `POST /zones/{id}/dns_records/import` (a form with a
//!   zone file, answers `recs_added` and `total_records_parsed`). It sits behind the account of
//!   [`crate::cloudflare_account::CloudflareAccount`] and keeps its zones and records in the
//!   [`CloudflareSim`].
//! - [`Delegations`] and [`PlayNet`]: the parent zone and the network of the app. The parent says
//!   which name servers a domain has; the test changes it the way the user does at the seller.
//!   Questions go to real DNS servers of the loopback ([`crate::dns_server`]).
//!
//! Where it differs from the real service:
//! - the quick scan Cloudflare does when a zone is made is a list the test gives
//!   ([`ZoneDesk::quick_scan`]); the real one finds what it finds;
//! - the activation check answers at once, and the zone becomes active only when the parent names
//!   exactly the zone's name servers and the check is the one the test asked for
//!   ([`ZoneDesk::activate_at_check`]); the real one runs on its own too, every few hours;
//! - the limit of one check an hour is the documented one for the free plan; the answer when it is
//!   exceeded (429) is the simulator's own words;
//! - the import reads the zone file with a reader of its own (absolute names, `TTL IN TYPE data`,
//!   quoted TXT), not the app's; it skips a record the zone does not take (a CNAME next to another
//!   record, a duplicate) and counts it as read. The real import's limits are not published, so
//!   there is none here, except a type the test can refuse ([`ZoneDesk::refuse_type`]);
//! - proxying is not simulated: every imported record is DNS only, as the app asks.

use std::{
    collections::BTreeMap,
    net::SocketAddr,
    sync::{Arc, Mutex},
};

use azul_storage::transport::HttpReply;
use azworkspace_core::{
    dns::{DnsLookup, MicroDns},
    move_dns::{ExtraLookup, MoveNet},
    timing::{CountingPace, Pace},
    words::{Outcome, Words},
    zone_net::{ServerEntry, ZoneNet},
};
use serde_json::{json, Value};

use crate::{
    cloudflare_sim::{CloudflareSim, ImportRow, ZoneInfo},
    net::json_reply,
};

/// The name servers a new zone gets, a pair at a time.
pub static NAME_SERVER_PAIRS: [[&str; 2]; 3] =
    [["matteo.ns.cloudflare.com", "ruth.ns.cloudflare.com"], ["anna.ns.cloudflare.com", "bob.ns.cloudflare.com"], ["lara.ns.cloudflare.com", "max.ns.cloudflare.com"]];

/// The name servers a domain has at its parent, by domain. The test sets them; the app asks.
#[derive(Clone, Debug, Default)]
pub struct Delegations {
    inner: Arc<Mutex<BTreeMap<String, Vec<String>>>>,
}

impl Delegations {
    /// An empty parent: no domain is delegated.
    #[must_use]
    pub fn new() -> Delegations {
        Delegations::default()
    }

    /// The name servers of `zone` from now on.
    pub fn set(&self, zone: &str, hosts: &[&str]) {
        self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(zone.to_ascii_lowercase(), hosts.iter().map(|h| (*h).to_ascii_lowercase()).collect());
    }

    /// The name servers of `zone`.
    #[must_use]
    pub fn get(&self, zone: &str) -> Vec<String> {
        self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&zone.to_ascii_lowercase()).cloned().unwrap_or_default()
    }
}

struct DeskState {
    clock: Arc<dyn Pace>,
    pairs_used: usize,
    quick_scan: BTreeMap<String, Vec<ImportRow>>,
    last_check: BTreeMap<String, i64>,
    checks_to_activate: u32,
    accepted_checks: u32,
    too_soon: u32,
    creates: u32,
    imports: Vec<usize>,
    refused_kinds: Vec<String>,
    racing: Vec<String>,
}

/// The zone calls of the account. Clones share the same state.
#[derive(Clone)]
pub struct ZoneDesk {
    state: Arc<Mutex<DeskState>>,
    dns: CloudflareSim,
    delegations: Delegations,
    account_id: String,
}

fn failure(status: u16, code: u64, message: &str) -> HttpReply {
    json_reply(status, &json!({ "success": false, "errors": [{ "code": code, "message": message }], "messages": [], "result": null }))
}

fn success(result: &Value) -> HttpReply {
    json_reply(200, &json!({ "success": true, "errors": [], "messages": [], "result": result }))
}

/// The one hour between two activation checks of a zone on the free plan, in seconds.
pub const CHECK_EVERY_SECS: i64 = 3600;

impl ZoneDesk {
    /// The desk of the account `account_id`, over the zones of `dns`.
    #[must_use]
    pub fn new(dns: CloudflareSim, account_id: &str) -> ZoneDesk {
        ZoneDesk {
            state: Arc::new(Mutex::new(DeskState {
                clock: Arc::new(CountingPace::at(0)),
                pairs_used: 0,
                quick_scan: BTreeMap::new(),
                last_check: BTreeMap::new(),
                checks_to_activate: 1,
                accepted_checks: 0,
                too_soon: 0,
                creates: 0,
                imports: Vec::new(),
                refused_kinds: Vec::new(),
                racing: Vec::new(),
            })),
            dns,
            delegations: Delegations::new(),
            account_id: account_id.to_string(),
        }
    }

    fn with<T>(&self, f: impl FnOnce(&mut DeskState) -> T) -> T {
        let mut guard = self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        f(&mut guard)
    }

    /// The parent zone this desk reads: the test sets the name servers there.
    #[must_use]
    pub fn delegations(&self) -> Delegations {
        self.delegations.clone()
    }

    /// The clock of the one-hour limit. Give it the clock the app waits on.
    pub fn set_clock(&self, clock: Arc<dyn Pace>) {
        self.with(|st| st.clock = clock);
    }

    /// What Cloudflare's own scan finds when it makes the zone of `domain`.
    pub fn quick_scan(&self, domain: &str, rows: &[(&str, &str, &str, Option<u64>)]) {
        let rows = rows.iter().map(|(kind, name, content, priority)| ImportRow { kind: (*kind).to_string(), name: (*name).to_string(), content: (*content).to_string(), priority: *priority, ttl: 300 }).collect();
        self.with(|st| st.quick_scan.insert(domain.to_ascii_lowercase(), rows));
    }

    /// The zone becomes active at the `n`-th accepted check (when the parent names its servers).
    pub fn activate_at_check(&self, n: u32) {
        self.with(|st| st.checks_to_activate = n);
    }

    /// The import skips records of this type, as a service that does not take them.
    pub fn refuse_type(&self, kind: &str) {
        self.with(|st| st.refused_kinds.push(kind.to_ascii_uppercase()));
    }

    /// The next make of the zone of `domain` finds it made a moment ago by somebody else (1061).
    pub fn race_on_create(&self, domain: &str) {
        self.with(|st| st.racing.push(domain.to_ascii_lowercase()));
    }

    /// Notes an activation check now, as if another run had asked.
    pub fn note_check_now(&self, zone_id: &str) {
        self.with(|st| {
            let now = st.clock.now();
            st.last_check.insert(zone_id.to_string(), now);
        });
    }

    /// Checks accepted so far.
    #[must_use]
    pub fn checks(&self) -> u32 {
        self.with(|st| st.accepted_checks)
    }

    /// Checks refused because the last one was less than an hour ago.
    #[must_use]
    pub fn too_soon(&self) -> u32 {
        self.with(|st| st.too_soon)
    }

    /// Calls to make a zone.
    #[must_use]
    pub fn creates(&self) -> u32 {
        self.with(|st| st.creates)
    }

    /// The number of records of each import call.
    #[must_use]
    pub fn imports(&self) -> Vec<usize> {
        self.with(|st| st.imports.clone())
    }

    fn zone_json(&self, zone: &ZoneInfo, original: &[String]) -> Value {
        json!({
            "id": zone.id, "name": zone.name, "status": zone.status, "name_servers": zone.name_servers,
            "original_name_servers": original, "type": "full", "paused": false,
            "account": { "id": zone.account_id, "name": zone.account_name },
        })
    }

    /// `POST /zones`.
    #[must_use]
    pub fn create(&self, body: &[u8]) -> HttpReply {
        let Ok(body) = serde_json::from_slice::<Value>(body) else { return failure(400, 9207, "Request body is invalid.") };
        let name = body.get("name").and_then(Value::as_str).unwrap_or_default().trim().to_ascii_lowercase();
        let account = body.pointer("/account/id").and_then(Value::as_str).unwrap_or_default();
        if account != self.account_id {
            return failure(400, 1001, "The account is not one of this token.");
        }
        if !name.contains('.') || name.len() > 253 || name.contains(' ') {
            return failure(400, 1049, "The name is not a registered domain.");
        }
        let racing = self.with(|st| {
            st.creates += 1;
            st.racing.iter().position(|d| *d == name).map(|at| st.racing.remove(at)).is_some()
        });
        if racing && self.dns.zone_info(&name).is_none() {
            self.dns.add_zone_with(&name, "pending", &NAME_SERVER_PAIRS[0], &self.account_id);
        }
        if self.dns.zone_info(&name).is_some() {
            return failure(400, 1061, "Zone already exists.");
        }
        let pair = self.with(|st| {
            let pair = NAME_SERVER_PAIRS[st.pairs_used % NAME_SERVER_PAIRS.len()];
            st.pairs_used += 1;
            pair
        });
        let id = self.dns.add_zone_with(&name, "pending", &pair, &self.account_id);
        let scanned = self.with(|st| st.quick_scan.get(&name).cloned().unwrap_or_default());
        self.dns.import_records(&id, &scanned);
        match self.dns.zone_info(&id) {
            Some(zone) => success(&self.zone_json(&zone, &self.delegations.get(&name))),
            None => failure(500, 7003, "Internal error."),
        }
    }

    /// `GET /zones/{id}`.
    #[must_use]
    pub fn get(&self, zone_id: &str) -> HttpReply {
        match self.dns.zone_info(zone_id) {
            Some(zone) => success(&self.zone_json(&zone, &[])),
            None => failure(404, 7003, "Could not route to /zones, perhaps your object identifier is invalid?"),
        }
    }

    /// `PUT /zones/{id}/activation_check`.
    #[must_use]
    pub fn activation_check(&self, zone_id: &str) -> HttpReply {
        let Some(zone) = self.dns.zone_info(zone_id) else { return failure(404, 7003, "Could not route to /zones, perhaps your object identifier is invalid?") };
        let (accepted, flip) = self.with(|st| {
            let now = st.clock.now();
            if st.last_check.get(&zone.id).is_some_and(|at| now - at < CHECK_EVERY_SECS) {
                st.too_soon += 1;
                return (false, false);
            }
            st.last_check.insert(zone.id.clone(), now);
            st.accepted_checks += 1;
            (true, st.accepted_checks >= st.checks_to_activate)
        });
        if !accepted {
            let mut reply = failure(429, 1118, "The activation check may run once an hour.");
            reply.headers.push(("Retry-After".to_string(), CHECK_EVERY_SECS.to_string()));
            return reply;
        }
        if flip {
            let mut parent = self.delegations.get(&zone.name);
            let mut own = zone.name_servers.clone();
            parent.sort();
            own.sort();
            if !parent.is_empty() && parent == own {
                self.dns.set_zone_status(&zone.id, "active");
            }
        }
        success(&json!({ "id": zone.id }))
    }

    /// `POST /zones/{id}/dns_records/import`.
    #[must_use]
    pub fn import(&self, zone_id: &str, content_type: &str, body: &[u8]) -> HttpReply {
        let Some(zone) = self.dns.zone_info(zone_id) else { return failure(404, 7003, "Could not route to /zones, perhaps your object identifier is invalid?") };
        let Some(file) = multipart_file(content_type, body) else { return failure(400, 9207, "The request has no file.") };
        let rows = parse_zone_text(&file, &zone.name);
        let refused = self.with(|st| {
            st.imports.push(rows.len());
            st.refused_kinds.clone()
        });
        let taken: Vec<ImportRow> = rows.iter().filter(|row| !refused.contains(&row.kind)).cloned().collect();
        let (added, _) = self.dns.import_records(zone_id, &taken);
        success(&json!({ "recs_added": added, "total_records_parsed": rows.len(), "timing": { "start_time": "2026-12-09T10:00:00Z", "end_time": "2026-12-09T10:00:01Z", "process_time": 1 } }))
    }
}

/// The content of the part `file` of a form.
fn multipart_file(content_type: &str, body: &[u8]) -> Option<String> {
    let boundary = content_type.split(';').filter_map(|p| p.trim().strip_prefix("boundary=")).next()?;
    let text = String::from_utf8_lossy(body);
    let marker = format!("--{boundary}");
    for part in text.split(&marker) {
        let Some((head, content)) = part.split_once("\r\n\r\n") else { continue };
        if head.contains("name=\"file\"") {
            return Some(content.strip_suffix("\r\n").unwrap_or(content).to_string());
        }
    }
    None
}

/// The words of one line: a quoted string is one word, with `\"` and `\\` unescaped.
fn words_of(line: &str) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    let mut chars = line.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
        } else if c == '"' {
            chars.next();
            let mut word = String::new();
            while let Some(q) = chars.next() {
                match q {
                    '"' => break,
                    '\\' => word.extend(chars.next()),
                    other => word.push(other),
                }
            }
            out.push((word, true));
        } else {
            let mut word = String::new();
            while let Some(&w) = chars.peek() {
                if w.is_whitespace() {
                    break;
                }
                word.push(w);
                chars.next();
            }
            out.push((word, false));
        }
    }
    out
}

/// The records of a zone file in the form the app writes: `name. ttl IN TYPE data`.
fn parse_zone_text(text: &str, zone: &str) -> Vec<ImportRow> {
    let host = |t: &str| t.trim_end_matches('.').to_ascii_lowercase();
    let mut rows = Vec::new();
    for line in text.lines() {
        let words = words_of(line);
        let plain: Vec<&str> = words.iter().map(|(w, _)| w.as_str()).collect();
        let [name, ttl, "IN", kind, data @ ..] = plain.as_slice() else { continue };
        let name = host(name);
        if !(name == zone || name.ends_with(&format!(".{zone}"))) {
            continue;
        }
        let ttl: u64 = ttl.parse().unwrap_or(1);
        let row = |content: String, priority: Option<u64>| ImportRow { kind: (*kind).to_string(), name: name.clone(), content, priority, ttl };
        let parsed = match (*kind, data) {
            ("A" | "AAAA", [value]) => Some(row((*value).to_string(), None)),
            ("CNAME" | "NS" | "PTR", [target]) => Some(row(host(target), None)),
            ("MX", [priority, target]) => priority.parse().ok().map(|p| row(host(target), Some(p))),
            ("SRV", [priority, weight, port, target]) => priority.parse().ok().map(|p| row(format!("{weight} {port} {}", host(target)), Some(p))),
            ("CAA", [flags, tag, value]) => Some(row(format!("{flags} {tag} \"{value}\""), None)),
            ("TXT", _) => Some(row(words.iter().skip(4).map(|(w, _)| w.as_str()).collect::<String>(), None)),
            _ => None,
        };
        rows.extend(parsed);
    }
    rows
}

/// The network of the app for the move: the parent zone says which name servers a domain has, and
/// the questions go to real DNS servers of the loopback. Clones share the host table.
#[derive(Clone)]
pub struct PlayNet {
    delegations: Delegations,
    hosts: Arc<Mutex<BTreeMap<String, Vec<SocketAddr>>>>,
    public: Arc<Mutex<Vec<SocketAddr>>>,
}

impl PlayNet {
    /// A network whose parent is `delegations`.
    #[must_use]
    pub fn new(delegations: Delegations) -> PlayNet {
        PlayNet { delegations, hosts: Arc::new(Mutex::new(BTreeMap::new())), public: Arc::new(Mutex::new(Vec::new())) }
    }

    /// The name server `name` answers at `address`.
    pub fn host(&self, name: &str, address: SocketAddr) {
        self.hosts.lock().unwrap_or_else(std::sync::PoisonError::into_inner).entry(name.to_ascii_lowercase()).or_default().push(address);
    }

    /// A public resolver answers at `address`.
    pub fn public(&self, address: SocketAddr) {
        self.public.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(address);
    }

    fn addresses_of(&self, host: &str) -> Vec<SocketAddr> {
        self.hosts.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&host.to_ascii_lowercase()).cloned().unwrap_or_default()
    }

    fn asking(addresses: &[SocketAddr], recursion: bool) -> MicroDns {
        MicroDns { servers: addresses.iter().map(SocketAddr::to_string).collect(), timeout_secs: 1, recursion, ..MicroDns::default() }
    }
}

impl ZoneNet for PlayNet {
    fn name_servers(&self, zone: &str) -> Outcome<Vec<ServerEntry>> {
        let hosts = self.delegations.get(zone);
        if hosts.is_empty() {
            return Err(Words::new("azworkspace-zone-not-delegated").arg("zone", zone));
        }
        Ok(hosts.into_iter().map(|host| ServerEntry { addresses: self.addresses_of(&host), host }).collect())
    }

    fn ask(&self, addresses: &[SocketAddr], recursion: bool) -> Box<dyn DnsLookup> {
        Box::new(PlayNet::asking(addresses, recursion))
    }

    fn public_servers(&self) -> Vec<ServerEntry> {
        self.public.lock().unwrap_or_else(std::sync::PoisonError::into_inner).iter().map(|a| ServerEntry { host: a.ip().to_string(), addresses: vec![*a] }).collect()
    }
}

impl MoveNet for PlayNet {
    fn ask_more(&self, addresses: &[SocketAddr], recursion: bool) -> Box<dyn ExtraLookup> {
        Box::new(PlayNet::asking(addresses, recursion))
    }

    fn resolve_servers(&self, hosts: &[String]) -> Vec<ServerEntry> {
        hosts.iter().map(|host| ServerEntry { host: host.clone(), addresses: self.addresses_of(host) }).collect()
    }
}

#[cfg(test)]
#[path = "move_dns_sim_test.rs"]
mod move_dns_sim_test;
