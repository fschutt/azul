//! The reputation as history: the four numbers of one look, what is left out and why, and which
//! domains are looked at. The server and the DNS are stand-ins.

use std::{path::Path, sync::Arc};

use azlin_metrics::Sample;

use super::*;
use crate::{
    admin_model,
    dns::{Kind as Dns, StaticDns},
    metrics::{
        gather,
        source::GapKind,
        testkit::{target, FakeSsh, NOW},
    },
    rep_dmarc_server::{BEGIN, END},
    rep_dnsbl::{reversed, DNSBLS},
    ssh_keys::KeyRef,
    words::Words,
};

const IP: &str = "203.0.113.7";

fn dns_with_name() -> Arc<dyn DnsLookup> {
    Arc::new(StaticDns::new().with(&format!("{}.in-addr.arpa", reversed(IP).unwrap_or_default()), Dns::Ptr, &["mail.example.org"]).with("mail.example.org", Dns::A, &[IP]))
}

fn dns_without_name() -> Arc<dyn DnsLookup> {
    Arc::new(StaticDns::new())
}

/// What the server prints for the look: every list answers its test, the first one names the subject
/// when `listed`, then the delivery counts and the reports.
fn answer(listed: bool, delivery: &str, reports: &[String]) -> String {
    let mut text = String::new();
    for (i, list) in DNSBLS.iter().enumerate() {
        text.push_str(&format!("AZ-DNSBL={}-test=127.0.0.2\nAZ-DNSBL={}={}\n", list.id, list.id, if listed && i == 0 { "127.0.0.4" } else { "" }));
    }
    text.push_str(&format!("AZ-DELIVERY={delivery}\nAZ-DMARC-QUERY=ok\n"));
    for report in reports {
        text.push_str(&format!("{BEGIN}\n{report}\n\n{END}\n"));
    }
    text
}

