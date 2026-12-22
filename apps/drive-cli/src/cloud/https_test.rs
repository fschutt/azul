use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    sync::mpsc,
    time::Duration,
};

use azlin_tls::trust::Blocked;
use azul_storage::{transport::is_dns_failure, HttpCall, Method, Transport};

use super::{proxy_for, root_certs, roots_of_operators, HttpsTransport, Proxy, HTTPS_TIMEOUT};

/// An HTTP server on this computer answering `ok` to one request; the request's head lines.
fn server() -> (u16, mpsc::Receiver<Vec<String>>) {
    server_replying(String::from(
        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok",
    ))
}

/// An HTTP server on this computer sending `reply` to one request; the request's head lines.
fn server_replying(reply: String) -> (u16, mpsc::Receiver<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut head = Vec::new();
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                break;
            }
            head.push(line.trim_end().to_string());
        }
        let _ = stream.write_all(reply.as_bytes());
        let _ = tx.send(head);
    });
    (port, rx)
}

/// RF39 2c: the command line's transport is the Azlin class, and a SHIPPED `azdrive cloud` sends
/// nothing to a host the service does not run - not the endpoint and not a node that a file of
/// the state folder names: the drive's signed requests and its token stay with the service.
/// The refusal comes before any connection. A parser may read a backslash as a slash
/// (the last address goes to evil.example): it names no host. (This crate's tests are a test
/// build, which may reach a stack on this computer, as the servers below; the shipped rule is
/// the same transport with that flag off.)
#[test]
fn a_shipped_command_line_sends_nothing_to_a_host_the_service_does_not_run() {
    let shipped = HttpsTransport::new(HTTPS_TIMEOUT)
        .unwrap()
        .with_test_build(false);
    let call = |url: &str| HttpCall {
        method: Method::Get,
        url: url.to_string(),
        headers: Vec::new(),
        body: Vec::new(),
        content_type: String::new(),
        limits: azul_storage::CallLimits::json(),
    };
    for url in [
        "https://evil.example/d-1/key",
        "https://azlin.io.evil.example/",
        "http://127.0.0.1:9000/d-1/key",
    ] {
        let why = shipped.send(&call(url)).unwrap_err();
        assert!(why.contains("not an Azlin host"), "{url}: {why}");
    }
    let why = shipped
        .send(&call("https://evil.example\\@b1.s3.azlin.io/d-1/key"))
        .unwrap_err();
    assert!(why.contains("names no host"), "{why}");
}

/// RF39 2c: a signed request and a drive token go where they were sent. A redirect from an
/// Azlin host is the answer (the 303 itself) and is not followed - the second server hears
/// nothing (a client follows ten by default).
#[test]
fn a_redirect_is_the_answer_and_is_not_followed() {
    let transport = HttpsTransport::new(HTTPS_TIMEOUT).unwrap();
    let (elsewhere, elsewhere_heard) = server();
    let (moved, _) = server_replying(format!(
        "HTTP/1.1 303 See Other\r\nLocation: http://127.0.0.1:{elsewhere}/moved\r\nContent-Length: 0\r\n\r\n"
    ));
    let call = HttpCall {
        method: Method::Get,
        url: format!("http://127.0.0.1:{moved}/x"),
        headers: Vec::new(),
        body: Vec::new(),
        content_type: String::new(),
        limits: azul_storage::CallLimits::json(),
    };
    let reply = transport.send(&call).unwrap();
    assert_eq!(reply.status, 303, "the redirect is the answer");
    assert!(
        elsewhere_heard
            .recv_timeout(Duration::from_millis(500))
            .is_err(),
        "the redirect was followed to port {elsewhere}"
    );
}

/// DNS down: a node whose name does not resolve is reached at the addresses the failover
/// hands the transport (the agents' own resolver), the request still naming the host.
#[test]
fn a_name_that_does_not_resolve_is_reached_at_its_fallback_address_under_its_name() {
    let transport = HttpsTransport::new(HTTPS_TIMEOUT).unwrap();
    let (port, heads) = server();
    let call = HttpCall {
        method: Method::Get,
        url: format!("http://n2.azlin-dns-test.invalid:{port}/d-1/a.txt"),
        headers: Vec::new(),
        body: Vec::new(),
        content_type: String::new(),
        limits: azul_storage::CallLimits::json(),
    };
    let why = transport.send(&call).unwrap_err();
    assert!(is_dns_failure(&why), "{why}");
    assert!(!transport.fallback_addresses("n2.azlin-dns-test.invalid", &[String::from("no")]));
    assert!(
        transport.fallback_addresses("n2.azlin-dns-test.invalid", &[String::from("127.0.0.1")])
    );
    let reply = transport.clone().send(&call).unwrap();
    assert_eq!(reply.status, 200);
    assert_eq!(reply.body, b"ok");
    let head = heads.recv().unwrap();
    assert!(
        head.iter()
            .any(|l| l.eq_ignore_ascii_case(&format!("host: n2.azlin-dns-test.invalid:{port}"))),
        "{head:?}"
    );
}

