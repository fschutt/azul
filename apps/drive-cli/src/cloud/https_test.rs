use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    sync::mpsc,
    time::Duration,
};

use azul_storage::{transport::is_dns_failure, HttpCall, Method, Transport};

use super::{HttpsTransport, HTTPS_TIMEOUT};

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
        HttpsTransport::trusting(HTTPS_TIMEOUT, Some(&pems)).unwrap()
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
}
