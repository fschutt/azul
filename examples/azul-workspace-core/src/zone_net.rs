//! Asking the servers of a zone, one by one, whether the records are there.
//!
//! A redirect or a report from a provider proves nothing. What counts is what the zone's own name
//! servers (the ones named in its NS records) answer, asked directly and without recursion. This
//! module finds those servers, asks each of them for every record (servers in parallel, a dead one
//! costs one probe, not one wait per record), and says which of them answered.
//!
//! It works against any authoritative server: the real ones, the test server of the testbeds, or a
//! server the user names by address for a zone that is not delegated yet.
//!
//! The network is a seam ([`ZoneNet`]) so the unit tests ask written-down answers. The real one is
//! [`MicroNet`], on the `microdns` crate.

use std::{
    net::{IpAddr, SocketAddr},
    thread,
};

use crate::{
    dns::{error_words, normalize_name, parse_server, DnsLookup, Kind, MicroDns},
    dns_records::{verify, Expected, State},
    words::{Outcome, Words},
};

/// Name servers of one zone that are asked: the most one delegation names that the app reads.
pub const MAX_SERVERS: usize = 16;
/// Addresses the user may name in the box "a name server I name".
pub const MAX_NAMED: usize = 8;

/// A name server and where it answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerEntry {
    /// The name from the NS record (or the address, for a resolver or a named server).
    pub host: String,
    /// Its addresses with the port to ask. Empty: the NS record names a host that has no address.
    pub addresses: Vec<SocketAddr>,
}

/// Who is asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CheckSource {
    /// The name servers named in the NS records of the zone.
    ZoneServers,
    /// The public resolvers: what the world sees, caches included.
    PublicResolvers,
    /// Servers the user names by address (a zone that is not delegated yet).
    Named(Vec<SocketAddr>),
}

impl CheckSource {
    /// Whether the servers are asked to resolve for us. Authoritative servers are not.
    #[must_use]
    pub fn recursion(&self) -> bool {
        matches!(self, CheckSource::PublicResolvers)
    }
}

/// The network of the zone check.
pub trait ZoneNet: Send + Sync {
    /// The name servers of `zone`, with their addresses.
    ///
    /// # Errors
    ///
    /// The zone is not delegated, has no reachable server, or the question could not be asked.
    fn name_servers(&self, zone: &str) -> Outcome<Vec<ServerEntry>>;

    /// A lookup that asks exactly `addresses`, in order. With `recursion`, the servers are asked to
    /// resolve for us (resolvers); without it they are asked as authoritative servers.
    fn ask(&self, addresses: &[SocketAddr], recursion: bool) -> Box<dyn DnsLookup>;

    /// The public resolvers.
    fn public_servers(&self) -> Vec<ServerEntry>;
}

/// The real network: the `microdns` crate.
#[derive(Clone, Debug, Default)]
pub struct MicroNet {
    /// The resolver that finds the delegation of a zone (and the base of the settings: timeout and
    /// limits).
    pub resolver: MicroDns,
    /// Ask the name servers on this port instead of 53. For the test server of the testbeds.
    pub port: Option<u16>,
}

impl ZoneNet for MicroNet {
    fn name_servers(&self, zone: &str) -> Outcome<Vec<ServerEntry>> {
        let zone = normalize_name(zone, &self.resolver.limits)?;
        match self.resolver.resolver().find_delegation(&zone) {
            Ok(delegation) => Ok(delegation
                .servers
                .iter()
                .take(MAX_SERVERS)
                .map(|server| ServerEntry {
                    host: server.host.trim_end_matches('.').to_ascii_lowercase(),
                    addresses: server.addresses.iter().map(|ip| SocketAddr::new(*ip, self.port.unwrap_or(53))).collect(),
                })
                .collect()),
            Err(error) if matches!(error, microdns::Error::NoServers) => Err(Words::new("azworkspace-zone-no-servers").arg("zone", zone)),
            Err(error) if error.is_missing() => Err(Words::new("azworkspace-zone-not-delegated").arg("zone", zone)),
            Err(error) => Err(error_words(&error, &zone, &self.resolver.servers.join(", "))),
        }
    }

    fn ask(&self, addresses: &[SocketAddr], recursion: bool) -> Box<dyn DnsLookup> {
        Box::new(MicroDns { servers: addresses.iter().map(SocketAddr::to_string).collect(), recursion, ..self.resolver.clone() })
    }

    fn public_servers(&self) -> Vec<ServerEntry> {
        microdns::DEFAULT_DNS_SERVERS
            .iter()
            .filter_map(|text| parse_server(text))
            .map(|address| ServerEntry { host: address.ip().to_string(), addresses: vec![address] })
            .collect()
    }
}

/// The addresses a user typed ("203.0.113.5, 2001:db8::1, 192.0.2.7:5353"): the ones that are
/// addresses, at most [`MAX_NAMED`], and a line for each one that is not.
#[must_use]
pub fn parse_named(text: &str) -> (Vec<SocketAddr>, Vec<Words>) {
    let mut out: Vec<SocketAddr> = Vec::new();
    let mut problems: Vec<Words> = Vec::new();
    for part in text.split([',', ';', ' ', '\n', '\t', '\r']).map(str::trim).filter(|p| !p.is_empty()) {
        if out.len() >= MAX_NAMED {
            problems.push(Words::new("azworkspace-adv-servers-capped").arg("max", MAX_NAMED));
            break;
        }
        // A bare IPv6 address has colons of its own: take it whole before a port is looked for.
        let parsed = part.parse::<IpAddr>().ok().map(|ip| SocketAddr::new(ip, 53)).or_else(|| parse_server(part));
        match parsed {
            Some(address) if !address.ip().is_unspecified() && !address.ip().is_multicast() && address.port() != 0 => {
                if !out.contains(&address) {
                    out.push(address);
                }
            }
            _ => problems.push(Words::new("azworkspace-adv-server-invalid").arg("text", part.chars().take(60).collect::<String>())),
        }
    }
    (out, problems)
}

