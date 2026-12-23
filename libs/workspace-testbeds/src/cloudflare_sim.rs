//! A Cloudflare API on the virtual network, written from the public documentation
//! (`developers.cloudflare.com/api`, DNS records, zones, token verify, batch DNS records). It keeps
//! zones and records in memory, answers in the envelope Cloudflare documents
//! (`success`, `errors`, `messages`, `result`, `result_info`), and can mirror the records into the
//! test DNS server so that "write through the API, then read the zone's own name servers" is one
//! test.
//!
//! What it implements: token verify, list zones (filter by name, pages), list records (pages,
//! filter by type and name), read, create, change (PATCH) and delete one record, and batch (deletes, then
//! patches, then puts, then posts; the whole batch is validated first and nothing is written when
//! one operation is invalid, the way a database transaction behaves).
//!
//! Where it differs from the real service (the README repeats this list):
//! - the error codes are the ones the documentation names for these cases, as far as it names
//!   them; the texts are not Cloudflare's;
//! - a TXT value is stored as the API answers it, with quotes ([`TxtStyle::Quoted`]), or without
//!   ([`TxtStyle::Plain`]): the documentation does not say which, so a test runs both;
//! - there is no plan limit (record count, TTL minimum is 60 for every account), proxying only as a flag
//!   (`put_proxied_record`: the name servers then answer with an address of the edge, for A and AAAA), no
//!   DNSSEC, no zone activation checks, no real rate limit: a rate limit happens only when a test
//!   asks for it;
//! - the propagation to name servers is instant, or after a number of questions when a test asks.

use std::sync::{Arc, Mutex};

use azul_storage::transport::{HttpCall, HttpReply, Method};
use serde_json::{json, Value};

use crate::{
    dns_server::{Rdata, Zone},
    net::{json_reply, query_value, Site},
};

/// How a TXT value is written in an answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TxtStyle {
    /// `"v=spf1 mx ~all"`, cut into strings of 255 bytes: `"..." "..."`.
    Quoted,
    /// The value as it is.
    Plain,
}

/// What a token may do.
#[derive(Clone, Debug)]
pub struct Token {
    pub value: String,
    /// `active`, `disabled` or `expired`.
    pub status: String,
    pub can_read: bool,
    pub can_edit: bool,
}

#[derive(Clone, Debug)]
struct ZoneEntry {
    id: String,
    name: String,
    status: String,
    name_servers: Vec<String>,
    account_id: String,
    account_name: String,
}

#[derive(Clone, Debug, PartialEq)]
struct Rec {
    zone_id: String,
    id: String,
    kind: String,
    name: String,
    /// The content as the API holds it (for a TXT record the plain value).
    content: String,
    ttl: u64,
    priority: Option<u64>,
    proxied: bool,
    comment: Option<String>,
}

struct State {
    tokens: Vec<Token>,
    /// Tokens that see only some zones: the token's value and the names of its zones. A token not listed sees every zone.
    scopes: Vec<(String, Vec<String>)>,
    zones: Vec<ZoneEntry>,
    records: Vec<Rec>,
    next_id: u64,
    style: TxtStyle,
    /// The next this-many calls answer 429.
    rate_limited: u32,
    /// The next this-many calls answer 500.
    failing: u32,
    calls: u64,
    mirror: Option<Zone>,
    /// A mirrored record shows in DNS only after this many questions.
    propagation_questions: u32,
    /// Tokens with an end: the token's value and the time `verify` names (`2027-01-01T00:00:00Z`).
    ends: Vec<(String, String)>,
    /// Tokens that see the zones and none of their records (Zone / Zone / Read alone).
    zone_read_only: Vec<String>,
    /// Tokens with more rights in every zone they see, in the names of the list (`#ssl:edit`).
    more_rights: Vec<(String, String)>,
    /// Tokens of an account: `/user/tokens/verify` does not know them.
    account_tokens: Vec<String>,
    /// The list of zones names no right about DNS.
    silent_about_dns: bool,
    /// Records of a service of Cloudflare (`meta.read_only`), by id.
    managed: Vec<String>,
    /// The next this-many writing calls are carried out and answer 502 without JSON.
    lost_answers: u32,
}

/// A zone as the API shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZoneInfo {
    pub id: String,
    pub name: String,
    pub status: String,
    pub name_servers: Vec<String>,
    pub account_id: String,
    pub account_name: String,
}

/// One record of an import: the content as the API holds it (for MX and SRV the priority is apart).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportRow {
    pub kind: String,
    pub name: String,
    pub content: String,
    pub priority: Option<u64>,
    pub ttl: u64,
}

