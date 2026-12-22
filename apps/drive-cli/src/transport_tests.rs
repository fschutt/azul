//! The TLS of the program's HTTP clients: they offer the hybrid groups first, and remember the
//! group a host took. Every request sets timeouts of its own, which makes ureq build a TLS
//! configuration for it; the connector keeps one, so a host that knows `X25519MLKEM768` only is
//! sent a `HelloRetryRequest` by the first request and by no other.

use std::time::Duration;

use azul_core::tls_testing::{serve_tls_classical_only, serve_tls_group_only, TestCa};
use azul_storage::{CallLimits, ExpectedBody, HttpCall, Method, RequestTimeout, Transport};

use crate::tools::ping::{Pinger, UreqPinger};
use crate::transport::UreqTransport;

const X25519_MLKEM768: u16 = 0x11EC;

fn roots_of(ca: &TestCa) -> ureq::tls::RootCerts {
    let cert = ureq::tls::Certificate::from_pem(ca.cert_pem.as_bytes()).expect("the root parses");
    ureq::tls::RootCerts::Specific(std::sync::Arc::new(vec![cert]))
}

#[test]
fn a_second_request_starts_with_the_group_the_first_one_ended_with() {
    let ca = TestCa::new("azul test root drive memory");
    let (port, _seen, group, retried) =
        serve_tls_group_only(ca.server_for_loopback(), X25519_MLKEM768);
    let transport = UreqTransport::with_root_certs(roots_of(&ca));
    let call = HttpCall {
        method: Method::Get,
        url: format!("https://127.0.0.1:{port}/bucket"),
        headers: Vec::new(),
        body: Vec::new(),
        content_type: String::new(),
        limits: CallLimits::json(),
    };
    for round in 0..3 {
        assert_eq!(transport.send(&call).expect("the host answers").status, 200);
        assert_eq!(group.recv().expect("group"), X25519_MLKEM768, "round {round}");
        assert_eq!(retried.recv().expect("retry"), round == 0, "round {round}");
    }
}

#[test]
fn a_second_ping_starts_with_the_group_the_first_one_ended_with() {
    let ca = TestCa::new("azul test root ping memory");
    let (port, _seen, group, retried) =
        serve_tls_group_only(ca.server_for_loopback(), X25519_MLKEM768);
    let pinger = UreqPinger::with_root_certs(roots_of(&ca));
    let url = format!("https://127.0.0.1:{port}/ping");
    for round in 0..3 {
        pinger.ping(&url, "").expect("the monitoring host answers");
        assert_eq!(group.recv().expect("group"), X25519_MLKEM768, "round {round}");
        assert_eq!(retried.recv().expect("retry"), round == 0, "round {round}");
    }
}

#[test]
fn a_host_without_hybrid_groups_is_refused_with_the_host_and_the_groups() {
    let ca = TestCa::new("azul test root drive classical");
    let (port, seen) = serve_tls_classical_only(ca.server_for_loopback());
    let transport = UreqTransport::with_root_certs(roots_of(&ca));
    let call = HttpCall {
        method: Method::Get,
        url: format!("https://127.0.0.1:{port}/bucket"),
        headers: Vec::new(),
        body: Vec::new(),
        content_type: String::new(),
        limits: CallLimits::json(),
    };
    let Err(refused) = transport.send(&call) else {
        panic!("a host with no hybrid group is refused");
    };
    assert!(refused.contains("127.0.0.1"), "the host: {refused}");
    assert!(refused.contains("SecP384r1MLKEM1024") && refused.contains("X25519MLKEM768"), "the groups: {refused}");
    assert!(seen.recv().expect("seen").is_err(), "no request was read");
}

#[test]
fn a_ping_to_a_host_without_hybrid_groups_is_refused_with_the_host_and_the_groups() {
    let ca = TestCa::new("azul test root ping classical");
    let (port, seen) = serve_tls_classical_only(ca.server_for_loopback());
    let pinger = UreqPinger::with_root_certs(roots_of(&ca));
    let Err(refused) = pinger.ping(&format!("https://127.0.0.1:{port}/ping"), "") else {
        panic!("a host with no hybrid group is refused");
    };
    assert!(refused.contains("127.0.0.1") && refused.contains("X25519MLKEM768"), "{refused}");
    assert!(seen.recv().expect("seen").is_err(), "no request was read");
}

#[test]
fn the_certificate_authority_is_the_one_host_that_may_use_a_classical_group() {
    let now = 1_800_000_000;
    let policy = UreqTransport::acme_policy("https://acme-v02.api.letsencrypt.org/directory", now)
        .expect("a policy");
    assert!(!policy.is_strict_for("acme-v02.api.letsencrypt.org", now), "the host of the directory");
    for other in [
        "acme-staging-v02.api.letsencrypt.org",
        "letsencrypt.org",
        "pages.example.org",
        "evil.test",
        "api.letsencrypt.org",
    ] {
        assert!(policy.is_strict_for(other, now), "{other} is not admitted classical");
    }
    assert_eq!(policy.allowances().len(), 1, "one allowance, and it names the host");
    assert!(UreqTransport::acme_policy("not an address", now).is_err());
    assert!(UreqTransport::for_acme("https://ca.test:14000/dir", now).is_ok());
    assert!(UreqTransport::for_acme_test_root(b"no certificate here", "https://ca.test/dir", now).is_err());
}