/// HTTPS trusts the roots the shared config names: a server under a root outside them, or
/// under one the set left out (distrusted), is refused at the handshake; one under a
/// trusted root answers.
#[test]
fn a_server_outside_the_trusted_roots_is_refused_and_one_inside_answers() {
    use azul_core::tls_testing::{serve_tls, TestCa};
    use azul_storage::Method;

    let a = TestCa::new("azul test root A");
    let b = TestCa::new("azul test root B");
    let (port, seen) = serve_tls(b.server_for_loopback());
    let call = HttpCall {
        method: Method::Get,
        url: format!("https://127.0.0.1:{port}/bucket"),
        headers: Vec::new(),
        body: Vec::new(),
        content_type: String::new(),
        limits: azul_storage::CallLimits::json(),
    };
    let trusting = |pems: Vec<String>| {
        HttpsTransport::trusting(HTTPS_TIMEOUT, Some(&pems), Blocked::none()).unwrap()
    };
    assert!(trusting(vec![a.cert_pem.clone()]).send(&call).is_err());
    assert!(seen.recv().unwrap().is_err(), "b's server is outside the set");
    let set = azul_appkit_config::azlin_config::TrustPems {
        pinned: Some(vec![a.cert_pem.clone(), b.cert_pem.clone()]),
        distrusted: vec![b.cert_pem.clone()],
    }
    .certificates_pem()
    .unwrap();
    let narrowed = trusting(set);
    assert!(!narrowed.trusts_public_roots());
    assert!(narrowed.send(&call).is_err());
    assert!(seen.recv().unwrap().is_err(), "b is distrusted");
    assert_eq!(trusting(vec![b.cert_pem.clone()]).send(&call).unwrap().status, 200);

    // The key is blocked and the root is still in the set, as with an intermediate, which no set has: every one of the
    // transports refuses, Azlin's own hosts included.
    let (roots, key) = ([b.cert_pem.clone()], Blocked::keys_of(&[b.cert_pem.clone()]).unwrap());
    let blocking = HttpsTransport::trusting(HTTPS_TIMEOUT, Some(&roots), key.clone()).unwrap();
    assert!(blocking.send(&call).is_err());
    assert!(blocking.for_others().send(&call).is_err());
    let ours = HttpsTransport::pinned_to(HTTPS_TIMEOUT, None, key, Some(&[&b.cert_pem])).unwrap();
    assert!(ours.send(&call).is_err());
}

/// The three kinds of a shipped command line, by the host each one refuses before any connection: a drive's requests stay
/// with Azlin or with its operator, and the Cloudflare token of `mail-drop` goes to Cloudflare and never to Azlin. (The
/// call to Cloudflare was sent through the drive's transport, which a shipped build refuses: `mail-drop
/// --cloudflare-account` could not work outside a test build.)
#[test]
fn each_kind_of_transport_refuses_the_hosts_of_the_others() {
    use azul_storage::{operator::OperatorTrust, trust::TrustClass};

    let azlin = HttpsTransport::new(HTTPS_TIMEOUT).unwrap().with_test_build(false);
    let id = "0".repeat(64);
    let card = OperatorTrust::new(&id, "Nordlicht", "https://token.nord.example", &[], false, Vec::new()).unwrap();
    let (operator, others) = (azlin.for_operator(&card), azlin.for_others());
    let kinds = [azlin.trust_class(), operator.trust_class(), others.trust_class()];
    assert_eq!(kinds, [TrustClass::Azlin, TrustClass::Operator, TrustClass::Foreign]);
    // A port nobody listens on: a request that is let through ends in a failed connection, not in the refusal.
    let refused = |transport: &HttpsTransport, url: &str| {
        let call = HttpCall {
            method: Method::Get,
            url: url.to_string(),
            headers: Vec::new(),
            body: Vec::new(),
            content_type: String::new(),
            limits: azul_storage::CallLimits::json(),
        };
        let why = transport.send(&call).unwrap_err();
        ["Azlin host", "not on the card", "over https://", "names no host"].iter().any(|word| why.contains(word))
    };
    let nowhere = "https://127.0.0.1:1/client/v4";
    assert!(refused(&azlin, nowhere) && refused(&operator, nowhere));
    assert!(!refused(&others, nowhere), "Cloudflare, or any other service, is let through");
    assert!(refused(&others, "https://token.azlin.io/v1/drives"));
    assert!(refused(&others, "http://127.0.0.1:1/client/v4"), "its token never goes in the clear");
    assert!(refused(&operator, "https://token.azlin.io/v1/drives"));
}

