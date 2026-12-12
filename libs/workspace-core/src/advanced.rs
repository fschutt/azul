//! The Advanced page: "I manage my DNS myself". One function gives the page everything it shows.
//!
//! A first-class path with the same weight as the others, not an error. It is what every user gets
//! while a provider's one-click does not exist, and what people with their own name servers use.
//!
//! The page has:
//!
//! - one row per record: a dot, the name, the type, the value, a state in words, and what the two
//!   Copy buttons copy (the name, the value);
//! - "Copy all": every record as a plain table, one per line;
//! - the zone-file text: a BIND excerpt with `$ORIGIN`, trailing dots and long TXT values cut into
//!   strings of 255 bytes, with the name of the file for "Save as file";
//! - "Check now": the zone's own name servers are asked directly, and the page shows which of
//!   them answered. The other choices are a public resolver (what the world sees) and a name
//!   server the user names by address (a zone that is not delegated yet);
//! - the rows of a record that is in the way (an old SPF or DMARC line is never replaced): "needs
//!   a change" with the old and the new line;
//! - the reverse name (PTR) as a row with a yellow dot: it is set at the server company.
//!
//! - a hint under a row that is not right, when the servers show why. The slips that are made
//!   most often are named: the provider added the domain to the name (`name.example.org.example.org`),
//!   the host of a value lacks its final dot (so the zone added its own name), an alias (CNAME)
//!   sits at the name, Cloudflare's proxy answers instead of the server, and the value was typed
//!   with quote marks the provider adds by itself;
//! - the long TXT value (a DKIM key) in pieces of at most 255 bytes, for a form that does not cut it;
//! - the four fields of a service record, one box each, in the order of the zone file (priority,
//!   weight, port, target): the forms of providers order them differently.
//!
//! A row turns green only from what the servers answer, never from a report of a provider.

use std::net::IpAddr;

use crate::{
    cloudflare_edge::is_cloudflare_edge,
    dns::{DnsLookup, Kind},
    dns_records::{conflicts, counts, quote_txt, required_ready, split_srv, srv_fields, Conflict, Counts, Expected, Need, Role, State},
    dns_writer::Wanted,
    words::Words,
    zone_net::{check_zone, CheckSource, ServerResult, ZoneNet},
};

/// The page looks again by itself this often, in seconds, while it is open.
pub const AUTO_CHECK_SECS: u64 = 30;
/// The `$TTL` line of the zone text.
pub const ZONE_DEFAULT_TTL: u32 = 3600;

/// The colour of a row's dot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dot {
    /// There, with the wanted value.
    Green,
    /// Not right, but mail works without it.
    Yellow,
    /// Not right, and the service does not work without it.
    Red,
    /// No verdict: not asked yet, or DNS could not be asked.
    Grey,
}

/// What a row is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    /// A line of the zone.
    Record,
    /// The reverse name, which lives in the zone of the server company.
    Reverse,
}

/// One row of the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdvancedRow {
    pub kind: RowKind,
    /// What the record is for (none for the reverse name).
    pub role: Option<Role>,
    pub dot: Dot,
    pub need: Need,
    /// The name as a provider's form wants it: `@`, `mail`, `sel1._domainkey`.
    pub name: String,
    /// The whole name.
    pub fqdn: String,
    /// `A`, `MX`, `TXT`, ...
    pub type_label: &'static str,
    /// The value as the row shows it: for MX `10 mail.example.org`.
    pub value: String,
    /// The priority of an MX record (a provider's form has a field of its own).
    pub priority: Option<u16>,
    pub ttl: u32,
    /// The state in words.
    pub state: Words,
    /// What the Copy button of the name copies.
    pub copy_name: String,
    /// What the Copy button of the value copies: for MX the host only, with the priority in its own field.
    pub copy_value: String,
    /// What is there and in the way (empty when nothing is).
    pub old_lines: Vec<String>,
    /// The line we want, when one is in the way.
    pub new_line: Option<String>,
    /// The exact line to give the server company (the reverse name).
    pub exact_line: Option<String>,
    /// A TXT value of more than 255 bytes as quoted pieces of at most 255 bytes (`"aaa" "bbb"`),
    /// for a form that does not cut it by itself. `copy_value` stays the whole text.
    pub copy_pieces: Option<String>,
    /// The fields of a service record, one box each.
    pub srv: Option<SrvFields>,
    /// Why the row is not right, when the servers show it.
    pub hint: Option<Words>,
}