#[test]
fn a_certificate_authority_that_accepts_and_never_answers_is_given_up_on_in_the_time_of_the_call() {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("the clock is after 1970")
        .as_secs();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = listener.local_addr().expect("its address").port();
    let holder = std::thread::spawn(move || {
        let held = listener.accept();
        std::thread::sleep(Duration::from_secs(8));
        drop(held);
    });
    let url = format!("https://localhost:{port}/dir");
    let transport = UreqTransport::for_acme(&url, now).expect("a transport");
    let call = HttpCall {
        method: Method::Get,
        url,
        headers: Vec::new(),
        body: Vec::new(),
        content_type: String::new(),
        limits: CallLimits {
            timeout: RequestTimeout::Overall(Duration::from_secs(2)),
            answer: ExpectedBody::Json { max: 1024 },
        },
    };
    let started = std::time::Instant::now();
    let error = transport.send(&call).expect_err("a host that never answers gives no answer");
    assert!(started.elapsed() < Duration::from_secs(6), "the call took {:?}: {error}", started.elapsed());
    assert!(error.contains("timeout") || error.contains("timed out"), "{error}");
    holder.join().expect("the stand-in ends");
}

#[test]
fn the_connection_to_a_certificate_authority_has_ten_seconds() {
    assert_eq!(crate::transport::ACME_CONNECT_TIMEOUT, Duration::from_secs(10));
}

fn link_call(url: &str) -> HttpCall {
    HttpCall {
        method: Method::Get,
        url: url.to_string(),
        headers: Vec::new(),
        body: Vec::new(),
        content_type: String::new(),
        limits: CallLimits::json(),
    }
}

#[test]
fn the_addresses_of_this_computer_and_of_private_networks_are_told_from_the_public_ones() {
    for (text, local) in [
        ("127.0.0.1", true),
        ("127.255.0.9", true),
        ("10.1.2.3", true),
        ("172.16.0.1", true),
        ("172.31.255.255", true),
        ("172.32.0.1", false),
        ("192.168.1.1", true),
        ("169.254.169.254", true),
        ("100.64.0.1", true),
        ("100.128.0.1", false),
        ("0.0.0.0", true),
        ("0.1.2.3", true),
        ("255.255.255.255", true),
        ("224.0.0.1", true),
        ("198.18.0.1", true),
        ("198.20.0.1", false),
        ("8.8.8.8", false),
        ("93.184.216.34", false),
        ("::1", true),
        ("::", true),
        ("fe80::1", true),
        ("fd00::1", true),
        ("fc00::1", true),
        ("ff02::1", true),
        ("::ffff:169.254.169.254", true),
        ("::ffff:8.8.8.8", false),
        ("64:ff9b::a9fe:a9fe", true),
        ("64:ff9b::808:808", false),
        ("64:ff9b:1::1", true),
        ("64:ff9b:1:ffff:ffff:ffff:ffff:ffff", true),
        ("64:ff9b:2::1", false),
        ("2002:a9fe:a9fe::1", true),
        ("2002:808:808::1", false),
        ("2001:4860:4860::8888", false),
    ] {
        let ip: std::net::IpAddr = text.parse().unwrap();
        assert_eq!(crate::transport::is_local_address(ip), local, "{text}");
    }
}

#[test]
fn a_transport_for_links_refuses_a_private_address_when_it_connects_and_names_the_setting() {
    let transport = UreqTransport::for_links(false);
    for url in [
        "https://169.254.169.254/l/abcdefghijkl",
        "https://10.0.0.1/l/abcdefghijkl",
        "https://127.0.0.1:9/l/abcdefghijkl",
        "https://[::1]:9/l/abcdefghijkl",
        "https://[::ffff:169.254.169.254]/l/abcdefghijkl",
    ] {
        let Err(refused) = transport.send(&link_call(url)) else {
            panic!("{url} is refused");
        };
        assert!(refused.contains("an address of this computer or of a private network") && refused.contains("link-private=1") && refused.contains("azproxy set link-private=1 --proxy NAME"), "{url}: {refused}");
    }
}

#[test]
fn a_transport_for_links_that_may_go_private_tries_the_address() {
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let url = format!("https://127.0.0.1:{closed}/l/abcdefghijkl");
    let Err(failed) = UreqTransport::for_links(true).send(&link_call(&url)) else {
        panic!("nothing listens there");
    };
    assert!(!failed.contains("private network"), "the address was tried: {failed}");
    let Err(refused) = UreqTransport::for_links(false).send(&link_call(&url)) else {
        panic!("refused");
    };
    assert!(refused.contains("private network"), "{refused}");
}

/// What an error says when the server's certificate is not believed: `true` when it is not the list of the person.
fn without_a_word_about_the_list(why: &str) -> bool {
    assert!(why.contains("invalid peer certificate") || why.contains("nowhere.pem"), "{why}");
    !why.contains("nowhere.pem")
}

#[test]
fn a_transfer_follows_what_the_person_has_blocked() {
    use azul_core::tls_testing::{serve_tls, TestCa};
    azlin_trust::testing::follows_the_shared_config(module_path!(), "a_transfer_follows_what_the_person_has_blocked", || {
        let (port, _seen) = serve_tls(TestCa::new("azlin test transfer").server_for_loopback());
        let why = |transport: UreqTransport| transport.send(&link_call(&format!("https://127.0.0.1:{port}/"))).unwrap_err();
        without_a_word_about_the_list(&why(UreqTransport::new())) && without_a_word_about_the_list(&why(UreqTransport::for_links(true)))
    });
}

#[test]
fn a_ping_follows_what_the_person_has_blocked() {
    use azul_core::tls_testing::{serve_tls, TestCa};
    azlin_trust::testing::follows_the_shared_config(module_path!(), "a_ping_follows_what_the_person_has_blocked", || {
        let (port, _seen) = serve_tls(TestCa::new("azlin test ping").server_for_loopback());
        without_a_word_about_the_list(&UreqPinger::new().ping(&format!("https://127.0.0.1:{port}/"), "").unwrap_err())
    });
}
