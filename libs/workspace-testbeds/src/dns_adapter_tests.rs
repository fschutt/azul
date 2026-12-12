//! The DNS client of the app (`MicroDns` of the core crate, on microdns 0.2) against the test DNS
//! server on the loopback: the same packets a real zone would send, over UDP and TCP, with the
//! misbehaviour a real network shows. Nothing leaves the machine.

use std::net::{Ipv4Addr, Ipv6Addr};

use azworkspace_core::{
    dns::{DnsLookup, Kind, MicroDns},
    limits::Limits,
};

use crate::dns_server::{Behaviour, DnsServer, Rdata, Zone};

fn started() -> (DnsServer, Zone, MicroDns) {
    let zone = Zone::new(&["example.org"]);
    zone.add("mail.example.org", Rdata::A(Ipv4Addr::new(203, 0, 113, 7)));
    zone.add("mail.example.org", Rdata::Aaaa(Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 7)));
    zone.add("example.org", Rdata::Mx(20, "Backup.Example.ORG".to_string()));
    zone.add("example.org", Rdata::Mx(10, "mail.example.org".to_string()));
    zone.add("example.org", Rdata::Ns("ns1.example.org".to_string()));
    zone.add("www.example.org", Rdata::Cname("mail.example.org".to_string()));
    zone.add("7.113.0.203.in-addr.example.org", Rdata::Ptr("mail.example.org".to_string()));
    zone.add_txt("_dmarc.example.org", "v=DMARC1; p=none");
    let server = DnsServer::start(zone.clone()).unwrap();
    let dns = MicroDns { timeout_secs: 1, ..MicroDns::with_servers(vec![server.address().to_string()]) };
    (server, zone, dns)
}

#[test]
fn each_kind_comes_back_as_the_text_the_seam_promises() {
    let (_server, _zone, dns) = started();
    assert_eq!(dns.lookup("mail.example.org", Kind::A).unwrap(), vec!["203.0.113.7"]);
    assert_eq!(dns.lookup("mail.example.org", Kind::Aaaa).unwrap(), vec!["2001:db8::7"]);
    assert_eq!(dns.lookup("example.org", Kind::Ns).unwrap(), vec!["ns1.example.org"]);
    assert_eq!(dns.lookup("www.example.org", Kind::Cname).unwrap(), vec!["mail.example.org"]);
    assert_eq!(dns.lookup("7.113.0.203.in-addr.example.org", Kind::Ptr).unwrap(), vec!["mail.example.org"]);
    assert_eq!(dns.lookup("_dmarc.example.org", Kind::Txt).unwrap(), vec!["v=DMARC1; p=none"]);
}

#[test]
fn a_mail_exchanger_has_its_preference_first_and_its_name_in_lower_case() {
    let (_server, _zone, dns) = started();
    let found = dns.lookup("example.org", Kind::Mx).unwrap();
    assert_eq!(found, vec!["10 mail.example.org", "20 backup.example.org"], "the lowest preference first");
}

#[test]
fn an_address_asked_at_an_alias_is_the_address_of_its_target() {
    let (_server, _zone, dns) = started();
    assert_eq!(dns.lookup("www.example.org", Kind::A).unwrap(), vec!["203.0.113.7"]);
}

#[test]
fn a_name_that_is_not_there_and_a_type_that_is_not_there_are_both_empty_not_errors() {
    let (_server, _zone, dns) = started();
    assert!(dns.lookup("nothing.example.org", Kind::Txt).unwrap().is_empty(), "NXDOMAIN");
    assert!(dns.lookup("mail.example.org", Kind::Txt).unwrap().is_empty(), "NODATA");
}

#[test]
fn a_dkim_key_over_255_bytes_comes_back_as_one_value() {
    let (_server, zone, dns) = started();
    let long = format!("v=DKIM1; k=rsa; p={}", "Q".repeat(600));
    zone.add_txt("azlin._domainkey.example.org", &long);
    assert_eq!(dns.lookup("azlin._domainkey.example.org", Kind::Txt).unwrap(), vec![long]);
}

