//! DNS lookups through the `microdns` crate (0.2), behind the [`DnsLookup`] seam.
//!
//! microdns 0.2 sends the query over UDP with a random id and EDNS0, ignores every answer that
//! does not repeat the id and the question, asks again over TCP when an answer is cut, follows
//! CNAME chains and reads A, AAAA, NS, CNAME, PTR, MX and TXT records. This module only maps its
//! answers to the text values of the seam and its errors to words, and cuts what an answer may
//! hold to the caps of [`Limits`].
//!
//! `Ok(vec![])` means "asked, and the name has no such record" (NXDOMAIN or an empty answer).
//! `Err(..)` means "could not ask": a caller must not call a record missing then.

use std::{net::SocketAddr, time::Duration};

use microdns::{RecordType, Resolver, ResolverConfig};
use serde::{Deserialize, Serialize};

use crate::{
    limits::Limits,
    words::{Outcome, Words},
};

/// The record types the workspace asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Kind {
    A,
    Aaaa,
    Ns,
    Cname,
    Ptr,
    Mx,
    Txt,
    /// A service record (RFC 2782). The data is `priority weight port target`.
    Srv,
}

impl Kind {
    /// The type number on the wire.
    #[must_use]
    pub const fn code(self) -> u16 {
        match self {
            Kind::A => 1,
            Kind::Ns => 2,
            Kind::Cname => 5,
            Kind::Ptr => 12,
            Kind::Mx => 15,
            Kind::Txt => 16,
            Kind::Aaaa => 28,
            Kind::Srv => 33,
        }
    }

    /// The type as a zone file spells it.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Kind::A => "A",
            Kind::Aaaa => "AAAA",
            Kind::Ns => "NS",
            Kind::Cname => "CNAME",
            Kind::Ptr => "PTR",
            Kind::Mx => "MX",
            Kind::Txt => "TXT",
            Kind::Srv => "SRV",
        }
    }
}

/// Asks DNS for the records of one name. The values are text: an IPv4 or IPv6 address, a name
/// in lower case without the trailing dot, `10 mail.example.org` for MX, the joined strings of
/// a TXT record.
pub trait DnsLookup: Send + Sync {
    /// The records of `kind` at `name`; empty when there are none.
    ///
    /// # Errors
    ///
    /// When the name is no domain name, or no server answered.
    fn lookup(&self, name: &str, kind: Kind) -> Outcome<Vec<String>>;
}

/// `name` as DNS wants it: lower case, no trailing dot, labels of letters, digits, hyphens and
/// underscores (`_dmarc`), at most the lengths of `limits`.
///
/// # Errors
///
/// `azworkspace-dns-name-invalid` with the name.
pub fn normalize_name(name: &str, limits: &Limits) -> Outcome<String> {
    let cleaned = name.trim().trim_end_matches('.').to_ascii_lowercase();
    let bad = || Words::new("azworkspace-dns-name-invalid").arg("name", name.trim());
    if cleaned.is_empty() || cleaned.chars().count() > limits.domain_chars {
        return Err(bad());
    }
    for label in cleaned.split('.') {
        let fine = !label.is_empty()
            && label.len() <= limits.label_chars
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
        if !fine {
            return Err(bad());
        }
    }
    Ok(cleaned)
}

/// The type of microdns that asks for `kind`.
pub(crate) const fn record_type(kind: Kind) -> RecordType {
    match kind {
        Kind::A => RecordType::A,
        Kind::Aaaa => RecordType::AAAA,
        Kind::Ns => RecordType::NS,
        Kind::Cname => RecordType::CNAME,
        Kind::Ptr => RecordType::PTR,
        Kind::Mx => RecordType::MX,
        Kind::Txt => RecordType::TXT,
        Kind::Srv => RecordType::SRV,
    }
}

