//! Asking the servers of a zone: which one answers, what they agree on, and what a dead one costs.

use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
};

use crate::{
    dns::{DnsLookup, Kind, StaticDns},
    dns_records::{mail_records, DkimAlgorithm, DkimKey, DmarcPolicy, Expected, MailSpec, State},
    words::{Outcome, Words},
    zone_net::{check_zone, combine, parse_named, servers_of, CheckSource, ServerEntry, ZoneNet, MAX_NAMED},
};

/// A network that answers from tables: the delegation, the authoritative servers by address, the
/// public resolvers by address, and servers that never answer (with a count of the questions).
pub(crate) struct StaticNet {
    pub delegation: Outcome<Vec<ServerEntry>>,
    pub servers: HashMap<SocketAddr, StaticDns>,
    pub resolvers: HashMap<SocketAddr, StaticDns>,
    pub public_list: Vec<ServerEntry>,
    pub dead: HashMap<SocketAddr, Arc<AtomicUsize>>,
}

struct Dead(Arc<AtomicUsize>);

impl DnsLookup for Dead {
    fn lookup(&self, _name: &str, _kind: Kind) -> Outcome<Vec<String>> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Err(Words::new("azworkspace-dns-unreachable").arg("server", "dead"))
    }
}

impl StaticNet {
    pub(crate) fn new() -> StaticNet {
        StaticNet { delegation: Ok(Vec::new()), servers: HashMap::new(), resolvers: HashMap::new(), public_list: Vec::new(), dead: HashMap::new() }
    }
}

impl ZoneNet for StaticNet {
    fn name_servers(&self, _zone: &str) -> Outcome<Vec<ServerEntry>> {
        self.delegation.clone()
    }

    fn ask(&self, addresses: &[SocketAddr], recursion: bool) -> Box<dyn DnsLookup> {
        for address in addresses {
            if let Some(counter) = self.dead.get(address) {
                return Box::new(Dead(counter.clone()));
            }
        }
        let table = if recursion { &self.resolvers } else { &self.servers };
        match addresses.iter().find_map(|a| table.get(a)) {
            Some(dns) => Box::new(dns.clone()),
            None => {
                let mut down = StaticDns::new();
                down.down = true;
                Box::new(down)
            }
        }
    }

    fn public_servers(&self) -> Vec<ServerEntry> {
        self.public_list.clone()
    }
}

pub(crate) fn addr(text: &str) -> SocketAddr {
    text.parse().unwrap()
}

pub(crate) fn entry(host: &str, address: &str) -> ServerEntry {
    ServerEntry { host: host.to_string(), addresses: vec![addr(address)] }
}

pub(crate) fn spec() -> MailSpec {
    MailSpec {
        domain: "example.org".to_string(),
        server_ip: Some("203.0.113.7".to_string()),
        dkim: vec![
            DkimKey { selector: "v1-rsa".to_string(), algorithm: DkimAlgorithm::Rsa, public_key: "MIIBIjANBgkq".to_string() },
            DkimKey { selector: "v1-ed".to_string(), algorithm: DkimAlgorithm::Ed25519, public_key: "e4EJRGw57q5WFRZ9L9ruOYs3qfbptpUx3HC8KIYjUxA=".to_string() },
        ],
        dmarc: DmarcPolicy::None,
    }
}

/// A server whose zone holds exactly what `records` want.
pub(crate) fn zone_with(records: &[Expected]) -> StaticDns {
    let mut dns = StaticDns::new();
    for r in records {
        dns.set(&r.fqdn, r.kind, &[r.value.as_str()]);
    }
    dns
}

fn net_with_two_servers(records: &[Expected]) -> StaticNet {
    let mut net = StaticNet::new();
    net.delegation = Ok(vec![entry("ns1.example.org", "192.0.2.1:53"), entry("ns2.example.org", "192.0.2.2:53")]);
    net.servers.insert(addr("192.0.2.1:53"), zone_with(records));
    net.servers.insert(addr("192.0.2.2:53"), zone_with(records));
    net
}

