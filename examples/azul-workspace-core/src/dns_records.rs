//! The records a domain has to hold, and the check that they are there.
//!
//! What we want comes from the plan ([`mail_records`], [`page_records`]); what is there comes from
//! DNS ([`verify`], through the [`DnsLookup`] seam, never through the server's own resolver). A
//! redirect back from a provider proves nothing: only this check does. The same list is the
//! checklist for a provider that cannot add records itself ([`checklist`], [`zone_text`]).

use std::{collections::HashMap, net::IpAddr};

use serde::{Deserialize, Serialize};

use crate::{
    dns::{DnsLookup, Kind},
    words::Outcome,
};

/// What a record is for, and so how it is compared with what DNS holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Role {
    /// An address of a server (`A` or `AAAA`): the value must be among the addresses.
    Address,
    /// The mail exchanger (`MX`): the host must be among the exchangers.
    MailExchanger,
    /// The SPF record: one record that lets the mail server send.
    Spf,
    /// A DKIM key: the `p=` value must be the one the server made.
    Dkim,
    /// The DMARC policy: a `v=DMARC1` record must exist.
    Dmarc,
    /// The TLS reports address: a `v=TLSRPTv1` record must exist.
    TlsReport,
}

/// Whether the service works without the record.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Need {
    /// Mail (or the page) does not work without it.
    Required,
    /// Mail works, but arrives worse (DKIM, DMARC, reports).
    Advised,
}

/// What the last check found.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum State {
    /// Not asked yet.
    Waiting,
    /// The record is there with the value we want.
    Found,
    /// The name has no such record.
    Missing,
    /// A record is there, with another value (the one found).
    Wrong(String),
    /// DNS could not be asked: no verdict.
    CouldNotAsk,
}

/// One record we want.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Expected {
    pub role: Role,
    /// The name relative to the domain, as a provider's form wants it: `mail`, `@`, `sel1._domainkey`.
    pub name: String,
    /// The whole name that is asked.
    pub fqdn: String,
    pub kind: Kind,
    /// The value we want: an address, `10 mail.example.org`, the text of a TXT record.
    pub value: String,
    pub need: Need,
    pub ttl: u32,
    pub state: State,
}

/// The algorithm of a DKIM key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DkimAlgorithm {
    Rsa,
    Ed25519,
}

impl DkimAlgorithm {
    /// The `k=` value of the record.
    #[must_use]
    pub const fn tag(self) -> &'static str {
        match self {
            DkimAlgorithm::Rsa => "rsa",
            DkimAlgorithm::Ed25519 => "ed25519",
        }
    }
}

/// A DKIM key the mail server made: the public half is what DNS publishes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DkimKey {
    pub selector: String,
    pub algorithm: DkimAlgorithm,
    /// The `p=` value: the base64 of the public key, no spaces.
    pub public_key: String,
}

/// The DMARC policy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DmarcPolicy {
    None,
    Quarantine,
    Reject,
}

impl DmarcPolicy {
    /// The `p=` value.
    #[must_use]
    pub const fn tag(self) -> &'static str {
        match self {
            DmarcPolicy::None => "none",
            DmarcPolicy::Quarantine => "quarantine",
            DmarcPolicy::Reject => "reject",
        }
    }

    /// The policy named `text` (`none`, `quarantine`, `reject`).
    #[must_use]
    pub fn parse(text: &str) -> Option<DmarcPolicy> {
        match text.trim().to_ascii_lowercase().as_str() {
            "none" => Some(DmarcPolicy::None),
            "quarantine" => Some(DmarcPolicy::Quarantine),
            "reject" => Some(DmarcPolicy::Reject),
            _ => None,
        }
    }
}

/// What a domain's mail needs in DNS.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailSpec {
    pub domain: String,
    /// The public address of the mail server, once known.
    pub server_ip: Option<String>,
    /// The keys the server signs with, once it made them.
    pub dkim: Vec<DkimKey>,
    pub dmarc: DmarcPolicy,
}

/// The mail host of a domain.
#[must_use]
pub fn mail_host(domain: &str) -> String {
    format!("mail.{domain}")
}

fn expected(role: Role, name: &str, domain: &str, kind: Kind, value: String, need: Need, ttl: u32) -> Expected {
    let fqdn = if name == "@" { domain.to_string() } else { format!("{name}.{domain}") };
    Expected { role, name: name.to_string(), fqdn, kind, value, need, ttl, state: State::Waiting }
}

/// The address record kind of `ip` (`A` or `AAAA`).
#[must_use]
pub fn address_kind(ip: &str) -> Kind {
    match ip.trim().parse::<IpAddr>() {
        Ok(IpAddr::V6(_)) => Kind::Aaaa,
        _ => Kind::A,
    }
}