/// A record of the simulated zone: `(kind, name, content, priority, comment)`.
pub type SimRecord = (String, String, String, Option<u64>, Option<String>);

/// The simulator. Clones share the same state.
#[derive(Clone)]
pub struct CloudflareSim {
    state: Arc<Mutex<State>>,
}

/// The most operations in one batch call. The documentation names no number this small for every
/// plan; the simulator uses 200, so that a client that sends 100 at a time is the one that fits.
pub const MAX_BATCH: usize = 200;

impl CloudflareSim {
    /// An empty account.
    #[must_use]
    pub fn new() -> CloudflareSim {
        CloudflareSim {
            state: Arc::new(Mutex::new(State {
                tokens: Vec::new(),
                scopes: Vec::new(),
                zones: Vec::new(),
                records: Vec::new(),
                next_id: 1,
                style: TxtStyle::Quoted,
                rate_limited: 0,
                failing: 0,
                calls: 0,
                mirror: None,
                propagation_questions: 0,
                ends: Vec::new(),
                zone_read_only: Vec::new(),
                more_rights: Vec::new(),
                account_tokens: Vec::new(),
                silent_about_dns: false,
                managed: Vec::new(),
                lost_answers: 0,
            })),
        }
    }

    fn with<T>(&self, f: impl FnOnce(&mut State) -> T) -> T {
        let mut guard = self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        f(&mut guard)
    }

    /// A token that may read zones and edit DNS.
    pub fn add_token(&self, value: &str) {
        self.add_token_with(Token { value: value.to_string(), status: "active".to_string(), can_read: true, can_edit: true });
    }

    /// A token with the rights and status of `token`.
    pub fn add_token_with(&self, token: Token) {
        self.with(|s| s.tokens.push(token));
    }

    /// An active token that sees only the zones named (Zone Read on them), with DNS Edit when `can_edit`. The list of zones
    /// does not show the others, and a call on another zone's id is refused (403, code 10000), as Cloudflare does for a
    /// token whose resources leave the zone out.
    pub fn add_zone_token(&self, value: &str, zones: &[&str], can_edit: bool) {
        let names: Vec<String> = zones.iter().map(|zone| zone.trim().trim_end_matches('.').to_ascii_lowercase()).collect();
        self.with(|s| {
            s.tokens.push(Token { value: value.to_string(), status: "active".to_string(), can_read: true, can_edit });
            s.scopes.push((value.to_string(), names));
        });
    }

    /// `verify` names this end for the token.
    pub fn token_ends(&self, value: &str, at: &str) {
        self.with(|s| s.ends.push((value.to_string(), at.to_string())));
    }

    /// The token sees its zones and is refused at their records (it has Zone / Zone / Read alone).
    pub fn token_reads_zones_only(&self, value: &str) {
        self.with(|s| s.zone_read_only.push(value.to_string()));
    }

    /// The token has the right `right` too, in the name of the list (`#ssl:edit`).
    pub fn token_has_more(&self, value: &str, right: &str) {
        self.with(|s| s.more_rights.push((value.to_string(), right.to_string())));
    }

    /// The token belongs to the account and not to a person.
    pub fn token_of_account(&self, value: &str) {
        self.with(|s| s.account_tokens.push(value.to_string()));
    }

    /// The list of zones says nothing about the rights on DNS records.
    pub fn say_nothing_about_dns(&self) {
        self.with(|s| s.silent_about_dns = true);
    }

    /// The record belongs to a service of Cloudflare: it is shown with `meta.read_only` and cannot be changed.
    pub fn manage_record(&self, record_id: &str) {
        self.with(|s| s.managed.push(record_id.to_string()));
    }

    /// The next `n` calls that write are carried out, and their answer is lost on the way (502 without JSON).
    pub fn lose_answers(&self, n: u32) {
        self.with(|s| s.lost_answers = n);
    }

    /// Changes the value of a record as somebody else would, at the page of Cloudflare.
    pub fn set_content(&self, record_id: &str, content: &str) {
        self.with(|s| {
            if let Some(rec) = s.records.iter_mut().find(|r| r.id == record_id) {
                rec.content = content.to_string();
            }
        });
    }

    /// The name, the TTL and the proxy switch of a record: `(name, ttl, proxied)`.
    #[must_use]
    pub fn settings_of(&self, record_id: &str) -> Option<(String, u64, bool)> {
        self.with(|s| s.records.iter().find(|r| r.id == record_id).map(|r| (r.name.clone(), r.ttl, r.proxied)))
    }