/// The four fields of a service (SRV) record. The zone file writes them in this order; the form of
/// a provider may not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SrvFields {
    pub priority: u16,
    pub weight: u16,
    pub port: u16,
    /// The host, without the final dot.
    pub target: String,
}

/// The reverse name of the server's address: a row that cannot be set in the zone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PtrSpec {
    pub ip: String,
    /// The mail host the address has to point back to.
    pub host: String,
    pub state: State,
}

impl PtrSpec {
    /// A reverse name that has not been asked yet.
    #[must_use]
    pub fn new(ip: &str, host: &str) -> PtrSpec {
        PtrSpec { ip: ip.trim().to_string(), host: host.trim().trim_end_matches('.').to_ascii_lowercase(), state: State::Waiting }
    }

    /// `7.113.0.203.in-addr.arpa` for `203.0.113.7`; none for text that is no address.
    #[must_use]
    pub fn reverse_name(&self) -> Option<String> {
        self.ip.parse::<IpAddr>().ok().map(microdns::reverse_name)
    }

    /// The line to give the server company: `7.113.0.203.in-addr.arpa. IN PTR mail.example.org.`
    #[must_use]
    pub fn line(&self) -> Option<String> {
        Some(format!("{}. IN PTR {}.", self.reverse_name()?, self.host))
    }
}

/// Asks DNS for the reverse name and sets the state of `ptr`: the answer must name the mail host.
pub fn check_ptr(dns: &dyn DnsLookup, ptr: &mut PtrSpec) {
    let Some(name) = ptr.reverse_name() else {
        ptr.state = State::CouldNotAsk;
        return;
    };
    ptr.state = match dns.lookup(&name, Kind::Ptr) {
        Ok(found) if found.iter().any(|f| f.trim_end_matches('.').eq_ignore_ascii_case(&ptr.host)) => State::Found,
        Ok(found) if found.is_empty() => State::Missing,
        Ok(found) => State::Wrong(found.join(", ")),
        Err(_) => State::CouldNotAsk,
    };
}

/// What the page asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdvancedRequest {
    /// The zone (`example.org`).
    pub zone: String,
    pub records: Vec<Expected>,
    /// Who is asked in "Check now".
    pub source: CheckSource,
    /// The reverse name of the server, when it is known.
    pub ptr: Option<PtrSpec>,
}

impl AdvancedRequest {
    /// The request for what a writer would write.
    #[must_use]
    pub fn from_wanted(wanted: &Wanted, source: CheckSource) -> AdvancedRequest {
        AdvancedRequest { zone: wanted.zone.clone(), records: wanted.records.clone(), source, ptr: None }
    }
}

/// Everything the Advanced page shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdvancedView {
    pub zone: String,
    pub rows: Vec<AdvancedRow>,
    pub counts: Counts,
    /// "3 of 6 lines are there".
    pub summary: Words,
    /// Every required record is there: the step may go on.
    pub ready: bool,
    /// "Copy all": a plain table, one record per line, columns separated by a tab.
    pub copy_all: String,
    /// The zone-file text.
    pub zone_text: String,
    /// The name of the file of "Save as file".
    pub zone_file_name: String,
    /// "Raise the serial of the zone and reload it."
    pub zone_hint: Words,
    /// Which servers were asked and which of them answered.
    pub servers: Vec<ServerResult>,
    pub source: CheckSource,
    /// Why no server could be asked at all.
    pub problem: Option<Words>,
    /// When the check ran (seconds since 1970): the page shows "last looked".
    pub checked_at: i64,
    /// The page looks again after this many seconds.
    pub next_check_secs: u64,
}

/// The name of a record relative to the zone: `@` for the zone itself, `mail` for
/// `mail.example.org`; a name outside the zone stays whole.
#[must_use]
pub fn relative_name(zone: &str, fqdn: &str) -> String {
    let zone = zone.trim().trim_end_matches('.').to_ascii_lowercase();
    let fqdn = fqdn.trim().trim_end_matches('.').to_ascii_lowercase();
    if fqdn == zone {
        return "@".to_string();
    }
    match fqdn.strip_suffix(&format!(".{zone}")) {
        Some(prefix) if !prefix.is_empty() => prefix.to_string(),
        _ => fqdn,
    }
}

