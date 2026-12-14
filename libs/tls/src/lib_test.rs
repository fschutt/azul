//! The policy of a TLS client: the hybrid groups for every host, a classical group only through a
//! named allowance, and a refusal that names the host and the groups.

use std::{io::Read, net::TcpStream, sync::Arc};

use azul_core::tls_testing::{serve_tls_classical_only_with, serve_tls_hybrid, Protocol, TestCa};
use rustls::pki_types::{pem::PemObject, CertificateDer, ServerName};

use super::*;

const NOW: u64 = 1_800_000_000;
const SECP384R1_MLKEM1024: u16 = 0x11ED;
const X25519_MLKEM768: u16 = 0x11EC;
const X25519: u16 = 0x001D;

fn codes(provider: &CryptoProvider) -> Vec<u16> {
    provider.kx_groups.iter().map(|group| u16::from(group.name())).collect()
}

#[test]
fn the_strict_provider_offers_the_hybrid_groups_and_tls_1_3_only() {
    let provider = strict_provider();
    assert_eq!(codes(&provider), vec![SECP384R1_MLKEM1024, X25519_MLKEM768]);
    assert!(
        provider.cipher_suites.iter().all(|suite| matches!(suite, rustls::SupportedCipherSuite::Tls13(_))),
        "no TLS 1.2 suite"
    );
}

#[test]
fn a_client_with_no_allowance_is_strict_for_every_host() {
    let tls = ClientTls::default();
    assert!(tls.allowances().is_empty());
    for host in ["api.example", "127.0.0.1", "a.b.example"] {
        let groups = tls.groups_at(host, NOW);
        assert!(groups.post_quantum_only(), "{host}");
        assert!(groups.rule_use.is_none(), "{host}");
        let (provider, used) = tls.provider_at(host, NOW);
        assert_eq!(codes(&provider), vec![SECP384R1_MLKEM1024, X25519_MLKEM768], "{host}");
        assert!(used.is_none(), "{host}");
    }
    assert!(tls.relaxed_provider_at(NOW).is_none(), "no allowance, no second provider");
}

#[test]
fn an_allowance_is_for_the_host_it_names_and_for_no_other() {
    let tls = ClientTls::strict().allowing("old.example", "the provider's server has no hybrid group", "AzMail", NOW).unwrap();
    let (provider, used) = tls.provider_at("old.example", NOW + 1);
    let codes = codes(&provider);
    assert_eq!(&codes[..2], &[SECP384R1_MLKEM1024, X25519_MLKEM768], "the hybrid groups stay first");
    assert!(codes.contains(&X25519), "{codes:?}");
    let used = used.expect("the use is to be logged");
    assert_eq!(used.peer, "old.example");
    assert_eq!(used.reason, "the provider's server has no hybrid group");
    assert_eq!(used.set_by, "AzMail");
    assert!(tls.is_strict_for("new.example", NOW + 1));
    assert!(tls.is_strict_for("sub.old.example", NOW + 1), "a name is not its domain");
    assert!(tls.relaxed_provider_at(NOW + 1).is_some());
}

#[test]
fn an_allowance_for_a_domain_or_for_every_host_is_a_pattern_and_says_so() {
    let domain = ClientTls::strict().allowing("*.old.example", "a provider's whole domain", "AzMaps", NOW).unwrap();
    assert!(!domain.is_strict_for("tiles.old.example", NOW));
    assert!(domain.is_strict_for("old.example", NOW));
    assert!(domain.is_strict_for("tiles.new.example", NOW));
    let every = ClientTls::strict().allowing("*", "a developer tool that reaches the public web", "azul-doc", NOW).unwrap();
    assert!(!every.is_strict_for("anyone.example", NOW));
}

#[test]
fn an_allowance_ends_after_90_days_and_never_starts_on_an_unknown_clock() {
    let tls = ClientTls::strict().allowing("old.example", "no hybrid group", "me", NOW).unwrap();
    assert!(!tls.is_strict_for("old.example", NOW + 1));
    assert!(tls.is_strict_for("old.example", NOW + 90 * 24 * 60 * 60), "ended");
    assert!(tls.is_strict_for("old.example", 0), "the clock is unknown: no allowance");
    assert!(tls.relaxed_provider_at(NOW + 90 * 24 * 60 * 60).is_none());
}

#[test]
fn an_allowance_needs_a_reason_a_host_and_stays_under_the_cap() {
    assert!(ClientTls::strict().allowing("old.example", "  ", "me", NOW).is_err(), "no reason");
    assert!(ClientTls::strict().allowing(" ", "no hybrid group", "me", NOW).is_err(), "no host");
    let mut tls = ClientTls::strict();
    for i in 0..MAX_ALLOWANCES {
        tls = tls.allowing(&format!("h{i}.example"), "no hybrid group", "me", NOW).unwrap();
    }
    assert_eq!(tls.allowances().len(), MAX_ALLOWANCES);
    assert!(tls.clone().allowing("one-more.example", "no hybrid group", "me", NOW).is_err(), "over the cap");
    assert!(tls.allowing("h0.example", "another reason", "me", NOW).is_ok(), "a host already in the list is changed");
}