/// What a lookup that cannot read the data of an SRV record gives for each record that is there:
/// it says that a record is there and not what it holds. The lookup of microdns (0.2.1 and later)
/// reads the data, so [`MicroDns`] gives the real text (`0 1 993 mail.example.org`); this text is
/// for stand-ins and for other lookups. [`crate::dns_records::verify`] takes a record with this
/// text as found; a lookup that gives the real text is compared with the wanted one.
pub const SRV_PRESENT: &str = "(present)";

/// `text` cut to at most `cap` bytes, at a character boundary.
pub(crate) fn cut_text(text: &str, cap: usize) -> String {
    if text.len() <= cap {
        return text.to_string();
    }
    let mut end = cap;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}

/// The words for an error of microdns that is not "the name is not there".
pub(crate) fn error_words(error: &microdns::Error, name: &str, servers: &str) -> Words {
    use microdns::Error;
    match error {
        Error::InvalidName => Words::new("azworkspace-dns-name-invalid").arg("name", name),
        Error::MalformedPacket | Error::Mismatch | Error::CnameLoop | Error::CnameChainTooLong => {
            Words::new("azworkspace-dns-answer-malformed")
        }
        Error::ServFail => Words::new("azworkspace-dns-server-error").arg("code", 2u16),
        Error::ServerError(code) => Words::new("azworkspace-dns-server-error").arg("code", *code),
        Error::Truncated => Words::new("azworkspace-dns-truncated").arg("name", name),
        // A timeout, a refused connection, an empty list of servers: nobody answered.
        _ => Words::new("azworkspace-dns-unreachable").arg("server", servers),
    }
}

/// An SRV record as text: `priority weight port target`, the target in lower case without the
/// trailing dot. The root target (the domain says that it does not offer the service, RFC 2782)
/// is a single dot: `0 0 0 .`.
fn srv_text(record: &microdns::SrvRecord) -> String {
    let target = if record.is_unavailable() { ".".to_string() } else { record.target.trim_end_matches('.').to_ascii_lowercase() };
    format!("{} {} {} {}", record.priority, record.weight, record.port, target)
}

/// The values of one answer as the seam wants them: addresses, lower-case names without the
/// trailing dot, `10 mail.example.org` for MX, the joined strings of a TXT record.
fn values_of(found: &microdns::Lookup, kind: Kind, limits: &Limits) -> Vec<String> {
    let mut values: Vec<String> = match kind {
        Kind::Txt => found.txt().iter().map(|text| cut_text(text, limits.dns_txt_bytes)).collect(),
        Kind::A | Kind::Aaaa => found.values(),
        // The lowest preference first: the order a mail server tries them in.
        Kind::Mx => found
            .mx()
            .into_iter()
            .map(|mx| format!("{} {}", mx.priority, mx.server.trim_end_matches('.').to_ascii_lowercase()))
            .collect(),
        // In the order to try them: the lowest priority first, then the highest weight.
        Kind::Srv => found.srv().iter().map(srv_text).collect(),
        Kind::Ns | Kind::Cname | Kind::Ptr => found
            .values()
            .into_iter()
            .map(|value| value.trim_end_matches('.').to_ascii_lowercase())
            .collect(),
    };
    values.truncate(limits.dns_records_per_answer);
    values
}

/// One server of the list: an address with or without a port, or a bracketed IPv6 address.
pub(crate) fn parse_server(text: &str) -> Option<SocketAddr> {
    let text = text.trim();
    microdns::parse_server_address(text).or_else(|| {
        let inner = text.strip_prefix('[')?.strip_suffix(']')?;
        inner.parse::<std::net::IpAddr>().ok().map(|ip| SocketAddr::new(ip, 53))
    })
}