/// `name` with a dot at the end, as a name inside a zone-file value is written.
fn trailing_dot(name: &str) -> String {
    let trimmed = name.trim();
    if trimmed.ends_with('.') {
        trimmed.to_string()
    } else {
        format!("{trimmed}.")
    }
}

/// The priority and the host of an MX value (`10 mail.example.org`).
fn split_mx(value: &str) -> (Option<u16>, String) {
    let mut parts = value.split_whitespace();
    let first = parts.next().unwrap_or_default();
    match (first.parse::<u16>().ok(), parts.next()) {
        (Some(priority), Some(host)) => (Some(priority), host.to_string()),
        _ => (None, value.trim().to_string()),
    }
}

/// "Copy all": `name<TAB>TYPE<TAB>TTL<TAB>value`, one record per line.
#[must_use]
pub fn copy_all_text(zone: &str, records: &[Expected]) -> String {
    records.iter().map(|r| format!("{}\t{}\t{}\t{}\n", relative_name(zone, &r.fqdn), r.kind.label(), r.ttl, r.value)).collect()
}

/// The name column of a zone file: relative to `$ORIGIN`, or absolute (with a dot) when it lies
/// outside the zone.
fn zone_file_name_of(zone: &str, fqdn: &str) -> String {
    let relative = relative_name(zone, fqdn);
    let inside = relative == "@" || fqdn.trim_end_matches('.').to_ascii_lowercase().ends_with(&format!(".{}", zone.trim_end_matches('.').to_ascii_lowercase()));
    if inside {
        relative
    } else {
        trailing_dot(&relative)
    }
}

/// The records as a BIND zone-file excerpt: `$ORIGIN`, a default `$TTL`, names relative to the
/// origin, names in values with a trailing dot, TXT values in quotes and in strings of at most
/// 255 bytes. The user adds one thing: raise the serial and reload the zone.
#[must_use]
pub fn bind_zone(zone: &str, records: &[Expected]) -> String {
    let zone = zone.trim().trim_end_matches('.').to_ascii_lowercase();
    let mut out = format!("$ORIGIN {zone}.\n$TTL {ZONE_DEFAULT_TTL}\n");
    for r in records {
        let value = match r.kind {
            Kind::Txt => quote_txt(&r.value),
            Kind::Mx => {
                let (priority, host) = split_mx(&r.value);
                match priority {
                    Some(priority) => format!("{priority} {}", trailing_dot(&host)),
                    None => trailing_dot(&host),
                }
            }
            Kind::Srv => {
                // priority weight port target.
                let (priority, rest) = split_srv(&r.value);
                let mut words: Vec<String> = rest.split_whitespace().map(str::to_string).collect();
                if let Some(target) = words.last_mut() {
                    *target = trailing_dot(target);
                }
                match priority {
                    Some(priority) => format!("{priority} {}", words.join(" ")),
                    None => words.join(" "),
                }
            }
            Kind::Cname | Kind::Ns | Kind::Ptr => trailing_dot(&r.value),
            Kind::A | Kind::Aaaa => r.value.clone(),
        };
        out.push_str(&format!("{} {} IN {} {value}\n", zone_file_name_of(&zone, &r.fqdn), r.ttl, r.kind.label()));
    }
    out
}

/// The name of the file for "Save as file": `example.org.zone`. Only characters a file name can
/// hold without harm are kept.
#[must_use]
pub fn zone_file_name(zone: &str) -> String {
    let clean: String = zone.trim().trim_end_matches('.').to_ascii_lowercase().chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')).collect();
    let clean = clean.trim_matches('.');
    if clean.is_empty() {
        "zone.txt".to_string()
    } else {
        format!("{clean}.zone")
    }
}

fn dot_of(state: &State, need: Need, in_the_way: bool) -> Dot {
    match state {
        State::Found => Dot::Green,
        State::Waiting | State::CouldNotAsk if !in_the_way => Dot::Grey,
        _ => {
            if need == Need::Required {
                Dot::Red
            } else {
                Dot::Yellow
            }
        }
    }
}