fn report(id: &str, rows: &[(u64, &str)]) -> String {
    let records: Vec<String> = rows.iter().map(|(count, result)| format!(r#"{{"sourceIp":"{IP}","count":{count},"evaluatedDkim":"{result}","evaluatedSpf":"{result}"}}"#)).collect();
    format!(r#"{{"report":{{"reportId":"{id}","orgName":"google.com","policyDomain":"example.org","records":[{}]}}}}"#, records.join(","))
}

fn source(ssh: Arc<FakeSsh>, dns: Arc<dyn DnsLookup>, relay: bool) -> ReputationSource {
    ReputationSource { server: "srv-1".to_string(), domain: "example.org".to_string(), relay, ip: Some(IP.to_string()), ssh, target: target(), dns }
}

fn value(samples: &[Sample], name: &str) -> Option<f64> {
    samples.iter().find(|s| s.key.name == name).map(|s| s.value)
}

#[test]
fn a_clean_server_gives_four_numbers_with_the_server_and_the_domain_on_each() {
    let ssh = Arc::new(FakeSsh::says(&answer(false, "120 6 5 2", &[report("r-1", &[(100, "pass")])])));
    let got = source(ssh.clone(), dns_with_name(), false).collect(&Context::at(NOW));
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
    assert_eq!(ssh.calls().len(), 1, "one call to the server");
}

#[test]
fn a_listing_is_counted_a_missing_reverse_name_is_one_and_a_part_of_the_mail_that_fails_is_said() {
    let ssh = Arc::new(FakeSsh::says(&answer(true, "80 4 6 20", &[report("r-1", &[(60, "pass"), (40, "fail")])])));
    let got = source(ssh, dns_without_name(), false).collect(&Context::at(NOW));
    assert_eq!(value(&got.samples, "mail.rep.listed.count"), Some(1.0));
    assert_eq!(value(&got.samples, "mail.rep.rdns.failed"), Some(1.0));
    assert_eq!(value(&got.samples, "mail.rep.bounce.percent"), Some(20.0));
    assert_eq!(value(&got.samples, "mail.rep.dmarc.pass.percent"), Some(60.0));
}

#[test]
fn a_domain_with_a_relay_has_no_reverse_name_and_asks_only_the_lists_about_the_domain() {
    let ssh = Arc::new(FakeSsh::says(&answer(false, "120 6 5 2", &[])));
    let got = source(ssh.clone(), dns_with_name(), true).collect(&Context::at(NOW));
    assert_eq!(value(&got.samples, "mail.rep.rdns.failed"), None, "the reverse name of the server says nothing for a relay");
    let script = ssh.calls().remove(0);
    assert!(!script.contains("zen.spamhaus.org"), "the list of addresses is not asked");
    assert!(script.contains("dbl.spamhaus.org"), "the list of domains is");
}

#[test]
fn what_was_not_measured_is_not_written_and_a_server_that_does_not_answer_is_a_gap() {
    let down = Arc::new(FakeSsh::new(|_| Err(Words::new("azworkspace-ssh-unreachable").arg("host", IP))));
    let got = source(down, dns_with_name(), false).collect(&Context::at(NOW));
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
    let ssh = Arc::new(FakeSsh::says(&answer(false, "5 0 0 1", &[])));
    let got = source(ssh, dns_with_name(), false).collect(&Context::at(NOW));
    assert_eq!(value(&got.samples, "mail.rep.bounce.percent"), None);
    assert_eq!(value(&got.samples, "mail.rep.dmarc.pass.percent"), None);
    assert_eq!(value(&got.samples, "mail.rep.listed.count"), Some(0.0));
}

#[test]
fn the_tool_that_did_not_run_and_a_script_that_did_not_end_well_are_told_not_counted() {
    let failed = Arc::new(FakeSsh::new(|_| Ok(crate::ssh::Output { code: 1, ..crate::ssh::Output::default() })));
    let got = source(failed, dns_with_name(), false).collect(&Context::at(NOW));
    assert_eq!(got.gaps.len(), 1);
    assert_eq!(got.gaps[0].why.key, "azworkspace-rep-look-failed");

    let without_tool = Arc::new(FakeSsh::says(&format!("{}AZ-DMARC-QUERY=failed\n", answer(false, "120 6 5 2", &[]).replace("AZ-DMARC-QUERY=ok\n", ""))));
    let got = source(without_tool, dns_with_name(), false).collect(&Context::at(NOW));
    assert_eq!(value(&got.samples, "mail.rep.dmarc.pass.percent"), None);
    assert_eq!(got.gaps, Vec::new(), "a server without the tool is no error of the look");
}

#[test]
fn the_id_names_the_server_and_the_domain_and_starts_the_way_the_cadence_reads_it() {
    let s = source(Arc::new(FakeSsh::says("")), dns_with_name(), false);
    assert_eq!(s.id(), "reputation:srv-1:example.org");
    assert!(s.id().starts_with(ID_PREFIX));
    assert_eq!(s.part(), Part::Mail);
}

fn with_key_and_code(mut workspace: admin_model::Workspace) -> admin_model::Workspace {
    let id = workspace.servers[0].id.clone();
    let server = workspace.server_mut(&id).expect("a server");
    server.key = Some(KeyRef { label: "one".to_string(), path: "/keys/one".to_string(), algorithm: "ssh-ed25519".to_string(), public_line: None, fingerprint: None, key_id: None, generated: false });
    server.ipv4 = Some(IP.to_string());
    workspace
}

#[test]
fn a_domain_is_looked_at_when_its_mail_server_has_a_key_and_a_confirmed_code() {
    let ssh: Arc<dyn SshTransport> = Arc::new(FakeSsh::says(""));
    let dns = dns_with_name();
    let none = sources(&admin_model::sample(), Path::new("/h"), &ssh, &dns, &[]);
    assert!(none.is_empty(), "no key, no look");

    let found = sources(&with_key_and_code(admin_model::sample()), Path::new("/h"), &ssh, &dns, &["example.org".to_string()]);
    assert_eq!(found.len(), 1, "one look for the one domain");
    assert!(found[0].id().starts_with(ID_PREFIX) && found[0].id().ends_with(":example.org"), "{}", found[0].id());

    let mut unconfirmed = with_key_and_code(admin_model::sample());
    unconfirmed.servers[0].host_key = None;
    assert!(sources(&unconfirmed, Path::new("/h"), &ssh, &dns, &[]).is_empty(), "no confirmed code, no look");
}

#[test]
fn the_cadence_of_a_reputation_look_is_slow_and_the_other_sources_keep_theirs() {
    let reputation: Arc<dyn Source> = Arc::new(source(Arc::new(FakeSsh::says("")), dns_with_name(), false));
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