#[test]
fn a_cut_answer_is_asked_again_over_tcp() {
    let (_server, zone, dns) = started();
    zone.set_behaviour(Behaviour::AlwaysTruncate);
    assert_eq!(dns.lookup("_dmarc.example.org", Kind::Txt).unwrap(), vec!["v=DMARC1; p=none"]);
}

#[test]
fn a_record_that_arrives_later_is_seen_when_it_has_arrived() {
    let (_server, zone, dns) = started();
    zone.add_after_questions("_dmarc.example.org", Rdata::txt("second"), 2);
    let first = dns.lookup("_dmarc.example.org", Kind::Txt).unwrap();
    assert_eq!(first, vec!["v=DMARC1; p=none"]);
    let mut seen = 0;
    for _ in 0..4 {
        seen = dns.lookup("_dmarc.example.org", Kind::Txt).unwrap().len();
        if seen == 2 {
            break;
        }
    }
    assert_eq!(seen, 2, "the second record is shown after two questions");
}

#[test]
fn a_server_that_fails_is_an_error_and_not_an_empty_answer() {
    let (_server, zone, dns) = started();
    zone.set_behaviour(Behaviour::ServFail);
    let error = dns.lookup("_dmarc.example.org", Kind::Txt).unwrap_err();
    assert_eq!(error.key, "azworkspace-dns-server-error", "the caller must not call the record missing");
}

#[test]
fn a_server_that_is_silent_is_no_answer() {
    let (_server, zone, dns) = started();
    zone.set_behaviour(Behaviour::Silent);
    let error = dns.lookup("_dmarc.example.org", Kind::Txt).unwrap_err();
    assert_eq!(error.key, "azworkspace-dns-unreachable");
}

#[test]
fn an_answer_with_another_id_is_ignored_and_is_no_answer() {
    let (_server, zone, dns) = started();
    zone.set_behaviour(Behaviour::WrongId);
    let error = dns.lookup("_dmarc.example.org", Kind::Txt).unwrap_err();
    assert_eq!(error.key, "azworkspace-dns-unreachable");
}

#[test]
fn a_name_outside_the_zones_is_refused_by_the_server_and_is_an_error() {
    let (_server, _zone, dns) = started();
    let error = dns.lookup("example.net", Kind::A).unwrap_err();
    assert_eq!(error.key, "azworkspace-dns-server-error");
}

#[test]
fn the_caps_of_an_answer_are_kept() {
    let (_server, zone, dns) = started();
    for last in 1..=10u8 {
        zone.add("many.example.org", Rdata::A(Ipv4Addr::new(10, 0, 0, last)));
    }
    let few = MicroDns { limits: Limits { dns_records_per_answer: 3, ..Limits::default() }, ..dns.clone() };
    assert_eq!(few.lookup("many.example.org", Kind::A).unwrap().len(), 3);
    assert_eq!(dns.lookup("many.example.org", Kind::A).unwrap().len(), 10);
    zone.add_txt("long.example.org", &"a".repeat(500));
    let short = MicroDns { limits: Limits { dns_txt_bytes: 300, ..Limits::default() }, ..dns.clone() };
    assert_eq!(short.lookup("long.example.org", Kind::Txt).unwrap()[0].len(), 300);
}

#[test]
fn the_first_server_that_does_not_answer_is_skipped() {
    let (server, _zone, _dns) = started();
    // A port nobody listens on (a closed UDP port answers with ICMP, or with nothing) goes first.
    let silent = DnsServer::start(Zone::new(&["example.org"])).unwrap();
    silent.zone().set_behaviour(Behaviour::Silent);
    let dns = MicroDns {
        timeout_secs: 1,
        ..MicroDns::with_servers(vec![silent.address().to_string(), server.address().to_string()])
    };
    assert_eq!(dns.lookup("mail.example.org", Kind::A).unwrap(), vec!["203.0.113.7"]);
}