#[test]
fn several_states_become_one_that_is_green_only_when_every_server_that_has_a_verdict_agrees() {
    use State::{CouldNotAsk, Found, Missing, Waiting, Wrong};
    assert_eq!(combine(&[Found, Found]), Found);
    assert_eq!(combine(&[Found, Missing]), Missing, "a server that still lacks the line holds the row back");
    assert_eq!(combine(&[Missing, Found]), Missing);
    assert_eq!(combine(&[Found, Wrong("x".into())]), Wrong("x".into()));
    assert_eq!(combine(&[Found, CouldNotAsk]), Found, "a server that did not answer does not decide");
    assert_eq!(combine(&[CouldNotAsk, CouldNotAsk]), CouldNotAsk);
    assert_eq!(combine(&[Waiting]), CouldNotAsk);
    assert_eq!(combine(&[]), CouldNotAsk);
}

#[test]
fn every_name_server_is_asked_and_the_records_are_found_when_all_of_them_hold_them() {
    let records = mail_records(&spec());
    let net = net_with_two_servers(&records);
    let check = check_zone(&net, "Example.org.", &records, &CheckSource::ZoneServers);
    assert_eq!(check.problem, None);
    assert_eq!(check.servers.len(), 2);
    assert!(check.servers.iter().all(|s| s.answered && s.found == records.len() && s.total == records.len() && s.error.is_none()));
    assert_eq!(check.servers[0].host, "ns1.example.org");
    assert!(check.records.iter().all(|r| r.state == State::Found), "{:?}", check.records);
}

#[test]
fn a_line_that_one_of_two_servers_still_lacks_is_not_green() {
    let records = mail_records(&spec());
    let mut net = net_with_two_servers(&records);
    // the second server has not got the A record of the mail host yet
    let mut second = zone_with(&records);
    second.set("mail.example.org", Kind::A, &[]);
    net.servers.insert(addr("192.0.2.2:53"), second);
    let check = check_zone(&net, "example.org", &records, &CheckSource::ZoneServers);
    let a = check.records.iter().find(|r| r.kind == Kind::A).unwrap();
    assert_eq!(a.state, State::Missing);
    assert_eq!(check.servers[0].found, records.len());
    assert_eq!(check.servers[1].found, records.len() - 1);
    assert_eq!(check.records.iter().filter(|r| r.state == State::Found).count(), records.len() - 1);
}

#[test]
fn a_dead_server_is_listed_with_its_reason_and_costs_one_question_not_one_per_record() {
    let records = mail_records(&spec());
    let mut net = net_with_two_servers(&records);
    let counter = Arc::new(AtomicUsize::new(0));
    net.dead.insert(addr("192.0.2.2:53"), counter.clone());
    let check = check_zone(&net, "example.org", &records, &CheckSource::ZoneServers);
    assert!(check.servers[0].answered);
    assert!(!check.servers[1].answered);
    assert_eq!(check.servers[1].error.as_ref().unwrap().key, "azworkspace-dns-unreachable");
    assert_eq!(counter.load(Ordering::SeqCst), 1, "one probe, then the server is given up");
    assert!(check.records.iter().all(|r| r.state == State::Found), "the living server decides");
}

#[test]
fn when_no_server_answers_no_record_is_called_missing() {
    let records = mail_records(&spec());
    let mut net = StaticNet::new();
    net.delegation = Ok(vec![entry("ns1.example.org", "192.0.2.1:53")]);
    net.dead.insert(addr("192.0.2.1:53"), Arc::new(AtomicUsize::new(0)));
    let check = check_zone(&net, "example.org", &records, &CheckSource::ZoneServers);
    assert!(check.records.iter().all(|r| r.state == State::CouldNotAsk), "no verdict is not 'missing'");
    assert_eq!(check.servers.len(), 1);
}

