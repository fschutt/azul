//! The records a domain has to hold, and the check that they are there.
//!
//! What we want comes from the plan ([`mail_records`], [`page_records`]); what is there comes from
//! DNS ([`verify`], through the [`DnsLookup`] seam, never through the server's own resolver). A
//! redirect back from a provider proves nothing: only this check does. The same list is the
//! checklist for a provider that cannot add records itself ([`checklist`], [`zone_text`]).

use std::{collections::HashMap, net::IpAddr};

use serde::{Deserialize, Serialize};

use crate::{
    dns::{DnsLookup, Kind, SRV_PRESENT},
    words::{Outcome, Words},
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
    /// A name that points to the mail host (`autoconfig`, `autodiscover`: a mail program asks it for its settings).
    /// The target must be the mail host.
    Alias,
    /// A service record that tells a mail program where the server is (RFC 6186). The record must exist,
    /// and when DNS gives its data it must name the mail host and the port.
    Service,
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
    // the records that let a mail program find its settings: Thunderbird asks `autoconfig`, Outlook
    // asks `autodiscover`, and the programs that follow RFC 6186 ask the two service names
    let host = mail_host(&domain);
    for name in CLIENT_ALIASES {
        out.push(expected(Role::Alias, name, &domain, Kind::Cname, host.clone(), Need::Advised, 3600));
    }
    for (name, port) in CLIENT_SERVICES {
        out.push(expected(Role::Service, name, &domain, Kind::Srv, format!("0 1 {port} {host}"), Need::Advised, 3600));
    }
    out
}

/// The names under which a mail program looks for the settings of a domain: Thunderbird, then Outlook.
pub static CLIENT_ALIASES: [&str; 2] = ["autoconfig", "autodiscover"];

/// The service names of RFC 6186 and the port of each: the secure IMAP and the secure submission.
pub static CLIENT_SERVICES: [(&str, u16); 2] = [("_imaps._tcp", 993), ("_submissions._tcp", 465)];

/// The priority and the rest of an SRV value (`0 1 993 mail.example.org` gives `Some(0)` and
/// `1 993 mail.example.org`). A value that does not start with a number has no priority.
#[must_use]
pub fn split_srv(value: &str) -> (Option<u16>, String) {
    let mut parts = value.split_whitespace();
    match parts.next().and_then(|p| p.parse::<u16>().ok()) {
        Some(priority) => (Some(priority), parts.collect::<Vec<_>>().join(" ")),
        None => (None, value.to_string()),
    }
}

/// The weight, the port and the target of an SRV value without its priority, or of a whole one.
pub(crate) fn srv_fields(value: &str) -> Option<(u16, u16, String)> {
    let parts: Vec<&str> = value.split_whitespace().collect();
    let [.., weight, port, target] = parts.as_slice() else { return None };
    Some((weight.parse().ok()?, port.parse().ok()?, target.trim_end_matches('.').to_ascii_lowercase()))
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
                    // what the wanted line has for a relay has to be there too: the relay sends from its own addresses
                    if lets_somebody_send(one) && missing_includes(&record.value, one).is_empty() {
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
        // RFC 7489: with more than one DMARC record a receiver finds no policy at all. The same
        // goes for the TLS reports record (RFC 8460).
        Role::Dmarc => one_policy_record(found, "v=DMARC1", "DMARC"),
        Role::TlsReport => one_policy_record(found, "v=TLSRPTv1", "TLS report"),
        Role::Alias => {
            let wanted = record.value.trim_end_matches('.');
            if found.iter().any(|f| f.trim_end_matches('.').eq_ignore_ascii_case(wanted)) {
                State::Found
            } else if found.is_empty() {
                State::Missing
            } else {
                State::Wrong(found.join(", "))
            }
        }
        Role::Service => {
            if found.is_empty() {
                return State::Missing;
            }
            // a lookup that cannot read the data of an SRV record only says that there is one
            if found.iter().any(|f| f == SRV_PRESENT) {
                return State::Found;
            }
            let wanted = srv_fields(&record.value);
            if found.iter().any(|f| srv_fields(f) == wanted && wanted.is_some()) {
                State::Found
            } else {
                State::Wrong(found.join(", "))
            }
        }
    }
}

/// `Found` for exactly one record that starts with `prefix`; `Missing` for none; `Wrong` for several.
fn one_policy_record(found: &[String], prefix: &str, what: &str) -> State {
    match txt_starting(found, prefix).as_slice() {
        [] => State::Missing,
        [_] => State::Found,
        [first, ..] => State::Wrong(format!("more than one {what} record: {first} ...")),
    }
}

/// Whether an SPF line names anybody who may send.
fn lets_somebody_send(line: &str) -> bool {
    line.split_whitespace().skip(1).any(|term| {
        let term = term.trim_start_matches(['+', '~', '-', '?']);
        term == "mx" || term == "a" || term.starts_with("ip4:") || term.starts_with("ip6:") || term.starts_with("include:")
    })
}