    /// A zone of the account (`active`, or `pending` before the name servers are switched).
    pub fn add_zone(&self, name: &str, status: &str) -> String {
        self.with(|s| {
            let id = format!("{:032x}", s.next_id);
            s.next_id += 1;
            s.zones.push(ZoneEntry {
                id: id.clone(),
                name: name.to_ascii_lowercase(),
                status: status.to_string(),
                name_servers: vec!["ann.ns.cloudflare.com".to_string(), "bob.ns.cloudflare.com".to_string()],
                account_id: "a".repeat(32),
                account_name: "Acme".to_string(),
            });
            id
        })
    }

    /// Writes every change to the records into `zone` of the test DNS server, after
    /// `propagation_questions` questions (0: at once).
    pub fn mirror_into(&self, zone: Zone, propagation_questions: u32) {
        self.with(|s| {
            s.mirror = Some(zone);
            s.propagation_questions = propagation_questions;
        });
    }

    /// How TXT values are answered.
    pub fn set_txt_style(&self, style: TxtStyle) {
        self.with(|s| s.style = style);
    }

    /// The next `n` calls answer 429 with `Retry-After: 5`.
    pub fn rate_limit_next(&self, n: u32) {
        self.with(|s| s.rate_limited = n);
    }

    /// The next `n` calls answer 500.
    pub fn fail_next(&self, n: u32) {
        self.with(|s| s.failing = n);
    }

    /// A zone with these name servers in this account (`pending` until the name servers are switched).
    pub fn add_zone_with(&self, name: &str, status: &str, name_servers: &[&str], account_id: &str) -> String {
        self.with(|s| {
            let id = format!("{:032x}", s.next_id);
            s.next_id += 1;
            s.zones.push(ZoneEntry {
                id: id.clone(),
                name: name.to_ascii_lowercase(),
                status: status.to_string(),
                name_servers: name_servers.iter().map(|n| (*n).to_string()).collect(),
                account_id: account_id.to_string(),
                account_name: "Acme".to_string(),
            });
            id
        })
    }

    /// The zone with this id or this name.
    #[must_use]
    pub fn zone_info(&self, id_or_name: &str) -> Option<ZoneInfo> {
        let wanted = id_or_name.to_ascii_lowercase();
        self.with(|s| {
            s.zones.iter().find(|z| z.id == wanted || z.name == wanted).map(|z| ZoneInfo {
                id: z.id.clone(),
                name: z.name.clone(),
                status: z.status.clone(),
                name_servers: z.name_servers.clone(),
                account_id: z.account_id.clone(),
                account_name: z.account_name.clone(),
            })
        })
    }

    /// Sets the status of a zone (`active`, `pending`).
    pub fn set_zone_status(&self, zone_id: &str, status: &str) {
        self.with(|s| {
            if let Some(zone) = s.zones.iter_mut().find(|z| z.id == zone_id) {
                zone.status = status.to_string();
            }
        });
    }

    /// Adds the records of an import. A record that is not valid in the zone (a CNAME next to
    /// another record, an identical record, a name outside the zone) is skipped, the others go in.
    /// Returns how many were added and how many were read.
    pub fn import_records(&self, zone_id: &str, rows: &[ImportRow]) -> (usize, usize) {
        self.with(|s| {
            let Some(zone) = s.zones.iter().find(|z| z.id == zone_id).cloned() else { return (0, rows.len()) };
            let mut added = 0;
            for row in rows {
                let mut body = json!({ "type": row.kind, "name": row.name, "content": row.content, "ttl": row.ttl });
                if let Some(priority) = row.priority {
                    body["priority"] = json!(priority);
                }
                let mut next = s.next_id;
                if let Ok(rec) = validate_new(&zone, &body, &s.records, &mut next) {
                    s.next_id = next;
                    let (name, kind) = (rec.name.clone(), rec.kind.clone());
                    s.records.push(rec);
                    sync_mirror(s, &name, &kind);
                    added += 1;
                }
            }
            (added, rows.len())
        })
    }

    /// A record put there by hand (a record of the user): `(kind, name, content, comment)`.
    pub fn put_record(&self, zone_id: &str, kind: &str, name: &str, content: &str, priority: Option<u64>, comment: Option<&str>) -> String {
        self.with(|s| {
            let id = format!("{:032x}", s.next_id);
            s.next_id += 1;
            s.records.push(Rec {
                zone_id: zone_id.to_string(),
                id: id.clone(),
                kind: kind.to_ascii_uppercase(),
                name: name.to_ascii_lowercase(),
                content: content.to_string(),
                ttl: 300,
                priority,
                proxied: false,
                comment: comment.map(str::to_string),
            });
            sync_mirror(s, name, kind);
            id
        })
    }

