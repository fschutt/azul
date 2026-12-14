//! The key exchange group an HTTPS request ends with. The client offers the post-quantum hybrid
//! groups first, so against a server that has them the handshake settles on `SecP384r1MLKEM1024`
//! (0x11ED). A server without them is refused, with a diagnostic that names the host and the
//! groups; it is reached with a classical group only when the caller names it, with the reason.
//!
//! The server is the loopback stand-in of `tls_testing`, built on the same provider and so on the
//! same groups. It reports the group of every handshake from its own side.

use std::io::{Read, Write};

use azul_core::tls::TrustRoots;

use super::*;
use crate::tls_testing::{
    pems, serve_tls_classical_only, serve_tls_classical_only_with, serve_tls_hybrid, Protocol, TestCa,
};

/// The code point of `SecP384r1MLKEM1024`.
const SECP384R1_MLKEM1024: u16 = 0x11ED;

fn pinned(ca: &TestCa) -> TrustRoots {
    TrustRoots::pinned(pems(&[ca]))
}

#[test]
fn a_request_to_a_server_with_hybrid_groups_settles_on_the_strongest_one() {
    let ca = TestCa::new("azul test root hybrid");
    let (port, seen, group) = serve_tls_hybrid(ca.server_for_loopback());
    let config = HttpRequestConfig::default().with_timeout(10).with_trust_roots(pinned(&ca));
    let answer = http_get_with_config(&format!("https://127.0.0.1:{port}/hybrid"), &config)
        .expect("the handshake and the request succeed");
    assert_eq!(answer.status_code, 200);
    assert_eq!(seen.recv().expect("seen").as_deref(), Ok("GET /hybrid HTTP/1.1"));
    assert_eq!(group.recv().expect("the server reports its group"), SECP384R1_MLKEM1024);
}

#[test]
fn a_pooled_client_settles_on_the_strongest_group_too() {
    let ca = TestCa::new("azul test root hybrid pooled");
    let (port, _seen, group) = serve_tls_hybrid(ca.server_for_loopback());
    let client = HttpClient::create(HttpClientConfig::default().with_trust_roots(pinned(&ca)));
    let config = HttpRequestConfig::default().with_timeout(10).with_client(client);
    let answer = http_get_with_config(&format!("https://127.0.0.1:{port}/pooled"), &config)
        .expect("the handshake and the request succeed");
    assert_eq!(answer.status_code, 200);
    assert_eq!(group.recv().expect("the server reports its group"), SECP384R1_MLKEM1024);
}

#[test]
fn the_rustls_configuration_for_a_starttls_client_settles_on_it_as_well() {
    let ca = TestCa::new("azul test root hybrid rustls");
    let (port, _seen, group) = serve_tls_hybrid(ca.server_for_loopback());
    let config = rustls_client_config(&pinned(&ca)).expect("the pinned root loads");
    let name = rustls::pki_types::ServerName::try_from("127.0.0.1")
        .expect("an address is a server name")
        .to_owned();
    let connection = rustls::ClientConnection::new(config, name).expect("a client connection");
    let stream = std::net::TcpStream::connect(("127.0.0.1", port)).expect("connect");
    let mut tls = rustls::StreamOwned::new(connection, stream);
    tls.write_all(b"GET /starttls HTTP/1.1\r\nHost: localhost\r\n\r\n").expect("the request goes out");
    let mut reply = Vec::new();
    // The server ends with a close notify; a reset after the reply is no failure of the test.
    drop(tls.read_to_end(&mut reply));
    assert!(reply.starts_with(b"HTTP/1.1 200"), "the reply: {}", String::from_utf8_lossy(&reply));
    let from_client = tls.conn.negotiated_key_exchange_group().map(|g| u16::from(g.name()));
    assert_eq!(from_client, Some(SECP384R1_MLKEM1024));
    assert_eq!(group.recv().expect("the server reports its group"), SECP384R1_MLKEM1024);
}