/// The includes of the wanted SPF line that the line `there` lacks.
fn missing_includes<'a>(wanted: &'a str, there: &str) -> Vec<&'a str> {
    wanted.split_whitespace().filter(|term| term.starts_with("include:")).filter(|include| !there.split_whitespace().any(|term| term.trim_start_matches('+').eq_ignore_ascii_case(include))).collect()
}

/// The one SPF line that is there and lets somebody send, with what it lacks of the wanted one put in: whoever sends for the domain today goes on
/// sending. `None` when there is nothing to keep or nothing to add.
fn with_what_is_there(wanted: &str, found: &[String]) -> Option<String> {
    let lines = txt_starting(found, "v=spf1");
    let [one] = lines.as_slice() else { return None };
    let missing = missing_includes(wanted, one);
    if missing.is_empty() || !lets_somebody_send(one) {
        return None;
    }
    Some(spf_with(one, missing))
}

/// Whether a term of an SPF line says how everybody who is not named before it is judged. No term behind it is read.
fn judges_the_rest(term: &str) -> bool {
    term.trim_start_matches(['+', '~', '-', '?']).eq_ignore_ascii_case("all") || term.to_ascii_lowercase().starts_with("redirect=")
}

/// The SPF line `line` with the terms `missing` put in.
fn spf_with(line: &str, missing: Vec<&str>) -> String {
    let mut terms: Vec<&str> = line.split_whitespace().collect();
    let at = terms.iter().position(|term| judges_the_rest(term)).unwrap_or(terms.len());
    terms.splice(at..at, missing);
    terms.join(" ")
}

/// The one SPF line that is there, with what it lacks of the wanted one put in: for the day the mail moves, when our server begins to send beside
/// everybody who sends already. `None` when there is no such line, or several, or one that lets nobody send.
pub(crate) fn spf_beside(wanted: &str, found: &[String]) -> Option<String> {
    let lines = txt_starting(found, "v=spf1");
    let [one] = lines.as_slice() else { return None };
    if !lets_somebody_send(one) {
        return None;
    }
    let has = |wanted: &str| one.split_whitespace().any(|term| term.trim_start_matches('+').eq_ignore_ascii_case(wanted));
    let missing = wanted.split_whitespace().skip(1).filter(|term| !judges_the_rest(term) && !has(term)).collect();
    Some(spf_with(one, missing))
}

/// Where the mail of a domain arrives today, as the last look at its lines says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MailToday {
    /// DNS was not asked, or gave no answer.
    NotKnown,
    /// Nobody takes mail for the domain.
    Nowhere,
    /// At the server of the plan.
    Here,
    /// At somebody else: what stands in DNS now (`1 aspmx.l.google.com`).
    Elsewhere(String),
}

/// Reads [`MailToday`] from the states of `records`.
#[must_use]
pub fn mail_today(records: &[Expected]) -> MailToday {
    let Some(exchanger) = records.iter().find(|record| record.role == Role::MailExchanger) else { return MailToday::NotKnown };
    match &exchanger.state {
        State::Waiting | State::CouldNotAsk => MailToday::NotKnown,
        State::Missing => MailToday::Nowhere,
        State::Wrong(found) => MailToday::Elsewhere(found.clone()),
        // the name of our mail host is in use already, at the machine of somebody else
        State::Found => records
            .iter()
            .find_map(|record| match (&record.state, record.role) {
                (State::Wrong(found), Role::Address) => Some(MailToday::Elsewhere(found.clone())),
                _ => None,
            })
            .unwrap_or(MailToday::Here),
    }
}

/// The host that [`MailToday::Elsewhere`] names first: `aspmx.l.google.com` of `1 aspmx.l.google.com, 5 alt1.aspmx.l.google.com`.
#[must_use]
pub fn first_host(found: &str) -> &str {
    found.split(',').next().and_then(|one| one.split_whitespace().last()).unwrap_or(found).trim_end_matches('.')
}

/// Whether the lines of a domain may take the mail away from where it arrives today. New mail goes to our server from the change of these
/// lines on, and there it needs a mailbox: so this is the last step, and a person says when.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MailMove {
    /// The mail stays where it is.
    #[default]
    NotYet,
    /// A person said so.
    Now,
}

/// Whether a line of `role` changes nothing for a mail server of somebody else. The others move the mail, or say who may send for the domain:
/// a new SPF or DMARC line would have the mail of the old provider refused, and the names for mail programs would send them to our server.
pub(crate) const fn leaves_the_mail(role: Role) -> bool {
    match role {
        Role::Address | Role::Dkim | Role::TlsReport => true,
        Role::MailExchanger | Role::Spf | Role::Dmarc | Role::Alias | Role::Service => false,
    }
}