#[test]
fn the_log_line_names_the_host_the_reason_and_who_set_it() {
    let tls = ClientTls::strict().allowing("old.example", "no hybrid group", "AzMail", NOW).unwrap();
    let used = tls.groups_at("old.example", NOW).rule_use.unwrap();
    let line = announcement(&used);
    for needed in ["old.example", "no hybrid group", "AzMail", "crypto-weaker-allowed"] {
        assert!(line.contains(needed), "{needed}: {line}");
    }
}

#[test]
fn the_alerts_of_a_server_with_no_common_group_are_told_from_the_other_failures() {
    use rustls::{AlertDescription, CertificateError};
    for alert in [
        AlertDescription::HandshakeFailure,
        AlertDescription::InsufficientSecurity,
        AlertDescription::ProtocolVersion,
        AlertDescription::IllegalParameter,
    ] {
        assert!(is_missing_group(&rustls::Error::AlertReceived(alert)), "{alert:?}");
    }
    assert!(!is_missing_group(&rustls::Error::AlertReceived(AlertDescription::BadCertificate)));
    assert!(!is_missing_group(&rustls::Error::InvalidCertificate(CertificateError::UnknownIssuer)));
    assert!(!is_missing_group(&rustls::Error::General(String::from("x"))));
}

fn roots_of(ca: &TestCa) -> rustls::RootCertStore {
    let mut roots = rustls::RootCertStore::empty();
    for cert in CertificateDer::pem_slice_iter(ca.cert_pem.as_bytes()) {
        roots.add(cert.expect("the root parses")).expect("the root is a root");
    }
    roots
}

/// One connection of a loopback client to `port`: the handshake, then the greeting. The error is the
/// stream's, as a program gets it.
fn greeting(provider: Arc<CryptoProvider>, ca: &TestCa, port: u16) -> Result<String, std::io::Error> {
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("the versions")
        .with_root_certificates(roots_of(ca))
        .with_no_client_auth();
    let tcp = TcpStream::connect(("127.0.0.1", port))?;
    let name = ServerName::try_from("127.0.0.1").expect("a server name");
    let connection = rustls::ClientConnection::new(Arc::new(config), name).expect("a connection");
    let mut tls = rustls::StreamOwned::new(connection, tcp);
    let mut text = [0_u8; 32];
    let read = tls.read(&mut text)?;
    Ok(String::from_utf8_lossy(&text[..read]).into_owned())
}

#[test]
fn a_server_with_no_hybrid_group_is_refused_with_the_host_and_the_groups() {
    let ca = TestCa::new("azul test root tls policy classical");
    let (port, seen) = serve_tls_classical_only_with(ca.server_for_loopback(), Protocol::Greeting("* OK ready\r\n"));
    let tls = ClientTls::strict();
    let refused = greeting(tls.provider_for("127.0.0.1"), &ca, port).expect_err("a host with no hybrid group is refused");
    let refusal = tls.explain_chain("127.0.0.1", &refused).expect("the refusal names it");
    assert_eq!(refusal.peer, "127.0.0.1");
    assert_eq!(refusal.missing, vec![SECP384R1_MLKEM1024, X25519_MLKEM768]);
    let words = tls.describe("127.0.0.1", &refused);
    for needed in ["tls-no-post-quantum-group", "127.0.0.1", "SecP384r1MLKEM1024", "X25519MLKEM768", SETTING] {
        assert!(words.contains(needed), "{needed}: {words}");
    }
    assert!(seen.recv().expect("seen").is_err(), "the server saw no greeting go out");
}

#[test]
fn the_same_server_is_reached_when_the_caller_names_the_host_and_says_why() {
    let ca = TestCa::new("azul test root tls policy allowed");
    let (port, seen) = serve_tls_classical_only_with(ca.server_for_loopback(), Protocol::Greeting("* OK ready\r\n"));
    let tls = ClientTls::strict().allowing("127.0.0.1", "a test server that has no hybrid group", "the test", unix_now()).unwrap();
    let text = greeting(tls.provider_for("127.0.0.1"), &ca, port).expect("an allowed host is reached");
    assert!(text.starts_with("* OK"), "{text}");
    assert!(seen.recv().expect("seen").is_ok());
    // The allowance is for that host: another name of the machine gets the strict provider.
    assert!(tls.is_strict_for("localhost", unix_now()));
}

#[test]
fn a_refused_certificate_is_no_refusal_of_a_group() {
    let ca = TestCa::new("azul test root tls policy trusted");
    let other = TestCa::new("azul test root tls policy other");
    let (port, _seen, _group) = serve_tls_hybrid(ca.server_for_loopback());
    let tls = ClientTls::strict();
    let refused = greeting(tls.provider_for("127.0.0.1"), &other, port).expect_err("a root that signed nothing here");
    assert!(tls.explain_chain("127.0.0.1", &refused).is_none(), "{refused}");
    assert_eq!(tls.describe("127.0.0.1", &refused), refused.to_string());
}
