//! What the engine adds to the TLS connector of the provider crate: the limit of hosts and the
//! diagnostic of a full memory. The memory and the connector are tested in `rustls-rustcrypto-azul`
//! (`tests/kx_memory.rs`, `tests/ureq_connector.rs`); what a client does with them is in
//! `http_tls_hrr_test.rs`.

use std::time::Instant;

use rustls::pki_types::ServerName;
use rustls::NamedGroup;

use super::*;
use crate::http::{HttpClientConfig, DEFAULT_TLS_MEMORY_HOSTS};

fn host(name: &'static str) -> ServerName<'static> {
    ServerName::try_from(name).expect("a valid name")
}

fn said(text: &str) -> bool {
    azul_core::diagnostics::any_contains(text)
}

#[test]
fn a_full_memory_says_so_once_through_the_diagnostics() {
    let connector = memory_connector(3);
    let memory = connector.sessions().memory();
    let now = Instant::now();
    for name in [
        "h0.kx-full.example",
        "h1.kx-full.example",
        "h2.kx-full.example",
    ] {
        memory.remember(host(name), NamedGroup::X25519, now);
    }
    assert_eq!(memory.hosts(), 3);
    assert!(!said("h0.kx-full.example"));

    memory.remember(host("h3.kx-full.example"), NamedGroup::X25519, now);
    assert_eq!(memory.evicted(), 1);
    assert!(said("h0.kx-full.example is forgotten to make room"));

    // The next one is forgotten too, and not said again.
    memory.remember(host("h4.kx-full.example"), NamedGroup::X25519, now);
    assert_eq!(memory.evicted(), 2);
    assert!(!said("h1.kx-full.example is forgotten to make room"));
}

#[test]
fn the_setting_is_capped_at_its_limit_and_a_larger_one_is_said() {
    assert_eq!(capped_hosts(0), 0);
    assert_eq!(capped_hosts(1024), 1024);
    assert_eq!(
        capped_hosts(MAX_TLS_MEMORY_HOSTS),
        MAX_TLS_MEMORY_HOSTS as usize
    );
    assert!(!said("tls_memory_hosts is 70001"));
    assert_eq!(capped_hosts(70_001), MAX_TLS_MEMORY_HOSTS as usize);
    assert!(said("tls_memory_hosts is 70001, above the limit 65536"));
    assert_eq!(DEFAULT_TLS_MEMORY_HOSTS, 1024);
    assert_eq!(HttpClientConfig::default().tls_memory_hosts, 1024);
}

fn names(list: &[&str]) -> Vec<azul_css::AzString> {
    list.iter().map(|name| azul_css::AzString::from((*name).to_string())).collect()
}

#[test]
fn a_name_matches_exactly_below_a_suffix_or_everywhere() {
    let exact = ClassicalHosts::named(&names(&["Old.Example.com"]), "an old server", "the setting")
        .expect("named with a reason");
    assert!(exact.names("old.example.com"));
    assert!(exact.names("OLD.EXAMPLE.COM."));
    assert!(!exact.names("example.com"));
    assert!(!exact.names("x.old.example.com"));
    assert!(!exact.names(""));

    let below = ClassicalHosts::named(&names(&["*.example.com"]), "old servers", "the setting")
        .expect("named with a reason");
    assert!(below.names("a.example.com"));
    assert!(below.names("a.b.example.com"));
    assert!(!below.names("example.com"), "the suffix itself is not below it");
    assert!(!below.names("badexample.com"));
    assert!(!below.names(".example.com"));

    let any = ClassicalHosts::named(&names(&["*"]), "the public web", "the setting").expect("named");
    assert!(any.names("anything.example"));
    assert!(any.names("[::1]"));
    assert!(!any.names(""));

    // A star anywhere else names nothing.
    let odd = ClassicalHosts::named(&names(&["a*.example.com", "*.*.example.com"]), "odd", "the setting")
        .expect("named");
    assert!(!odd.names("ab.example.com") && !odd.names("a.b.example.com"));
}

#[test]
fn an_allowance_without_a_reason_or_without_hosts_is_not_taken_and_the_first_is_said() {
    assert!(ClassicalHosts::named(&[], "a reason", "the setting").is_none());
    assert!(ClassicalHosts::named(&names(&["", "  "]), "a reason", "the setting").is_none());
    assert!(!said("no-reason-host.example"));
    assert!(ClassicalHosts::named(&names(&["no-reason-host.example"]), "  ", "the-no-reason-setting").is_none());
    assert!(said("the-no-reason-setting names 1 host(s) without a reason"));
}

#[test]
fn a_longer_list_is_cut_to_the_limit_and_said() {
    let many: Vec<String> = (0..MAX_TLS_CLASSICAL_HOSTS + 5).map(|i| format!("host{i}.cut.example")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    let allowance = ClassicalHosts::named(&names(&many), "a long list", "the-cut-setting").expect("named");
    assert!(said(&format!(
        "the-cut-setting names {} hosts, above the limit {MAX_TLS_CLASSICAL_HOSTS}",
        MAX_TLS_CLASSICAL_HOSTS + 5
    )));
    assert!(allowance.names(&format!("host{}.cut.example", MAX_TLS_CLASSICAL_HOSTS - 1)));
    assert!(!allowance.names(&format!("host{MAX_TLS_CLASSICAL_HOSTS}.cut.example")));
}

#[test]
fn a_use_of_the_allowance_is_logged_with_the_host_the_reason_and_the_setting() {
    let allowance = ClassicalHosts::named(&names(&["logged.example"]), "the box runs a 2019 server", "the-logging-setting")
        .expect("named");
    allowance.announce("logged.example");
    assert!(said("logged.example: classical key exchange groups are allowed"));
    assert!(said("the box runs a 2019 server"));
    assert!(said("allowed by the-logging-setting"));
}

#[test]
fn the_alerts_of_a_host_without_a_group_are_told_from_other_failures() {
    use rustls::{AlertDescription, Error as Rustls};
    let io = |e: Rustls| ureq::Error::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, e));
    assert!(is_missing_group(&io(Rustls::AlertReceived(AlertDescription::HandshakeFailure))));
    assert!(is_missing_group(&io(Rustls::AlertReceived(AlertDescription::ProtocolVersion))));
    assert!(is_missing_group(&ureq::Error::Rustls(Rustls::AlertReceived(AlertDescription::InsufficientSecurity))));
    assert!(!is_missing_group(&io(Rustls::AlertReceived(AlertDescription::BadCertificate))));
    assert!(!is_missing_group(&io(Rustls::General("another failure".to_string()))));
    assert!(!is_missing_group(&ureq::Error::Timeout(ureq::Timeout::Global)));
}

#[test]
fn the_refusal_names_the_host_both_groups_the_code_and_the_setting() {
    let text = TlsRefused::NoGroup { host: "old.example".to_string() }.to_string();
    for part in ["old.example", "SecP384r1MLKEM1024 (0x11ed)", "X25519MLKEM768 (0x11ec)", REFUSAL_CODE, "tls_classical_hosts", "does not fall back"] {
        assert!(text.contains(part), "{part}: {text}");
    }
    let text = TlsRefused::NotNamed { host: "other.example".to_string() }.to_string();
    for part in ["other.example", REFUSAL_CODE, "tls_classical_hosts"] {
        assert!(text.contains(part), "{part}: {text}");
    }
}
