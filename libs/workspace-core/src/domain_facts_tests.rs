//! "I do not know", "I do not have a domain yet" and the waiting screen, against written-down DNS
//! answers and a stand-in RDAP service.

use azul_storage::transport::{HttpCall, HttpReply, Transport};
use serde_json::{json, Value};

use crate::{
    dns::{Kind, StaticDns},
    domain_facts::{availability, identify, look, Next, PollPlan, Verdict, WaitStep},
    limits::Limits,
    presets::DnsHost,
    rdap::{Bootstrap, Rdap},
};

/// An RDAP service that answers every call with one status and one body, or is down.
struct Service {
    status: u16,
    body: Value,
    down: bool,
}

impl Transport for Service {
    fn send(&self, _call: &HttpCall) -> Result<HttpReply, String> {
        if self.down {
            return Err("down".to_string());
        }
        Ok(HttpReply { status: self.status, headers: Vec::new(), body: self.body.to_string().into_bytes() })
    }
}

fn registered(registrar: &str, iana: u32, since: &str) -> Service {
    Service {
        status: 200,
        body: json!({
            "ldhName": "example.org",
            "events": [ { "eventAction": "registration", "eventDate": since } ],
            "entities": [ { "roles": ["registrar"], "publicIds": [ { "type": "IANA Registrar ID", "identifier": iana.to_string() } ], "vcardArray": ["vcard", [["fn", {}, "text", registrar]]] } ]
        }),
        down: false,
    }
}

fn not_found() -> Service {
    Service { status: 404, body: json!({}), down: false }
}

fn down() -> Service {
    Service { status: 0, body: json!({}), down: true }
}

fn dns_of(servers: &[&str]) -> StaticDns {
    StaticDns::new().with("example.org", Kind::Ns, servers)
}

fn identify_with(dns: &StaticDns, service: &Service, input: &str) -> crate::words::Outcome<crate::domain_facts::DomainFacts> {
    let boot = Bootstrap::builtin();
    let rdap = Rdap::new(service, &boot, Limits::default());
    identify(dns, &rdap, input, &Limits::default())
}

#[test]
fn a_domain_sold_by_one_company_with_its_dns_at_another_says_both() {
    let dns = dns_of(&["ada.ns.cloudflare.com", "matteo.ns.cloudflare.com"]);
    let facts = identify_with(&dns, &registered("NameCheap, Inc.", 1068, "2019-05-02T00:00:00Z"), "example.org").unwrap();
    assert_eq!(facts.domain, "example.org");
    assert_eq!(facts.seller.map(|p| p.id), Some("namecheap"));
    assert!(matches!(&facts.dns_host, DnsHost::Known(p) if p.id == "cloudflare"));
    let sentence = facts.sentence();
    assert_eq!(sentence.key, "azworkspace-facts-both");
    assert_eq!(sentence.get("seller"), Some("Namecheap"));
    assert_eq!(sentence.get("host"), Some("Cloudflare"));
    assert!(matches!(facts.next(), Next::Provider(p) if p.id == "cloudflare"), "the DNS host decides the path, not the seller");
    assert!(facts.problems.is_empty());
}

#[test]
fn a_domain_whose_seller_and_dns_host_are_the_same_says_it_once() {
    let dns = dns_of(&["ns1.domaincontrol.com", "ns2.domaincontrol.com"]);
    let facts = identify_with(&dns, &registered("GoDaddy.com, LLC", 146, "2020-01-01T00:00:00Z"), "example.org").unwrap();
    let sentence = facts.sentence();
    assert_eq!(sentence.key, "azworkspace-facts-same");
    assert_eq!(sentence.get("host"), Some("GoDaddy"));
}

#[test]
fn name_servers_that_match_no_row_go_to_advanced_with_their_names_shown() {
    let dns = dns_of(&["ns1.example.org", "ns2.example.org"]);
    let facts = identify_with(&dns, &registered("Small Registrar Ltd", 4242, "2020-01-01T00:00:00Z"), "example.org").unwrap();
    assert_eq!(facts.next(), Next::Advanced);
    assert_eq!(facts.seller, None);
    let sentence = facts.sentence();
    assert_eq!(sentence.key, "azworkspace-facts-unknown-with-seller");
    assert_eq!(sentence.get("seller"), Some("Small Registrar Ltd"), "an unknown seller is named as the registry writes it");
    assert_eq!(sentence.get("servers"), Some("ns1.example.org, ns2.example.org"));
}

#[test]
fn many_name_servers_are_cut_in_the_sentence_and_all_kept_in_the_data() {
    let servers: Vec<String> = (0..10).map(|i| format!("ns{i}.elsewhere.example")).collect();
    let refs: Vec<&str> = servers.iter().map(String::as_str).collect();
    let facts = identify_with(&dns_of(&refs), &not_found(), "example.org").unwrap();
    assert_eq!(facts.name_servers.len(), 10);
    assert_eq!(facts.sentence().get("servers").unwrap().matches(',').count(), 3, "four names are shown");
    assert_eq!(facts.sentence().key, "azworkspace-facts-unknown");
}