/// The resolvers of microdns: the public ones by default, or the list the owner of the
/// workspace names.
#[derive(Clone, Debug)]
pub struct MicroDns {
    /// The servers to ask, in order: IP addresses (`1.1.1.1`, `[2606:4700:4700::1111]`), port 53
    /// unless one is written (`127.0.0.1:5353`). An entry that is no address is left out.
    pub servers: Vec<String>,
    /// Seconds to wait for one attempt; a server is asked twice before the next one.
    pub timeout_secs: u64,
    /// The caps of what an answer may hold.
    pub limits: Limits,
    /// Ask the servers to resolve the name for us (the RD flag). Off for the authoritative
    /// servers of a zone: they know nothing outside it.
    pub recursion: bool,
}

impl Default for MicroDns {
    fn default() -> MicroDns {
        MicroDns {
            servers: microdns::DEFAULT_DNS_SERVERS.iter().map(|s| (*s).to_string()).collect(),
            timeout_secs: 3,
            limits: Limits::default(),
            recursion: true,
        }
    }
}

impl MicroDns {
    /// Asks `servers` instead of the public resolvers.
    #[must_use]
    pub fn with_servers(servers: Vec<String>) -> MicroDns {
        MicroDns { servers, ..MicroDns::default() }
    }

    /// Asks `servers` directly, as the authoritative servers of a zone: no recursion.
    #[must_use]
    pub fn direct(servers: Vec<String>) -> MicroDns {
        MicroDns { recursion: false, ..MicroDns::with_servers(servers) }
    }

    /// The servers as socket addresses; the ones that are no address are left out. An IPv6 address
    /// may be written in brackets with no port (`[::1]`).
    #[must_use]
    pub fn addresses(&self) -> Vec<SocketAddr> {
        self.servers.iter().filter_map(|server| parse_server(server)).collect()
    }

    /// The resolver of microdns for this list of servers.
    #[must_use]
    pub fn resolver(&self) -> Resolver {
        let mut config = if self.recursion { ResolverConfig::new(self.addresses()) } else { ResolverConfig::direct(self.addresses()) };
        config.timeout = Duration::from_secs(self.timeout_secs.max(1));
        Resolver::new(config)
    }
}

impl DnsLookup for MicroDns {
    fn lookup(&self, name: &str, kind: Kind) -> Outcome<Vec<String>> {
        let name = normalize_name(name, &self.limits)?;
        match self.resolver().lookup(&name, record_type(kind)) {
            Ok(found) => Ok(values_of(&found, kind, &self.limits)),
            Err(error) if error.is_missing() => Ok(Vec::new()),
            Err(error) => Err(error_words(&error, &name, &self.servers.join(", "))),
        }
    }
}

/// A resolver with answers written down: the stand-in of the unit tests, of the `--sample` run
/// and of the scenarios, where nobody may ask the real DNS.
#[derive(Clone, Debug, Default)]
pub struct StaticDns {
    answers: std::collections::HashMap<(String, Kind), Vec<String>>,
    /// Answer every question with "could not ask".
    pub down: bool,
}

impl StaticDns {
    /// A resolver that knows nothing: every name has no records.
    #[must_use]
    pub fn new() -> StaticDns {
        StaticDns::default()
    }

    /// The records of `kind` at `name` are `values` from now on.
    pub fn set(&mut self, name: &str, kind: Kind, values: &[&str]) {
        let key = (name.trim_end_matches('.').to_ascii_lowercase(), kind);
        self.answers.insert(key, values.iter().map(|v| (*v).to_string()).collect());
    }

    /// The same, in builder form.
    #[must_use]
    pub fn with(mut self, name: &str, kind: Kind, values: &[&str]) -> StaticDns {
        self.set(name, kind, values);
        self
    }
}

impl DnsLookup for StaticDns {
    fn lookup(&self, name: &str, kind: Kind) -> Outcome<Vec<String>> {
        if self.down {
            return Err(Words::new("azworkspace-dns-unreachable").arg("server", "stand-in"));
        }
        let name = normalize_name(name, &Limits::default())?;
        Ok(self.answers.get(&(name, kind)).cloned().unwrap_or_default())
    }
}
