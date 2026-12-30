//! The reputation as history: the four numbers of one look, what is left out and why, and which
//! domains are looked at. The server and the DNS are stand-ins.

use std::{net::Ipv4Addr, sync::Arc};

use azlin_metrics::Sample;

use super::*;
use crate::{
    admin_model,
    dns::{Kind as Dns, StaticDns},
    metrics::{
        gather,
        source::GapKind,
        testkit::{Server, NOW},
    },
    rep_dnsbl::reversed,
    server_orders::{
        watch::{Deliveries, Done, Order, Reports, Reputation},
        Seen,
    },
};

const IP: &str = "203.0.113.7";

fn dns_with_name() -> Arc<dyn DnsLookup> {
    Arc::new(StaticDns::new().with(&format!("{}.in-addr.arpa", reversed(IP).unwrap_or_default()), Dns::Ptr, &["mail.example.org"]).with("mail.example.org", Dns::A, &[IP]))
}

fn dns_without_name() -> Arc<dyn DnsLookup> {
    Arc::new(StaticDns::new())
}

/// What the first list says about the address.
#[derive(Clone, Copy, PartialEq, Eq)]
enum First {
    Listed,
    Clear,
}

/// A server whose lists answer their test entries, with these counts of the mail (delivered, bounced) and of the reports (messages, passed).
fn server(first: First, (delivered, bounced): (u32, u32), (messages, passed): (u64, u64)) -> Server {
    Server::new(move |order| {
        let Order::LookReputation { names, .. } = order else { panic!("{order:?}") };
        let answer = |at: usize| Seen::Known(if at % 2 == 0 || (at == 1 && first == First::Listed) { vec![Ipv4Addr::new(127, 0, 0, 2)] } else { Vec::new() });
        let reports = Reports { reports: usize::from(messages > 0), messages, passed, ..Reports::default() };
        Ok(Done::Reputation(Reputation {
            names: (0..names.len()).map(answer).collect(),
            deliveries: Seen::Known(Deliveries { delivered, bounced, ..Deliveries::default() }),
            reports: Seen::Known(reports),
        }))
    })
}

fn source(asks: Arc<Server>, dns: Arc<dyn DnsLookup>, relay: bool) -> ReputationSource {
    ReputationSource { server: "srv-1".to_string(), domain: "example.org".to_string(), relay, ip: Some(IP.to_string()), asks, dns }
}

fn value(samples: &[Sample], name: &str) -> Option<f64> {
    samples.iter().find(|s| s.key.name == name).map(|s| s.value)
}

#[test]
fn a_clean_server_gives_four_numbers_with_the_server_and_the_domain_on_each() {
    let server = Arc::new(server(First::Clear, (120, 2), (100, 100)));
    let got = source(server.clone(), dns_with_name(), false).collect(&Context::at(NOW));
    assert_eq!(got.gaps, Vec::new());
    assert_eq!(value(&got.samples, "mail.rep.rdns.failed"), Some(0.0));
    assert_eq!(value(&got.samples, "mail.rep.listed.count"), Some(0.0));
    let bounce = value(&got.samples, "mail.rep.bounce.percent").expect("a bounce rate");
    assert!((bounce - 100.0 * 2.0 / 122.0).abs() < 1e-9, "{bounce}");
    assert_eq!(value(&got.samples, "mail.rep.dmarc.pass.percent"), Some(100.0));
    assert_eq!(got.samples.len(), 4);
    for s in &got.samples {
        assert_eq!((s.key.label("server"), s.key.label("domain")), (Some("srv-1"), Some("example.org")), "{}", s.key.name);
    }
    assert_eq!(server.orders().len(), 1, "one call to the server");
}

#[test]
fn a_listing_is_counted_a_missing_reverse_name_is_one_and_a_part_of_the_mail_that_fails_is_said() {
    let got = source(Arc::new(server(First::Listed, (80, 20), (100, 60))), dns_without_name(), false).collect(&Context::at(NOW));
    assert_eq!(value(&got.samples, "mail.rep.listed.count"), Some(1.0));
    assert_eq!(value(&got.samples, "mail.rep.rdns.failed"), Some(1.0));
    assert_eq!(value(&got.samples, "mail.rep.bounce.percent"), Some(20.0));
    assert_eq!(value(&got.samples, "mail.rep.dmarc.pass.percent"), Some(60.0));
}

#[test]
fn a_domain_with_a_relay_has_no_reverse_name_and_asks_only_the_lists_about_the_domain() {
    let server = Arc::new(server(First::Clear, (120, 2), (0, 0)));
    let got = source(server.clone(), dns_with_name(), true).collect(&Context::at(NOW));
    assert_eq!(value(&got.samples, "mail.rep.rdns.failed"), None, "the reverse name of the server says nothing for a relay");
    let [Order::LookReputation { names, .. }] = &server.orders()[..] else { panic!("one question") };
    assert!(!names.is_empty() && names.iter().all(|name| name.as_str().ends_with(".dbl.spamhaus.org")), "only the list of domains is asked: {names:?}");
}

