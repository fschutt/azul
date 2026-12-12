use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpStream},
    sync::Arc,
    thread::JoinHandle,
    time::Duration,
};

use azul_storage::testing::TempDir;

use super::*;
use crate::fixtures::{container, keyset, open, small_site, SITE};

fn decoded(dir: &TempDir, name: &str, version: u64, files: &[(&str, &[u8])]) -> Site {
    let keys = keyset();
    let (bytes, _) = container(&keys, SITE, version, files);
    crate::site::decode(&open(bytes, &keys), &dir.path().join(name)).unwrap();
    Site::load(&dir.path().join(name)).unwrap()
}

struct Running {
    addr: SocketAddr,
    stop: Stop,
    thread: Option<JoinHandle<()>>,
}

impl Running {
    fn start(shared: Arc<Shared>, limits: Limits) -> Running {
        let clock: Clock = Arc::new(|| 784_111_777);
        let server = Server::bind("127.0.0.1", 0, shared, limits, clock).unwrap();
        let (addr, stop) = (server.addr(), server.stop_handle());
        Running { addr, stop, thread: Some(thread::spawn(move || server.run())) }
    }

    fn finish(mut self) {
        self.stop.stop();
        self.thread.take().unwrap().join().unwrap();
    }
}

fn talk(addr: SocketAddr, raw: &[u8]) -> String {
    let mut stream = TcpStream::connect(addr).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    stream.write_all(raw).unwrap();
    let mut out = Vec::new();
    let _ = stream.read_to_end(&mut out);
    String::from_utf8_lossy(&out).into_owned()
}

#[test]
fn a_site_is_served_over_a_socket_and_a_new_version_takes_over_without_a_restart() {
    let dir = TempDir::new("azproxy-server");
    let shared = Arc::new(Shared::new(Some(decoded(&dir, "v1", 1, &small_site()))));
    let running = Running::start(Arc::clone(&shared), Limits::default());
    let front = talk(running.addr, b"GET / HTTP/1.1\r\nHost: x\r\n\r\n");
    assert!(front.starts_with("HTTP/1.1 200 OK\r\n"), "{front}");
    assert!(front.ends_with("<h1>front</h1>"), "{front}");
    assert!(front.contains("Date: Sun, 06 Nov 1994 08:49:37 GMT\r\n") && front.contains("Connection: close\r\n"), "{front}");
    let head = talk(running.addr, b"HEAD /style.css HTTP/1.1\r\n\r\n");
    assert!(head.contains("Content-Length: 14\r\n") && head.ends_with("\r\n\r\n"), "{head}");
    assert!(talk(running.addr, b"GET /nope HTTP/1.0\r\n\r\n").starts_with("HTTP/1.1 404 Not Found\r\n"));
    assert!(talk(running.addr, b"POST / HTTP/1.1\r\nContent-Length: 3\r\n\r\nabc").starts_with("HTTP/1.1 405 "));
    assert!(talk(running.addr, b"nonsense\r\n\r\n").starts_with("HTTP/1.1 400 "));
    shared.set(decoded(&dir, "v2", 2, &[("index.html", b"<h1>second</h1>")]));
    assert!(talk(running.addr, b"GET / HTTP/1.1\r\n\r\n").ends_with("<h1>second</h1>"));
    running.finish();
}

#[test]
fn no_live_version_is_a_503() {
    let running = Running::start(Arc::new(Shared::new(None)), Limits::default());
    let answer = talk(running.addr, b"GET / HTTP/1.1\r\n\r\n");
    assert!(answer.starts_with("HTTP/1.1 503 ") && answer.contains("Retry-After: 30\r\n"), "{answer}");
    running.finish();
}

