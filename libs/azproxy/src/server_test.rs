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
    crate::fixtures::decode(&open(bytes, &keys), &dir.path().join(name)).unwrap();
    Site::load(&dir.path().join(name)).unwrap()
}

/// The table of sites with one site, `example.test`, whose live version is `shared`.
fn one_site(shared: Arc<Shared>) -> Arc<Sites> {
    let sites = Arc::new(Sites::new());
    sites.add("example.test", shared);
    sites
}

/// A table with the sites named, each with the live version of the page it is given.
fn sites_with(pages: &[(&str, Arc<Shared>)]) -> Arc<Sites> {
    let sites = Arc::new(Sites::new());
    for (host, shared) in pages {
        sites.add(host, Arc::clone(shared));
    }
    sites
}

struct Running {
    addr: SocketAddr,
    stop: Stop,
    watch: Watch,
    thread: Option<JoinHandle<()>>,
}

impl Running {
    fn start(shared: Arc<Shared>, limits: Limits) -> Running {
        Running::start_sites(one_site(shared), limits)
    }

    fn start_sites(sites: Arc<Sites>, limits: Limits) -> Running {
        Running::start_behind(sites, limits, "")
    }

    /// A listener that takes a PROXY protocol header from the addresses in `trusted` (a list of `proxy-from`; empty: none).
    fn start_behind(sites: Arc<Sites>, limits: Limits, trusted: &str) -> Running {
        let clock: Clock = Arc::new(|| 784_111_777);
        let trusted = if trusted.is_empty() { crate::proxy_protocol::Trusted::default() } else { crate::proxy_protocol::Trusted::parse(trusted).unwrap() };
        let server = Server::bind("127.0.0.1", 0, sites, limits, clock).unwrap().with_trusted(trusted);
        let (addr, stop, watch) = (server.addr(), server.stop_handle(), server.watch());
        Running { addr, stop, watch, thread: Some(thread::spawn(move || server.run())) }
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

/// A connection that sends nothing and that the server has counted. Several threads accept, so without the wait a request that comes later
/// can be counted first, and the holder is the one too many.
fn holder(running: &Running) -> TcpStream {
    let stream = TcpStream::connect(running.addr).unwrap();
    for _ in 0..100 {
        if running.watch.open() == 1 {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(running.watch.open(), 1, "the server counts the connection");
    stream
}

#[test]
fn a_site_is_served_over_a_socket_and_a_new_version_takes_over_without_a_restart() {
    let dir = TempDir::new("azproxy-server");
    let shared = Arc::new(Shared::new(Some(decoded(&dir, "v1", 1, &small_site()))));
    let running = Running::start(Arc::clone(&shared), Limits::default());
    let front = talk(running.addr, b"GET / HTTP/1.1\r\nConnection: close\r\nHost: x\r\n\r\n");
    assert!(front.starts_with("HTTP/1.1 200 OK\r\n"), "{front}");
    assert!(front.ends_with("<h1>front</h1>"), "{front}");
    assert!(front.contains("Date: Sun, 06 Nov 1994 08:49:37 GMT\r\n") && front.contains("Connection: close\r\n"), "{front}");
    let head = talk(running.addr, b"HEAD /style.css HTTP/1.1\r\nConnection: close\r\n\r\n");
    assert!(head.contains("Content-Length: 14\r\n") && head.ends_with("\r\n\r\n"), "{head}");
    assert!(talk(running.addr, b"GET /nope HTTP/1.0\r\n\r\n").starts_with("HTTP/1.1 404 Not Found\r\n"));
    assert!(talk(running.addr, b"POST / HTTP/1.1\r\nConnection: close\r\nContent-Length: 3\r\n\r\nabc").starts_with("HTTP/1.1 405 "));
    assert!(talk(running.addr, b"nonsense\r\n\r\n").starts_with("HTTP/1.1 400 "));
    shared.set(decoded(&dir, "v2", 2, &[("index.html", b"<h1>second</h1>")]));
    assert!(talk(running.addr, b"GET / HTTP/1.1\r\nConnection: close\r\n\r\n").ends_with("<h1>second</h1>"));
    running.finish();
}

#[test]
fn no_live_version_is_a_503() {
    let running = Running::start(Arc::new(Shared::new(None)), Limits::default());
    let answer = talk(running.addr, b"GET / HTTP/1.1\r\nConnection: close\r\n\r\n");
    assert!(answer.starts_with("HTTP/1.1 503 ") && answer.contains("Retry-After: 30\r\n"), "{answer}");
    running.finish();
}

#[test]
fn a_head_over_the_cap_is_a_431_and_a_head_under_it_is_read_in_pieces() {
    let limits = Limits { header_bytes: 1024, ..Limits::default() };
    let running = Running::start(Arc::new(Shared::new(None)), limits);
    let long = format!("GET / HTTP/1.1\r\nConnection: close\r\nX-Long: {}\r\n\r\n", "a".repeat(4000));
    assert!(talk(running.addr, long.as_bytes()).starts_with("HTTP/1.1 431 "));
    let mut stream = TcpStream::connect(running.addr).unwrap();
    for piece in [&b"GET / HT"[..], b"TP/1.1\r\nHo", b"st: x\r\nConnection: close\r\n\r\n"] {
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
    let limits = Limits { read_seconds: 1, ..Limits::default() };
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
    let limits = Limits { connections: 1, ..Limits::default() };
    let dir = TempDir::new("azproxy-server");
    let shared = Arc::new(Shared::new(Some(decoded(&dir, "v1", 1, &small_site()))));
    let running = Running::start(shared, limits);
    let holder = holder(&running);
    let refused = talk(running.addr, b"GET / HTTP/1.1\r\nConnection: close\r\n\r\n");
    assert!(refused.starts_with("HTTP/1.1 503 ") && refused.contains("too many connections"), "{refused}");
    drop(holder);
    let mut served = String::new();
    for _ in 0..50 {
        served = talk(running.addr, b"GET / HTTP/1.1\r\nConnection: close\r\n\r\n");
        if served.starts_with("HTTP/1.1 200 ") {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    assert!(served.starts_with("HTTP/1.1 200 "), "{served}");
    running.finish();
}

/// A connection from a balancer has a thread from the start, and so has every one of a listener that only redirects. As many as may work at the
/// same moment have one, and not as many as may be open.
#[test]
fn a_connection_that_needs_a_thread_is_refused_when_as_many_have_one_as_may() {
    let dir = TempDir::new("azproxy-server");
    let shared = Arc::new(Shared::new(Some(decoded(&dir, "v1", 1, &small_site()))));
    let limits = Limits { requests: 2, connections: 100, read_seconds: 60, ..Limits::default() };
    let running = Running::start_behind(one_site(shared), limits, "127.0.0.1");
    let silent: Vec<TcpStream> = (0..2).map(|_| TcpStream::connect(running.addr).unwrap()).collect();
    let mut refused = String::new();
    for _ in 0..100 {
        if running.watch.open() == 2 {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    for _ in 0..50 {
        refused = talk(running.addr, b"");
        if refused.contains("too many requests") {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    assert!(refused.starts_with("HTTP/1.1 503 ") && refused.contains("too many requests"), "{refused}");
    drop(silent);
    let mut served = String::new();
    for _ in 0..50 {
        served = talk(running.addr, b"\r\n\r\n\0\r\nQUIT\n\x21\x11\0\x0c\xcb\0\x71\x07\x7f\0\0\x01\x9c\x40\0\x50GET / HTTP/1.1\r\nHost: example.test\r\nConnection: close\r\n\r\n");
        if served.starts_with("HTTP/1.1 200 ") {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    assert!(served.starts_with("HTTP/1.1 200 "), "their places are free again: {served}");
    running.finish();
}

#[test]
fn a_refused_client_that_sent_a_body_still_reads_the_whole_503() {
    let limits = Limits { connections: 1, ..Limits::default() };
    let dir = TempDir::new("azproxy-server");
    let shared = Arc::new(Shared::new(Some(decoded(&dir, "v1", 1, &small_site()))));
    let running = Running::start(shared, limits);
    let holder = holder(&running);
    // The request has a body that the proxy never reads. Closing at once would reset the connection and could take the answer with it.
    let mut raw = b"POST / HTTP/1.1\r\nConnection: close\r\nContent-Length: 40000\r\n\r\n".to_vec();
    raw.extend(vec![b'x'; 40_000]);
    let refused = talk(running.addr, &raw);
    assert!(refused.starts_with("HTTP/1.1 503 ") && refused.contains("too many connections: the server holds at most 1 at the same moment (its setting connections)"), "{refused}");
    drop(holder);
    running.finish();
}

#[test]
fn an_address_that_is_none_and_a_port_that_is_taken_are_failures_with_a_hint() {
    let clock: Clock = Arc::new(|| 0);
    let none = Server::bind("localhost", 0, Arc::new(Sites::new()), Limits::default(), Arc::clone(&clock));
    assert_eq!(none.err().unwrap().exit, 78);
    for public in ["0.0.0.0", "::", "203.0.113.7"] {
        let refused = Server::bind(public, 0, Arc::new(Sites::new()), Limits::default(), Arc::clone(&clock));
        assert_eq!(refused.err().unwrap().code, "plain-http-public", "{public}");
    }
    let first = Server::bind("127.0.0.1", 0, Arc::new(Sites::new()), Limits::default(), Arc::clone(&clock)).unwrap();
    let taken = Server::bind("127.0.0.1", first.addr().port(), Arc::new(Sites::new()), Limits::default(), clock);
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

    fn loaded(pki: &pki::Pki) -> tls::Loaded {
        tls::load(&pki.chain_pem, &pki.key_pem, &Limits::default(), Policy::Hybrid, NOW).unwrap()
    }

    /// The table with the certificate of `pki` for `example.test`.
    fn certificates(pki: &pki::Pki) -> Arc<Certificates> {
        let certificates = Arc::new(Certificates::new());
        certificates.set("example.test", loaded(pki));
        certificates
    }

    fn secure(shared: Arc<Shared>, certificates: &Arc<Certificates>, limits: Limits) -> Running {
        secure_sites(one_site(shared), certificates, limits)
    }

    fn secure_sites(sites: Arc<Sites>, certificates: &Arc<Certificates>, limits: Limits) -> Running {
        let clock: Clock = Arc::new(|| 784_111_777);
        let config = tls::server_config(Arc::clone(certificates), Policy::Hybrid).unwrap();
        let server = Server::bind_mode("127.0.0.1", 0, Mode::Tls { config, certificates: Arc::clone(certificates) }, sites, limits, clock).unwrap();
        let (addr, stop, watch) = (server.addr(), server.stop_handle(), server.watch());
        Running { addr, stop, watch, thread: Some(thread::spawn(move || server.run())) }
    }

    fn redirecting(sites: Arc<Sites>, certificates: &Arc<Certificates>, https_port: u16) -> Running {
        redirecting_acme(sites, certificates, https_port, None)
    }

    fn redirecting_acme(sites: Arc<Sites>, certificates: &Arc<Certificates>, https_port: u16, acme: Option<Arc<Responder>>) -> Running {
        let clock: Clock = Arc::new(|| 784_111_777);
        let mode = Mode::Redirect { https_port, certificates: Arc::clone(certificates), acme };
        let server = Server::bind_mode("127.0.0.1", 0, mode, sites, Limits::default(), clock).unwrap();
        let (addr, stop, watch) = (server.addr(), server.stop_handle(), server.watch());
        Running { addr, stop, watch, thread: Some(thread::spawn(move || server.run())) }
    }

    fn client(pki: &pki::Pki) -> Arc<ClientConfig> {
        pki::client_config(pki, rustls_rustcrypto::provider_hybrid(), &[&rustls::version::TLS13])
    }

    /// One request over TLS: what came back as text, and the certificate the server showed.
    fn ask(addr: SocketAddr, config: Arc<ClientConfig>, raw: &[u8]) -> std::io::Result<(String, Vec<u8>)> {
        ask_as(addr, config, "example.test", raw)
    }

    /// The same, asking for the name `host` in the handshake (SNI).
    fn ask_as(addr: SocketAddr, config: Arc<ClientConfig>, host: &str, raw: &[u8]) -> std::io::Result<(String, Vec<u8>)> {
        let sock = TcpStream::connect(addr)?;
        sock.set_read_timeout(Some(Duration::from_secs(10)))?;
        let mut stream = StreamOwned::new(ClientConnection::new(config, ServerName::try_from(host.to_string()).unwrap()).unwrap(), sock);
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
        let (front, leaf) = ask(running.addr, client(&pki), b"GET / HTTP/1.1\r\nConnection: close\r\nHost: example.test\r\n\r\n").unwrap();
        assert!(front.starts_with("HTTP/1.1 200 OK\r\n") && front.ends_with("<h1>front</h1>"), "{front}");
        assert!(front.contains("Strict-Transport-Security: max-age=15552000\r\n"), "{front}");
        assert_eq!(leaf, pki.leaf_der);
        let (missing, _) = ask(running.addr, client(&pki), b"GET /nope HTTP/1.1\r\nConnection: close\r\n\r\n").unwrap();
        assert!(missing.starts_with("HTTP/1.1 404 ") && missing.contains("Strict-Transport-Security"), "{missing}");
        let (refused, _) = ask(running.addr, client(&pki), b"POST / HTTP/1.1\r\nConnection: close\r\n\r\n").unwrap();
        assert!(refused.starts_with("HTTP/1.1 405 ") && refused.contains("Strict-Transport-Security"), "{refused}");
        shared.set(decoded(&dir, "v2", 2, &[("index.html", b"<h1>second</h1>")]));
        assert!(ask(running.addr, client(&pki), b"GET / HTTP/1.1\r\nConnection: close\r\n\r\n").unwrap().0.ends_with("<h1>second</h1>"), "a new version is served over https at once");
        running.finish();
    }

    #[test]
    fn the_plain_listener_does_not_say_hsts() {
        let running = Running::start(Arc::new(Shared::new(None)), Limits::default());
        assert!(!talk(running.addr, b"GET / HTTP/1.1\r\nConnection: close\r\n\r\n").contains("Strict-Transport-Security"));
        running.finish();
    }

    #[test]
    fn a_static_site_on_a_certificate_that_is_its_own_issuer_is_served_without_hsts_until_a_real_one_comes() {
        let dir = TempDir::new("azproxy-server");
        let real = pki::make(&["example.test"], pki::LONG, 1);
        let certificates = Arc::new(Certificates::new());
        let now = crate::clock::now();
        let own = crate::selfsigned::make("example.test", now, &mut azul_crypto::rng::OsRng).unwrap();
        let own = crate::certs::check(&own, &Limits::default(), Policy::Hybrid, now, Some("example.test")).unwrap();
        let leaf = own.key.cert[0].as_ref().to_vec();
        certificates.set("example.test", own);
        let site = decoded(&dir, "v1", 1, &small_site());
        let site = Arc::new(Site::load_with(site.dir(), Some(&Limits::default())).unwrap());
        let shared = Arc::new(Shared::new(None));
        shared.set_arc(Arc::clone(&site));
        let running = secure(Arc::clone(&shared), &certificates, Limits::default());
        let trusting = pki::Pki { ca_der: leaf.clone(), leaf_der: leaf, chain_pem: Vec::new(), key_pem: Vec::new() };
        // From the files of the version, and then from the memory, which answers before them.
        let get = |pki: &pki::Pki, path: &str| ask(running.addr, client(pki), format!("GET {path} HTTP/1.1\r\nConnection: close\r\nHost: example.test\r\n\r\n").as_bytes()).unwrap().0;
        for in_memory in [false, true] {
            if in_memory {
                let files = crate::kept::fixed::files_of(&site, &std::collections::BTreeSet::new(), &crate::kept::fixed::Pins::default());
                assert!(files.contains_key("/"));
                shared.kept.set_files(&site.root, files);
            }
            for path in ["/", "/nope"] {
                let answer = get(&trusting, path);
                assert!(answer.starts_with("HTTP/1.1 ") && !answer.contains("Strict-Transport-Security"), "in memory {in_memory}: {answer}");
            }
        }
        certificates.set("example.test", loaded(&real));
        let answer = get(&real, "/");
        assert!(answer.contains("Strict-Transport-Security: max-age=15552000\r\n"), "{answer}");
        shared.kept.set_files(&site.root, crate::kept::table::Files::new());
        assert!(get(&real, "/").contains("Strict-Transport-Security: max-age=15552000\r\n"), "and the same without the memory");
        running.finish();
    }

    #[test]
    fn plain_text_sent_to_the_https_port_gets_no_answer() {
        let pki = pki::make(&["example.test"], pki::LONG, 1);
        let running = secure(Arc::new(Shared::new(None)), &certificates(&pki), Limits::default());
        let answer = talk(running.addr, b"GET / HTTP/1.1\r\nConnection: close\r\nHost: example.test\r\n\r\n");
        assert!(!answer.contains("HTTP/1.1 200") && !answer.contains("<h1>"), "{answer:?}");
        running.finish();
    }

    #[test]
    fn a_client_that_does_not_finish_the_handshake_is_dropped_after_the_read_time() {
        let pki = pki::make(&["example.test"], pki::LONG, 1);
        let limits = Limits { read_seconds: 1, ..Limits::default() };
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
    fn a_header_of_a_balancer_comes_before_the_handshake_and_the_visitor_is_the_address_in_it() {
        let dir = TempDir::new("azproxy-server");
        let pki = pki::make(&["example.test"], pki::LONG, 1);
        let certificates = certificates(&pki);
        let shared = Arc::new(Shared::new(Some(decoded(&dir, "v1", 1, &small_site()))));
        let clock: Clock = Arc::new(|| 784_111_777);
        let config = tls::server_config(Arc::clone(&certificates), Policy::Hybrid).unwrap();
        let limits = Limits { per_address: 1, ..Limits::default() };
        let trusted = crate::proxy_protocol::Trusted::parse("127.0.0.1").unwrap();
        let server = Server::bind_mode("127.0.0.1", 0, Mode::Tls { config, certificates: Arc::clone(&certificates) }, one_site(shared), limits, clock).unwrap().with_trusted(trusted);
        let (addr, stop, watch) = (server.addr(), server.stop_handle(), server.watch());
        let running = Running { addr, stop, watch, thread: Some(thread::spawn(move || server.run())) };
        // The first visitor holds its connection: a handshake that is begun and not finished.
        let mut held = TcpStream::connect(running.addr).unwrap();
        held.write_all(&header_v4([203, 0, 113, 7])).unwrap();
        held.write_all(&[0x16, 0x03, 0x01]).unwrap();
        for _ in 0..50 {
            if running.watch.addresses() == vec![("203.0.113.7".to_string(), 1)] {
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
        assert_eq!(running.watch.addresses(), vec![("203.0.113.7".to_string(), 1)], "the visitor is counted, not the balancer");
        let ask_with = |source: [u8; 4]| {
            let mut sock = TcpStream::connect(running.addr).unwrap();
            sock.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            sock.write_all(&header_v4(source)).unwrap();
            let mut stream = StreamOwned::new(ClientConnection::new(client(&pki), ServerName::try_from("example.test".to_string()).unwrap()).unwrap(), sock);
            let _ = stream.write_all(b"GET / HTTP/1.1\r\nConnection: close\r\nHost: example.test\r\n\r\n");
            let mut text = Vec::new();
            let _ = stream.read_to_end(&mut text);
            String::from_utf8_lossy(&text).into_owned()
        };
        assert!(ask_with([203, 0, 113, 8]).starts_with("HTTP/1.1 200 OK\r\n"), "another visitor is served");
        assert!(!ask_with([203, 0, 113, 7]).starts_with("HTTP/1.1 200"), "the visitor over its cap is not: the connection is closed");
        drop(held);
        running.finish();
    }

    #[test]
    fn a_new_certificate_is_shown_to_the_next_client_and_the_site_stays_up() {
        let first = pki::make_with(&["example.test"], pki::LONG, 1, 2);
        let second = pki::make_with(&["example.test"], pki::LONG, 1, 3);
        let certificates = certificates(&first);
        let running = secure(Arc::new(Shared::new(None)), &certificates, Limits::default());
        assert_eq!(ask(running.addr, client(&first), b"GET / HTTP/1.1\r\nConnection: close\r\n\r\n").unwrap().1, first.leaf_der);
        certificates.set("example.test", loaded(&second));
        let (answer, leaf) = ask(running.addr, client(&first), b"GET / HTTP/1.1\r\nConnection: close\r\n\r\n").unwrap();
        assert_eq!(leaf, second.leaf_der);
        assert!(answer.starts_with("HTTP/1.1 503 "), "{answer}");
        assert_eq!(certificates.handshakes("example.test").0, 2);
        running.finish();
    }

    #[test]
    fn over_the_cap_on_https_the_connection_is_closed_and_the_next_is_served() {
        let pki = pki::make(&["example.test"], pki::LONG, 1);
        let dir = TempDir::new("azproxy-server");
        let limits = Limits { connections: 1, ..Limits::default() };
        let shared = Arc::new(Shared::new(Some(decoded(&dir, "v1", 1, &small_site()))));
        let running = secure(shared, &certificates(&pki), limits);
        let holder = holder(&running);
        let closed = ask(running.addr, client(&pki), b"GET / HTTP/1.1\r\nConnection: close\r\n\r\n").is_err();
        assert!(closed, "the connection over the cap is closed");
        drop(holder);
        let mut served = String::new();
        for _ in 0..50 {
            served = ask(running.addr, client(&pki), b"GET / HTTP/1.1\r\nConnection: close\r\n\r\n").map(|(text, _)| text).unwrap_or_default();
            if served.starts_with("HTTP/1.1 200 ") {
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
        assert!(served.starts_with("HTTP/1.1 200 "), "{served}");
        running.finish();
    }

    #[test]
    fn a_public_address_is_for_https_and_the_redirect_and_never_for_plain_content() {
        let pki = pki::make(&["example.test"], pki::LONG, 1);
        let certificates = certificates(&pki);
        let clock: Clock = Arc::new(|| 0);
        let config = tls::server_config(Arc::clone(&certificates), Policy::Hybrid).unwrap();
        for public in ["0.0.0.0", "::"] {
            let plain = Server::bind(public, 0, Arc::new(Sites::new()), Limits::default(), Arc::clone(&clock));
            assert_eq!(plain.err().unwrap().code, "plain-http-public", "{public}");
        }
        let tls_mode = Mode::Tls { config, certificates: Arc::clone(&certificates) };
        assert!(Server::bind_mode("0.0.0.0", 0, tls_mode, Arc::new(Sites::new()), Limits::default(), Arc::clone(&clock)).is_ok());
        let redirect = Mode::Redirect { https_port: 443, certificates, acme: None };
        assert!(Server::bind_mode("0.0.0.0", 0, redirect, Arc::new(Sites::new()), Limits::default(), clock).is_ok());
    }

    #[test]
    fn the_redirect_sends_the_host_of_a_site_that_has_a_certificate_to_https_and_no_other_host() {
        let pki = pki::make(&["example.test", "*.pages.test"], pki::LONG, 1);
        let certificates = certificates(&pki);
        certificates.set("shop.pages.test", loaded(&pki));
        let sites = sites_with(&[("example.test", Arc::new(Shared::new(None))), ("shop.pages.test", Arc::new(Shared::new(None)))]);
        let running = redirecting(sites, &certificates, 8443);
        let moved = talk(running.addr, b"GET /docs/a%20b/?x=1 HTTP/1.1\r\nConnection: close\r\nHost: Example.test:80\r\n\r\n");
        assert!(moved.starts_with("HTTP/1.1 308 Permanent Redirect\r\n"), "{moved}");
        assert!(moved.contains("Location: https://example.test:8443/docs/a%20b/?x=1\r\n"), "{moved}");
        assert!(!moved.contains("Strict-Transport-Security"), "HSTS is for the HTTPS answers only");
        assert!(talk(running.addr, b"GET / HTTP/1.1\r\nConnection: close\r\nHost: shop.pages.test\r\n\r\n").contains("Location: https://shop.pages.test:8443/\r\n"));
        // A name the certificate covers that is no site of this proxy is not served either.
        for host in ["evil.test", "a.b.pages.test", "blog.pages.test"] {
            let answer = talk(running.addr, format!("GET / HTTP/1.1\r\nConnection: close\r\nHost: {host}\r\n\r\n").as_bytes());
            assert!(answer.starts_with("HTTP/1.1 421 ") && !answer.contains("Location:"), "{host}: {answer}");
            assert!(answer.contains(&format!("<h1>No site for {host} on this server</h1>")) && answer.contains("azproxy deploy --site"), "{host}: {answer}");
            assert!(!answer.contains("example.test") && !answer.contains("shop.pages.test"), "no site of this server is named: {answer}");
        }
        // The bare address of the server, or no Host at all: the page, 200, without a lookup and without a site name.
        for raw in [&b"GET / HTTP/1.1\r\nConnection: close\r\nHost: 203.0.113.9\r\n\r\n"[..], b"GET / HTTP/1.1\r\nConnection: close\r\nHost: [::1]\r\n\r\n", b"GET / HTTP/1.0\r\n\r\n"] {
            let answer = talk(running.addr, raw);
            assert!(answer.starts_with("HTTP/1.1 200 ") && answer.contains("No site for this address on this server") && !answer.contains("Location:"), "{answer}");
            assert!(!answer.contains("example.test") && !answer.contains("Self-check"), "{answer}");
        }
        let head = talk(running.addr, b"HEAD /x HTTP/1.1\r\nConnection: close\r\nHost: example.test\r\n\r\n");
        assert!(head.starts_with("HTTP/1.1 308 ") && head.ends_with("\r\n\r\n"), "{head}");
        assert!(talk(running.addr, b"POST / HTTP/1.1\r\nConnection: close\r\nHost: example.test\r\n\r\n").starts_with("HTTP/1.1 405 "));
        running.finish();
    }

    #[test]
    fn the_redirect_does_not_send_a_site_to_https_with_a_certificate_of_another_host() {
        // The table holds the certificate of a.test under the name b.test: b.test is a site, but its certificate does
        // not name it, so there is nothing to send a visitor to.
        let a = pki::make(&["a.test"], pki::LONG, 1);
        let certificates = Arc::new(Certificates::new());
        certificates.set("b.test", loaded(&a));
        let sites = sites_with(&[("b.test", Arc::new(Shared::new(None)))]);
        let running = redirecting(sites, &certificates, 443);
        let answer = talk(running.addr, b"GET / HTTP/1.1\r\nConnection: close\r\nHost: b.test\r\n\r\n");
        assert!(answer.starts_with("HTTP/1.1 503 ") && !answer.contains("Location:"), "{answer}");
        running.finish();
    }

    #[test]
    fn the_redirect_says_503_for_a_site_with_no_certificate_and_421_for_a_host_that_is_no_site() {
        let sites = sites_with(&[("example.test", Arc::new(Shared::new(None)))]);
        let running = redirecting(sites, &Arc::new(Certificates::new()), 443);
        let answer = talk(running.addr, b"GET / HTTP/1.1\r\nConnection: close\r\nHost: example.test\r\n\r\n");
        assert!(answer.starts_with("HTTP/1.1 503 ") && answer.contains("Retry-After: 30\r\n") && !answer.contains("Location:"), "{answer}");
        let stranger = talk(running.addr, b"GET / HTTP/1.1\r\nConnection: close\r\nHost: other.test\r\n\r\n");
        assert!(stranger.starts_with("HTTP/1.1 421 "), "{stranger}");
        running.finish();
    }

    #[test]
    fn the_port_is_left_out_of_the_redirect_when_it_is_443() {
        let pki = pki::make(&["example.test"], pki::LONG, 1);
        let running = redirecting(one_site(Arc::new(Shared::new(None))), &certificates(&pki), 443);
        let moved = talk(running.addr, b"GET /a HTTP/1.1\r\nConnection: close\r\nHost: example.test\r\n\r\n");
        assert!(moved.contains("Location: https://example.test/a\r\n"), "{moved}");
        running.finish();
    }

    const THUMB: &str = "0123456789abcdefghijklmnopqrstuvwxyzABCDEFG";

    /// A proxy folder with the sites `example.test` (kept by ACME) and `shop.test` (not), and the thumbprint of an account.
    fn acme_proxy(dir: &TempDir, thumbprint: Option<&str>) -> (crate::store::Store, Arc<Sites>) {
        use azdrive_cli::tools::perm;
        let proxy = crate::store::Store::new(dir.path().join("state"));
        let site = proxy.ensure_site("example.test").unwrap();
        proxy.ensure_site("shop.test").unwrap();
        perm::write_file(&site.acme_file(), b"azproxy-acme 1\n", 0o600, true).unwrap();
        if let Some(thumbprint) = thumbprint {
            let account = crate::acme::AccountName::of("main", crate::acme::LETS_ENCRYPT).unwrap();
            crate::acme_site::keep_account(&proxy, &account, "", thumbprint).unwrap();
            crate::acme_site::use_account(&site, &account).unwrap();
        }
        (proxy, sites_with(&[("example.test", Arc::new(Shared::new(None))), ("shop.test", Arc::new(Shared::new(None)))]))
    }

    #[test]
    fn the_redirect_listener_answers_the_authority_with_the_token_and_the_thumbprint_and_nothing_more() {
        let dir = TempDir::new("azproxy-server");
        let (proxy, sites) = acme_proxy(&dir, Some(THUMB));
        let running = redirecting_acme(sites, &Arc::new(Certificates::new()), 443, Some(Arc::new(Responder::new(&proxy))));
        let answer = talk(running.addr, b"GET /.well-known/acme-challenge/tok-EN_1 HTTP/1.1\r\nConnection: close\r\nHost: Example.test:80\r\n\r\n");
        let body = format!("tok-EN_1.{THUMB}");
        assert!(answer.starts_with("HTTP/1.1 200 "), "{answer}");
        assert!(answer.ends_with(&format!("\r\n\r\n{body}")) && answer.contains(&format!("Content-Length: {}\r\n", body.len())), "{answer}");
        assert!(answer.contains("Content-Type: application/octet-stream\r\n"), "{answer}");
        let lower = answer.to_ascii_lowercase();
        for header in ["cache-control", "set-cookie", "location", "etag", "last-modified", "strict-transport-security"] {
            assert!(!lower.contains(&format!("{header}:")), "{header}: {answer}");
        }
        assert!(!answer.contains("tok-EN_1.tok") && answer.matches("tok-EN_1").count() == 1, "nothing of the request is echoed but the token in the body: {answer}");
        running.finish();
    }

    #[test]
    fn a_path_that_is_not_a_token_a_host_that_is_not_kept_by_acme_and_a_method_that_is_not_get_are_not_answered() {
        let dir = TempDir::new("azproxy-server");
        let (proxy, sites) = acme_proxy(&dir, Some(THUMB));
        let running = redirecting_acme(sites, &Arc::new(Certificates::new()), 443, Some(Arc::new(Responder::new(&proxy))));
        let long = format!("GET /.well-known/acme-challenge/{} HTTP/1.1\r\nConnection: close\r\nHost: example.test\r\n\r\n", "t".repeat(129));
        let longest = format!("GET /.well-known/acme-challenge/{} HTTP/1.1\r\nConnection: close\r\nHost: example.test\r\n\r\n", "t".repeat(128));
        assert!(talk(running.addr, long.as_bytes()).starts_with("HTTP/1.1 404 "), "129 characters are no token");
        assert!(talk(running.addr, longest.as_bytes()).starts_with("HTTP/1.1 200 "), "128 are");
        for token in ["a.b", "..", "a%2f..", "a%20b", "a%25", ""] {
            let answer = talk(running.addr, format!("GET /.well-known/acme-challenge/{token} HTTP/1.1\r\nConnection: close\r\nHost: example.test\r\n\r\n").as_bytes());
            assert!(answer.starts_with("HTTP/1.1 404 ") && !answer.contains(THUMB), "{token:?}: {answer}");
        }
        // A line break or any other control character in the path is not a request at all: it never reaches the responder, and nothing of it
        // is echoed (no header is made of it).
        for token in ["a%0d%0aSet-Cookie:%20x=1", "a%0a", "a%00"] {
            let answer = talk(running.addr, format!("GET /.well-known/acme-challenge/{token} HTTP/1.1\r\nConnection: close\r\nHost: example.test\r\n\r\n").as_bytes());
            assert!(answer.starts_with("HTTP/1.1 400 ") && !answer.contains(THUMB) && !answer.to_ascii_lowercase().contains("set-cookie"), "{token:?}: {answer}");
        }
        let queried = talk(running.addr, b"GET /.well-known/acme-challenge/tok?x=1 HTTP/1.1\r\nConnection: close\r\nHost: example.test\r\n\r\n");
        assert!(queried.ends_with(&format!("\r\n\r\ntok.{THUMB}")), "the query is not part of the token: {queried}");
        let shop = talk(running.addr, b"GET /.well-known/acme-challenge/tok HTTP/1.1\r\nConnection: close\r\nHost: shop.test\r\n\r\n");
        assert!(shop.starts_with("HTTP/1.1 404 ") && !shop.contains(THUMB), "a site that is not kept by ACME gives no thumbprint: {shop}");
        let stranger = talk(running.addr, b"GET /.well-known/acme-challenge/tok HTTP/1.1\r\nConnection: close\r\nHost: evil.test\r\n\r\n");
        assert!(stranger.starts_with("HTTP/1.1 404 ") && !stranger.contains(THUMB), "{stranger}");
        let none = talk(running.addr, b"GET /.well-known/acme-challenge/tok HTTP/1.0\r\n\r\n");
        assert!(none.starts_with("HTTP/1.1 404 ") && !none.contains(THUMB), "{none}");
        for method in ["HEAD", "POST", "PUT", "DELETE", "OPTIONS"] {
            let answer = talk(running.addr, format!("{method} /.well-known/acme-challenge/tok HTTP/1.1\r\nConnection: close\r\nHost: example.test\r\nContent-Length: 0\r\n\r\n").as_bytes());
            assert!(!answer.contains(THUMB) && !answer.starts_with("HTTP/1.1 200 "), "{method}: {answer}");
        }
        let other = talk(running.addr, b"GET /.well-known/acme-challenge HTTP/1.1\r\nConnection: close\r\nHost: example.test\r\n\r\n");
        assert!(other.starts_with("HTTP/1.1 503 "), "the path without a token is an ordinary path: {other}");
        // What the servers of a network tell each other goes over their links alone.
        for path in ["azproxy-list/main", "azproxy-peer/live"] {
            let answer = talk(running.addr, format!("GET /.well-known/{path} HTTP/1.1\r\nConnection: close\r\nHost: example.test\r\n\r\n").as_bytes());
            assert!(answer.starts_with("HTTP/1.1 503 "), "{path} is an ordinary path: {answer}");
        }
        running.finish();
    }

    #[test]
    fn a_proxy_without_an_account_or_without_a_responder_answers_no_challenge_and_redirects_as_before() {
        let dir = TempDir::new("azproxy-server");
        let (proxy, sites) = acme_proxy(&dir, None);
        let running = redirecting_acme(Arc::clone(&sites), &Arc::new(Certificates::new()), 443, Some(Arc::new(Responder::new(&proxy))));
        let answer = talk(running.addr, b"GET /.well-known/acme-challenge/tok HTTP/1.1\r\nConnection: close\r\nHost: example.test\r\n\r\n");
        assert!(answer.starts_with("HTTP/1.1 404 "), "{answer}");
        running.finish();
        let running = redirecting_acme(sites, &Arc::new(Certificates::new()), 443, None);
        let answer = talk(running.addr, b"GET /.well-known/acme-challenge/tok HTTP/1.1\r\nConnection: close\r\nHost: example.test\r\n\r\n");
        assert!(answer.starts_with("HTTP/1.1 503 "), "a proxy that has no responder treats the path as any other: {answer}");
        running.finish();
    }

    /// Two sites with their own pages and their own certificates, on one HTTPS listener.
    fn two_sites(dir: &TempDir) -> (Arc<Sites>, Arc<Certificates>, pki::Pki, pki::Pki) {
        let (a, b) = (pki::make(&["a.test"], pki::LONG, 1), pki::make(&["b.test"], pki::LONG, 5));
        let page_a = Arc::new(Shared::new(Some(decoded(dir, "a", 1, &[("index.html", b"<h1>site A</h1>")]))));
        let page_b = Arc::new(Shared::new(Some(decoded(dir, "b", 1, &[("index.html", b"<h1>site B</h1>")]))));
        let certificates = Arc::new(Certificates::new());
        certificates.set("a.test", loaded(&a));
        certificates.set("b.test", loaded(&b));
        (sites_with(&[("a.test", page_a), ("b.test", page_b)]), certificates, a, b)
    }

    #[test]
    fn two_sites_are_served_each_by_the_name_of_its_handshake_with_its_own_certificate() {
        let dir = TempDir::new("azproxy-server");
        let (sites, certificates, a, b) = two_sites(&dir);
        let running = secure_sites(sites, &certificates, Limits::default());
        let (page, leaf) = ask_as(running.addr, client(&a), "a.test", b"GET / HTTP/1.1\r\nConnection: close\r\nHost: a.test\r\n\r\n").unwrap();
        assert!(page.ends_with("<h1>site A</h1>"), "{page}");
        assert_eq!(leaf, a.leaf_der);
        let (page, leaf) = ask_as(running.addr, client(&b), "b.test", b"GET / HTTP/1.1\r\nConnection: close\r\nHost: b.test\r\n\r\n").unwrap();
        assert!(page.ends_with("<h1>site B</h1>"), "{page}");
        assert_eq!(leaf, b.leaf_der);
        assert_eq!(certificates.handshakes("a.test").0 + certificates.handshakes("a.test").1, 1);
        running.finish();
    }

    #[test]
    fn a_connection_with_the_certificate_of_site_a_never_carries_a_request_for_site_b() {
        let dir = TempDir::new("azproxy-server");
        let (sites, certificates, a, b) = two_sites(&dir);
        let running = secure_sites(sites, &certificates, Limits::default());
        let (answer, leaf) = ask_as(running.addr, client(&a), "a.test", b"GET / HTTP/1.1\r\nConnection: close\r\nHost: b.test\r\n\r\n").unwrap();
        assert_eq!(leaf, a.leaf_der, "the connection has the certificate of a.test");
        assert!(answer.starts_with("HTTP/1.1 421 ") && !answer.contains("site B") && !answer.contains("site A"), "{answer}");
        let (answer, _) = ask_as(running.addr, client(&b), "b.test", b"GET / HTTP/1.1\r\nConnection: close\r\nHost: a.test\r\n\r\n").unwrap();
        assert!(answer.starts_with("HTTP/1.1 421 ") && !answer.contains("site A") && answer.contains("a.test is served here, on a connection of its own"), "{answer}");
        let (answer, _) = ask_as(running.addr, client(&a), "a.test", b"GET / HTTP/1.1\r\nConnection: close\r\nHost: nobody.test\r\n\r\n").unwrap();
        assert!(answer.starts_with("HTTP/1.1 421 ") && answer.contains("Content-Type: text/plain") && answer.contains("No site for nobody.test on this server") && answer.contains("  azproxy deploy --site nobody.test") && !answer.contains("b.test"), "{answer}");
        let (own, _) = ask_as(running.addr, client(&a), "a.test", b"GET / HTTP/1.1\r\nConnection: close\r\n\r\n").unwrap();
        assert!(own.ends_with("<h1>site A</h1>"), "a request with no Host is for the site of the handshake: {own}");
        running.finish();
    }

    #[test]
    fn a_name_that_is_no_site_gets_no_certificate_and_a_site_that_is_gone_gets_none_any_more() {
        let dir = TempDir::new("azproxy-server");
        let (sites, certificates, a, _b) = two_sites(&dir);
        let running = secure_sites(Arc::clone(&sites), &certificates, Limits::default());
        assert!(ask_as(running.addr, client(&a), "nobody.test", b"GET / HTTP/1.1\r\nConnection: close\r\n\r\n").is_err(), "no handshake for a name that is none of the sites");
        // The site goes: its table entries go, and the next handshake for its name ends.
        sites.remove("a.test");
        certificates.remove("a.test");
        assert!(ask_as(running.addr, client(&a), "a.test", b"GET / HTTP/1.1\r\nConnection: close\r\n\r\n").is_err());
        running.finish();
    }

    #[test]
    fn a_certificate_in_the_table_that_does_not_name_its_host_is_never_shown() {
        let dir = TempDir::new("azproxy-server");
        let (sites, _, a, _b) = two_sites(&dir);
        let certificates = Arc::new(Certificates::new());
        certificates.set("b.test", loaded(&a));
        let running = secure_sites(sites, &certificates, Limits::default());
        assert!(ask_as(running.addr, client(&a), "b.test", b"GET / HTTP/1.1\r\nConnection: close\r\nHost: b.test\r\n\r\n").is_err());
        running.finish();
    }
}

#[test]
fn on_the_plain_listener_the_host_names_the_site_and_a_lone_site_answers_every_host() {
    let dir = TempDir::new("azproxy-server");
    let page_a = Arc::new(Shared::new(Some(decoded(&dir, "a", 1, &[("index.html", b"<h1>site A</h1>")]))));
    let page_b = Arc::new(Shared::new(Some(decoded(&dir, "b", 1, &[("index.html", b"<h1>site B</h1>")]))));
    let lone = Running::start_sites(sites_with(&[("a.test", Arc::clone(&page_a))]), Limits::default());
    for raw in [&b"GET / HTTP/1.1\r\nConnection: close\r\nHost: a.test\r\n\r\n"[..], b"GET / HTTP/1.1\r\nConnection: close\r\nHost: 127.0.0.1:8080\r\n\r\n", b"GET / HTTP/1.0\r\n\r\n"] {
        assert!(talk(lone.addr, raw).ends_with("<h1>site A</h1>"));
    }
    lone.finish();
    let two = Running::start_sites(sites_with(&[("a.test", page_a), ("b.test", page_b)]), Limits::default());
    assert!(talk(two.addr, b"GET / HTTP/1.1\r\nConnection: close\r\nHost: a.test\r\n\r\n").ends_with("<h1>site A</h1>"));
    assert!(talk(two.addr, b"GET / HTTP/1.1\r\nConnection: close\r\nHost: B.test:8080\r\n\r\n").ends_with("<h1>site B</h1>"));
    let answer = talk(two.addr, b"GET / HTTP/1.1\r\nConnection: close\r\nHost: c.test\r\n\r\n");
    assert!(answer.starts_with("HTTP/1.1 421 ") && !answer.contains("site A") && !answer.contains("site B") && !answer.contains("a.test"), "{answer}");
    for raw in [&b"GET / HTTP/1.1\r\nConnection: close\r\nHost: 127.0.0.1\r\n\r\n"[..], b"GET / HTTP/1.0\r\n\r\n"] {
        let answer = talk(two.addr, raw);
        assert!(answer.starts_with("HTTP/1.1 200 ") && answer.contains("No site for this address") && !answer.contains("site A") && !answer.contains("a.test"), "{answer}");
    }
    two.finish();
    let none = Running::start_sites(Arc::new(Sites::new()), Limits::default());
    assert!(talk(none.addr, b"GET / HTTP/1.1\r\nConnection: close\r\nHost: a.test\r\n\r\n").starts_with("HTTP/1.1 503 "), "no site yet: the answer for no live version");
    none.finish();
}

/// After a break-in a worker of somebody else lives in the browsers, and the browser asks for its script after each page. The first time after the word
/// `clean` it hears that every worker of the site goes; then it does not hear it again, so the site may have a worker of its own.
#[test]
fn after_the_word_clean_a_browser_that_asks_for_a_foreign_worker_removes_all_workers_once() {
    use crate::webclient::switch::Told;
    let dir = TempDir::new("azproxy-server");
    let shared = Arc::new(Shared::new(Some(decoded(&dir, "v1", 1, &[("index.html", b"<h1>front</h1>"), ("own.js", b"mine")]))));
    let running = Running::start(Arc::clone(&shared), Limits::default());
    let ask = |path: &str, more: &str| talk(running.addr, format!("GET {path} HTTP/1.1\r\nHost: example.test\r\n{more}Connection: close\r\n\r\n").as_bytes());
    let worker = "Service-Worker: script\r\n";
    assert!(!ask("/x/sw.js", worker).contains("Clear-Site-Data") && ask("/own.js", worker).ends_with("mine"), "nobody said clean");
    shared.desk.tell(Told { clean: 7, ..Told::default() });
    for path in ["/x/sw.js", "/own.js", "/"] {
        let answer = ask(path, worker);
        assert!(answer.starts_with("HTTP/1.1 404") && answer.contains("\r\nClear-Site-Data: \"storage\"\r\n") && answer.contains("\r\nSet-Cookie: azp-clean=7; Max-Age=34560000; Path=/; HttpOnly; SameSite=Lax\r\n"), "{path}: {answer}");
        assert!(answer.contains("Cache-Control: no-store"), "{answer}");
        assert!(ask(path, &format!("{worker}Cookie: azp-clean=6\r\n")).contains("Clear-Site-Data"), "it knows an older start only");
        assert!(!ask(path, &format!("{worker}Cookie: a=b; azp-clean=7\r\n")).contains("Clear-Site-Data"), "{path}");
        assert!(!ask(path, "").contains("Clear-Site-Data"), "{path}: a page or a file is as it was");
    }
    assert!(ask("/own.js", &format!("{worker}Cookie: azp-clean=7\r\n")).ends_with("mine"));
    assert!(!ask(crate::webclient::WORKER_PATH, worker).contains("Clear-Site-Data"), "ours hears it in its own way");
    running.finish();
}

/// The answer of a site over a socket that is in a rollout: the old version is live, `percent` of the buckets get the new one.
fn rollout_running(dir: &TempDir, percent: u8) -> (Running, String) {
    let old = Arc::new(decoded(dir, "old", 1, &[("index.html", b"<h1>old</h1>")]));
    let new = Arc::new(decoded(dir, "new", 2, &[("index.html", b"<h1>new</h1>")]));
    let tag = crate::rollout::tag_of(&new);
    let shared = Arc::new(Shared::new(None));
    shared.set_arc(Arc::clone(&old));
    shared.set_picture(Picture { complete: true, host: "example.test".to_string(), split: Some(crate::rollout::Split { new, old, percent }), ..Picture::default() });
    (Running::start(shared, Limits::default()), tag)
}

#[test]
fn a_site_in_a_rollout_answers_by_the_bucket_of_the_cookie_and_is_private_to_a_cache() {
    let dir = TempDir::new("azproxy-server");
    let (running, tag) = rollout_running(&dir, 50);
    let low = talk(running.addr, format!("GET / HTTP/1.1\r\nConnection: close\r\nHost: x\r\nCookie: azp-bucket=0.{tag}\r\n\r\n").as_bytes());
    assert!(low.starts_with("HTTP/1.1 200 OK\r\n") && low.ends_with("<h1>new</h1>"), "{low}");
    assert!(low.contains("Vary: Cookie\r\n") && low.contains("Cache-Control: private"), "{low}");
    assert!(!low.contains("Set-Cookie:"), "a visitor that holds its bucket gets no new cookie: {low}");
    let high = talk(running.addr, format!("GET / HTTP/1.1\r\nConnection: close\r\nCookie: a=b; azp-bucket=9999.{tag}\r\n\r\n").as_bytes());
    assert!(high.ends_with("<h1>old</h1>"), "{high}");
    // No cookie: the bucket is made of the address and the User-Agent, and the answer sets the cookie that keeps it.
    let first = talk(running.addr, b"GET / HTTP/1.1\r\nConnection: close\r\nUser-Agent: one visitor\r\n\r\n");
    let cookie = first.lines().find_map(|line| line.strip_prefix("Set-Cookie: ")).unwrap_or_else(|| panic!("no cookie: {first}"));
    assert!(cookie.starts_with("azp-bucket=") && cookie.contains(&format!(".{tag}; Max-Age=86400; Path=/; HttpOnly; SameSite=Lax")) && !cookie.contains("Secure"), "{cookie}");
    let again = talk(running.addr, b"GET / HTTP/1.1\r\nConnection: close\r\nUser-Agent: one visitor\r\n\r\n");
    assert_eq!(first.rsplit("\r\n\r\n").next(), again.rsplit("\r\n\r\n").next(), "the same client gets the same version every time");
    let head = talk(running.addr, format!("HEAD / HTTP/1.1\r\nConnection: close\r\nCookie: azp-bucket=0.{tag}\r\n\r\n").as_bytes());
    assert!(head.contains("Vary: Cookie\r\n") && head.ends_with("\r\n\r\n"), "{head}");
    running.finish();
}

#[test]
fn a_preview_link_is_a_302_with_a_cookie_and_the_cookie_shows_the_version_of_its_grant() {
    let dir = TempDir::new("azproxy-server");
    let live = Arc::new(decoded(&dir, "live", 1, &[("index.html", b"<h1>live</h1>")]));
    let draft = Arc::new(decoded(&dir, "draft", 2, &[("index.html", b"<h1>draft</h1>")]));
    let shared = Arc::new(Shared::new(None));
    shared.set_arc(live);
    let grant = crate::rollout::Preview { token: crate::plan::token_hash("example.test", "abc123"), until: 784_111_777 + 600, site: draft, of_key: false };
    shared.set_picture(Picture { complete: true, host: "example.test".to_string(), previews: vec![grant], ..Picture::default() });
    let running = Running::start(shared, Limits::default());
    let link = talk(running.addr, b"GET /?azp-preview=abc123&x=1 HTTP/1.1\r\nConnection: close\r\nHost: example.test\r\n\r\n");
    assert!(link.starts_with("HTTP/1.1 302 Found\r\n"), "{link}");
    assert!(link.contains("Location: /?x=1\r\n") && link.contains("Set-Cookie: azp-preview=abc123; Max-Age=87000; Path=/; HttpOnly; SameSite=Lax\r\n") && link.contains("Cache-Control: no-store\r\n"), "{link}");
    let seen = talk(running.addr, b"GET / HTTP/1.1\r\nConnection: close\r\nCookie: azp-preview=abc123\r\n\r\n");
    assert!(seen.starts_with("HTTP/1.1 200 OK\r\n") && seen.ends_with("<h1>draft</h1>") && seen.contains("Vary: Cookie\r\n"), "{seen}");
    // A link or a cookie that no grant has: a page that says so, whatever the method and the path, and nothing of the live site.
    let head = |first: &str, cookie: &str| format!("{first} HTTP/1.1\r\nHost: example.test\r\nConnection: close\r\n{cookie}Content-Length: 0\r\n\r\n");
    let dead = "Cookie: a=b; azp-preview=wrong\r\n";
    for path in ["/", "/index.html", "/wp-admin/", "/wp-json/wp/v2/posts", "/?rest_route=/wp/v2/posts", "/wp-content/uploads/a.png", "/_azl/sql", "/_azl/line", "/_azl/auth/me"] {
        for (method, status) in [("GET", "404"), ("POST", "409"), ("PUT", "409"), ("DELETE", "409"), ("PATCH", "409")] {
            let answer = talk(running.addr, head(&format!("{method} {path}"), dead).as_bytes());
            assert!(answer.starts_with(&format!("HTTP/1.1 {status} ")) && answer.contains("This preview is not available") && answer.contains("no-store") && !answer.contains("<h1>live</h1>"), "{method} {path}: {answer}");
            assert_eq!(answer.contains("was not saved"), method != "GET", "{method} {path}");
        }
    }
    let answer = talk(running.addr, head("HEAD /", dead).as_bytes());
    assert!(answer.starts_with("HTTP/1.1 404 ") && answer.ends_with("\r\n\r\n"), "{answer}");
    let answer = talk(running.addr, head("POST /?azp-preview=wrong", "").as_bytes());
    assert!(answer.starts_with("HTTP/1.1 409 "), "{answer}");
    // "Try again" is the same address, with its token: another one would be the live site. The only other way on is the exit.
    let answer = talk(running.addr, head("GET /?x=1&azp-preview=wrong", "").as_bytes());
    let links: Vec<&str> = answer.split("href=\"").skip(1).filter_map(|rest| rest.split('"').next()).collect();
    assert_eq!(links, ["", "/?azp-exit=1"], "{answer}");
    // Behind more cookies than are kept the one of the preview is still seen.
    let many = format!("Cookie: {}azp-preview=abc123\r\n", "filler=0123456789; ".repeat(300));
    let answer = talk(running.addr, head("GET /", &many).as_bytes());
    assert!(answer.ends_with("<h1>draft</h1>"), "{answer}");
    // The way out takes the cookie away. Whoever has none is on the live site.
    let answer = talk(running.addr, head("GET /?azp-exit=1", dead).as_bytes());
    assert!(answer.starts_with("HTTP/1.1 302 ") && answer.contains("\r\nLocation: /\r\n") && answer.contains("Set-Cookie: azp-preview=; Max-Age=0; "), "{answer}");
    assert!(talk(running.addr, head("GET /", "").as_bytes()).ends_with("<h1>live</h1>"));
    running.finish();
}

#[test]
fn a_paused_site_shows_its_page_on_every_way_in_and_the_owner_sees_the_site_through_a_preview_link() {
    let dir = TempDir::new("azproxy-server");
    let live = Arc::new(decoded(&dir, "live", 1, &[("index.html", b"<h1>live</h1>")]));
    let shared = Arc::new(Shared::new(None));
    shared.set_arc(Arc::clone(&live));
    let grant = crate::rollout::Preview { token: crate::plan::token_hash("example.test", "abc123"), until: 784_111_777 + 600, site: Arc::clone(&live), of_key: false };
    let over = crate::rollout::Preview { token: crate::plan::token_hash("example.test", "old456"), until: 784_111_777 - 1, site: live, of_key: false };
    let other = Arc::new(Shared::new(Some(decoded(&dir, "other", 1, &[("index.html", b"<h1>other</h1>")]))));
    let sites = sites_with(&[("example.test", Arc::clone(&shared)), ("other.test", other)]);
    let running = Running::start_sites(Arc::clone(&sites), Limits::default());
    let head = |first: &str, more: &str| format!("{first} HTTP/1.1\r\nHost: example.test\r\nConnection: close\r\n{more}Content-Length: 0\r\n\r\n");
    let get = |more: &str| talk(running.addr, head("GET /", more).as_bytes());
    // the page is in memory now, where the next request would find it
    assert!(get("").ends_with("<h1>live</h1>") && get("").ends_with("<h1>live</h1>"));
    sites.set_has_paused(true);
    assert!(shared.set_paused(true) && !shared.set_paused(true), "news only once");
    for path in ["/", "/index.html", "/wp-admin/", "/wp-cron.php", "/wp-json/wp/v2/posts", "/_azl/sql", "/_azl/line", "/_azl/auth/me", "/_azl/fn/x", "//", "http://example.test/", "/.well-known/azproxy-deploy/../"] {
        for method in ["GET", "POST", "PUT", "DELETE", "OPTIONS", "BREW"] {
            let answer = talk(running.addr, head(&format!("{method} {path}"), "").as_bytes());
            assert!(answer.starts_with("HTTP/1.1 503 ") && answer.contains("Retry-After: 600\r\n") && answer.contains("Back soon") && !answer.contains("live"), "{method} {path}: {answer}");
        }
    }
    let answer = talk(running.addr, head("GET /_azl/line", "Upgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n").as_bytes());
    assert!(answer.starts_with("HTTP/1.1 503 "), "{answer}");
    assert!(get("Accept-Language: de\r\n").contains("Gleich wieder da"));
    assert!(talk(running.addr, head("HEAD /", "").as_bytes()).ends_with("\r\n\r\n"));
    // the owner, with an open link; a link that is over or made up is no way round
    let picture = |previews| Picture { complete: true, host: "example.test".to_string(), previews, ..Picture::default() };
    shared.set_picture(picture(vec![grant, over]));
    assert!(get("Cookie: azp-preview=abc123\r\n").ends_with("<h1>live</h1>"));
    assert!(talk(running.addr, head("GET /?azp-preview=abc123", "").as_bytes()).starts_with("HTTP/1.1 302 "));
    // a preview of a deploy key is one of a CI job, not of the owner
    let of_key = crate::rollout::Preview { token: crate::plan::token_hash("example.test", "key789"), until: 784_111_777 + 600, site: shared.get().unwrap(), of_key: true };
    let mut previews = shared.picture().previews.clone();
    previews.push(of_key);
    shared.set_picture(picture(previews));
    for cookie in ["azp-preview=key789", "azp-preview=old456", "azp-preview=wrong", "azp-preview=", "azp-bucket=0.x"] {
        assert!(!get(&format!("Cookie: {cookie}\r\n")).contains("<h1>live</h1>"), "{cookie}");
    }
    // the site beside it goes on
    assert!(talk(running.addr, b"GET / HTTP/1.1\r\nHost: other.test\r\nConnection: close\r\n\r\n").ends_with("<h1>other</h1>"));
    // a deploy with a key gets through: its answer is the one of the door
    assert!(!talk(running.addr, head("POST /.well-known/azproxy-deploy", "").as_bytes()).contains("Back soon"));
    // what the door does not take ends there, and does not fall through to the site
    for hosts in ["Host: example.test\r\nHost: example.test\r\n", "Host: example.test\r\nHost: other.test\r\n", "Host: example.test:x\r\n"] {
        for method in ["GET", "POST", "PUT"] {
            let answer = talk(running.addr, format!("{method} /.well-known/azproxy-deploy HTTP/1.1\r\n{hosts}Connection: close\r\nContent-Length: 0\r\n\r\n").as_bytes());
            assert!(!answer.starts_with("HTTP/1.1 2") && !answer.contains("<h1>live") && !answer.contains("<h1>other"), "{method} {hosts}: {answer}");
        }
    }
    assert!(shared.set_paused(false));
    sites.set_has_paused(false);
    assert!(get("").ends_with("<h1>live</h1>"));
    running.finish();
}

#[test]
fn a_staged_site_with_nothing_released_says_so_and_a_site_in_the_mode_auto_says_what_it_always_did() {
    let staged = Arc::new(Shared::new(None));
    staged.set_picture(Picture { complete: true, staged: true, ..Picture::default() });
    let running = Running::start(staged, Limits::default());
    let answer = talk(running.addr, b"GET / HTTP/1.1\r\nConnection: close\r\n\r\n");
    assert!(answer.starts_with("HTTP/1.1 503 ") && answer.contains("Retry-After: 30\r\n") && answer.contains("has no released version yet") && answer.contains("(mode staged)"), "{answer}");
    let head = talk(running.addr, b"HEAD / HTTP/1.1\r\nConnection: close\r\n\r\n");
    assert!(head.starts_with("HTTP/1.1 503 ") && head.ends_with("\r\n\r\n"), "{head}");
    running.finish();
    let auto = Running::start(Arc::new(Shared::new(None)), Limits::default());
    let answer = talk(auto.addr, b"GET / HTTP/1.1\r\nConnection: close\r\n\r\n");
    assert!(answer.starts_with("HTTP/1.1 503 ") && !answer.contains("released"), "{answer}");
    auto.finish();
}

fn ip(text: &str) -> IpAddr {
    text.parse().unwrap()
}

#[test]
fn an_address_has_at_most_so_many_connections_and_a_closed_one_gives_its_place_back() {
    let counts = Arc::new(AddressCounts::default());
    let first = AddressCounts::enter(&counts, ip("203.0.113.7"), 2).unwrap();
    let second = AddressCounts::enter(&counts, ip("203.0.113.7"), 2).unwrap();
    assert!(AddressCounts::enter(&counts, ip("203.0.113.7"), 2).is_none(), "the third of one address");
    assert!(AddressCounts::enter(&counts, ip("127.0.0.2"), 2).is_some(), "another address is answered");
    assert_eq!(counts.held(ip("203.0.113.7")), 2);
    drop(first);
    assert_eq!(counts.held(ip("203.0.113.7")), 1);
    let third = AddressCounts::enter(&counts, ip("203.0.113.7"), 2).unwrap();
    drop((second, third));
    assert_eq!(counts.held(ip("203.0.113.7")), 0);
    assert!(counts.all().iter().all(|(address, _)| *address != ip("203.0.113.7")), "an address with none open is not kept");
}

#[test]
fn the_addresses_of_one_ipv6_block_share_their_connections_and_cannot_take_more_by_changing_the_end() {
    let counts = Arc::new(AddressCounts::default());
    let held: Vec<AddressSlot> = (0..3).map(|n| AddressCounts::enter(&counts, ip(&format!("2001:db8:1:2::{n:x}")), 3).unwrap()).collect();
    assert!(AddressCounts::enter(&counts, ip("2001:db8:1:2:ffff::1"), 3).is_none());
    assert!(AddressCounts::enter(&counts, ip("2001:db8:1:3::1"), 3).is_some(), "the next /64 block is another subscriber");
    assert_eq!(counts.held(ip("2001:db8:1:2::99")), 3);
    drop(held);
}

#[test]
fn the_time_of_a_response_is_the_write_time_and_a_second_for_each_64_kib() {
    assert_eq!(response_seconds(30, 0), 30);
    assert_eq!(response_seconds(30, 65_535), 30);
    assert_eq!(response_seconds(30, 65_536), 31);
    assert_eq!(response_seconds(30, 10 * 1024 * 1024), 30 + 160);
    assert_eq!(response_seconds(u64::MAX, u64::MAX), u64::MAX);
}

#[test]
fn a_reader_that_takes_a_little_at_a_time_is_cut_off_at_the_deadline_of_the_whole_response() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let (done, finished) = std::sync::mpsc::channel::<()>();
    let reader = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
        let (mut buffer, mut total) = ([0u8; 1024], 0usize);
        while finished.try_recv().is_err() {
            thread::sleep(Duration::from_millis(20));
            if let Ok(count) = stream.read(&mut buffer) {
                total += count;
            }
        }
        total
    });
    let mut wire = Wire::Plain(TcpStream::connect(addr).unwrap());
    let started = Instant::now();
    // Each write may take five seconds, so a reader that never lets a write time out is not cut off by that; the deadline of the response is 700 ms.
    let mut paced = Paced { wire: &mut wire, deadline: started + Duration::from_millis(700), each: Duration::from_secs(5), set: None };
    let result = paced.write_all(&vec![0u8; 64 * 1024 * 1024]);
    let took = started.elapsed();
    assert!(result.is_err(), "the body is far more than the sockets hold, and the reader takes about 50 KB a second");
    assert!(took >= Duration::from_millis(600) && took < Duration::from_secs(4), "{took:?}");
    done.send(()).unwrap();
    let read = reader.join().unwrap();
    assert!(read < 64 * 1024 * 1024, "{read} bytes were read");
}

#[test]
fn a_write_that_starts_after_the_deadline_fails_at_once() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut wire = Wire::Plain(TcpStream::connect(listener.local_addr().unwrap()).unwrap());
    let deadline = Instant::now().checked_sub(Duration::from_millis(1)).unwrap_or_else(Instant::now);
    thread::sleep(Duration::from_millis(5));
    let mut paced = Paced { wire: &mut wire, deadline, each: Duration::from_secs(30), set: None };
    assert_eq!(paced.write(b"x").unwrap_err().kind(), io::ErrorKind::TimedOut);
}

#[test]
fn one_address_with_more_connections_than_its_share_is_refused_and_is_served_again_when_one_closes() {
    let limits = Limits { per_address: 2, ..Limits::default() };
    let dir = TempDir::new("azproxy-server");
    let shared = Arc::new(Shared::new(Some(decoded(&dir, "v1", 1, &small_site()))));
    let running = Running::start(shared, limits);
    let first = TcpStream::connect(running.addr).unwrap();
    let second = TcpStream::connect(running.addr).unwrap();
    // Several acceptors take the connections, so the third is sent only when both are counted.
    let both = || (running.watch.open(), running.watch.addresses()) == (2, vec![("127.0.0.1".to_string(), 2)]);
    for _ in 0..50 {
        if both() {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    assert!(both(), "{:?}", running.watch.addresses());
    let refused = talk(running.addr, b"GET / HTTP/1.1\r\nConnection: close\r\n\r\n");
    assert!(refused.starts_with("HTTP/1.1 503 ") && refused.contains("too many connections from your address") && refused.contains("at most 2 for one address (its setting per-address)"), "{refused}");
    // The refused connection leaves the count a moment after its answer was sent.
    for _ in 0..50 {
        if running.watch.open() == 2 {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    assert_eq!((running.watch.open(), running.watch.addresses()), (2, vec![("127.0.0.1".to_string(), 2)]));
    drop(first);
    let mut served = String::new();
    for _ in 0..50 {
        served = talk(running.addr, b"GET / HTTP/1.1\r\nConnection: close\r\n\r\n");
        if served.starts_with("HTTP/1.1 200 ") {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    assert!(served.starts_with("HTTP/1.1 200 "), "{served}");
    drop(second);
    running.finish();
}

/// A PROXY protocol v2 header for a TCP connection over IPv4 from `source`.
fn header_v4(source: [u8; 4]) -> Vec<u8> {
    let mut bytes = crate::proxy_protocol::SIGNATURE.to_vec();
    bytes.extend_from_slice(&[0x21, 0x11, 0x00, 0x0c]);
    bytes.extend_from_slice(&source);
    bytes.extend_from_slice(&[192, 0, 2, 1, 0x30, 0x39, 0x00, 0x50]);
    bytes
}

fn with_header(source: [u8; 4], request: &[u8]) -> Vec<u8> {
    let mut bytes = header_v4(source);
    bytes.extend_from_slice(request);
    bytes
}

#[test]
fn behind_a_balancer_the_cap_per_address_counts_the_visitor_and_not_the_balancer() {
    let limits = Limits { per_address: 1, ..Limits::default() };
    let dir = TempDir::new("azproxy-server");
    let shared = Arc::new(Shared::new(Some(decoded(&dir, "v1", 1, &small_site()))));
    let running = Running::start_behind(one_site(shared), limits, "127.0.0.1");
    // A visitor holds a connection that has sent its header and part of its request.
    let mut held = TcpStream::connect(running.addr).unwrap();
    held.write_all(&with_header([203, 0, 113, 7], b"GET / HT")).unwrap();
    for _ in 0..50 {
        if running.watch.addresses() == vec![("203.0.113.7".to_string(), 1)] {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(running.watch.addresses(), vec![("203.0.113.7".to_string(), 1)], "the address of the header is counted, and 127.0.0.1 is not");
    let refused = talk(running.addr, &with_header([203, 0, 113, 7], b"GET / HTTP/1.1\r\nConnection: close\r\n\r\n"));
    assert!(refused.starts_with("HTTP/1.1 503 ") && refused.contains("too many connections from your address") && refused.contains("its setting per-address"), "{refused}");
    let served = talk(running.addr, &with_header([203, 0, 113, 8], b"GET / HTTP/1.1\r\nConnection: close\r\n\r\n"));
    assert!(served.starts_with("HTTP/1.1 200 ") && served.ends_with("<h1>front</h1>"), "another visitor behind the same balancer is served: {served}");
    drop(held);
    for _ in 0..50 {
        if running.watch.addresses().is_empty() {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    assert!(running.watch.addresses().is_empty(), "{:?}", running.watch.addresses());
    let again = talk(running.addr, &with_header([203, 0, 113, 7], b"GET / HTTP/1.1\r\nConnection: close\r\n\r\n"));
    assert!(again.starts_with("HTTP/1.1 200 "), "the visitor is served again when its connection is closed: {again}");
    running.finish();
}

#[test]
fn behind_a_balancer_the_rollout_bucket_is_made_of_the_address_of_the_visitor() {
    let dir = TempDir::new("azproxy-server");
    let (running, _tag) = rollout_running(&dir, 50);
    // `rollout_running` starts a listener that takes no header: a second one for the same pages takes it from 127.0.0.1.
    running.finish();
    let old = Arc::new(decoded(&dir, "old2", 1, &[("index.html", b"<h1>old</h1>")]));
    let new = Arc::new(decoded(&dir, "new2", 2, &[("index.html", b"<h1>new</h1>")]));
    let shared = Arc::new(Shared::new(None));
    shared.set_arc(Arc::clone(&old));
    shared.set_picture(Picture { complete: true, host: "example.test".to_string(), split: Some(crate::rollout::Split { new, old, percent: 50 }), ..Picture::default() });
    let behind = Running::start_behind(one_site(Arc::clone(&shared)), Limits::default(), "127.0.0.1");
    let mut versions = Vec::new();
    for last in 1..=40u8 {
        let answer = talk(behind.addr, &with_header([203, 0, 113, last], b"GET / HTTP/1.1\r\nConnection: close\r\nUser-Agent: one browser\r\n\r\n"));
        versions.push(answer.ends_with("<h1>new</h1>"));
    }
    assert!(versions.iter().any(|new| *new) && versions.iter().any(|new| !*new), "visitors behind one balancer, with one User-Agent, see both versions of a 50 percent rollout: {versions:?}");
    let first = talk(behind.addr, &with_header([203, 0, 113, 5], b"GET / HTTP/1.1\r\nConnection: close\r\nUser-Agent: one browser\r\n\r\n"));
    let second = talk(behind.addr, &with_header([203, 0, 113, 5], b"GET / HTTP/1.1\r\nConnection: close\r\nUser-Agent: one browser\r\n\r\n"));
    assert_eq!(first.rsplit("\r\n\r\n").next(), second.rsplit("\r\n\r\n").next(), "one visitor gets one version");
    behind.finish();
    // The same visitors through a listener with no balancer are all the address of the connection: one bucket for all of them.
    let plain = Running::start_behind(one_site(shared), Limits::default(), "");
    let mut same = std::collections::HashSet::new();
    for _ in 0..10 {
        same.insert(talk(plain.addr, b"GET / HTTP/1.1\r\nConnection: close\r\nUser-Agent: one browser\r\n\r\n").ends_with("<h1>new</h1>"));
    }
    assert_eq!(same.len(), 1, "{same:?}");
    plain.finish();
}

#[test]
fn an_address_that_is_not_listed_cannot_write_its_address_into_a_header() {
    let dir = TempDir::new("azproxy-server");
    let shared = Arc::new(Shared::new(Some(decoded(&dir, "v1", 1, &small_site()))));
    let running = Running::start_behind(one_site(shared), Limits::default(), "10.9.9.9");
    let answer = talk(running.addr, &with_header([203, 0, 113, 7], b"GET / HTTP/1.1\r\nConnection: close\r\n\r\n"));
    assert!(answer.starts_with("HTTP/1.1 400 ") && answer.contains("not in proxy-from"), "{answer}");
    assert!(!answer.contains("<h1>"), "{answer}");
    let plain = talk(running.addr, b"GET / HTTP/1.1\r\nConnection: close\r\n\r\n");
    assert!(plain.starts_with("HTTP/1.1 200 "), "a visitor that is no balancer is served as before: {plain}");
    running.finish();
}

#[test]
fn a_listed_address_that_sends_no_header_or_a_bad_one_is_told_what_to_change() {
    let dir = TempDir::new("azproxy-server");
    let shared = Arc::new(Shared::new(Some(decoded(&dir, "v1", 1, &small_site()))));
    let limits = Limits { read_seconds: 1, ..Limits::default() };
    let running = Running::start_behind(one_site(shared), limits, "127.0.0.0/8");
    let none = talk(running.addr, b"GET / HTTP/1.1\r\nConnection: close\r\nHost: example.test\r\n\r\n");
    assert!(none.starts_with("HTTP/1.1 400 ") && none.contains("listed in proxy-from") && none.contains("PROXY protocol v2 header"), "{none}");
    let mut version_one = header_v4([1, 2, 3, 4]);
    version_one[12] = 0x11;
    let other = talk(running.addr, &version_one);
    assert!(other.starts_with("HTTP/1.1 400 ") && other.contains("version 2"), "{other}");
    let mut too_long = crate::proxy_protocol::SIGNATURE.to_vec();
    too_long.extend_from_slice(&[0x21, 0x11, 0xff, 0xff]);
    let long = talk(running.addr, &too_long);
    assert!(long.starts_with("HTTP/1.1 400 ") && long.contains("bad length"), "{long}");
    let started = std::time::Instant::now();
    let silent = talk(running.addr, b"");
    assert!(silent.starts_with("HTTP/1.1 400 ") && silent.contains("did not arrive in time"), "{silent}");
    assert!(started.elapsed() < Duration::from_secs(8), "{:?}", started.elapsed());
    running.finish();
}

#[test]
fn a_check_of_the_balancer_keeps_the_address_of_the_connection() {
    let dir = TempDir::new("azproxy-server");
    let shared = Arc::new(Shared::new(Some(decoded(&dir, "v1", 1, &small_site()))));
    let running = Running::start_behind(one_site(shared), Limits::default(), "127.0.0.1");
    let mut local = crate::proxy_protocol::SIGNATURE.to_vec();
    local.extend_from_slice(&[0x20, 0x00, 0x00, 0x00]);
    local.extend_from_slice(b"GET / HTTP/1.1\r\nConnection: close\r\n\r\n");
    let served = talk(running.addr, &local);
    assert!(served.starts_with("HTTP/1.1 200 "), "{served}");
    running.finish();
}

const OLD_ASSET: &str = "/app.3f9c1e2a.js";
const NEW_ASSET: &str = "/app.7d41b9c0.js";

fn get(running: &Running, path: &str) -> String {
    talk(running.addr, format!("GET {path} HTTP/1.1\r\nConnection: close\r\nHost: example.test\r\n\r\n").as_bytes())
}

#[test]
fn a_hashed_file_that_the_live_version_has_not_is_answered_from_the_version_before() {
    let dir = TempDir::new("azproxy-server");
    let first = decoded(&dir, "v1", 1, &[("index.html", b"<h1>one</h1>"), ("app.3f9c1e2a.js", b"old code"), ("legacy.txt", b"only in one")]);
    let shared = Arc::new(Shared::new(Some(first)));
    shared.set(decoded(&dir, "v2", 2, &[("index.html", b"<h1>two</h1>"), ("app.7d41b9c0.js", b"new code")]));
    let running = Running::start(Arc::clone(&shared), Limits::default());
    let old = get(&running, OLD_ASSET);
    assert!(old.starts_with("HTTP/1.1 200 ") && old.ends_with("old code") && old.contains("immutable"), "a page of the version before names this file: {old}");
    let new = get(&running, NEW_ASSET);
    assert!(new.starts_with("HTTP/1.1 200 ") && new.ends_with("new code"), "{new}");
    assert!(get(&running, "/index.html").ends_with("<h1>two</h1>"), "a name that is not hashed is the live version's, always");
    let plain = get(&running, "/legacy.txt");
    assert!(plain.starts_with("HTTP/1.1 404 "), "a file without a hash in its name is not looked for in the version before: {plain}");
    let nowhere = get(&running, "/app.0a1b2c3d4e.js");
    assert!(nowhere.starts_with("HTTP/1.1 404 "), "{nowhere}");
    let head = talk(running.addr, format!("HEAD {OLD_ASSET} HTTP/1.1\r\nConnection: close\r\n\r\n").as_bytes());
    assert!(head.starts_with("HTTP/1.1 200 ") && head.contains("Content-Length: 8"), "{head}");
    let tag = old.lines().find_map(|line| line.strip_prefix("ETag: ")).expect("an ETag").to_string();
    let again = talk(running.addr, format!("GET {OLD_ASSET} HTTP/1.1\r\nConnection: close\r\nIf-None-Match: {tag}\r\n\r\n").as_bytes());
    assert!(again.starts_with("HTTP/1.1 304 "), "{again}");
    // One version more: the first one is two versions back and is not looked in.
    shared.set(decoded(&dir, "v3", 3, &[("index.html", b"<h1>three</h1>")]));
    assert!(get(&running, OLD_ASSET).starts_with("HTTP/1.1 404 "));
    assert!(get(&running, NEW_ASSET).ends_with("new code"), "the version before is now the second");
    running.finish();
}

/// An app whose page takes every address (the template `spa`): the page of the live version is no answer for a script of the version before, and
/// for no other file that is missing.
#[test]
fn the_page_of_an_app_does_not_stand_in_for_a_script_of_the_version_before() {
    use crate::kept::bed::{text, version};
    let dir = TempDir::new("azproxy-server");
    let rules = text("static", "[[rewrite]]\nfrom = \"/*\"\nto = \"/index.html\"\nonly_if_missing = true\n[optimize]\nhashed_names = [\"/assets/*\"]\n");
    let shared = Arc::new(Shared::new(None));
    shared.set_arc(version(&dir, 1, &rules, &[("index.html", b"<h1>one</h1>"), ("assets/index-DiwrgTda.js", b"old code"), ("assets/photo.jpg", b"old photo"), ("docs/index.html", b"old docs")]));
    shared.set_arc(version(&dir, 2, &rules, &[("index.html", b"<h1>two</h1>"), ("assets/index-CUvQtVyF.js", b"new code")]));
    let running = Running::start(Arc::clone(&shared), Limits::default());
    let old = get(&running, "/assets/index-DiwrgTda.js");
    assert!(old.starts_with("HTTP/1.1 200 ") && old.ends_with("old code") && old.contains("immutable"), "{old}");
    let part = talk(running.addr, b"GET /assets/index-DiwrgTda.js HTTP/1.1\r\nConnection: close\r\nHost: example.test\r\nRange: bytes=0-2\r\n\r\n");
    assert!(part.starts_with("HTTP/1.1 206 ") && part.ends_with("old"), "{part}");
    for path in ["/assets/index-never0there.js", "/assets/photo.jpg"] {
        let missing = get(&running, path);
        assert!(missing.starts_with("HTTP/1.1 404 ") && !missing.contains("<h1>two</h1>") && !missing.contains("old photo"), "{path}: {missing}");
    }
    for path in ["/docs/", "/user/7"] {
        let page = get(&running, path);
        assert!(page.ends_with("<h1>two</h1>") && !page.contains("immutable"), "{path}: {page}");
    }
    running.finish();
}

#[test]
fn the_version_before_is_kept_when_another_one_takes_over_and_dropped_when_a_rollout_begins() {
    let dir = TempDir::new("azproxy-server");
    let (one, two) = (Arc::new(decoded(&dir, "v1", 1, &small_site())), Arc::new(decoded(&dir, "v2", 2, &[("index.html", b"<h1>two</h1>")])));
    let shared = Shared::new(None);
    assert!(shared.older(None).is_empty());
    shared.set_arc(Arc::clone(&one));
    assert!(shared.older(Some(&one)).is_empty(), "the first version has none before it");
    shared.set_arc(Arc::clone(&one));
    assert!(shared.older(Some(&one)).is_empty(), "the same version again is not a version before");
    shared.set_arc(Arc::clone(&two));
    let before = shared.older(Some(&two));
    assert_eq!(before.len(), 1);
    assert_eq!(before[0].root, one.root);
    assert!(shared.older(Some(&one)).iter().all(|site| site.root != one.root), "the live version is never its own older one");
    shared.set_picture(Picture { complete: true, host: "example.test".to_string(), split: Some(crate::rollout::Split { new: Arc::clone(&one), old: Arc::clone(&two), percent: 10 }), ..Picture::default() });
    let rolling = shared.older(Some(&two));
    assert_eq!(rolling.len(), 1, "the other version of the rollout: {}", rolling.len());
    assert_eq!(rolling[0].root, one.root);
    shared.set_picture(Picture::default());
    assert!(shared.older(Some(&two)).is_empty(), "a rollout drops the version before, so that three versions are never held: it is not back when the rollout ends");
}

#[test]
fn the_write_timeout_of_a_socket_is_set_once_and_again_only_when_the_time_that_is_left_has_fallen_by_a_second() {
    let each = Duration::from_secs(30);
    assert_eq!(timeout_to_set(Duration::from_secs(100), each, None), Some(each), "the first piece sets it");
    assert_eq!(timeout_to_set(Duration::from_secs(100), each, Some(each)), None, "a long time is left: the timeout stays");
    assert_eq!(timeout_to_set(Duration::from_secs(30), each, Some(each)), None);
    assert_eq!(timeout_to_set(Duration::from_millis(29_500), each, Some(each)), None, "half a second is inside the allowance");
    assert_eq!(timeout_to_set(Duration::from_secs(29), each, Some(each)), Some(Duration::from_secs(29)), "a second less is set");
    assert_eq!(timeout_to_set(Duration::from_millis(10), each, Some(Duration::from_secs(2))), Some(Duration::from_millis(10)), "near the end it follows the deadline");
    assert_eq!(timeout_to_set(Duration::from_millis(1500), each, Some(Duration::from_secs(2))), None);
    // A response of many pieces asks the system a handful of times, not once for each piece.
    let (mut set, mut calls) = (None, 0u32);
    for left_ms in (0..=120_000u64).rev().step_by(5) {
        if let Some(time) = timeout_to_set(Duration::from_millis(left_ms), each, set) {
            set = Some(time);
            calls += 1;
        }
    }
    assert!(calls <= 35, "{calls} calls for 24,000 pieces");
}

/// Reads one response (a head with a Content-Length and its body) from a connection that stays open.
fn one_response(stream: &mut TcpStream) -> String {
    let mut bytes = Vec::new();
    let mut byte = [0u8; 1];
    while !bytes.ends_with(b"\r\n\r\n") {
        assert_eq!(stream.read(&mut byte).unwrap(), 1, "the connection closed in a head: {}", String::from_utf8_lossy(&bytes));
        bytes.push(byte[0]);
    }
    let head = String::from_utf8(bytes).unwrap();
    let length: usize = head.lines().find_map(|line| line.strip_prefix("Content-Length: ")).unwrap().parse().unwrap();
    let mut body = vec![0u8; length];
    stream.read_exact(&mut body).unwrap();
    head + &String::from_utf8_lossy(&body)
}

#[test]
fn a_connection_carries_one_request_after_the_other_until_the_client_says_close() {
    let dir = TempDir::new("azproxy-server");
    let running = Running::start(Arc::new(Shared::new(Some(decoded(&dir, "v1", 1, &small_site())))), Limits::default());
    let mut stream = TcpStream::connect(running.addr).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    stream.write_all(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
    let first = one_response(&mut stream);
    assert!(first.starts_with("HTTP/1.1 200 ") && first.contains("Connection: keep-alive\r\n") && first.ends_with("<h1>front</h1>"), "{first}");
    // Two at once (one after the other in one write): both are answered, in order.
    stream.write_all(b"GET /nope HTTP/1.1\r\nHost: x\r\n\r\nHEAD /style.css HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
    assert!(one_response(&mut stream).starts_with("HTTP/1.1 404 "));
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut byte).unwrap();
        head.push(byte[0]);
    }
    assert!(String::from_utf8_lossy(&head).starts_with("HTTP/1.1 200 "));
    stream.write_all(b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").unwrap();
    let mut last = String::new();
    stream.read_to_string(&mut last).unwrap();
    assert!(last.starts_with("HTTP/1.1 200 ") && last.contains("Connection: close\r\n") && last.ends_with("<h1>front</h1>"), "{last}");
    running.finish();
}

#[test]
fn a_request_that_announces_a_body_closes_the_connection_so_the_body_is_never_a_request() {
    let dir = TempDir::new("azproxy-server");
    let running = Running::start(Arc::new(Shared::new(Some(decoded(&dir, "v1", 1, &small_site())))), Limits::default());
    for announced in ["Content-Length: 37", "Transfer-Encoding: chunked"] {
        let raw = format!("GET / HTTP/1.1\r\nHost: x\r\n{announced}\r\n\r\nGET /style.css HTTP/1.1\r\nHost: x\r\n\r\n");
        let out = talk(running.addr, raw.as_bytes());
        assert_eq!(out.matches("HTTP/1.1 ").count(), 1, "{out}");
        assert!(out.contains("Connection: close\r\n") && out.ends_with("<h1>front</h1>"), "{out}");
    }
    running.finish();
}

#[test]
fn a_kept_connection_that_sends_nothing_more_is_closed_after_the_keep_alive_time() {
    let dir = TempDir::new("azproxy-server");
    let limits = Limits { keep_alive_seconds: 1, ..Limits::default() };
    let running = Running::start(Arc::new(Shared::new(Some(decoded(&dir, "v1", 1, &small_site())))), limits);
    let mut stream = TcpStream::connect(running.addr).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    stream.write_all(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
    assert!(one_response(&mut stream).contains("Connection: keep-alive\r\n"));
    let started = std::time::Instant::now();
    let mut rest = Vec::new();
    let _ = stream.read_to_end(&mut rest);
    assert!(rest.is_empty() && started.elapsed() < Duration::from_secs(5), "{} bytes after {:?}", rest.len(), started.elapsed());
    running.finish();
}