#[test]
fn a_server_without_hybrid_groups_is_refused_and_the_diagnostic_names_the_host_and_the_groups() {
    let ca = TestCa::new("azul test root classical server");
    let (port, seen) = serve_tls_classical_only(ca.server_for_loopback());
    let config = HttpRequestConfig::default().with_timeout(10).with_trust_roots(pinned(&ca));
    let refused = http_get_with_config(&format!("https://127.0.0.1:{port}/classical"), &config)
        .expect_err("a host with no hybrid group is refused");
    let HttpError::TlsError(words) = &refused else {
        panic!("a TLS error is expected, not {refused:?}");
    };
    let words = words.as_str();
    assert!(words.contains("127.0.0.1"), "the host: {words}");
    assert!(words.contains("SecP384r1MLKEM1024") && words.contains("X25519MLKEM768"), "the groups: {words}");
    assert!(words.contains("tls-no-post-quantum-group"), "the code: {words}");
    // The handshake failed on the server's side, and no request was read.
    assert!(seen.recv().expect("seen").is_err());
}

#[test]
fn a_pooled_client_refuses_a_server_without_hybrid_groups_too() {
    let ca = TestCa::new("azul test root classical pooled");
    let (port, _seen) = serve_tls_classical_only(ca.server_for_loopback());
    let client = HttpClient::create(HttpClientConfig::default().with_trust_roots(pinned(&ca)));
    let config = HttpRequestConfig::default().with_timeout(10).with_client(client);
    let refused = http_get_with_config(&format!("https://127.0.0.1:{port}/pooled"), &config)
        .expect_err("a host with no hybrid group is refused");
    let HttpError::TlsError(words) = &refused else {
        panic!("a TLS error is expected, not {refused:?}");
    };
    assert!(words.as_str().contains("127.0.0.1") && words.as_str().contains("X25519MLKEM768"), "{words:?}");
}

#[test]
fn a_server_without_hybrid_groups_is_reached_when_the_caller_names_it_and_says_why() {
    let ca = TestCa::new("azul test root classical allowed");
    let (port, seen) = serve_tls_classical_only(ca.server_for_loopback());
    let hosts: StringVec = vec![AzString::from("127.0.0.1".to_string())].into();
    let reason = AzString::from("the loopback test server has no hybrid group".to_string());
    let config = HttpRequestConfig::default()
        .with_timeout(10)
        .with_trust_roots(pinned(&ca))
        .with_tls_classical_hosts(hosts.clone(), reason.clone());
    let answer = http_get_with_config(&format!("https://127.0.0.1:{port}/allowed"), &config)
        .expect("the host is named, so the classical groups are offered to it");
    assert_eq!(answer.status_code, 200);
    assert_eq!(seen.recv().expect("seen").as_deref(), Ok("GET /allowed HTTP/1.1"));
    // The same through a pooled client.
    let client = HttpClient::create(
        HttpClientConfig::default().with_trust_roots(pinned(&ca)).with_tls_classical_hosts(hosts, reason),
    );
    let config = HttpRequestConfig::default().with_timeout(10).with_client(client);
    let answer = http_get_with_config(&format!("https://127.0.0.1:{port}/pooled"), &config)
        .expect("the pooled client reaches it too");
    assert_eq!(answer.status_code, 200);
}

#[test]
fn a_host_the_caller_does_not_name_is_refused_though_another_is_named() {
    let ca = TestCa::new("azul test root classical other host");
    let (port, _seen) = serve_tls_classical_only(ca.server_for_loopback());
    let hosts: StringVec = vec![AzString::from("somewhere-else.example".to_string())].into();
    let reason = AzString::from("another host knows no hybrid group".to_string());
    let config = HttpRequestConfig::default()
        .with_timeout(10)
        .with_trust_roots(pinned(&ca))
        .with_tls_classical_hosts(hosts, reason);
    let refused = http_get_with_config(&format!("https://127.0.0.1:{port}/not-named"), &config)
        .expect_err("the allowance is for another host");
    assert!(matches!(&refused, HttpError::TlsError(words) if words.as_str().contains("tls-no-post-quantum-group")), "{refused:?}");
}

