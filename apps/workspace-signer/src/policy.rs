//! What the signer signs, and what it refuses. A signature on our link makes a provider show "Azlin
//! Workspace" on its consent page. A signer that signs anything would let a stranger show that page
//! with an MX record that points at the stranger's server. So the signer signs only a link that
//! our app could have built:
//!
//! - the query is in the exact form [`azworkspace_core::domain_connect::apply_query`] writes (sorted
//!   by name, encoded like Python's `urlencode`), so that what is signed is what is sent;
//! - the names of the parameters are those of one of our three templates, all of them, and no other;
//! - `redirect_uri` is the fixed return page of ours;
//! - every value is of the plain kind the template expects: a domain name, an IPv4 address, a DKIM
//!   selector, base64, one of three DMARC words, a group of the template, a short state text.
//!
//! The variable names and the groups are read from the template files of the core crate, so there
//! is one source. A template that cannot be read gives a policy that refuses everything.

use std::collections::BTreeSet;
use std::net::Ipv4Addr;

use azworkspace_core::domain_connect::{percent_encode, Service, REDIRECT_URI};

/// The longest query the signer reads: the mail template with a 4096-bit DKIM key is about 2 KB.
pub const MAX_QUERY_BYTES: usize = 4096;
/// The most parameters in a query: 6 variables and 5 base parameters make 11.
const MAX_PARAMETERS: usize = 16;
/// The longest name of a parameter.
const MAX_NAME_BYTES: usize = 32;
/// The longest `state` the signer signs.
const MAX_STATE_BYTES: usize = 128;

/// The parameters every link has, whatever the template is. `host` and `state` and `groupId` are
/// optional; `domain` and `redirect_uri` are not.
static BASE_PARAMETERS: [&str; 5] = ["domain", "host", "redirect_uri", "state", "groupId"];
/// The names that stand for the zone and the host and are never a template variable.
static RESERVED_VARIABLES: [&str; 3] = ["fqdn", "domain", "host"];
/// Our three templates.
static SERVICES: [Service; 3] = [Service::MailStalwart, Service::PagesProxy, Service::PagesProxyTwo];

/// Why a query is refused. The reason is a fixed word; no value of the query is in it, because the
/// service keeps no domain names and no addresses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub reason: &'static str,
    /// The name of the parameter the reason is about, when it is a plain short name.
    pub parameter: Option<String>,
}

impl Refusal {
    fn new(reason: &'static str) -> Refusal {
        Refusal { reason, parameter: None }
    }

    fn about(reason: &'static str, parameter: &str) -> Refusal {
        let plain = !parameter.is_empty() && parameter.len() <= MAX_NAME_BYTES && parameter.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
        Refusal { reason, parameter: plain.then(|| parameter.to_string()) }
    }
}

/// What the check found out about a query that passed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Checked {
    pub service: Service,
}

struct ServicePolicy {
    service: Service,
    /// The variables of the template: every one must be in the query, and nothing else.
    variables: BTreeSet<String>,
    /// The `groupId` values of the template's records.
    groups: BTreeSet<String>,
}

/// The allow-list. Made once, read many times.
pub struct Policy {
    services: Vec<ServicePolicy>,
}

fn variables_in(text: &str, into: &mut BTreeSet<String>) {
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('%') else { break };
        let name = &after[..end];
        if !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') && !RESERVED_VARIABLES.contains(&name) {
            into.insert(name.to_string());
        }
        rest = &after[end + 1..];
    }
}

fn read_template(service: Service) -> Option<ServicePolicy> {
    let json: serde_json::Value = serde_json::from_str(service.template()).ok()?;
    let records = json.get("records")?.as_array()?;
    let mut variables = BTreeSet::new();
    let mut groups = BTreeSet::new();
    for record in records {
        for (name, value) in record.as_object()? {
            if let Some(text) = value.as_str() {
                if name == "groupId" {
                    groups.insert(text.to_string());
                } else {
                    variables_in(text, &mut variables);
                }
            }
        }
    }
    Some(ServicePolicy { service, variables, groups })
}

impl Policy {
    /// The policy of our three templates.
    #[must_use]
    pub fn new() -> Policy {
        Policy { services: SERVICES.iter().filter_map(|s| read_template(*s)).collect() }
    }

    /// The variable names of a template (for the tests, and for the README's table).
    #[must_use]
    pub fn variables_of(&self, service: Service) -> Vec<String> {
        self.services.iter().find(|p| p.service == service).map(|p| p.variables.iter().cloned().collect()).unwrap_or_default()
    }

    /// Checks `query`: the text exactly as the app sends it, without `sig` and `key`.
    ///
    /// # Errors
    ///
    /// The reason it is not signed.
    pub fn check(&self, query: &str) -> Result<Checked, Refusal> {
        if query.is_empty() {
            return Err(Refusal::new("query-empty"));
        }
        if query.len() > MAX_QUERY_BYTES {
            return Err(Refusal::new("query-too-long"));
        }
        let pairs = read_pairs(query)?;

        let mut canonical = pairs.clone();
        canonical.sort();
        let again = canonical.iter().map(|(n, v)| format!("{}={}", percent_encode(n), percent_encode(v))).collect::<Vec<_>>().join("&");
        if again != query {
            return Err(Refusal::new("query-not-canonical"));
        }

        let value_of = |name: &str| pairs.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str());