fn state_words(record: &Expected, in_the_way: bool) -> Words {
    if in_the_way && record.state != State::Found {
        return Words::new("azworkspace-adv-state-needs-change");
    }
    match &record.state {
        State::Waiting => Words::new("azworkspace-adv-state-waiting"),
        State::Found => Words::new("azworkspace-adv-state-found"),
        State::Missing => Words::new("azworkspace-adv-state-missing"),
        State::Wrong(found) => Words::new("azworkspace-adv-state-wrong").arg("found", found),
        State::CouldNotAsk => Words::new("azworkspace-adv-state-could-not-ask"),
    }
}

/// The slip that explains a row that is missing or wrong, found by asking `dns` once more. `None`
/// when the row is right or nothing explains it.
fn hint_of(dns: &dyn DnsLookup, zone: &str, record: &Expected) -> Option<Words> {
    let asked = |name: &str, kind: Kind| dns.lookup(name, kind).ok().filter(|found| !found.is_empty());
    let wrong_value = match &record.state {
        State::Missing => None,
        State::Wrong(found) => Some(found.as_str()),
        _ => return None,
    };
    let name = relative_name(zone, &record.fqdn);
    // the provider put the domain after a name that already had it
    if wrong_value.is_none() {
        let doubled = format!("{}.{}", record.fqdn.trim_end_matches('.'), zone.trim_end_matches('.'));
        if asked(&doubled, record.kind).is_some() {
            return Some(Words::new("azworkspace-adv-hint-doubled-name").arg("found", doubled).arg("name", &name));
        }
    }
    // an alias shares its name with no other line
    if record.kind != Kind::Cname {
        if let Some(target) = asked(&record.fqdn, Kind::Cname).and_then(|found| found.into_iter().next()) {
            return Some(Words::new("azworkspace-adv-hint-alias-in-the-way").arg("name", &record.fqdn).arg("target", target));
        }
    }
    // a host typed without its final dot: the zone put its own name after it
    if let Some(found) = wrong_value {
        let host = match record.kind {
            Kind::Mx => record.value.split_whitespace().last(),
            Kind::Cname => Some(record.value.as_str()),
            _ => None,
        };
        if let Some(host) = host.map(|h| h.trim_end_matches('.')) {
            let doubled = format!("{host}.{}", zone.trim_end_matches('.')).to_ascii_lowercase();
            if found.to_ascii_lowercase().contains(&doubled) {
                return Some(Words::new("azworkspace-adv-hint-missing-dot").arg("host", format!("{host}.")));
            }
        }
    }
    // Cloudflare's proxy answers with an address of its own
    if matches!(record.kind, Kind::A | Kind::Aaaa) {
        if let Some(found) = wrong_value {
            let answers: Vec<&str> = found.split(", ").collect();
            if !answers.is_empty() && answers.iter().all(|a| is_cloudflare_edge(a)) {
                return Some(Words::new("azworkspace-adv-hint-proxied").arg("name", &record.fqdn));
            }
        }
    }
    // a value typed with quote marks, where the provider adds its own
    if record.kind == Kind::Txt {
        let quoted = asked(&record.fqdn, Kind::Txt).is_some_and(|found| found.iter().any(|f| f.trim().len() > 1 && f.trim().starts_with('"') && f.trim().ends_with('"')));
        if quoted {
            return Some(Words::new("azworkspace-adv-hint-quotes").arg("name", &name));
        }
    }
    None
}

fn row_of(zone: &str, record: &Expected, conflict: Option<&Conflict>, hint: Option<Words>) -> AdvancedRow {
    let in_the_way = conflict.is_some();
    let (priority, copy_value) = match record.kind {
        Kind::Mx => split_mx(&record.value),
        Kind::Srv => split_srv(&record.value),
        _ => (None, record.value.clone()),
    };
    let name = relative_name(zone, &record.fqdn);
    AdvancedRow {
        kind: RowKind::Record,
        role: Some(record.role),
        dot: dot_of(&record.state, record.need, in_the_way),
        need: record.need,
        copy_name: name.clone(),
        name,
        fqdn: record.fqdn.clone(),
        type_label: record.kind.label(),
        value: record.value.clone(),
        priority,
        ttl: record.ttl,
        state: state_words(record, in_the_way),
        copy_value,
        old_lines: conflict.map(|c| c.existing.clone()).unwrap_or_default(),
        new_line: conflict.map(|c| c.wanted.clone()),
        exact_line: None,
        copy_pieces: (record.kind == Kind::Txt && record.value.len() > 255).then(|| quote_txt(&record.value)),
        srv: srv_of(record),
        hint,
    }
}