/// The records the mail of `spec.domain` needs, the required ones first. The address of the mail
/// host is left out until the server's address is known; a DKIM record is there per key.
#[must_use]
pub fn mail_records(spec: &MailSpec) -> Vec<Expected> {
    let domain = spec.domain.trim().trim_end_matches('.').to_ascii_lowercase();
    let mut out = Vec::new();
    if let Some(ip) = spec.server_ip.as_deref().map(str::trim).filter(|ip| !ip.is_empty()) {
        out.push(expected(Role::Address, "mail", &domain, address_kind(ip), ip.to_string(), Need::Required, 3600));
    }
    out.push(expected(
        Role::MailExchanger,
        "@",
        &domain,
        Kind::Mx,
        format!("10 {}", mail_host(&domain)),
        Need::Required,
        3600,
    ));
    out.push(expected(Role::Spf, "@", &domain, Kind::Txt, "v=spf1 mx ~all".to_string(), Need::Required, 3600));
    for key in &spec.dkim {
        let name = format!("{}._domainkey", key.selector);
        let value = format!("v=DKIM1; k={}; h=sha256; p={}", key.algorithm.tag(), key.public_key);
        out.push(expected(Role::Dkim, &name, &domain, Kind::Txt, value, Need::Advised, 3600));
    }
    out.push(expected(
        Role::Dmarc,
        "_dmarc",
        &domain,
        Kind::Txt,
        format!("v=DMARC1; p={}; rua=mailto:postmaster@{domain}", spec.dmarc.tag()),
        Need::Advised,
        3600,
    ));
    out.push(expected(
        Role::TlsReport,
        "_smtp._tls",
        &domain,
        Kind::Txt,
        format!("v=TLSRPTv1; rua=mailto:postmaster@{domain}"),
        Need::Advised,
        3600,
    ));
    out
}

/// The records that put the address `address` (`docs.example.org`) on the servers `ips`: one
/// address record per server (never a CNAME: an apex cannot hold one, and two servers need two).
#[must_use]
pub fn page_records(address: &str, ips: &[String]) -> Vec<Expected> {
    let fqdn = address.trim().trim_end_matches('.').to_ascii_lowercase();
    ips.iter()
        .map(|ip| ip.trim())
        .filter(|ip| !ip.is_empty())
        .map(|ip| Expected {
            role: Role::Address,
            name: fqdn.clone(),
            fqdn: fqdn.clone(),
            kind: address_kind(ip),
            value: ip.to_string(),
            need: Need::Required,
            ttl: 300,
            state: State::Waiting,
        })
        .collect()
}

/// The TXT values of a domain's records that start with `prefix` (case does not matter).
fn txt_starting<'a>(found: &'a [String], prefix: &str) -> Vec<&'a str> {
    found
        .iter()
        .map(String::as_str)
        .filter(|f| f.trim_start().get(..prefix.len()).is_some_and(|p| p.eq_ignore_ascii_case(prefix)))
        .collect()
}

/// The `p=` value of a DKIM record, spaces and quotes taken out.
#[must_use]
pub fn dkim_public_key(record: &str) -> Option<String> {
    record.split(';').map(str::trim).find_map(|part| {
        let value = part.strip_prefix("p=").or_else(|| part.strip_prefix("P="))?;
        Some(value.chars().filter(|c| !c.is_whitespace() && *c != '"').collect())
    })
}

fn same_address(a: &str, b: &str) -> bool {
    match (a.trim().parse::<IpAddr>(), b.trim().parse::<IpAddr>()) {
        (Ok(x), Ok(y)) => x == y,
        _ => a.trim().eq_ignore_ascii_case(b.trim()),
    }
}

/// The verdict for one record, from the values found at its name. `siblings` are the addresses
/// of every address record we want at the same name: with two servers, the other one's address
/// being there does not make this one wrong, only missing.
fn judge(record: &Expected, found: &[String], siblings: &[String]) -> State {
    let wrong = |what: &str| State::Wrong(what.to_string());
    match record.role {
        Role::Address => {
            if found.iter().any(|f| same_address(f, &record.value)) {
                State::Found
            } else if found.is_empty() || found.iter().all(|f| siblings.iter().any(|s| same_address(f, s))) {
                State::Missing
            } else {
                State::Wrong(found.join(", "))
            }
        }
        Role::MailExchanger => {
            let wanted = record.value.split_whitespace().last().unwrap_or_default();
            let hosts: Vec<&str> = found.iter().filter_map(|f| f.split_whitespace().last()).collect();
            if hosts.iter().any(|h| h.eq_ignore_ascii_case(wanted)) {
                State::Found
            } else if found.is_empty() {
                State::Missing
            } else {
                State::Wrong(found.join(", "))
            }
        }
        Role::Spf => {
            let spf = txt_starting(found, "v=spf1");
            match spf.as_slice() {
                [] => State::Missing,
                [one] => {
                    let lets_us_send = one.split_whitespace().skip(1).any(|term| {
                        let term = term.trim_start_matches(['+', '~', '-', '?']);
                        term == "mx" || term == "a" || term.starts_with("ip4:") || term.starts_with("ip6:") || term.starts_with("include:")
                    });
                    if lets_us_send {
                        State::Found
                    } else {
                        wrong(one)
                    }
                }
                [first, ..] => wrong(&format!("more than one SPF record: {first} ...")),
            }
        }
        Role::Dkim => {
            let keys = txt_starting(found, "v=DKIM1");
            let wanted = dkim_public_key(&record.value).unwrap_or_default();
            if keys.iter().any(|k| dkim_public_key(k).as_deref() == Some(wanted.as_str())) {
                State::Found
            } else if let Some(other) = keys.first() {
                wrong(other)
            } else {
                State::Missing
            }
        }
        Role::Dmarc => {
            if txt_starting(found, "v=DMARC1").is_empty() {
                State::Missing
            } else {
                State::Found
            }
        }
        Role::TlsReport => {
            if txt_starting(found, "v=TLSRPTv1").is_empty() {
                State::Missing
            } else {
                State::Found
            }
        }
    }
}

