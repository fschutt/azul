//! The zone check of the app (`MicroNet`, with its port override) against the test DNS server: the
//! name servers are found from the NS records of the zone, each one is asked for every record
//! directly, and a server that has no address or does not answer is listed and left out of the
//! verdict.

use std::net::Ipv4Addr;

use azworkspace_core::{
    dns_records::{mail_records, State},
    zone_net::{check_zone, CheckSource, MicroNet, ZoneNet},
};

use crate::{
    browser::Browser,
    dc_e2e_tests::{discovery, link, spec},
    dc_sim::Config,
    dns_server::Rdata,
    lab::{Lab, DOMAIN},
};

/// The lab with one name server of its own that has an address (the others, as in a real
/// delegation of a provider, are names this machine does not serve).
fn lab_with_a_reachable_name_server() -> (Lab, MicroNet) {
    let lab = Lab::new(Config::godaddy()).unwrap();
    lab.zone.add(DOMAIN, Rdata::Ns(format!("ns.{DOMAIN}")));
    lab.zone.add(&format!("ns.{DOMAIN}"), Rdata::A(Ipv4Addr::LOCALHOST));
    let net = MicroNet { resolver: lab.dns.clone(), port: Some(lab.server.address().port()) };
    (lab, net)
}

#[test]
fn the_name_servers_are_found_from_the_ns_records_and_the_port_is_the_one_of_the_test_server() {
    let (lab, net) = lab_with_a_reachable_name_server();
    let servers = net.name_servers(DOMAIN).unwrap();
    let ours = servers.iter().find(|s| s.host == format!("ns.{DOMAIN}")).unwrap_or_else(|| panic!("{servers:?}"));
    assert_eq!(ours.addresses.len(), 1);
    assert_eq!(ours.addresses[0].ip().to_string(), "127.0.0.1");
    assert_eq!(ours.addresses[0].port(), lab.server.address().port());
}

#[test]
fn before_and_after_the_provider_wrote_the_records_the_zone_servers_say_so() {
    let (lab, net) = lab_with_a_reachable_name_server();
    let rows = mail_records(&spec());

    let before = check_zone(&net, DOMAIN, &rows, &CheckSource::ZoneServers);
    assert!(before.problem.is_none(), "{:?}", before.problem);
    assert!(before.records.iter().all(|r| r.state == State::Missing), "{:?}", before.records.iter().map(|r| &r.state).collect::<Vec<_>>());
    assert_eq!(before.servers.iter().filter(|s| s.answered).count(), 1, "{:?}", before.servers);

    let found = discovery(&lab);
    let url = link(&lab, &found).unwrap();
    let browser = Browser::new(&lab.net);
    let page = browser.get(&url).unwrap();
    assert_eq!(page.status, 200, "{}", page.body);
    assert_eq!(browser.post(&page.form_ending("approve").unwrap()).unwrap().status, 302);

    let after = check_zone(&net, DOMAIN, &rows, &CheckSource::ZoneServers);
    assert!(after.records.iter().all(|r| r.state == State::Found), "{:?}", after.records.iter().map(|r| &r.state).collect::<Vec<_>>());
    let server = after.servers.iter().find(|s| s.answered).unwrap();
    assert_eq!(server.found, server.total);
}

#[test]
fn a_zone_the_server_does_not_serve_is_not_found_and_says_so() {
    let (_lab, net) = lab_with_a_reachable_name_server();
    let check = check_zone(&net, "unknown.example", &mail_records(&spec()), &CheckSource::ZoneServers);
    assert!(check.records.iter().all(|r| r.state == State::CouldNotAsk));
    assert!(check.problem.is_some() || check.servers.iter().all(|s| !s.answered));
}
