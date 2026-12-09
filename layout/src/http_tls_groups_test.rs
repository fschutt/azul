//! The key exchange group an HTTPS request ends with. The client offers the post-quantum hybrid
//! groups first, so against a server that has them the handshake settles on `SecP384r1MLKEM1024`
//! (0x11ED). A server without them is still reached with a classical group.
//!
//! The server is the loopback stand-in of `tls_testing`, built on the same provider and so on the
//! same groups. It reports the group of every handshake from its own side.

use std::io::{Read, Write};

use azul_core::tls::TrustRoots;

use super::*;
use crate::tls_testing::{pems, serve_tls, serve_tls_hybrid, TestCa};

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
fn a_server_without_hybrid_groups_is_still_reached() {
    let ca = TestCa::new("azul test root classical server");
    let (port, seen) = serve_tls(ca.server_for_loopback());
    let config = HttpRequestConfig::default().with_timeout(10).with_trust_roots(pinned(&ca));
    let answer = http_get_with_config(&format!("https://127.0.0.1:{port}/classical"), &config)
        .expect("the client falls back to a classical group");
    assert_eq!(answer.status_code, 200);
    assert_eq!(seen.recv().expect("seen").as_deref(), Ok("GET /classical HTTP/1.1"));
}
