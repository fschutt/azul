//! DNS lookups through the `microdns` crate, behind the [`DnsLookup`] seam.
//!
//! microdns sends the query over UDP and hands back the raw answer packet; it reads A, AAAA and
//! MX records only. This module reads the rest (TXT, NS, CNAME, PTR) out of the same packet with
//! a reader of its own: every name read follows compression pointers at most [`MAX_JUMPS`] times,
//! every length is checked against the packet, and nothing in an answer can make it panic or loop.
//! When a server cuts its answer to fit UDP (the TC bit), the question is asked again over TCP.
//!
//! `Ok(vec![])` means "asked, and the name has no such record" (NXDOMAIN or an empty answer).
//! `Err(..)` means "could not ask": a caller must not call a record missing then.

use std::{
    io::{Read, Write},
    net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream, ToSocketAddrs},
    time::Duration,
};

use serde::{Deserialize, Serialize};

use crate::{
    limits::Limits,
    words::{Outcome, Words},
};

/// How many compression pointers one name may follow.
pub const MAX_JUMPS: usize = 16;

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
            && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
        if !fine {
            return Err(bad());
        }
    }
    Ok(cleaned)
}

/// What one answer packet says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decoded {
    /// The values of the wanted type.
    pub records: Vec<String>,
    /// The server cut the answer (TC): ask again over TCP.
    pub truncated: bool,
    /// The name does not exist.
    pub nxdomain: bool,
}

fn malformed() -> Words {
    Words::new("azworkspace-dns-answer-malformed")
}

/// Reads the name at `start`: the name in lower case and the position after it in the packet
/// (after the first pointer, when there is one).
fn read_name(buf: &[u8], start: usize) -> Option<(String, usize)> {
    let mut pos = start;
    let mut after: Option<usize> = None;
    let mut jumps = 0usize;
    let mut name = String::new();
    loop {
        let len = usize::from(*buf.get(pos)?);
        if len == 0 {
            return Some((name, after.unwrap_or(pos + 1)));
        }
        if len & 0xC0 == 0xC0 {
            let low = usize::from(*buf.get(pos + 1)?);
            if after.is_none() {
                after = Some(pos + 2);
            }
            jumps += 1;
            if jumps > MAX_JUMPS {
                return None;
            }
            pos = ((len & 0x3F) << 8) | low;
            continue;
        }
        if len & 0xC0 != 0 {
            return None;
        }
        let label = buf.get(pos + 1..pos + 1 + len)?;
        if !name.is_empty() {
            name.push('.');
        }
        name.push_str(&String::from_utf8_lossy(label).to_ascii_lowercase());
        if name.len() > 255 {
            return None;
        }
        pos += 1 + len;
    }
}

fn be16(buf: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*buf.get(at)?, *buf.get(at + 1)?]))
}

/// The value of one record's data (`start..end` of the packet), as text.
fn read_rdata(buf: &[u8], start: usize, end: usize, kind: Kind, limits: &Limits) -> Option<String> {
    let data = buf.get(start..end)?;
    match kind {
        Kind::A => {
            let octets: [u8; 4] = data.try_into().ok()?;
            Some(Ipv4Addr::from(octets).to_string())
        }
        Kind::Aaaa => {
            let octets: [u8; 16] = data.try_into().ok()?;
            Some(Ipv6Addr::from(octets).to_string())
        }
        Kind::Ns | Kind::Cname | Kind::Ptr => read_name(buf, start).map(|(name, _)| name),
        Kind::Mx => {
            if data.len() < 3 {
                return None;
            }
            let preference = be16(buf, start)?;
            let (exchange, _) = read_name(buf, start + 2)?;
            Some(format!("{preference} {exchange}"))
        }
        Kind::Txt => {
            let mut joined = Vec::new();
            let mut at = 0usize;
            while at < data.len() {
                let len = usize::from(data[at]);
                let piece = data.get(at + 1..at + 1 + len)?;
                joined.extend_from_slice(piece);
                at += 1 + len;
                if joined.len() > limits.dns_txt_bytes {
                    joined.truncate(limits.dns_txt_bytes);
                    break;
                }
            }
            Some(String::from_utf8_lossy(&joined).into_owned())
        }
    }
}

