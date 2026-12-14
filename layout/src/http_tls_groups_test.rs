//! The key exchange group an HTTPS request ends with. The client offers the post-quantum hybrid
//! groups first, so against a server that has them the handshake settles on `SecP384r1MLKEM1024`
//! (0x11ED). A server without them is still reached with a classical group.
//!
//! The server is the loopback stand-in of `tls_testing`, built on the same provider and so on the
//! same groups. It reports the group of every handshake from its own side.

use std::io::{Read, Write};

use azul_core::tls::TrustRoots;

use super::*;
use crate::tls_testing::{pems, serve_tls_classical_only, serve_tls_hybrid, TestCa};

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