/// What one server said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerResult {
    pub host: String,
    pub addresses: Vec<SocketAddr>,
    /// The server answered at least one question (an empty answer is an answer).
    pub answered: bool,
    /// How many of the records it holds with the wanted value.
    pub found: usize,
    pub total: usize,
    /// Why it did not answer.
    pub error: Option<Words>,
}

/// The result of asking all servers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZoneCheck {
    pub servers: Vec<ServerResult>,
    /// The records with the state the servers agree on (see [`combine`]).
    pub records: Vec<Expected>,
    /// Why no server could be asked at all.
    pub problem: Option<Words>,
}

/// One state out of the states of several servers. A server with no verdict (it did not answer, or
/// the question was not asked) does not count. When none has a verdict: `CouldNotAsk`. When all of
/// them say `Found`: `Found`. Otherwise the first one that says something else, so a record that
/// one of two servers still lacks is not green.
#[must_use]
pub fn combine(states: &[State]) -> State {
    let verdicts: Vec<&State> = states.iter().filter(|s| !matches!(s, State::CouldNotAsk | State::Waiting)).collect();
    if verdicts.is_empty() {
        return State::CouldNotAsk;
    }
    match verdicts.iter().find(|s| ***s != State::Found) {
        Some(other) => (**other).clone(),
        None => State::Found,
    }
}

/// What asking one server gave: its result and the state of every record.
struct Asked {
    result: ServerResult,
    states: Vec<State>,
}

fn ask_server(net: &dyn ZoneNet, entry: &ServerEntry, zone: &str, records: &[Expected], recursion: bool) -> Asked {
    let total = records.len();
    let none_answered = |error: Option<Words>| Asked {
        result: ServerResult { host: entry.host.clone(), addresses: entry.addresses.clone(), answered: false, found: 0, total, error },
        states: vec![State::CouldNotAsk; total],
    };
    if entry.addresses.is_empty() {
        return none_answered(Some(Words::new("azworkspace-zone-server-no-address").arg("host", &entry.host)));
    }
    let dns = net.ask(&entry.addresses, recursion);
    // One probe first: a dead server then costs one wait, not one per record.
    if let Err(why) = dns.lookup(zone, Kind::Ns) {
        return none_answered(Some(why));
    }
    let mut mine: Vec<Expected> = records.to_vec();
    verify(dns.as_ref(), &mut mine);
    let answered = mine.iter().any(|r| r.state != State::CouldNotAsk);
    let found = mine.iter().filter(|r| r.state == State::Found).count();
    Asked {
        result: ServerResult { host: entry.host.clone(), addresses: entry.addresses.clone(), answered, found, total, error: None },
        states: mine.into_iter().map(|r| r.state).collect(),
    }
}

/// The servers of `source` for `zone`.
///
/// # Errors
///
/// The zone's servers cannot be found (for `ZoneServers`).
pub fn servers_of(net: &dyn ZoneNet, zone: &str, source: &CheckSource) -> Outcome<Vec<ServerEntry>> {
    match source {
        CheckSource::ZoneServers => net.name_servers(zone),
        CheckSource::PublicResolvers => Ok(net.public_servers()),
        CheckSource::Named(addresses) => Ok(addresses.iter().map(|a| ServerEntry { host: a.ip().to_string(), addresses: vec![*a] }).collect()),
    }
}

/// Asks every server of `source` for every record and combines what they say.
///
/// A server that cannot be reached is listed with its reason and left out of the verdict.
#[must_use]
pub fn check_zone(net: &dyn ZoneNet, zone: &str, records: &[Expected], source: &CheckSource) -> ZoneCheck {
    let zone = zone.trim().trim_end_matches('.').to_ascii_lowercase();
    let entries = match servers_of(net, &zone, source) {
        Ok(entries) => entries,
        Err(why) => {
            let mut unknown = records.to_vec();
            for record in &mut unknown {
                record.state = State::CouldNotAsk;
            }
            return ZoneCheck { servers: Vec::new(), records: unknown, problem: Some(why) };
        }
    };
    let recursion = source.recursion();
    let asked: Vec<Asked> = thread::scope(|scope| {
        let handles: Vec<_> = entries
            .iter()
            .map(|entry| {
                let zone = zone.as_str();
                thread::Builder::new().spawn_scoped(scope, move || ask_server(net, entry, zone, records, recursion)).ok()
            })
            .collect();
        handles
            .into_iter()
            .zip(&entries)
            .map(|(handle, entry)| match handle {
                Some(handle) => handle.join().unwrap_or_else(|_| Asked {
                    result: ServerResult { host: entry.host.clone(), addresses: entry.addresses.clone(), answered: false, found: 0, total: records.len(), error: Some(Words::new("azworkspace-zone-ask-failed")) },
                    states: vec![State::CouldNotAsk; records.len()],
                }),
                // No thread could be made: ask in this one.
                None => ask_server(net, entry, &zone, records, recursion),
            })
            .collect()
    });
    let mut combined = records.to_vec();
    for (index, record) in combined.iter_mut().enumerate() {
        let states: Vec<State> = asked.iter().filter_map(|a| a.states.get(index).cloned()).collect();
        record.state = if asked.is_empty() { State::CouldNotAsk } else { combine(&states) };
    }
    let problem = if asked.is_empty() { Some(Words::new("azworkspace-zone-no-servers").arg("zone", &zone)) } else { None };
    ZoneCheck { servers: asked.into_iter().map(|a| a.result).collect(), records: combined, problem }
}