/// Reads an answer packet for a question of `kind` about `asked` (when given: an answer to
/// another name is refused).
///
/// # Errors
///
/// `azworkspace-dns-answer-malformed` for a packet that is cut or lies about its lengths, a
/// question that is not the one asked, or a server error other than "no such name".
pub fn decode(packet: &[u8], kind: Kind, asked: Option<&str>, limits: &Limits) -> Outcome<Decoded> {
    let truncated = packet.get(2).is_some_and(|flags| flags & 0x02 != 0);
    let header = match microdns::parse_dns_header(packet) {
        Ok(header) => header,
        Err(microdns::Error::ServerError(3)) => {
            return Ok(Decoded { records: Vec::new(), truncated, nxdomain: true });
        }
        Err(microdns::Error::ServerError(code)) => {
            return Err(Words::new("azworkspace-dns-server-error").arg("code", code));
        }
        Err(_) => return Err(malformed()),
    };
    let mut pos = 12usize;
    for index in 0..header.questions.min(8) {
        let (name, next) = read_name(packet, pos).ok_or_else(malformed)?;
        if next + 4 > packet.len() {
            return Err(malformed());
        }
        if index == 0 {
            if let Some(asked) = asked {
                if name != asked {
                    return Err(malformed());
                }
            }
        }
        pos = next + 4;
    }
    let mut records = Vec::new();
    for _ in 0..header.answers.min(1024) {
        let (_, next) = read_name(packet, pos).ok_or_else(malformed)?;
        let rr_kind = be16(packet, next).ok_or_else(malformed)?;
        let class = be16(packet, next + 2).ok_or_else(malformed)?;
        let length = usize::from(be16(packet, next + 8).ok_or_else(malformed)?);
        let start = next + 10;
        let end = start + length;
        if end > packet.len() {
            return Err(malformed());
        }
        if rr_kind == kind.code() && class == 1 && records.len() < limits.dns_records_per_answer {
            records.push(read_rdata(packet, start, end, kind, limits).ok_or_else(malformed)?);
        }
        pos = end;
    }
    Ok(Decoded { records, truncated, nxdomain: false })
}

/// One question over TCP to `server` (two length bytes, then the packet, both ways).
///
/// # Errors
///
/// `azworkspace-dns-unreachable` when the server cannot be reached or answers nothing.
pub fn tcp_exchange(server: SocketAddr, query: &[u8], timeout: Duration) -> Outcome<Vec<u8>> {
    let unreachable = || Words::new("azworkspace-dns-unreachable").arg("server", server);
    let mut stream = TcpStream::connect_timeout(&server, timeout).map_err(|_| unreachable())?;
    stream.set_read_timeout(Some(timeout)).map_err(|_| unreachable())?;
    stream.set_write_timeout(Some(timeout)).map_err(|_| unreachable())?;
    let length = u16::try_from(query.len()).map_err(|_| malformed())?;
    stream.write_all(&length.to_be_bytes()).map_err(|_| unreachable())?;
    stream.write_all(query).map_err(|_| unreachable())?;
    let mut size = [0u8; 2];
    stream.read_exact(&mut size).map_err(|_| unreachable())?;
    let mut answer = vec![0u8; usize::from(u16::from_be_bytes(size))];
    stream.read_exact(&mut answer).map_err(|_| unreachable())?;
    Ok(answer)
}

/// The resolvers of microdns: the public ones by default, or the list the owner of the
/// workspace names.
#[derive(Clone, Debug)]
pub struct MicroDns {
    /// The servers to ask, in order: IP addresses (`1.1.1.1`, `[2606:4700:4700::1111]`), port 53.
    pub servers: Vec<String>,
    /// Seconds to wait for one server.
    pub timeout_secs: u64,
    /// The caps of what an answer may hold.
    pub limits: Limits,
}

impl Default for MicroDns {
    fn default() -> MicroDns {
        MicroDns {
            servers: microdns::DEFAULT_DNS_SERVERS.iter().map(|s| (*s).to_string()).collect(),
            timeout_secs: 4,
            limits: Limits::default(),
        }
    }
}

impl MicroDns {
    /// Asks `servers` instead of the public resolvers.
    #[must_use]
    pub fn with_servers(servers: Vec<String>) -> MicroDns {
        MicroDns { servers, ..MicroDns::default() }
    }

    /// The same question over TCP, to the first server that answers.
    fn ask_over_tcp(&self, name: &str, kind: Kind) -> Option<Outcome<Decoded>> {
        let query = microdns::build_dns_query(name, kind.code()).ok()?;
        let timeout = Duration::from_secs(self.timeout_secs.max(1));
        for server in &self.servers {
            let Some(address) = format!("{server}:53").to_socket_addrs().ok().and_then(|mut a| a.next()) else {
                continue;
            };
            if let Ok(packet) = tcp_exchange(address, &query, timeout) {
                return Some(decode(&packet, kind, Some(name), &self.limits));
            }
        }
        None
    }
}

impl DnsLookup for MicroDns {
    fn lookup(&self, name: &str, kind: Kind) -> Outcome<Vec<String>> {
        let name = normalize_name(name, &self.limits)?;
        let config = microdns::DnsConfig { servers: self.servers.clone(), timeout: self.timeout_secs };
        let packet = microdns::lookup_dns_records(&name, kind.code(), Some(config))
            .map_err(|_| Words::new("azworkspace-dns-unreachable").arg("server", self.servers.join(", ")))?;
        let decoded = decode(&packet, kind, Some(&name), &self.limits)?;
        if !decoded.truncated {
            return Ok(decoded.records);
        }
        match self.ask_over_tcp(&name, kind) {
            Some(Ok(whole)) => Ok(whole.records),
            _ if !decoded.records.is_empty() => Ok(decoded.records),
            _ => Err(Words::new("azworkspace-dns-truncated").arg("name", name)),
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