#[test]
fn a_head_over_the_cap_is_a_431_and_a_head_under_it_is_read_in_pieces() {
    let mut limits = Limits::default();
    limits.header_bytes = 1024;
    let running = Running::start(Arc::new(Shared::new(None)), limits);
    let long = format!("GET / HTTP/1.1\r\nX-Long: {}\r\n\r\n", "a".repeat(4000));
    assert!(talk(running.addr, long.as_bytes()).starts_with("HTTP/1.1 431 "));
    let mut stream = TcpStream::connect(running.addr).unwrap();
    for piece in [&b"GET / HT"[..], b"TP/1.1\r\nHo", b"st: x\r\n\r\n"] {
        stream.write_all(piece).unwrap();
        stream.flush().unwrap();
        thread::sleep(Duration::from_millis(50));
    }
    let mut out = String::new();
    stream.read_to_string(&mut out).unwrap();
    assert!(out.starts_with("HTTP/1.1 503 "), "{out}");
    running.finish();
}

#[test]
fn a_client_that_sends_nothing_is_dropped_after_the_read_time() {
    let mut limits = Limits::default();
    limits.read_seconds = 1;
    let running = Running::start(Arc::new(Shared::new(None)), limits);
    let mut stream = TcpStream::connect(running.addr).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    stream.write_all(b"GET / HT").unwrap();
    let mut out = Vec::new();
    let _ = stream.read_to_end(&mut out);
    assert!(out.is_empty(), "no answer to a head that never ended");
    running.finish();
}

#[test]
fn one_connection_more_than_the_cap_is_a_503_and_the_next_one_is_served_when_a_slot_is_free() {
    let mut limits = Limits::default();
    limits.connections = 1;
    let dir = TempDir::new("azproxy-server");
    let shared = Arc::new(Shared::new(Some(decoded(&dir, "v1", 1, &small_site()))));
    let running = Running::start(shared, limits);
    let holder = TcpStream::connect(running.addr).unwrap();
    thread::sleep(Duration::from_millis(100));
    let refused = talk(running.addr, b"GET / HTTP/1.1\r\n\r\n");
    assert!(refused.starts_with("HTTP/1.1 503 ") && refused.contains("too many connections"), "{refused}");
    drop(holder);
    thread::sleep(Duration::from_millis(300));
    assert!(talk(running.addr, b"GET / HTTP/1.1\r\n\r\n").starts_with("HTTP/1.1 200 "));
    running.finish();
}

#[test]
fn an_address_that_is_none_and_a_port_that_is_taken_are_failures_with_a_hint() {
    let clock: Clock = Arc::new(|| 0);
    let none = Server::bind("localhost", 0, Arc::new(Shared::new(None)), Limits::default(), Arc::clone(&clock));
    assert_eq!(none.err().unwrap().exit, 78);
    for public in ["0.0.0.0", "::", "203.0.113.7"] {
        let refused = Server::bind(public, 0, Arc::new(Shared::new(None)), Limits::default(), Arc::clone(&clock));
        assert_eq!(refused.err().unwrap().code, "plain-http-public", "{public}");
    }
    let first = Server::bind("127.0.0.1", 0, Arc::new(Shared::new(None)), Limits::default(), Arc::clone(&clock)).unwrap();
    let taken = Server::bind("127.0.0.1", first.addr().port(), Arc::new(Shared::new(None)), Limits::default(), clock);
    let error = taken.err().unwrap();
    assert_eq!(error.exit, 74);
    assert!(error.message.contains("choose another port"), "{}", error.message);
}

mod https {
    use rustls::{pki_types::ServerName, ClientConfig, ClientConnection, StreamOwned};

    use super::*;
    use crate::{
        pki,
        tls::{self, Certificates, Policy},
    };

    const NOW: u64 = 1_800_000_000;

    fn certificates(pki: &pki::Pki) -> Arc<Certificates> {
        let certificates = Arc::new(Certificates::new());
        certificates.set(tls::load(&pki.chain_pem, &pki.key_pem, &Limits::default(), Policy::Hybrid, NOW).unwrap());
        certificates
    }