/// Asks DNS for every record and sets its state. One question per name and type.
pub fn verify(dns: &dyn DnsLookup, records: &mut [Expected]) {
    let mut asked: HashMap<(String, Kind), Outcome<Vec<String>>> = HashMap::new();
    let wanted: Vec<(String, Kind, String)> = records
        .iter()
        .filter(|r| r.role == Role::Address)
        .map(|r| (r.fqdn.clone(), r.kind, r.value.clone()))
        .collect();
    for record in records.iter_mut() {
        let siblings: Vec<String> = wanted
            .iter()
            .filter(|(fqdn, kind, _)| *fqdn == record.fqdn && *kind == record.kind)
            .map(|(_, _, value)| value.clone())
            .collect();
        let answer = asked
            .entry((record.fqdn.clone(), record.kind))
            .or_insert_with(|| dns.lookup(&record.fqdn, record.kind));
        record.state = match answer {
            Ok(found) => judge(record, found, &siblings),
            Err(_) => State::CouldNotAsk,
        };
    }
}

/// How many records are right.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub found: usize,
    pub total: usize,
    pub required_found: usize,
    pub required_total: usize,
}

/// The counts of `records`.
#[must_use]
pub fn counts(records: &[Expected]) -> Counts {
    let mut c = Counts::default();
    for r in records {
        let ok = r.state == State::Found;
        c.total += 1;
        c.found += usize::from(ok);
        if r.need == Need::Required {
            c.required_total += 1;
            c.required_found += usize::from(ok);
        }
    }
    c
}

/// Every required record is there (the step may go on; DKIM and DMARC only warn).
#[must_use]
pub fn required_ready(records: &[Expected]) -> bool {
    let c = counts(records);
    c.required_total > 0 && c.required_found == c.required_total
}

/// One line of the checklist for a provider that cannot add records itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChecklistRow {
    /// The record type as a provider's form names it.
    pub kind: &'static str,
    pub name: String,
    /// The value: for an MX record the host only (the priority is its own field).
    pub value: String,
    pub priority: Option<u16>,
    pub ttl: u32,
    pub need: Need,
}

/// The rows to copy, in the order of `records`.
#[must_use]
pub fn checklist(records: &[Expected]) -> Vec<ChecklistRow> {
    records
        .iter()
        .map(|r| {
            let (value, priority) = if r.kind == Kind::Mx {
                let mut parts = r.value.split_whitespace();
                let priority = parts.next().and_then(|p| p.parse::<u16>().ok());
                (parts.next().unwrap_or_default().to_string(), priority)
            } else {
                (r.value.clone(), None)
            };
            ChecklistRow { kind: r.kind.label(), name: r.name.clone(), value, priority, ttl: r.ttl, need: r.need }
        })
        .collect()
}

/// A TXT value as a zone file writes it: in quotes, in strings of at most 255 bytes.
#[must_use]
pub fn quote_txt(value: &str) -> String {
    let mut pieces: Vec<String> = Vec::new();
    let mut current = String::new();
    for ch in value.chars() {
        if current.len() + ch.len_utf8() > 255 {
            pieces.push(std::mem::take(&mut current));
        }
        current.push(ch);
    }
    pieces.push(current);
    pieces
        .iter()
        .map(|p| format!("\"{}\"", p.replace('\\', "\\\\").replace('"', "\\\"")))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The records as zone file lines (`name ttl IN TYPE value`), for a provider that takes a file
/// or for the copy button of the whole list.
#[must_use]
pub fn zone_text(records: &[Expected]) -> String {
    let mut out = String::new();
    for r in records {
        let value = if r.kind == Kind::Txt { quote_txt(&r.value) } else { r.value.clone() };
        out.push_str(&format!("{} {} IN {} {}\n", r.name, r.ttl, r.kind.label(), value));
    }
    out
}