/// The fields of a service record: the priority, then the weight, the port and the host.
fn srv_of(record: &Expected) -> Option<SrvFields> {
    if record.kind != Kind::Srv {
        return None;
    }
    let (priority, rest) = split_srv(&record.value);
    let (weight, port, target) = srv_fields(&rest)?;
    Some(SrvFields { priority: priority?, weight, port, target })
}

fn ptr_row(ptr: &PtrSpec) -> AdvancedRow {
    let name = ptr.reverse_name().unwrap_or_default();
    let dot = match ptr.state {
        State::Found => Dot::Green,
        State::Waiting | State::CouldNotAsk => Dot::Grey,
        State::Missing | State::Wrong(_) => Dot::Yellow,
    };
    let state = match &ptr.state {
        State::Found => Words::new("azworkspace-adv-state-found"),
        State::Wrong(found) => Words::new("azworkspace-adv-ptr-wrong").arg("found", found),
        _ => Words::new("azworkspace-adv-ptr-set-at-server-company"),
    };
    AdvancedRow {
        kind: RowKind::Reverse,
        role: None,
        dot,
        need: Need::Advised,
        copy_name: name.clone(),
        fqdn: name.clone(),
        name,
        type_label: Kind::Ptr.label(),
        value: ptr.host.clone(),
        priority: None,
        ttl: 3600,
        state,
        copy_value: ptr.host.clone(),
        old_lines: Vec::new(),
        new_line: None,
        exact_line: ptr.line(),
        copy_pieces: None,
        srv: None,
        hint: None,
    }
}

/// The whole Advanced view for `request`: asks the servers of the chosen source, finds the
/// records that are in the way, checks the reverse name through a public resolver, and writes the
/// texts. `now_unix` is the clock of the caller.
#[must_use]
pub fn advanced(net: &dyn ZoneNet, request: &AdvancedRequest, now_unix: i64) -> AdvancedView {
    let zone = request.zone.trim().trim_end_matches('.').to_ascii_lowercase();
    let check = check_zone(net, &zone, &request.records, &request.source);
    // What is in the way, and why a row is not right, is read from the first server that answered.
    let dns = check.servers.iter().find(|s| s.answered).map(|server| net.ask(&server.addresses, request.source.recursion()));
    let in_the_way = match &dns {
        Some(dns) => conflicts(dns.as_ref(), &check.records).found,
        None => Vec::new(),
    };
    let mut rows: Vec<AdvancedRow> = check
        .records
        .iter()
        .map(|record| {
            let conflict = in_the_way.iter().find(|c| c.role == record.role && c.fqdn == record.fqdn && c.kind == record.kind);
            let hint = dns.as_ref().and_then(|dns| hint_of(dns.as_ref(), &zone, record));
            row_of(&zone, record, conflict, hint)
        })
        .collect();
    if let Some(spec) = &request.ptr {
        let mut ptr = spec.clone();
        if let Some(public) = net.public_servers().first() {
            check_ptr(net.ask(&public.addresses, true).as_ref(), &mut ptr);
        }
        rows.push(ptr_row(&ptr));
    }
    let totals = counts(&check.records);
    AdvancedView {
        zone_file_name: zone_file_name(&zone),
        copy_all: copy_all_text(&zone, &check.records),
        zone_text: bind_zone(&zone, &check.records),
        zone_hint: Words::new("azworkspace-adv-zone-hint"),
        summary: Words::new("azworkspace-adv-summary").arg("found", totals.found).arg("total", totals.total),
        ready: required_ready(&check.records),
        counts: totals,
        rows,
        servers: check.servers,
        source: request.source.clone(),
        problem: check.problem,
        checked_at: now_unix,
        next_check_secs: AUTO_CHECK_SECS,
        zone,
    }
}
