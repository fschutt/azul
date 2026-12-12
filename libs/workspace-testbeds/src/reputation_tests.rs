//! The reputation panel over real DNS answers: the app's DNS client (`MicroDns`) asks the test DNS
//! server on the loopback, which holds the zone of a domain, the reverse zone of its address and
//! the zones of the block lists. Nothing leaves the machine and no real block list is asked.

use azworkspace_core::{
    checks::{Check, Fix, Level},
    dns::{DnsLookup, Kind, MicroDns},
    dns_records::{mail_records, verify, DkimAlgorithm, DkimKey, DmarcPolicy, Expected, MailSpec},
    limits::Limits,
    rep_dnsbl::{self, BlStatus, DNSBLS},
    reputation::{findings, fcrdns, Inputs, Rdns},
    timing::CountingPace,
};
use std::net::Ipv4Addr;

use crate::dns_server::{Behaviour, DnsServer, Rdata, Zone};

const IP: &str = "203.0.113.7";

fn started() -> (DnsServer, Zone, MicroDns) {
    let zone = Zone::new(&["example.org", "113.0.203.in-addr.arpa", "spamhaus.org", "spamcop.net", "barracudacentral.org"]);
    let server = DnsServer::start(zone.clone()).unwrap();
    let dns = MicroDns { timeout_secs: 1, ..MicroDns::with_servers(vec![server.address().to_string()]) };
    (server, zone, dns)
}

fn spec() -> MailSpec {
    MailSpec {
        domain: "example.org".to_string(),
        server_ip: Some(IP.to_string()),
        dkim: vec![DkimKey { selector: "rsa1".to_string(), algorithm: DkimAlgorithm::Rsa, public_key: "MIIBIjANBgkq".to_string() }],
        dmarc: DmarcPolicy::None,
    }
}

/// The zone holds every record the app wants, and a reverse name that is confirmed.
fn publish_all(zone: &Zone) {
    zone.add("mail.example.org", Rdata::A(IP.parse::<Ipv4Addr>().unwrap()));
    zone.add("example.org", Rdata::Mx(10, "mail.example.org".to_string()));
    zone.add_txt("example.org", "v=spf1 mx ~all");
    zone.add_txt("rsa1._domainkey.example.org", "v=DKIM1; k=rsa; h=sha256; p=MIIBIjANBgkq");
    zone.add_txt("_dmarc.example.org", "v=DMARC1; p=none; rua=mailto:postmaster@example.org");
    zone.add("7.113.0.203.in-addr.arpa", Rdata::Ptr("mail.example.org".to_string()));
}

fn find<'a>(checks: &'a [Check], id: &str) -> &'a Check {
    checks.iter().find(|c| c.id == id).unwrap_or_else(|| panic!("no row {id} in {:?}", checks.iter().map(|c| (&c.id, c.level)).collect::<Vec<_>>()))
}

fn panel(records: &[Expected], rdns: &Rdns) -> Vec<Check> {
    let inputs = Inputs { domain: "example.org", server_ip: Some(IP), relay: false, records, rdns: Some(rdns), lists: &[], dmarc: None, delivery: None, age_days: None };
    findings(&inputs)
}

#[test]
fn a_reverse_name_is_confirmed_through_real_ptr_and_a_answers() {
    let (_server, zone, dns) = started();
    publish_all(&zone);
    assert_eq!(fcrdns(&dns, IP), Rdns::Confirmed("mail.example.org".to_string()));
}

#[test]
fn a_reverse_name_that_points_to_a_name_with_another_address_is_not_confirmed() {
    let (_server, zone, dns) = started();
    zone.add("7.113.0.203.in-addr.arpa", Rdata::Ptr("mail.example.org".to_string()));
    zone.add("mail.example.org", Rdata::A("198.51.100.1".parse().unwrap()));
    assert_eq!(fcrdns(&dns, IP), Rdns::NotConfirmed(vec!["mail.example.org".to_string()]));
}

#[test]
fn an_address_with_no_reverse_record_is_missing_and_a_silent_server_is_could_not_ask() {
    let (server, _zone, dns) = started();
    assert_eq!(fcrdns(&dns, IP), Rdns::Missing);
    server.zone().set_behaviour(Behaviour::Silent);
    assert_eq!(fcrdns(&dns, IP), Rdns::CouldNotAsk);
}

#[test]
fn a_domain_with_everything_in_place_has_only_green_rows() {
    let (_server, zone, dns) = started();
    publish_all(&zone);
    let mut records = mail_records(&spec());
    verify(&dns, &mut records);
    let out = panel(&records, &fcrdns(&dns, IP));
    for id in ["rep-rdns", "rep-spf", "rep-dkim", "rep-dmarc"] {
        assert_eq!(find(&out, id).level, Level::Ok, "{id}");
    }
}

