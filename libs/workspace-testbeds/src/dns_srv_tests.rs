//! SRV records through the DNS client of the app (`MicroDns`, on microdns 0.2.1, which decodes
//! them) against the test DNS server on the loopback. The text of a record is `priority weight
//! port target`; the records come in the order to try them; the root target says that the domain
//! does not offer the service. The last tests run the check of the mail records
//! (`dns_records::verify` and `conflicts`) over a real answer. Nothing leaves the machine.

use azworkspace_core::{
    dns::{DnsLookup, Kind, MicroDns},
    dns_records::{conflicts, mail_records, verify, DkimAlgorithm, DkimKey, DmarcPolicy, Expected, MailSpec, Role, State},
};

use crate::dns_server::{DnsServer, Rdata, Zone};

fn started() -> (DnsServer, Zone, MicroDns) {
    let zone = Zone::new(&["example.org"]);
    let server = DnsServer::start(zone.clone()).unwrap();
    let dns = MicroDns { timeout_secs: 1, ..MicroDns::with_servers(vec![server.address().to_string()]) };
    (server, zone, dns)
}

fn spec() -> MailSpec {
    MailSpec {
        domain: "example.org".to_string(),
        server_ip: Some("203.0.113.7".to_string()),
        dkim: vec![DkimKey { selector: "rsa1".to_string(), algorithm: DkimAlgorithm::Rsa, public_key: "MIIBIjANBgkq".to_string() }],
        dmarc: DmarcPolicy::Quarantine,
    }
}

fn state_of(records: &[Expected], name: &str) -> State {
    records.iter().find(|r| r.role == Role::Service && r.name == name).unwrap().state.clone()
}

#[test]
fn a_service_record_comes_back_as_priority_weight_port_and_target_in_lower_case() {
    let (_server, zone, dns) = started();
    zone.add("_imaps._tcp.example.org", Rdata::Srv(0, 1, 993, "Mail.Example.ORG".to_string()));
    assert_eq!(dns.lookup("_imaps._tcp.example.org", Kind::Srv).unwrap(), vec!["0 1 993 mail.example.org"]);
}

#[test]
fn service_records_come_back_lowest_priority_first_then_highest_weight_first() {
    let (_server, zone, dns) = started();
    zone.add("_imaps._tcp.example.org", Rdata::Srv(10, 5, 993, "later.example.org".to_string()));
    zone.add("_imaps._tcp.example.org", Rdata::Srv(0, 1, 993, "light.example.org".to_string()));
    zone.add("_imaps._tcp.example.org", Rdata::Srv(0, 9, 993, "heavy.example.org".to_string()));
    assert_eq!(
        dns.lookup("_imaps._tcp.example.org", Kind::Srv).unwrap(),
        vec!["0 9 993 heavy.example.org", "0 1 993 light.example.org", "10 5 993 later.example.org"]
    );
}

#[test]
fn a_service_with_the_root_as_its_target_is_a_single_dot() {
    let (_server, zone, dns) = started();
    zone.add("_imaps._tcp.example.org", Rdata::Srv(0, 0, 0, String::new()));
    assert_eq!(dns.lookup("_imaps._tcp.example.org", Kind::Srv).unwrap(), vec!["0 0 0 ."]);
}

#[test]
fn a_service_name_that_is_not_there_is_empty_and_not_an_error() {
    let (_server, zone, dns) = started();
    zone.add_txt("other.example.org", "x");
    assert!(dns.lookup("_imaps._tcp.example.org", Kind::Srv).unwrap().is_empty(), "NXDOMAIN");
    assert!(dns.lookup("other.example.org", Kind::Srv).unwrap().is_empty(), "NODATA");
}

#[test]
fn the_check_of_the_mail_records_compares_the_port_and_the_target_of_a_real_answer() {
    let (_server, zone, dns) = started();
    let mut records = mail_records(&spec());
    // the secure IMAP record is ours; the secure submission record names another port
    zone.add("_imaps._tcp.example.org", Rdata::Srv(0, 1, 993, "mail.example.org".to_string()));
    zone.add("_submissions._tcp.example.org", Rdata::Srv(0, 1, 587, "mail.example.org".to_string()));
    verify(&dns, &mut records);
    assert_eq!(state_of(&records, "_imaps._tcp"), State::Found);
    assert_eq!(state_of(&records, "_submissions._tcp"), State::Wrong("0 1 587 mail.example.org".to_string()));
}

#[test]
fn a_service_record_that_is_not_there_is_missing_and_the_root_target_is_wrong() {
    let (_server, zone, dns) = started();
    let mut records = mail_records(&spec());
    zone.add("_submissions._tcp.example.org", Rdata::Srv(0, 0, 0, String::new()));
    verify(&dns, &mut records);
    assert_eq!(state_of(&records, "_imaps._tcp"), State::Missing);
    assert_eq!(state_of(&records, "_submissions._tcp"), State::Wrong("0 0 0 .".to_string()));
}

#[test]
fn a_service_record_of_ours_is_no_conflict_and_one_that_names_another_host_is() {
    let (_server, zone, dns) = started();
    let records = mail_records(&spec());
    zone.add("_imaps._tcp.example.org", Rdata::Srv(0, 1, 993, "mail.example.org".to_string()));
    zone.add("_submissions._tcp.example.org", Rdata::Srv(0, 1, 465, "other.example.net".to_string()));
    let scan = conflicts(&dns, &records);
    let services: Vec<_> = scan.found.iter().filter(|c| c.role == Role::Service).collect();
    assert_eq!(services.len(), 1, "{:?}", scan.found);
    assert_eq!(services[0].fqdn, "_submissions._tcp.example.org");
    assert_eq!(services[0].existing, vec!["0 1 465 other.example.net".to_string()]);
}