        for (name, _) in &pairs {
            if !BASE_PARAMETERS.contains(&name.as_str()) && !self.services.iter().any(|p| p.variables.contains(name)) {
                return Err(Refusal::about("parameter-unknown", name));
            }
        }
        if value_of("redirect_uri") != Some(REDIRECT_URI) {
            return Err(Refusal::new("redirect-uri"));
        }
        let domain = value_of("domain").ok_or_else(|| Refusal::about("parameter-missing", "domain"))?;
        if !valid_domain(domain) {
            return Err(Refusal::about("value", "domain"));
        }
        if let Some(host) = value_of("host") {
            if !valid_host(host) {
                return Err(Refusal::about("value", "host"));
            }
        }
        if let Some(state) = value_of("state") {
            if !valid_state(state) {
                return Err(Refusal::about("value", "state"));
            }
        }

        let names: BTreeSet<String> = pairs.iter().map(|(n, _)| n.clone()).filter(|n| !BASE_PARAMETERS.contains(&n.as_str())).collect();
        let Some(policy) = self.services.iter().find(|p| p.variables == names) else {
            return Err(Refusal::new("no-template"));
        };
        for name in &names {
            let value = value_of(name).unwrap_or_default();
            if !valid_variable(name, value) {
                return Err(Refusal::about("value", name));
            }
        }
        if let Some(groups) = value_of("groupId") {
            if groups.is_empty() || !groups.split(',').all(|g| policy.groups.contains(g)) {
                return Err(Refusal::about("value", "groupId"));
            }
        }
        Ok(Checked { service: policy.service })
    }
}

impl Default for Policy {
    fn default() -> Policy {
        Policy::new()
    }
}

/// The parameters of a query, decoded. A pair without `=`, an empty name, a name that is too
/// long, a name twice, an escape that is not `%XX`, bytes that are not UTF-8: all refused.
fn read_pairs(query: &str) -> Result<Vec<(String, String)>, Refusal> {
    let mut pairs: Vec<(String, String)> = Vec::new();
    for pair in query.split('&') {
        if pairs.len() >= MAX_PARAMETERS {
            return Err(Refusal::new("query-too-many"));
        }
        let Some((raw_name, raw_value)) = pair.split_once('=') else {
            return Err(Refusal::new("query-form"));
        };
        if raw_name.is_empty() || raw_name.len() > MAX_NAME_BYTES {
            return Err(Refusal::new("query-form"));
        }
        let name = decode(raw_name).ok_or_else(|| Refusal::new("query-encoding"))?;
        let value = decode(raw_value).ok_or_else(|| Refusal::new("query-encoding"))?;
        if pairs.iter().any(|(n, _)| *n == name) {
            return Err(Refusal::about("parameter-twice", &name));
        }
        pairs.push((name, value));
    }
    Ok(pairs)
}

/// `%XX` and `+` as Python's `unquote_plus` reads them; `None` when an escape is broken or the
/// bytes are not UTF-8.
fn decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' => {
                let hex = bytes.get(i + 1..i + 3)?;
                let byte = u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?;
                out.push(byte);
                i += 2;
            }
            other => out.push(other),
        }
        i += 1;
    }
    String::from_utf8(out).ok()
}

fn is_label(label: &str, allow_underscore: bool) -> bool {
    !label.is_empty()
        && label.len() <= 63
        && !label.starts_with('-')
        && !label.ends_with('-')
        && label.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || (allow_underscore && b == b'_'))
}

/// A plain lower-case domain name of two labels or more (punycode for non-ASCII), whose last label
/// is not all digits (so it is no address).
fn valid_domain(name: &str) -> bool {
    let labels: Vec<&str> = name.split('.').collect();
    name.len() <= 253 && labels.len() >= 2 && labels.iter().all(|l| is_label(l, false)) && labels.last().is_some_and(|l| !l.bytes().all(|b| b.is_ascii_digit()))
}

/// A name inside the zone: labels, dots, hyphens and underscores.
fn valid_host(host: &str) -> bool {
    host.len() <= 253 && host.split('.').all(|l| is_label(l, true))
}

fn valid_state(state: &str) -> bool {
    !state.is_empty() && state.len() <= MAX_STATE_BYTES && state.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'~' | b'-'))
}

/// A public IPv4 address as the text of four numbers. The loopback, the unspecified address, the
/// multicast and broadcast addresses and the link-local range are refused. A private address is
/// not: a lab server sits behind one.
fn valid_ip(text: &str) -> bool {
    let Ok(ip) = text.parse::<Ipv4Addr>() else { return false };
    ip.to_string() == text && !(ip.is_unspecified() || ip.is_loopback() || ip.is_multicast() || ip.is_broadcast() || ip.is_link_local())
}

fn valid_selector(text: &str) -> bool {
    !text.is_empty() && text.len() <= 63 && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn valid_base64_text(text: &str, max: usize) -> bool {
    !text.is_empty() && text.len() <= max && text.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
}

/// The check of one variable of a template, by its name. A name that is not in this list is
/// refused: a new variable in a template needs its rule here, and the test that reads the
/// templates fails until it has one.
fn valid_variable(name: &str, value: &str) -> bool {
    match name {
        "ip" | "ip2" => valid_ip(value),
        "dkimselector" | "dkimedselector" => valid_selector(value),
        "dkimrsakey" => valid_base64_text(value, 1024),
        "dkimedkey" => valid_base64_text(value, 128),
        "dmarcpolicy" => matches!(value, "none" | "quarantine" | "reject"),
        _ => false,
    }
}

/// The names of the variables that [`valid_variable`] has a rule for (a test compares them with the
/// templates).
#[must_use]
pub fn ruled_variables() -> &'static [&'static str] {
    static RULED: [&str; 7] = ["dkimedkey", "dkimedselector", "dkimrsakey", "dkimselector", "dmarcpolicy", "ip", "ip2"];
    &RULED
}