    /// A record that the user made with the orange cloud on (proxied): the API shows the address
    /// of the record, the name servers answer with an address of Cloudflare's edge. Only A and AAAA
    /// are proxied here; the real service proxies a CNAME in the same way.
    pub fn put_proxied_record(&self, zone_id: &str, kind: &str, name: &str, content: &str) -> String {
        self.with(|s| {
            let id = format!("{:032x}", s.next_id);
            s.next_id += 1;
            s.records.push(Rec {
                zone_id: zone_id.to_string(),
                id: id.clone(),
                kind: kind.to_ascii_uppercase(),
                name: name.to_ascii_lowercase(),
                content: content.to_string(),
                ttl: 1,
                priority: None,
                proxied: true,
                comment: None,
            });
            sync_mirror(s, name, kind);
            id
        })
    }

    /// Whether a record of the zone is proxied.
    #[must_use]
    pub fn is_proxied(&self, zone_id: &str, record_id: &str) -> bool {
        self.with(|s| s.records.iter().any(|r| r.zone_id == zone_id && r.id == record_id && r.proxied))
    }

    /// The records of a zone now.
    #[must_use]
    pub fn records(&self, zone_id: &str) -> Vec<SimRecord> {
        self.with(|s| {
            s.records.iter().filter(|r| r.zone_id == zone_id).map(|r| (r.kind.clone(), r.name.clone(), r.content.clone(), r.priority, r.comment.clone())).collect()
        })
    }

    /// How many calls the account has served.
    #[must_use]
    pub fn calls(&self) -> u64 {
        self.with(|s| s.calls)
    }
}

impl Default for CloudflareSim {
    fn default() -> CloudflareSim {
        CloudflareSim::new()
    }
}

fn failure(status: u16, code: u64, message: &str) -> HttpReply {
    json_reply(status, &json!({ "success": false, "errors": [{ "code": code, "message": message }], "messages": [], "result": null }))
}

fn success(result: &Value) -> HttpReply {
    json_reply(200, &json!({ "success": true, "errors": [], "messages": [], "result": result }))
}

fn paged(result: &[Value], page: usize, per_page: usize, total: usize) -> HttpReply {
    let total_pages = total.div_ceil(per_page.max(1)).max(1);
    json_reply(
        200,
        &json!({ "success": true, "errors": [], "messages": [], "result": result,
        "result_info": { "page": page, "per_page": per_page, "count": result.len(), "total_count": total, "total_pages": total_pages } }),
    )
}

/// The TXT value in the form an answer has it.
fn shown_content(rec: &Rec, style: TxtStyle) -> String {
    if rec.kind != "TXT" || style == TxtStyle::Plain {
        return rec.content.clone();
    }
    let mut pieces: Vec<String> = Vec::new();
    let mut current = String::new();
    for ch in rec.content.chars() {
        if current.len() + ch.len_utf8() > 255 {
            pieces.push(std::mem::take(&mut current));
        }
        current.push(ch);
    }
    pieces.push(current);
    pieces.iter().map(|p| format!("\"{}\"", p.replace('\\', "\\\\").replace('"', "\\\""))).collect::<Vec<_>>().join(" ")
}

fn record_json(rec: &Rec, style: TxtStyle) -> Value {
    let mut value = json!({
        "id": rec.id, "zone_id": rec.zone_id, "type": rec.kind, "name": rec.name,
        "content": shown_content(rec, style), "ttl": rec.ttl, "proxied": rec.proxied, "proxiable": matches!(rec.kind.as_str(), "A" | "AAAA" | "CNAME"),
        "comment": rec.comment,
    });
    if let Some(priority) = rec.priority {
        value["priority"] = json!(priority);
    }
    if rec.kind == "SRV" {
        let parts: Vec<&str> = rec.content.split_whitespace().collect();
        if let [weight, port, target] = parts.as_slice() {
            value["data"] = json!({
                "priority": rec.priority,
                "weight": weight.parse::<u64>().unwrap_or(0),
                "port": port.parse::<u64>().unwrap_or(0),
                "target": target,
            });
        }
    }
    value
}

/// The plain value of a TXT content that arrives with or without quotes.
fn plain_txt(content: &str) -> String {
    let trimmed = content.trim();
    if !trimmed.starts_with('"') {
        return trimmed.to_string();
    }
    let mut out = String::new();
    let mut inside = false;
    let mut chars = trimmed.chars();
    while let Some(ch) = chars.next() {
        match (ch, inside) {
            ('"', _) => inside = !inside,
            ('\\', true) => out.extend(chars.next()),
            (c, true) => out.push(c),
            _ => {}
        }
    }
    out
}