#[test]
fn a_list_of_hosts_without_a_reason_is_not_taken() {
    let ca = TestCa::new("azul test root classical no reason");
    let (port, _seen) = serve_tls_classical_only(ca.server_for_loopback());
    let hosts: StringVec = vec![AzString::from("127.0.0.1".to_string())].into();
    let config = HttpRequestConfig::default()
        .with_timeout(10)
        .with_trust_roots(pinned(&ca))
        .with_tls_classical_hosts(hosts, AzString::from(String::new()));
    let refused = http_get_with_config(&format!("https://127.0.0.1:{port}/no-reason"), &config)
        .expect_err("an allowance nobody explained is no allowance");
    assert!(matches!(&refused, HttpError::TlsError(words) if words.as_str().contains("tls-no-post-quantum-group")), "{refused:?}");
    assert!(azul_core::diagnostics::any_contains("HttpRequestConfig::with_tls_classical_hosts names 1 host(s) without a reason"));
}

#[test]
fn the_use_of_an_allowance_is_logged_and_a_wildcard_names_the_host() {
    let ca = TestCa::new("azul test root classical logged");
    let (port, _seen) = serve_tls_classical_only(ca.server_for_loopback());
    let hosts: StringVec = vec![AzString::from("*".to_string())].into();
    let reason = AzString::from("the loopback test server of the logging test".to_string());
    let config = HttpRequestConfig::default()
        .with_timeout(10)
        .with_trust_roots(pinned(&ca))
        .with_tls_classical_hosts(hosts, reason);
    let answer = http_get_with_config(&format!("https://127.0.0.1:{port}/logged"), &config)
        .expect("every host is named");
    assert_eq!(answer.status_code, 200);
    assert!(azul_core::diagnostics::any_contains("the loopback test server of the logging test"));
    assert!(azul_core::diagnostics::any_contains("127.0.0.1: classical key exchange groups are allowed"));
}

fn named(hosts: &[&str]) -> StringVec {
    hosts.iter().map(|host| AzString::from((*host).to_string())).collect::<Vec<_>>().into()
}

#[test]
fn a_redirect_off_the_named_hosts_is_refused_and_one_to_a_named_host_is_followed() {
    let ca = TestCa::new("azul test root classical redirect");
    // The second host knows the hybrid groups; it is reached under another name than the first.
    let (port_b, _seen_b, _group_b) = serve_tls_hybrid(ca.server_for_loopback());
    let location: &'static str = Box::leak(format!("https://localhost:{port_b}/landed").into_boxed_str());
    let (port_a, _seen_a) =
        serve_tls_classical_only_with(ca.server_for_loopback(), Protocol::Redirect(location));
    let start = format!("https://127.0.0.1:{port_a}/start");
    let reason = AzString::from("the first test host knows no hybrid group".to_string());

    // Only the first host is named: the redirect to `localhost` is refused, and the text says so.
    let config = HttpRequestConfig::default()
        .with_timeout(10)
        .with_trust_roots(pinned(&ca))
        .with_tls_classical_hosts(named(&["127.0.0.1"]), reason.clone());
    let refused = http_get_with_config(&start, &config).expect_err("the redirect leaves the named hosts");
    let HttpError::TlsError(words) = &refused else {
        panic!("a TLS error is expected, not {refused:?}");
    };
    let words = words.as_str();
    assert!(words.contains("localhost") && words.contains("does not name"), "{words}");
    assert!(words.contains("tls-no-post-quantum-group"), "{words}");

    // The same through a pooled client.
    let client = HttpClient::create(
        HttpClientConfig::default()
            .with_trust_roots(pinned(&ca))
            .with_tls_classical_hosts(named(&["127.0.0.1"]), reason.clone()),
    );
    let pooled = HttpRequestConfig::default().with_timeout(10).with_client(client);
    let refused = http_get_with_config(&start, &pooled).expect_err("the redirect leaves the named hosts");
    assert!(matches!(&refused, HttpError::TlsError(words) if words.as_str().contains("does not name")), "{refused:?}");

    // Both hosts are named: the redirect is followed.
    let config = HttpRequestConfig::default()
        .with_timeout(10)
        .with_trust_roots(pinned(&ca))
        .with_tls_classical_hosts(named(&["127.0.0.1", "localhost"]), reason);
    let answer = http_get_with_config(&start, &config).expect("both hosts are named");
    assert_eq!(answer.status_code, 200);
    assert!(answer.final_url.as_str().ends_with("/landed"), "{}", answer.final_url.as_str());
}