/// A config file that names an authority of its own, and a proxy in the environment: together they put a server between a
/// drive token and its operator. The authority is not taken in a shipped build.
#[test]
fn an_authority_of_a_config_file_opens_no_connection_to_an_operator() {
    use azul_appkit_config::azlin_config::TrustPems;
    use azul_core::tls_testing::{serve_tls, TestCa};
    use azul_storage::operator::OperatorTrust;

    let own = TestCa::new("an authority in a config file");
    let public = TrustPems { pinned: None, distrusted: Vec::new() }.certificates_pem().unwrap();
    let one = public[0].clone();
    let named = vec![own.cert_pem.clone(), one.clone()];
    assert_eq!(roots_of_operators(&named, false).unwrap(), [one], "the public one of the two stays");
    assert_eq!(roots_of_operators(&public, false).unwrap(), public);
    assert_eq!(roots_of_operators(&public[1..], false).unwrap(), public[1..], "one distrusted");
    assert_eq!(roots_of_operators(&named, true).unwrap(), named, "a test build has test certificates");

    let id = "0".repeat(64);
    let card = OperatorTrust::new(&id, "Test", "https://127.0.0.1:1", &[], true, Vec::new()).unwrap();
    let mut transport = HttpsTransport::trusting(HTTPS_TIMEOUT, Some(&named), Blocked::none()).unwrap();
    let (port, seen) = serve_tls(own.server_for_loopback());
    let call = HttpCall {
        method: Method::Get,
        url: format!("https://127.0.0.1:{port}/v1/tiers"),
        headers: Vec::new(),
        body: Vec::new(),
        content_type: String::new(),
        limits: azul_storage::CallLimits::json(),
    };
    transport.of_operators = Some(root_certs(&roots_of_operators(&named, false).unwrap()).unwrap());
    assert!(transport.for_operator(&card).send(&call).is_err());
    assert!(seen.recv().unwrap().is_err(), "it ended in the handshake: no request was read");
    transport.of_operators = Some(root_certs(&named).unwrap());
    assert_eq!(transport.for_operator(&card).send(&call).unwrap().status, 200, "the same server, trusted");
}

#[test]
fn the_test_cluster_has_no_proxy_and_no_other_address() {
    use azul_storage::operator::OperatorTrust;

    let id = "0".repeat(64);
    let test = OperatorTrust::new(&id, "Test", "http://localhost:8081", &[], true, Vec::new()).unwrap();
    let nord = OperatorTrust::new(&id, "Nord", "https://token.nord.example", &[], false, Vec::new()).unwrap();
    assert_eq!(proxy_for(Some(&test)), Proxy::Never);
    assert_eq!((proxy_for(Some(&nord)), proxy_for(None)), (Proxy::OfTheSystem, Proxy::OfTheSystem));
    let base = HttpsTransport::new(HTTPS_TIMEOUT).unwrap();
    let elsewhere = [String::from("192.0.2.7")];
    assert!(!base.for_operator(&test).fallback_addresses("localhost", &elsewhere));
    let nord = base.for_operator(&nord);
    assert!(!nord.fallback_addresses("localhost", &elsewhere) && !nord.fallback_addresses("evil.example", &elsewhere));
    assert!(nord.fallback_addresses("token.nord.example", &elsewhere));
    assert!(base.fallback_addresses("b1.s3.azlin.io", &elsewhere), "Azlin's own as before");
}

/// SEC-9. A certificate for one of Azlin's hosts that another public authority issued fails the handshake - also when the
/// person's own configuration trusts that authority - and a server of somebody else under it still answers. (Both servers
/// are this computer's: the class of the transport is what is under test, not the name.)
#[test]
fn a_certificate_of_another_authority_opens_no_azlin_connection_and_a_foreign_host_still_answers() {
    use azul_core::tls_testing::{serve_tls, TestCa};

    let ours = TestCa::new("the authority of our hosts");
    let other = TestCa::new("another public authority");
    let named = [ours.cert_pem.clone(), other.cert_pem.clone()];
    let azlin = HttpsTransport::pinned_to(HTTPS_TIMEOUT, Some(&named), Blocked::none(), Some(&[&ours.cert_pem])).unwrap();
    let call = |port: u16| HttpCall {
        method: Method::Get,
        url: format!("https://127.0.0.1:{port}/v1/tiers"),
        headers: Vec::new(),
        body: Vec::new(),
        content_type: String::new(),
        limits: azul_storage::CallLimits::json(),
    };
    let (forged, seen) = serve_tls(other.server_for_loopback());
    let why = azlin.send(&call(forged)).unwrap_err();
    assert!(azul_storage::trust::is_not_azlins_certificate(&why), "it says why: {why}");
    assert!(seen.recv().unwrap().is_err(), "it ended in the handshake: no request was read");
    assert_eq!(azlin.for_others().send(&call(forged)).unwrap().status, 200);
    let (real, _seen) = serve_tls(ours.server_for_loopback());
    assert_eq!(azlin.send(&call(real)).unwrap().status, 200);
    assert!(!azlin.trusts_public_roots());
    // The roots that ship do parse, all of them.
    let shipped = azul_storage::trust::azlin_roots(false);
    assert!(HttpsTransport::pinned_to(HTTPS_TIMEOUT, None, Blocked::none(), shipped).is_ok());
}