/// One record to create, checked against the zone and the records there.
fn validate_new(zone: &ZoneEntry, body: &Value, existing: &[Rec], next_id: &mut u64) -> Result<Rec, (u16, u64, String)> {
    let kind = body.get("type").and_then(Value::as_str).unwrap_or_default().to_ascii_uppercase();
    if !["A", "AAAA", "CNAME", "MX", "TXT", "NS", "PTR", "SRV", "CAA"].contains(&kind.as_str()) {
        return Err((400, 9005, "Invalid DNS record type.".to_string()));
    }
    let name = body.get("name").and_then(Value::as_str).unwrap_or_default().trim().trim_end_matches('.').to_ascii_lowercase();
    let name = if name == "@" { zone.name.clone() } else { name };
    if name.is_empty() || !(name == zone.name || name.ends_with(&format!(".{}", zone.name))) {
        return Err((400, 9007, "The record name is not in the zone.".to_string()));
    }
    let mut content = body.get("content").and_then(Value::as_str).unwrap_or_default().to_string();
    let mut priority = body.get("priority").and_then(Value::as_u64);
    // a service record comes with its fields in `data`; the answer keeps `weight port target` as the content
    if kind == "SRV" && content.is_empty() {
        if let Some(data) = body.get("data") {
            let number = |name: &str| data.get(name).and_then(Value::as_u64);
            if let (Some(p), Some(weight), Some(port), Some(target)) = (number("priority"), number("weight"), number("port"), data.get("target").and_then(Value::as_str)) {
                priority = Some(p);
                content = format!("{weight} {port} {target}");
            }
        }
    }
    if content.is_empty() {
        return Err((400, 9004, "Content for the record is missing.".to_string()));
    }
    if kind == "MX" && priority.is_none() {
        return Err((400, 9004, "Priority is required for MX records.".to_string()));
    }
    let ttl = body.get("ttl").and_then(Value::as_u64).unwrap_or(1);
    if ttl != 1 && !(60..=86_400).contains(&ttl) {
        return Err((400, 9033, "TTL must be 1 (automatic) or between 60 and 86400.".to_string()));
    }
    let comment = body.get("comment").and_then(Value::as_str).map(str::to_string);
    if comment.as_deref().is_some_and(|c| c.chars().count() > 100) {
        return Err((400, 9037, "The comment is too long.".to_string()));
    }
    let content = if kind == "TXT" { plain_txt(&content) } else { content.trim_end_matches('.').to_ascii_lowercase() };
    let same_name: Vec<&Rec> = existing.iter().filter(|r| r.zone_id == zone.id && r.name == name).collect();
    if same_name.iter().any(|r| r.kind == kind && r.content == content && r.priority == priority) {
        return Err((400, 81058, "An identical record already exists.".to_string()));
    }
    if kind == "CNAME" && !same_name.is_empty() {
        return Err((400, 81053, "A CNAME record cannot coexist with other records of this name.".to_string()));
    }
    if kind != "CNAME" && same_name.iter().any(|r| r.kind == "CNAME") {
        return Err((400, 81054, "A record cannot coexist with a CNAME of this name.".to_string()));
    }
    let id = format!("{:032x}", *next_id);
    *next_id += 1;
    let proxied = body.get("proxied").and_then(Value::as_bool).unwrap_or(false) && matches!(kind.as_str(), "A" | "AAAA" | "CNAME");
    Ok(Rec { zone_id: zone.id.clone(), id, kind, name, content, ttl, priority, proxied, comment })
}

/// Rebuilds the mirror's records of `name` and `kind` from the records of the simulator.
/// The addresses a proxied record is answered with: inside the ranges Cloudflare publishes.
const EDGE_V4: std::net::Ipv4Addr = std::net::Ipv4Addr::new(104, 21, 7, 7);
const EDGE_V6: std::net::Ipv6Addr = std::net::Ipv6Addr::new(0x2606, 0x4700, 0x3030, 0, 0, 0, 0x6815, 0x707);