#[test]
fn a_domain_with_no_name_servers_and_no_registration_says_so() {
    let facts = identify_with(&StaticDns::new(), &not_found(), "example.org").unwrap();
    assert_eq!(facts.dns_host, DnsHost::None);
    assert_eq!(facts.sentence().key, "azworkspace-facts-nothing");
    assert_eq!(facts.next(), Next::Advanced);
}

#[test]
fn one_source_down_does_not_hide_the_other() {
    // DNS cannot be asked, RDAP can
    let mut dns = dns_of(&["ada.ns.cloudflare.com"]);
    dns.down = true;
    let facts = identify_with(&dns, &registered("Porkbun LLC", 1861, "2020-01-01T00:00:00Z"), "example.org").unwrap();
    assert_eq!(facts.problems.len(), 1);
    assert_eq!(facts.sentence().key, "azworkspace-facts-seller-only");
    assert_eq!(facts.seller.map(|p| p.id), Some("porkbun"));
    // RDAP cannot be asked, DNS can
    let facts = identify_with(&dns_of(&["ada.ns.cloudflare.com"]), &down(), "example.org").unwrap();
    assert_eq!(facts.problems.len(), 1);
    assert_eq!(facts.problems[0].key, "azworkspace-rdap-unreachable");
    assert_eq!(facts.sentence().key, "azworkspace-facts-host-only");
}

#[test]
fn a_name_below_the_domain_is_asked_for_its_domain() {
    let dns = dns_of(&["ada.ns.cloudflare.com"]);
    let facts = identify_with(&dns, &not_found(), "Mail.Example.org.").unwrap();
    assert_eq!(facts.domain, "example.org");
    assert!(identify_with(&dns, &not_found(), "nodot").is_err());
    assert!(identify_with(&dns, &not_found(), "bad name.org").is_err());
}

#[test]
fn the_registry_name_servers_are_used_when_dns_has_none() {
    let service = Service { status: 200, body: json!({ "nameservers": [ { "ldhName": "ns1.domaincontrol.com" } ] }), down: false };
    let facts = identify_with(&StaticDns::new(), &service, "example.org").unwrap();
    assert!(matches!(&facts.dns_host, DnsHost::Known(p) if p.id == "godaddy"));
}

fn check(dns: &StaticDns, service: &Service, name: &str) -> crate::domain_facts::Availability {
    let boot = Bootstrap::builtin();
    let rdap = Rdap::new(service, &boot, Limits::default());
    availability(dns, &rdap, name, &Limits::default()).unwrap()
}

#[test]
fn a_name_the_registry_knows_is_taken() {
    let found = check(&StaticDns::new(), &registered("Porkbun LLC", 1861, "2019-05-02T00:00:00Z"), "example.org");
    assert_eq!(found.verdict, Verdict::Taken);
    assert_eq!(found.words().key, "azworkspace-avail-taken");
    assert_eq!(found.registration.unwrap().registered_year(), Some(2019));
}

#[test]
fn a_name_with_name_servers_is_taken_even_when_the_registry_says_404() {
    let found = check(&dns_of(&["ns1.example.net"]), &not_found(), "example.org");
    assert_eq!(found.verdict, Verdict::Taken);
}

#[test]
fn a_name_that_neither_the_registry_nor_dns_knows_looks_free_and_says_the_seller_decides() {
    let found = check(&StaticDns::new(), &not_found(), "fresh-name.org");
    assert_eq!(found.verdict, Verdict::LooksFree);
    assert_eq!(found.words().key, "azworkspace-avail-free");
    assert_eq!(found.words().get("name"), Some("fresh-name.org"));
}

#[test]
fn a_failed_source_means_cannot_tell_never_looks_free() {
    // the registry cannot be reached and DNS has nothing
    let found = check(&StaticDns::new(), &down(), "fresh-name.org");
    assert_eq!(found.verdict, Verdict::CannotTell);
    assert_eq!(found.notes[0].key, "azworkspace-rdap-unreachable");
    // the registry says 404 and DNS cannot be asked
    let mut dns = StaticDns::new();
    dns.down = true;
    let found = check(&dns, &not_found(), "fresh-name.org");
    assert_eq!(found.verdict, Verdict::CannotTell);
    // the registry asks to wait
    let busy = Service { status: 429, body: json!({}), down: false };
    assert_eq!(check(&StaticDns::new(), &busy, "fresh-name.org").verdict, Verdict::CannotTell);
}

#[test]
fn an_ending_without_a_public_service_is_cannot_tell_unless_dns_has_name_servers() {
    let found = check(&StaticDns::new(), &not_found(), "fresh-name.eu");
    assert_eq!(found.verdict, Verdict::CannotTell);
    assert_eq!(found.notes[0].key, "azworkspace-avail-no-service");
    let taken = check(&StaticDns::new().with("known.eu", Kind::Ns, &["ns1.example.net"]), &not_found(), "known.eu");
    assert_eq!(taken.verdict, Verdict::Taken);
}