    fn secure(shared: Arc<Shared>, certificates: &Arc<Certificates>, limits: Limits) -> Running {
        let clock: Clock = Arc::new(|| 784_111_777);
        let config = tls::server_config(Arc::clone(certificates), Policy::Hybrid).unwrap();
        let server = Server::bind_mode("127.0.0.1", 0, Mode::Tls { config, certificates: Arc::clone(certificates) }, shared, limits, clock).unwrap();
        let (addr, stop) = (server.addr(), server.stop_handle());
        Running { addr, stop, thread: Some(thread::spawn(move || server.run())) }
    }

    fn redirecting(certificates: &Arc<Certificates>, https_port: u16) -> Running {
        let clock: Clock = Arc::new(|| 784_111_777);
        let mode = Mode::Redirect { https_port, certificates: Arc::clone(certificates) };
        let server = Server::bind_mode("127.0.0.1", 0, mode, Arc::new(Shared::new(None)), Limits::default(), clock).unwrap();
        let (addr, stop) = (server.addr(), server.stop_handle());
        Running { addr, stop, thread: Some(thread::spawn(move || server.run())) }
    }

    fn client(pki: &pki::Pki) -> Arc<ClientConfig> {
        pki::client_config(pki, rustls_rustcrypto::provider_hybrid(), &[&rustls::version::TLS13])
    }