fn sync_mirror(s: &State, name: &str, kind: &str) {
    let Some(zone) = &s.mirror else { return };
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    let code = match kind.to_ascii_uppercase().as_str() {
        "A" => 1,
        "NS" => 2,
        "CNAME" => 5,
        "PTR" => 12,
        "MX" => 15,
        "TXT" => 16,
        "AAAA" => 28,
        "SRV" => 33,
        "CAA" => 257,
        _ => return,
    };
    zone.remove(&name, code);
    for rec in s.records.iter().filter(|r| r.name == name && r.kind.eq_ignore_ascii_case(kind)) {
        let data = match rec.kind.as_str() {
            // behind the proxy the name servers answer with an address of Cloudflare's edge, not the one in the record
            "A" if rec.proxied => Some(Rdata::A(EDGE_V4)),
            "AAAA" if rec.proxied => Some(Rdata::Aaaa(EDGE_V6)),
            "A" => rec.content.parse().ok().map(Rdata::A),
            "AAAA" => rec.content.parse().ok().map(Rdata::Aaaa),
            "MX" => rec.priority.and_then(|p| u16::try_from(p).ok()).map(|p| Rdata::Mx(p, rec.content.clone())),
            "TXT" => Some(Rdata::txt(&rec.content)),
            "CNAME" => Some(Rdata::Cname(rec.content.clone())),
            "NS" => Some(Rdata::Ns(rec.content.clone())),
            "PTR" => Some(Rdata::Ptr(rec.content.clone())),
            "CAA" => {
                let mut parts = rec.content.splitn(3, ' ');
                match (parts.next().and_then(|f| f.parse().ok()), parts.next(), parts.next()) {
                    (Some(flags), Some(tag), Some(value)) => Some(Rdata::Caa(flags, tag.to_string(), value.trim().trim_matches('"').to_string())),
                    _ => None,
                }
            }
            "SRV" => {
                let parts: Vec<&str> = rec.content.split_whitespace().collect();
                match (parts.as_slice(), rec.priority.and_then(|p| u16::try_from(p).ok())) {
                    ([weight, port, target], Some(priority)) => weight.parse().ok().zip(port.parse().ok()).map(|(w, p)| Rdata::Srv(priority, w, p, (*target).to_string())),
                    _ => None,
                }
            }
            _ => None,
        };
        if let Some(data) = data {
            if s.propagation_questions == 0 {
                zone.add(&name, data);
            } else {
                zone.add_after_questions(&name, data, s.propagation_questions);
            }
        }
    }
}

impl Site for CloudflareSim {
    fn handle(&self, call: &HttpCall, path: &str, query: &str) -> HttpReply {
        self.with(|s| {
            s.calls += 1;
            if s.rate_limited > 0 {
                s.rate_limited -= 1;
                let mut reply = failure(429, 971, "Too many requests.");
                reply.headers.push(("Retry-After".to_string(), "5".to_string()));
                return reply;
            }
            if s.failing > 0 {
                s.failing -= 1;
                return failure(500, 7003, "Internal error.");
            }
            let reply = route(s, call, path, query);
            if call.method != Method::Get && s.lost_answers > 0 {
                s.lost_answers -= 1;
                return HttpReply { status: 502, headers: Vec::new(), body: b"bad gateway".to_vec() };
            }
            reply
        })
    }
}