#[test]
fn a_name_on_hold_or_about_to_be_deleted_is_taken_with_a_note() {
    let service = Service { status: 200, body: json!({ "status": ["redemption period"] }), down: false };
    let found = check(&StaticDns::new(), &service, "example.org");
    assert_eq!(found.verdict, Verdict::Taken);
    assert_eq!(found.notes[0].key, "azworkspace-avail-leaving");
}

#[test]
fn the_waiting_screen_looks_often_at_first_and_then_less_and_less() {
    let plan = PollPlan::default();
    assert_eq!(plan.next_in(0), 30);
    assert_eq!(plan.next_in(599), 30);
    assert_eq!(plan.next_in(600), 300);
    assert_eq!(plan.next_in(7199), 300);
    assert_eq!(plan.next_in(7200), 3600);
    assert_eq!(plan.next_in(u64::MAX), 3600);
}

const NOW: i64 = 1_796_774_400; // 2026-12-09

fn look_with(dns: &StaticDns, service: &Service) -> WaitStep {
    let boot = Bootstrap::builtin();
    let rdap = Rdap::new(service, &boot, Limits::default());
    look(dns, &rdap, "example.org", NOW, &Limits::default()).unwrap()
}

#[test]
fn the_waiting_screen_sees_nothing_until_the_name_servers_appear() {
    let step = look_with(&StaticDns::new(), &not_found());
    assert!(matches!(&step, WaitStep::NotYet(w) if w.key == "azworkspace-wait-not-yet"), "{step:?}");
    let step = look_with(&StaticDns::new(), &registered("GoDaddy.com, LLC", 146, "2026-12-08T10:00:00Z"));
    assert!(matches!(&step, WaitStep::NotYet(w) if w.key == "azworkspace-wait-registered-no-dns"), "{step:?}");
}

#[test]
fn a_new_name_with_name_servers_is_matched_to_a_provider() {
    let dns = dns_of(&["ns1.domaincontrol.com", "ns2.domaincontrol.com"]);
    let step = look_with(&dns, &registered("GoDaddy.com, LLC", 146, "2026-12-08T10:00:00Z"));
    let WaitStep::Appeared { facts, say } = step else { panic!("{step:?}") };
    assert_eq!(say.key, "azworkspace-wait-appeared-at");
    assert_eq!(say.get("host"), Some("GoDaddy"));
    assert!(matches!(facts.next(), Next::Provider(p) if p.id == "godaddy"));
    // name servers nobody knows
    let step = look_with(&dns_of(&["ns1.example.net"]), &registered("GoDaddy.com, LLC", 146, "2026-12-08T10:00:00Z"));
    assert!(matches!(&step, WaitStep::Appeared { say, .. } if say.key == "azworkspace-wait-appeared-unknown"), "{step:?}");
}

#[test]
fn a_name_registered_long_ago_is_asked_about_and_never_taken_as_the_users() {
    let dns = dns_of(&["ns1.domaincontrol.com"]);
    let step = look_with(&dns, &registered("GoDaddy.com, LLC", 146, "2019-05-02T00:00:00Z"));
    let WaitStep::AskIfYours { year, say, .. } = step else { panic!("{step:?}") };
    assert_eq!(year, Some(2019));
    assert_eq!(say.key, "azworkspace-wait-ask-yours");
    assert_eq!(say.get("year"), Some("2019"));
}

#[test]
fn two_days_is_still_new_and_three_is_not() {
    let dns = dns_of(&["ns1.domaincontrol.com"]);
    // 2026-12-07 is two days before NOW
    let step = look_with(&dns, &registered("GoDaddy.com, LLC", 146, "2026-12-07T00:00:00Z"));
    assert!(matches!(step, WaitStep::Appeared { .. }), "{step:?}");
    let step = look_with(&dns, &registered("GoDaddy.com, LLC", 146, "2026-12-06T00:00:00Z"));
    assert!(matches!(step, WaitStep::AskIfYours { .. }), "{step:?}");
}

#[test]
fn a_registration_without_a_date_is_not_called_old() {
    let dns = dns_of(&["ns1.domaincontrol.com"]);
    let service = Service { status: 200, body: json!({ "ldhName": "example.org" }), down: false };
    assert!(matches!(look_with(&dns, &service), WaitStep::Appeared { .. }));
}

#[test]
fn a_name_that_is_no_domain_is_an_error_not_a_wait() {
    let boot = Bootstrap::builtin();
    let service = not_found();
    let rdap = Rdap::new(&service, &boot, Limits::default());
    assert!(look(&StaticDns::new(), &rdap, "nodot", NOW, &Limits::default()).is_err());
}