#[test]
fn what_was_not_measured_is_not_written_and_a_server_that_does_not_answer_is_a_gap() {
    let got = source(Arc::new(Server::down()), dns_with_name(), false).collect(&Context::at(NOW));
    assert_eq!(got.gaps.len(), 1);
    assert_eq!((got.gaps[0].kind, got.gaps[0].what.as_str(), got.gaps[0].part), (GapKind::Unreachable, "reputation", Part::Mail));
    assert_eq!(got.gaps[0].source, "reputation:srv-1:example.org");
    assert_eq!(value(&got.samples, "mail.rep.rdns.failed"), Some(0.0), "the reverse name is asked from here, not from the server");
    for name in ["mail.rep.listed.count", "mail.rep.bounce.percent", "mail.rep.dmarc.pass.percent"] {
        assert_eq!(value(&got.samples, name), None, "{name} would be a zero that was never measured");
    }
}

#[test]
fn too_few_mails_for_a_rate_and_no_report_yet_leave_those_numbers_out() {
    let got = source(Arc::new(server(First::Clear, (5, 1), (0, 0))), dns_with_name(), false).collect(&Context::at(NOW));
    assert_eq!(value(&got.samples, "mail.rep.bounce.percent"), None);
    assert_eq!(value(&got.samples, "mail.rep.dmarc.pass.percent"), None);
    assert_eq!(value(&got.samples, "mail.rep.listed.count"), Some(0.0));
}

#[test]
fn a_part_that_the_server_does_not_know_is_no_number_and_no_gap() {
    let part = |order: &Order| {
        let Order::LookReputation { names, .. } = order else { panic!("{order:?}") };
        Ok(Done::Reputation(Reputation { names: vec![Seen::NotKnown; names.len()], deliveries: Seen::NotKnown, reports: Seen::NotKnown }))
    };
    let got = source(Arc::new(Server::new(part)), dns_with_name(), false).collect(&Context::at(NOW));
    assert_eq!(value(&got.samples, "mail.rep.bounce.percent"), None);
    assert_eq!(value(&got.samples, "mail.rep.dmarc.pass.percent"), None);
    assert_eq!(got.gaps, Vec::new());
}

#[test]
fn the_id_names_the_server_and_the_domain_and_starts_the_way_the_cadence_reads_it() {
    let s = source(Arc::new(Server::down()), dns_with_name(), false);
    assert_eq!(s.id(), "reputation:srv-1:example.org");
    assert!(s.id().starts_with(ID_PREFIX));
    assert_eq!(s.part(), Part::Mail);
}

#[test]
fn a_domain_is_looked_at_when_its_mail_server_can_be_asked() {
    let dns = dns_with_name();
    let mut workspace = admin_model::sample();
    assert!(sources(&workspace, &BTreeMap::new(), &dns, &[]).is_empty(), "no way there, no look");

    let id = workspace.servers[0].id.clone();
    workspace.server_mut(&id).expect("a server").ipv4 = Some(IP.to_string());
    let asks: Arc<dyn Asks> = Arc::new(Server::down());
    let found = sources(&workspace, &BTreeMap::from([(id, asks)]), &dns, &["example.org".to_string()]);
    assert_eq!(found.len(), 1, "one look for the one domain");
    assert!(found[0].id().starts_with(ID_PREFIX) && found[0].id().ends_with(":example.org"), "{}", found[0].id());
}

#[test]
fn the_cadence_of_a_reputation_look_is_slow_and_the_other_sources_keep_theirs() {
    let reputation: Arc<dyn Source> = Arc::new(source(Arc::new(Server::down()), dns_with_name(), false));
    let mut last = std::collections::BTreeMap::new();
    last.insert(reputation.id(), NOW);
    let base = 60;
    assert!(gather::due(vec![reputation.clone()], &last, NOW + base * 10, base).is_empty(), "ten minutes after a look is too early");
    assert_eq!(gather::due(vec![reputation.clone()], &last, NOW + gather::REPUTATION_STEP, base).len(), 1);
    assert_eq!(gather::due(vec![reputation], &std::collections::BTreeMap::new(), NOW, base).len(), 1, "a source never looked at is due");
    assert_eq!(gather::cadence(Part::Mail, base), base);
}

#[test]
fn the_metrics_are_in_the_catalog_with_the_kinds_the_panels_draw() {
    use azlin_metrics::{model::info, Kind, Unit};
    for (name, kind, unit) in [
        ("mail.rep.rdns.failed", Kind::State, Unit::None),
        ("mail.rep.listed.count", Kind::Gauge, Unit::Count),
        ("mail.rep.bounce.percent", Kind::Gauge, Unit::Percent),
        ("mail.rep.dmarc.pass.percent", Kind::Gauge, Unit::Percent),
    ] {
        let entry = info(name).unwrap_or_else(|| panic!("{name} is not in the catalog"));
        assert_eq!((entry.kind, entry.unit), (kind, unit), "{name}");
    }
}