fn route(s: &mut State, call: &HttpCall, path: &str, query: &str) -> HttpReply {
    let Some(path) = path.strip_prefix("/client/v4") else {
        return failure(404, 7000, "No route for that URI.");
    };
    // who is asking
    let bearer = call.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("authorization")).and_then(|(_, v)| v.strip_prefix("Bearer ")).unwrap_or_default().trim().to_string();
    let Some(token) = s.tokens.iter().find(|t| t.value == bearer).cloned() else {
        return failure(401, 1000, "Invalid API Token.");
    };
    let segments: Vec<&str> = path.trim_matches('/').split('/').collect();
    let scope: Option<Vec<String>> = s.scopes.iter().find(|(value, _)| *value == token.value).map(|(_, zones)| zones.clone());
    let sees = |zone_name: &str| scope.as_ref().is_none_or(|zones| zones.iter().any(|z| z == zone_name));
    if let [first, zone_id, ..] = segments.as_slice() {
        if *first == "zones" {
            let name = s.zones.iter().find(|z| z.id == *zone_id).map(|z| z.name.clone());
            if name.is_some_and(|name| !sees(&name)) {
                return failure(403, 10000, "Authentication error.");
            }
        }
    }
    match (call.method, segments.as_slice()) {
        (Method::Get, ["user", "tokens", "verify"]) if s.account_tokens.contains(&token.value) => failure(401, 1000, "Invalid API Token."),
        (Method::Get, ["user", "tokens", "verify"] | ["accounts", _, "tokens", "verify"]) => {
            let mut shown = json!({ "id": "token-id", "status": token.status });
            if let Some((_, end)) = s.ends.iter().find(|(value, _)| *value == token.value) {
                shown["expires_on"] = json!(end);
            }
            success(&shown)
        }
        (Method::Get, ["zones"]) => {
            if !token.can_read {
                return failure(403, 10000, "Authentication error.");
            }
            let wanted = query_value(query, "name").map(|n| n.to_ascii_lowercase());
            let list: Vec<&ZoneEntry> = s.zones.iter().filter(|z| wanted.as_ref().is_none_or(|n| *n == z.name) && sees(&z.name)).collect();
            let per_page = query_value(query, "per_page").and_then(|v| v.parse::<usize>().ok()).unwrap_or(20).clamp(5, 50);
            let page = query_value(query, "page").and_then(|v| v.parse::<usize>().ok()).unwrap_or(1).max(1);
            let slice: Vec<Value> = list
                .iter()
                .skip((page - 1) * per_page)
                .take(per_page)
                .map(|z| {
                    json!({ "id": z.id, "name": z.name, "status": z.status, "name_servers": z.name_servers,
                    "account": { "id": z.account_id, "name": z.account_name }, "paused": false, "type": "full", "permissions": permissions_of(s, &token) })
                })
                .collect();
            paged(&slice, page, per_page, list.len())
        }
        (Method::Get, ["zones", zone_id, "dns_records"]) => {
            if !token.can_read || s.zone_read_only.contains(&token.value) {
                return failure(403, 10000, "Authentication error.");
            }
            if !s.zones.iter().any(|z| z.id == *zone_id) {
                return failure(404, 7003, "Could not route to /zones/dns_records, perhaps your object identifier is invalid?");
            }
            let kind = query_value(query, "type").map(|t| t.to_ascii_uppercase());
            let name = query_value(query, "name").map(|n| n.to_ascii_lowercase());
            let list: Vec<&Rec> = s
                .records
                .iter()
                .filter(|r| r.zone_id == *zone_id && kind.as_ref().is_none_or(|k| *k == r.kind) && name.as_ref().is_none_or(|n| *n == r.name))
                .collect();
            let per_page = query_value(query, "per_page").and_then(|v| v.parse::<usize>().ok()).unwrap_or(100).clamp(5, 5_000_000);
            let page = query_value(query, "page").and_then(|v| v.parse::<usize>().ok()).unwrap_or(1).max(1);
            let slice: Vec<Value> = list.iter().skip((page - 1) * per_page).take(per_page).map(|r| shown_record(s, r)).collect();
            paged(&slice, page, per_page, list.len())
        }
        (Method::Post, ["zones", zone_id, "dns_records"]) => {
            if !token.can_edit {
                return failure(403, 10000, "Authentication error.");
            }
            let Some(zone) = s.zones.iter().find(|z| z.id == *zone_id).cloned() else {
                return failure(404, 7003, "Could not route to /zones/dns_records, perhaps your object identifier is invalid?");
            };
            let Ok(body) = serde_json::from_slice::<Value>(&call.body) else {
                return failure(400, 9207, "Request body is invalid.");
            };
            let mut next = s.next_id;
            match validate_new(&zone, &body, &s.records, &mut next) {
                Ok(rec) => {
                    s.next_id = next;
                    let shown = record_json(&rec, s.style);
                    let (name, kind) = (rec.name.clone(), rec.kind.clone());
                    s.records.push(rec);
                    sync_mirror(s, &name, &kind);
                    success(&shown)
                }
                Err((status, code, message)) => failure(status, code, &message),
            }
        }
        (Method::Get, ["zones", zone_id, "dns_records", record_id]) => {
            if !token.can_read || s.zone_read_only.contains(&token.value) {
                return failure(403, 10000, "Authentication error.");
            }
            match s.records.iter().find(|r| r.zone_id == *zone_id && r.id == *record_id) {
                Some(rec) => success(&shown_record(s, rec)),
                None => failure(404, 81044, "Record does not exist."),
            }
        }
        (Method::Patch, ["zones", zone_id, "dns_records", record_id]) => patch_record(s, &token, zone_id, record_id, &call.body),
        (Method::Delete, ["zones", zone_id, "dns_records", record_id]) => {
            if !token.can_edit {
                return failure(403, 10000, "Authentication error.");
            }
            if s.managed.iter().any(|id| id == record_id) {
                return failure(400, 1043, "This record is managed by another service.");
            }
            let at = s.records.iter().position(|r| r.zone_id == *zone_id && r.id == *record_id);
            match at {
                Some(at) => {
                    let gone = s.records.remove(at);
                    sync_mirror(s, &gone.name, &gone.kind);
                    success(&json!({ "id": gone.id }))
                }
                None => failure(404, 81044, "Record does not exist."),
            }
        }
        (Method::Post, ["zones", zone_id, "dns_records", "batch"]) => batch(s, &token, zone_id, &call.body),
        _ => failure(404, 7000, "No route for that URI."),
    }
}

