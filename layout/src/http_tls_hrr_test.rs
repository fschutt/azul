//! The extra round trip of a `HelloRetryRequest`, and what a client remembers about a host.
//!
//! The client offers `SecP384r1MLKEM1024` (0x11ED) first and sends its key share. A server that
//! knows another group answers with a `HelloRetryRequest`, which costs one round trip. The TLS
//! connector of the client keeps one configuration, and in its session store the group each host
//! took, so the next connection starts with that group's share. A pooled `HttpClient` has one agent,
//! so one such store. The stand-in servers of `tls_testing` close every connection, so each request
//! is a new connection, and they report the group and whether a retry was needed.
//!
//! The servers of one test share the name `127.0.0.1`, the key of the memory, on different ports.
//!
//! The client offers the hybrid groups only, so the host with a classical group alone is named in
//! the client's allowance.

use azul_core::tls::TrustRoots;

use super::*;
use crate::tls_testing::{pems, serve_tls_group_only, serve_tls_hybrid, TestCa};

const X25519_MLKEM768: u16 = 0x11EC;
const SECP384R1_MLKEM1024: u16 = 0x11ED;
const X25519: u16 = 0x001D;

fn client_trusting(cas: &[&TestCa]) -> HttpRequestConfig {
    client_remembering(cas, HttpClientConfig::default().tls_memory_hosts)
}

fn client_remembering(cas: &[&TestCa], hosts: u32) -> HttpRequestConfig {
    let roots = TrustRoots::pinned(pems(cas));
    let client = HttpClient::create(
        HttpClientConfig::default()
            .with_trust_roots(roots)
            .with_tls_memory_hosts(hosts),
    );
    HttpRequestConfig::default()
        .with_timeout(10)
        .with_client(client)
}

fn get(config: &HttpRequestConfig, port: u16, path: &str) -> HttpResult<HttpResponse> {
    http_get_with_config(&format!("https://127.0.0.1:{port}{path}"), config)
}

#[test]
fn a_client_pays_one_retry_for_a_host_with_another_group_and_remembers_it() {
    let ca = TestCa::new("azul test root retry remembered");
    let (port, _seen, group, retried) =
        serve_tls_group_only(ca.server_for_loopback(), X25519_MLKEM768);
    let config = client_trusting(&[&ca]);
    for round in 0..3 {
        assert_eq!(
            get(&config, port, "/a")
                .expect("the request succeeds")
                .status_code,
            200
        );
        assert_eq!(
            group.recv().expect("group"),
            X25519_MLKEM768,
            "round {round}"
        );
        // The first handshake needs the retry; the next ones start with the remembered group.
        assert_eq!(retried.recv().expect("retry"), round == 0, "round {round}");
    }
}

#[test]
fn a_host_that_failed_the_handshake_is_not_remembered() {
    let trusted = TestCa::new("azul test root retry trusted");
    let forged = TestCa::new("azul test root retry forged");
    let config = client_trusting(&[&trusted]);
    // The first host answers with a certificate nobody trusts: the handshake fails.
    let (port_bad, seen_bad, _group, _retried) =
        serve_tls_group_only(forged.server_for_loopback(), X25519_MLKEM768);
    assert!(get(&config, port_bad, "/bad").is_err());
    assert!(seen_bad
        .recv()
        .expect("the server saw the attempt")
        .is_err());
    // The next host (the same name, another port) is reached as a stranger: it needs the retry.
    let (port, _seen, group, retried) =
        serve_tls_group_only(trusted.server_for_loopback(), X25519_MLKEM768);
    assert_eq!(
        get(&config, port, "/good")
            .expect("the request succeeds")
            .status_code,
        200
    );
    assert_eq!(group.recv().expect("group"), X25519_MLKEM768);
    assert!(
        retried.recv().expect("retry"),
        "nothing was remembered after the failure"
    );
}

#[test]
fn a_host_that_later_knows_the_strong_group_is_moved_back_to_it() {
    let ca = TestCa::new("azul test root retry upgrade");
    let config = client_trusting(&[&ca]);
    let (port_old, _seen_old, group_old, retried_old) =
        serve_tls_group_only(ca.server_for_loopback(), X25519_MLKEM768);
    assert_eq!(
        get(&config, port_old, "/").expect("request").status_code,
        200
    );
    assert_eq!(group_old.recv().expect("group"), X25519_MLKEM768);
    assert!(retried_old.recv().expect("retry"));
    // The host (the same name) now knows both: the client starts with the remembered group, and
    // the server, which takes the client's order, asks for the strong one with one retry.
    let (port_new, _seen_new, group_new) = serve_tls_hybrid(ca.server_for_loopback());
    for _ in 0..2 {
        assert_eq!(
            get(&config, port_new, "/").expect("request").status_code,
            200
        );
        assert_eq!(group_new.recv().expect("group"), SECP384R1_MLKEM1024);
    }
}

#[test]
fn a_classical_only_host_the_client_names_is_reached_and_remembered_too() {
    let ca = TestCa::new("azul test root retry classical");
    let (port, _seen, group, retried) = serve_tls_group_only(ca.server_for_loopback(), X25519);
    // The client offers hybrid groups only, so the host has to be named, with the reason.
    let hosts: StringVec = vec![AzString::from("127.0.0.1".to_string())].into();
    let client = HttpClient::create(
        HttpClientConfig::default()
            .with_trust_roots(TrustRoots::pinned(pems(&[&ca])))
            .with_tls_classical_hosts(hosts, AzString::from("the loopback test host knows X25519 only".to_string())),
    );
    let config = HttpRequestConfig::default().with_timeout(10).with_client(client);
    for round in 0..2 {
        assert_eq!(
            get(&config, port, "/c")
                .expect("the request succeeds")
                .status_code,
            200
        );
        assert_eq!(group.recv().expect("group"), X25519, "round {round}");
        assert_eq!(retried.recv().expect("retry"), round == 0, "round {round}");
    }
}

#[test]
fn a_client_that_remembers_no_host_pays_the_retry_every_time() {
    let ca = TestCa::new("azul test root retry no memory");
    let (port, _seen, group, retried) =
        serve_tls_group_only(ca.server_for_loopback(), X25519_MLKEM768);
    let config = client_remembering(&[&ca], 0);
    for round in 0..3 {
        assert_eq!(
            get(&config, port, "/n")
                .expect("the request succeeds")
                .status_code,
            200
        );
        assert_eq!(
            group.recv().expect("group"),
            X25519_MLKEM768,
            "round {round}"
        );
        assert!(
            retried.recv().expect("retry"),
            "nothing is remembered, round {round}"
        );
    }
}

#[test]
fn the_memory_belongs_to_its_client_and_another_client_starts_without_it() {
    let ca = TestCa::new("azul test root retry two clients");
    let (port, _seen, group, retried) =
        serve_tls_group_only(ca.server_for_loopback(), X25519_MLKEM768);
    let first = client_trusting(&[&ca]);
    let second = client_trusting(&[&ca]);
    for config in [&first, &second] {
        assert_eq!(
            get(config, port, "/o")
                .expect("the request succeeds")
                .status_code,
            200
        );
        assert_eq!(group.recv().expect("group"), X25519_MLKEM768);
        assert!(
            retried.recv().expect("retry"),
            "a new client knows nothing of the host"
        );
        assert_eq!(
            get(config, port, "/o")
                .expect("the request succeeds")
                .status_code,
            200
        );
        assert_eq!(group.recv().expect("group"), X25519_MLKEM768);
        assert!(
            !retried.recv().expect("retry"),
            "the client that made the first request remembers"
        );
    }
}