#[test]
fn a_zone_that_is_not_delegated_says_why_and_asks_nobody() {
    let records = mail_records(&spec());
    let mut net = StaticNet::new();
    net.delegation = Err(Words::new("azworkspace-zone-not-delegated").arg("zone", "example.org"));
    let check = check_zone(&net, "example.org", &records, &CheckSource::ZoneServers);
    assert_eq!(check.problem.as_ref().unwrap().key, "azworkspace-zone-not-delegated");
    assert!(check.servers.is_empty());
    assert!(check.records.iter().all(|r| r.state == State::CouldNotAsk));
    // an empty delegation is the same problem
    let net = StaticNet::new();
    let check = check_zone(&net, "example.org", &records, &CheckSource::ZoneServers);
    assert_eq!(check.problem.as_ref().unwrap().key, "azworkspace-zone-no-servers");
}

#[test]
fn a_name_server_with_no_address_is_listed_and_not_asked() {
    let records = mail_records(&spec());
    let mut net = net_with_two_servers(&records);
    net.delegation = Ok(vec![entry("ns1.example.org", "192.0.2.1:53"), ServerEntry { host: "ns9.example.org".to_string(), addresses: Vec::new() }]);
    let check = check_zone(&net, "example.org", &records, &CheckSource::ZoneServers);
    assert_eq!(check.servers[1].error.as_ref().unwrap().key, "azworkspace-zone-server-no-address");
    assert!(!check.servers[1].answered);
    assert!(check.records.iter().all(|r| r.state == State::Found));
}

#[test]
fn a_named_server_is_asked_as_an_authoritative_one_and_a_public_resolver_as_a_resolver() {
    let records = mail_records(&spec());
    let mut net = StaticNet::new();
    net.servers.insert(addr("198.51.100.5:53"), zone_with(&records));
    // the public resolver has not seen the new lines yet
    net.resolvers.insert(addr("1.1.1.1:53"), StaticDns::new());
    net.public_list = vec![entry("1.1.1.1", "1.1.1.1:53")];
    let named = check_zone(&net, "example.org", &records, &CheckSource::Named(vec![addr("198.51.100.5:53")]));
    assert!(named.records.iter().all(|r| r.state == State::Found));
    assert_eq!(named.servers[0].host, "198.51.100.5");
    let public = check_zone(&net, "example.org", &records, &CheckSource::PublicResolvers);
    assert!(public.records.iter().all(|r| r.state == State::Missing), "what the world sees");
    assert!(CheckSource::PublicResolvers.recursion());
    assert!(!CheckSource::ZoneServers.recursion() && !CheckSource::Named(Vec::new()).recursion());
    assert_eq!(servers_of(&net, "example.org", &CheckSource::PublicResolvers).unwrap().len(), 1);
}

#[test]
fn typed_addresses_are_read_cleaned_capped_and_the_odd_ones_are_named() {
    let (list, problems) = parse_named("203.0.113.5, 2001:db8::1 192.0.2.7:5353\n[2001:db8::2]:5353;203.0.113.5");
    assert_eq!(list, vec![addr("203.0.113.5:53"), addr("[2001:db8::1]:53"), addr("192.0.2.7:5353"), addr("[2001:db8::2]:5353")], "a repeat is dropped");
    assert!(problems.is_empty(), "{problems:?}");
    let (list, problems) = parse_named("ns1.example.org, 0.0.0.0, 224.0.0.1, 1.2.3.4:0, 999.1.1.1, , 192.0.2.9");
    assert_eq!(list, vec![addr("192.0.2.9:53")]);
    assert_eq!(problems.len(), 5);
    assert!(problems.iter().all(|p| p.key == "azworkspace-adv-server-invalid"));
    assert_eq!(problems[0].get("text"), Some("ns1.example.org"));
    let many: Vec<String> = (1..=20).map(|i| format!("192.0.2.{i}")).collect();
    let (list, problems) = parse_named(&many.join(" "));
    assert_eq!(list.len(), MAX_NAMED);
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].key, "azworkspace-adv-servers-capped");
    let (list, problems) = parse_named("   ");
    assert!(list.is_empty() && problems.is_empty());
}

#[test]
fn a_very_long_typed_text_is_cut_in_the_message() {
    let (_, problems) = parse_named(&"x".repeat(5000));
    assert_eq!(problems[0].get("text").unwrap().chars().count(), 60);
}