/// What the list of zones says about the rights of a token.
fn permissions_of(s: &State, token: &Token) -> Vec<String> {
    let mut rights = vec!["#zone:read".to_string()];
    if !s.silent_about_dns && !s.zone_read_only.contains(&token.value) {
        rights.push("#dns_records:read".to_string());
        if token.can_edit {
            rights.push("#dns_records:edit".to_string());
        }
    }
    rights.extend(s.more_rights.iter().filter(|(value, _)| *value == token.value).map(|(_, right)| right.clone()));
    rights
}

/// A record as an answer shows it, with the mark of a service that looks after it.
fn shown_record(s: &State, rec: &Rec) -> Value {
    let mut value = record_json(rec, s.style);
    if s.managed.contains(&rec.id) {
        value["meta"] = json!({ "read_only": true });
    }
    value
}

/// Changes the fields that the body names; every other field of the record stays.
fn patch_record(s: &mut State, token: &Token, zone_id: &str, record_id: &str, body: &[u8]) -> HttpReply {
    if !token.can_edit {
        return failure(403, 10000, "Authentication error.");
    }
    if s.managed.iter().any(|id| id == record_id) {
        return failure(400, 1043, "This record is managed by another service.");
    }
    let Ok(Value::Object(fields)) = serde_json::from_slice::<Value>(body) else {
        return failure(400, 9207, "Request body is invalid.");
    };
    let Some(zone) = s.zones.iter().find(|z| z.id == zone_id).cloned() else {
        return failure(404, 7003, "Could not route to /zones/dns_records, perhaps your object identifier is invalid?");
    };
    let Some(at) = s.records.iter().position(|r| r.zone_id == zone_id && r.id == record_id) else {
        return failure(404, 81044, "Record does not exist.");
    };
    let before = s.records[at].clone();
    let mut whole = record_json(&before, TxtStyle::Plain);
    for (field, value) in fields {
        whole[field.as_str()] = value;
    }
    let others: Vec<Rec> = s.records.iter().filter(|r| r.id != record_id).cloned().collect();
    let mut unused = 0;
    match validate_new(&zone, &whole, &others, &mut unused) {
        Ok(rec) => {
            let now = Rec { id: before.id.clone(), ..rec };
            s.records[at] = now.clone();
            sync_mirror(s, &before.name, &before.kind);
            sync_mirror(s, &now.name, &now.kind);
            success(&shown_record(s, &now))
        }
        Err((status, code, message)) => failure(status, code, &message),
    }
}

/// `deletes`, then `patches`, then `puts`, then `posts`, all or nothing.
fn batch(s: &mut State, token: &Token, zone_id: &str, body: &[u8]) -> HttpReply {
    if !token.can_edit {
        return failure(403, 10000, "Authentication error.");
    }
    let Some(zone) = s.zones.iter().find(|z| z.id == zone_id).cloned() else {
        return failure(404, 7003, "Could not route to /zones/dns_records, perhaps your object identifier is invalid?");
    };
    let Ok(body) = serde_json::from_slice::<Value>(body) else {
        return failure(400, 9207, "Request body is invalid.");
    };
    let list = |name: &str| body.get(name).and_then(Value::as_array).cloned().unwrap_or_default();
    let (deletes, patches, puts, posts) = (list("deletes"), list("patches"), list("puts"), list("posts"));
    if deletes.len() + patches.len() + puts.len() + posts.len() > MAX_BATCH {
        return failure(400, 9300, "The batch has too many operations.");
    }
    if !patches.is_empty() || !puts.is_empty() {
        return failure(501, 9999, "This simulator does not implement patches and puts in a batch.");
    }
    // work on a copy: the batch is a transaction
    let mut records = s.records.clone();
    let mut touched: Vec<(String, String)> = Vec::new();
    for delete in &deletes {
        let id = delete.get("id").and_then(Value::as_str).unwrap_or_default();
        match records.iter().position(|r| r.zone_id == zone_id && r.id == id) {
            Some(at) => {
                let gone = records.remove(at);
                touched.push((gone.name, gone.kind));
            }
            None => return failure(404, 81044, "Record does not exist."),
        }
    }
    let mut next = s.next_id;
    let mut created = Vec::new();
    for post in &posts {
        match validate_new(&zone, post, &records, &mut next) {
            Ok(rec) => {
                touched.push((rec.name.clone(), rec.kind.clone()));
                created.push(record_json(&rec, s.style));
                records.push(rec);
            }
            Err((status, code, message)) => return failure(status, code, &message),
        }
    }
    s.records = records;
    s.next_id = next;
    for (name, kind) in touched {
        sync_mirror(s, &name, &kind);
    }
    success(&json!({ "deletes": deletes.iter().map(|d| json!({ "id": d.get("id") })).collect::<Vec<_>>(), "patches": [], "puts": [], "posts": created }))
}