#[test]
fn a_domain_with_no_records_gets_rows_that_name_what_to_add_and_who_adds_it() {
    let (_server, _zone, dns) = started();
    let mut records = mail_records(&spec());
    verify(&dns, &mut records);
    let out = panel(&records, &fcrdns(&dns, IP));
    let spf = find(&out, "rep-spf");
    assert_eq!((spf.level, spf.fix), (Level::Fail, Some(Fix::AddDnsRecords)));
    assert_eq!(find(&out, "rep-dkim").fix, Some(Fix::AddDnsRecords));
    assert_eq!(find(&out, "rep-dmarc").fix, Some(Fix::AddDnsRecords));
    let rdns = find(&out, "rep-rdns");
    assert_eq!((rdns.level, rdns.fix), (Level::Fail, Some(Fix::AtTheHost)), "only the hosting company can set it");
}

#[test]
fn another_spf_record_is_found_and_said_with_its_text() {
    let (_server, zone, dns) = started();
    publish_all(&zone);
    zone.remove("example.org", 16);
    zone.add_txt("example.org", "v=spf1 -all");
    let mut records = mail_records(&spec());
    verify(&dns, &mut records);
    let out = panel(&records, &fcrdns(&dns, IP));
    let spf = find(&out, "rep-spf");
    assert_eq!(spf.level, Level::Warn);
    assert_eq!(spf.words.get("found"), Some("v=spf1 -all"));
}

fn lists_zone(zone: &Zone, listed_address: bool, listed_domain: bool) {
    zone.add("2.0.0.127.zen.spamhaus.org", Rdata::A("127.0.0.2".parse().unwrap()));
    zone.add("test.dbl.spamhaus.org", Rdata::A("127.0.1.2".parse().unwrap()));
    if listed_address {
        zone.add("7.113.0.203.zen.spamhaus.org", Rdata::A("127.0.0.3".parse().unwrap()));
    }
    if listed_domain {
        zone.add("example.org.dbl.spamhaus.org", Rdata::A("127.0.1.2".parse().unwrap()));
    }
}

#[test]
fn the_block_lists_are_asked_by_dns_and_a_listing_is_named() {
    let (_server, zone, dns) = started();
    lists_zone(&zone, true, false);
    let pace = CountingPace::at(0);
    let results = rep_dnsbl::check(&dns, &pace, &DNSBLS[..2], IP, "example.org", &Limits::default());
    assert_eq!(results[0].status, BlStatus::Listed("127.0.0.3".to_string()));
    assert_eq!(results[1].status, BlStatus::Clear);
    assert_eq!(pace.slept(), 3, "one query a second");
}

#[test]
fn a_listed_domain_is_the_finding_of_the_domain_not_of_the_address() {
    let (_server, zone, dns) = started();
    lists_zone(&zone, false, true);
    let results = rep_dnsbl::check(&dns, &CountingPace::at(0), &DNSBLS[..2], IP, "example.org", &Limits::default());
    assert_eq!(results[0].status, BlStatus::Clear);
    assert_eq!(results[1].status, BlStatus::Listed("127.0.1.2".to_string()));
    let mut records = mail_records(&spec());
    publish_all(&zone);
    verify(&dns, &mut records);
    let inputs = Inputs { domain: "example.org", server_ip: Some(IP), relay: false, records: &records, rdns: None, lists: &results, dmarc: None, delivery: None, age_days: None };
    let out = findings(&inputs);
    let listed = find(&out, "rep-dnsbl-spamhaus-dbl");
    assert_eq!((listed.level, listed.words.get("subject")), (Level::Fail, Some("example.org")));
    assert!(listed.fix.is_none(), "no button: the tip says what to do");
}

#[test]
fn a_list_that_refuses_the_resolver_is_refused_not_listed() {
    let (_server, zone, dns) = started();
    zone.add("2.0.0.127.zen.spamhaus.org", Rdata::A("127.255.255.254".parse().unwrap()));
    zone.add("7.113.0.203.zen.spamhaus.org", Rdata::A("127.255.255.254".parse().unwrap()));
    let results = rep_dnsbl::check(&dns, &CountingPace::at(0), &DNSBLS[..1], IP, "example.org", &Limits::default());
    assert_eq!(results[0].status, BlStatus::Refused);
}

#[test]
fn a_list_that_does_not_know_its_own_test_entry_is_unclear_even_when_the_subject_is_absent() {
    let (_server, _zone, dns) = started();
    let results = rep_dnsbl::check(&dns, &CountingPace::at(0), &DNSBLS[..1], IP, "example.org", &Limits::default());
    assert_eq!(results[0].status, BlStatus::Unclear, "an empty answer from a list that cannot be asked is no \"not listed\"");
}

#[test]
fn a_dns_server_that_never_answers_makes_every_list_unclear() {
    let (server, zone, dns) = started();
    lists_zone(&zone, true, true);
    server.zone().set_behaviour(Behaviour::Silent);
    let results = rep_dnsbl::check(&dns, &CountingPace::at(0), &DNSBLS[..1], IP, "example.org", &Limits::default());
    assert_eq!(results[0].status, BlStatus::Unclear);
    assert!(DnsLookup::lookup(&dns, "x.example.org", Kind::A).is_err());
}