    fn name() -> ServerName<'static> {
        ServerName::try_from("example.test".to_string()).unwrap()
    }

    /// One request over TLS: what came back as text, and the certificate the server showed.
    fn ask(addr: SocketAddr, config: Arc<ClientConfig>, raw: &[u8]) -> std::io::Result<(String, Vec<u8>)> {
        let sock = TcpStream::connect(addr)?;
        sock.set_read_timeout(Some(Duration::from_secs(10)))?;
        let mut stream = StreamOwned::new(ClientConnection::new(config, name()).unwrap(), sock);
        stream.write_all(raw)?;
        let mut text = Vec::new();
        let result = stream.read_to_end(&mut text);
        if let Err(error) = result {
            if text.is_empty() || error.kind() != std::io::ErrorKind::UnexpectedEof {
                return Err(error);
            }
        }
        let leaf = stream.conn.peer_certificates().map(|chain| chain[0].as_ref().to_vec()).unwrap_or_default();
        Ok((String::from_utf8_lossy(&text).into_owned(), leaf))
    }

    #[test]
    fn a_site_is_served_over_https_with_hsts_and_the_same_answers_as_over_http() {
        let dir = TempDir::new("azproxy-server");
        let pki = pki::make(&["example.test"], pki::LONG, 1);
        let shared = Arc::new(Shared::new(Some(decoded(&dir, "v1", 1, &small_site()))));
        let running = secure(Arc::clone(&shared), &certificates(&pki), Limits::default());
        let (front, leaf) = ask(running.addr, client(&pki), b"GET / HTTP/1.1\r\nHost: example.test\r\n\r\n").unwrap();
        assert!(front.starts_with("HTTP/1.1 200 OK\r\n") && front.ends_with("<h1>front</h1>"), "{front}");
        assert!(front.contains("Strict-Transport-Security: max-age=15552000\r\n"), "{front}");
        assert_eq!(leaf, pki.leaf_der);
        let (missing, _) = ask(running.addr, client(&pki), b"GET /nope HTTP/1.1\r\n\r\n").unwrap();
        assert!(missing.starts_with("HTTP/1.1 404 ") && missing.contains("Strict-Transport-Security"), "{missing}");
        let (refused, _) = ask(running.addr, client(&pki), b"POST / HTTP/1.1\r\n\r\n").unwrap();
        assert!(refused.starts_with("HTTP/1.1 405 ") && refused.contains("Strict-Transport-Security"), "{refused}");
        shared.set(decoded(&dir, "v2", 2, &[("index.html", b"<h1>second</h1>")]));
        assert!(ask(running.addr, client(&pki), b"GET / HTTP/1.1\r\n\r\n").unwrap().0.ends_with("<h1>second</h1>"), "a new version is served over https at once");
        running.finish();
    }

    #[test]
    fn the_plain_listener_does_not_say_hsts() {
        let running = Running::start(Arc::new(Shared::new(None)), Limits::default());
        assert!(!talk(running.addr, b"GET / HTTP/1.1\r\n\r\n").contains("Strict-Transport-Security"));
        running.finish();
    }

    #[test]
    fn plain_text_sent_to_the_https_port_gets_no_answer() {
        let pki = pki::make(&["example.test"], pki::LONG, 1);
        let running = secure(Arc::new(Shared::new(None)), &certificates(&pki), Limits::default());
        let answer = talk(running.addr, b"GET / HTTP/1.1\r\nHost: example.test\r\n\r\n");
        assert!(!answer.contains("HTTP/1.1 200") && !answer.contains("<h1>"), "{answer:?}");
        running.finish();
    }

    #[test]
    fn a_client_that_does_not_finish_the_handshake_is_dropped_after_the_read_time() {
        let pki = pki::make(&["example.test"], pki::LONG, 1);
        let mut limits = Limits::default();
        limits.read_seconds = 1;
        let running = secure(Arc::new(Shared::new(None)), &certificates(&pki), limits);
        let started = std::time::Instant::now();
        let mut stream = TcpStream::connect(running.addr).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        stream.write_all(&[0x16, 0x03, 0x01, 0x00]).unwrap();
        let mut out = Vec::new();
        let _ = stream.read_to_end(&mut out);
        assert!(started.elapsed() < Duration::from_secs(8), "{:?}", started.elapsed());
        running.finish();
    }

    #[test]
    fn a_new_certificate_is_shown_to_the_next_client_and_the_site_stays_up() {
        let first = pki::make_with(&["example.test"], pki::LONG, 1, 2);
        let second = pki::make_with(&["example.test"], pki::LONG, 1, 3);
        let certificates = certificates(&first);
        let running = secure(Arc::new(Shared::new(None)), &certificates, Limits::default());
        assert_eq!(ask(running.addr, client(&first), b"GET / HTTP/1.1\r\n\r\n").unwrap().1, first.leaf_der);
        certificates.set(tls::load(&second.chain_pem, &second.key_pem, &Limits::default(), Policy::Hybrid, NOW).unwrap());
        let (answer, leaf) = ask(running.addr, client(&first), b"GET / HTTP/1.1\r\n\r\n").unwrap();
        assert_eq!(leaf, second.leaf_der);
        assert!(answer.starts_with("HTTP/1.1 503 "), "{answer}");
        assert_eq!(certificates.handshakes().0, 2);
        running.finish();
    }

    #[test]
    fn over_the_cap_on_https_the_connection_is_closed_and_the_next_is_served() {
        let pki = pki::make(&["example.test"], pki::LONG, 1);
        let dir = TempDir::new("azproxy-server");
        let mut limits = Limits::default();
        limits.connections = 1;
        let shared = Arc::new(Shared::new(Some(decoded(&dir, "v1", 1, &small_site()))));
        let running = secure(shared, &certificates(&pki), limits);
        let holder = TcpStream::connect(running.addr).unwrap();
        thread::sleep(Duration::from_millis(100));
        assert!(ask(running.addr, client(&pki), b"GET / HTTP/1.1\r\n\r\n").is_err(), "the connection over the cap is closed");
        drop(holder);
        thread::sleep(Duration::from_millis(300));
        assert!(ask(running.addr, client(&pki), b"GET / HTTP/1.1\r\n\r\n").unwrap().0.starts_with("HTTP/1.1 200 "));
        running.finish();
    }

    #[test]
    fn a_public_address_is_for_https_and_the_redirect_and_never_for_plain_content() {
        let pki = pki::make(&["example.test"], pki::LONG, 1);
        let certificates = certificates(&pki);
        let clock: Clock = Arc::new(|| 0);
        let config = tls::server_config(Arc::clone(&certificates), Policy::Hybrid).unwrap();
        for public in ["0.0.0.0", "::"] {
            let plain = Server::bind(public, 0, Arc::new(Shared::new(None)), Limits::default(), Arc::clone(&clock));
            assert_eq!(plain.err().unwrap().code, "plain-http-public", "{public}");
        }
        let tls_mode = Mode::Tls { config, certificates: Arc::clone(&certificates) };
        assert!(Server::bind_mode("0.0.0.0", 0, tls_mode, Arc::new(Shared::new(None)), Limits::default(), Arc::clone(&clock)).is_ok());
        let redirect = Mode::Redirect { https_port: 443, certificates };
        assert!(Server::bind_mode("0.0.0.0", 0, redirect, Arc::new(Shared::new(None)), Limits::default(), clock).is_ok());
    }

    #[test]
    fn the_redirect_sends_a_host_of_the_certificate_to_https_and_no_other_host() {
        let pki = pki::make(&["example.test", "*.pages.test"], pki::LONG, 1);
        let running = redirecting(&certificates(&pki), 8443);
        let moved = talk(running.addr, b"GET /docs/a%20b/?x=1 HTTP/1.1\r\nHost: Example.test:80\r\n\r\n");
        assert!(moved.starts_with("HTTP/1.1 308 Permanent Redirect\r\n"), "{moved}");
        assert!(moved.contains("Location: https://example.test:8443/docs/a%20b/?x=1\r\n"), "{moved}");
        assert!(!moved.contains("Strict-Transport-Security"), "HSTS is for the HTTPS answers only");
        assert!(talk(running.addr, b"GET / HTTP/1.1\r\nHost: shop.pages.test\r\n\r\n").contains("Location: https://shop.pages.test:8443/\r\n"));
        for host in ["Host: evil.test", "Host: a.b.pages.test", "Host: 203.0.113.9", "Host: [::1]"] {
            let answer = talk(running.addr, format!("GET / HTTP/1.1\r\n{host}\r\n\r\n").as_bytes());
            assert!(answer.starts_with("HTTP/1.1 421 ") && !answer.contains("Location:"), "{host}: {answer}");
        }
        let none = talk(running.addr, b"GET / HTTP/1.0\r\n\r\n");
        assert!(none.starts_with("HTTP/1.1 421 "), "{none}");
        let head = talk(running.addr, b"HEAD /x HTTP/1.1\r\nHost: example.test\r\n\r\n");
        assert!(head.starts_with("HTTP/1.1 308 ") && head.ends_with("\r\n\r\n"), "{head}");
        assert!(talk(running.addr, b"POST / HTTP/1.1\r\nHost: example.test\r\n\r\n").starts_with("HTTP/1.1 405 "));
        running.finish();
    }

    #[test]
    fn the_redirect_says_503_while_there_is_no_certificate() {
        let running = redirecting(&Arc::new(Certificates::new()), 443);
        let answer = talk(running.addr, b"GET / HTTP/1.1\r\nHost: example.test\r\n\r\n");
        assert!(answer.starts_with("HTTP/1.1 503 ") && answer.contains("Retry-After: 30\r\n") && !answer.contains("Location:"), "{answer}");
        running.finish();
    }

    #[test]
    fn the_port_is_left_out_of_the_redirect_when_it_is_443() {
        let pki = pki::make(&["example.test"], pki::LONG, 1);
        let running = redirecting(&certificates(&pki), 443);
        let moved = talk(running.addr, b"GET /a HTTP/1.1\r\nHost: example.test\r\n\r\n");
        assert!(moved.contains("Location: https://example.test/a\r\n"), "{moved}");
        running.finish();
    }
}