/// The lines as a person copies them and as they are written: the planned ones, but an SPF line that is there already is completed and not
/// replaced. Made anew of each look, so a sender that the person took out of the line is not wanted for good. While the mail arrives at
/// somebody else, the lines that would move it are left out until a person says so.
#[must_use]
pub fn to_have(records: &[Expected], mail: MailMove) -> Vec<Expected> {
    let mut lines = records.to_vec();
    match (mail_today(records), mail) {
        (MailToday::Elsewhere(_), MailMove::NotYet) => lines.retain(|line| leaves_the_mail(line.role) && !(line.role == Role::Address && matches!(line.state, State::Wrong(_)))),
        (MailToday::Elsewhere(_), MailMove::Now) | (MailToday::NotKnown | MailToday::Nowhere | MailToday::Here, _) => {}
    }
    for line in lines.iter_mut().filter(|line| line.role == Role::Spf) {
        if let State::Wrong(found) = &line.state {
            if let Some(whole) = with_what_is_there(&line.value, std::slice::from_ref(found)) {
                line.value = whole;
            }
        }
    }
    lines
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

/// A record that is already there and that the lines we add would not replace. Providers differ
/// (GoDaddy replaces what the template says it may, Cloudflare ignores `txtConflictMatchingMode`
/// and `essential`), so the app shows these before it opens a link, and the user decides.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    pub role: Role,
    /// The whole name.
    pub fqdn: String,
    pub kind: Kind,
    /// What is there now.
    pub existing: Vec<String>,
    /// What we would add.
    pub wanted: String,
}

impl Conflict {
    /// The row to show: which name, what is there, what comes in addition.
    #[must_use]
    pub fn words(&self) -> Words {
        let key = match self.role {
            Role::Dmarc => "azworkspace-conflict-dmarc",
            Role::TlsReport => "azworkspace-conflict-tls-report",
            Role::MailExchanger => "azworkspace-conflict-mail-exchanger",
            Role::Address => "azworkspace-conflict-address",
            Role::Dkim => "azworkspace-conflict-dkim",
            Role::Spf => "azworkspace-conflict-spf",
            Role::Alias => "azworkspace-conflict-alias",
            Role::Service => "azworkspace-conflict-service",
        };
        Words::new(key).arg("name", &self.fqdn).arg("found", self.existing.join(" | ")).arg("wanted", &self.wanted)
    }
}

/// What a scan for conflicts found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Conflicts {
    pub found: Vec<Conflict>,
    /// Names DNS could not be asked about: no verdict for these.
    pub could_not_ask: Vec<String>,
}

/// A TXT value as it is compared: no quotes, no white space, lower case.
fn same_text(a: &str, b: &str) -> bool {
    let clean = |t: &str| t.chars().filter(|c| !c.is_whitespace() && *c != '"').collect::<String>().to_ascii_lowercase();
    clean(a) == clean(b)
}

/// Looks at the names of `records` before anything is added and lists what is there already and
/// differs from what we would add. One of the same value is no conflict: nothing changes.
///
/// SPF is not here: providers merge it into the one record (`SPFM`); a second SPF record is found
/// afterwards by [`verify`]. A missing record is no conflict either. Address and mail exchanger
/// rows count only when the name holds other values than ours.
pub fn conflicts(dns: &dyn DnsLookup, records: &[Expected]) -> Conflicts {
    let mut scan = Conflicts::default();
    let mut asked: Vec<(&str, Kind)> = Vec::new();
    for record in records {
        if record.role == Role::Spf || asked.contains(&(record.fqdn.as_str(), record.kind)) {
            continue;
        }
        asked.push((record.fqdn.as_str(), record.kind));
        // Every record we want at this name and type: two servers, two addresses, no conflict between them.
        let ours: Vec<&Expected> = records.iter().filter(|r| r.fqdn == record.fqdn && r.kind == record.kind).collect();
        let existing = match dns.lookup(&record.fqdn, record.kind) {
            Ok(existing) => existing,
            Err(_) => {
                scan.could_not_ask.push(record.fqdn.clone());
                continue;
            }
        };
        let prefix = match record.role {
            Role::Dmarc => Some("v=DMARC1"),
            Role::TlsReport => Some("v=TLSRPTv1"),
            Role::Dkim => Some("v=DKIM1"),
            _ => None,
        };
        let others: Vec<String> = match prefix {
            Some(prefix) => txt_starting(&existing, prefix).into_iter().map(str::to_string).collect(),
            None => existing,
        };
        let is_ours = |value: &str| {
            ours.iter().any(|r| match record.role {
                Role::Address => same_address(value, &r.value),
                Role::Dkim => dkim_public_key(value) == dkim_public_key(&r.value),
                // a lookup that cannot read the data says only that a record is there: it is taken as ours
                Role::Service => value == SRV_PRESENT || srv_fields(value) == srv_fields(&r.value),
                _ => same_text(value, &r.value),
            })
        };
        if others.iter().any(|value| !is_ours(value)) {
            scan.found.push(Conflict { role: record.role, fqdn: record.fqdn.clone(), kind: record.kind, existing: others, wanted: record.value.clone() });
        }
    }
    scan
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

/// Whether the certificate of the mail host can be asked for: its name points to our server. No other line counts for that.
#[must_use]
pub fn host_ready(records: &[Expected]) -> bool {
    !records.is_empty() && records.iter().filter(|record| record.role == Role::Address).all(|record| record.state == State::Found)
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
            } else if r.kind == Kind::Srv {
                let (priority, rest) = split_srv(&r.value);
                (rest, priority)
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
