//! The web server on a real loopback port with a real TLS client: HTTPS with checked certificate
//! files, their renewal while it runs, clear HTTP on the HTTPS port, keep-alive and the limits.
//! Also runs `src/web/http1_test.rs`: the library's own test target does not compile with `web` yet.
//!
//! `cargo test -p azul-dll --features web --test web_server`

use std::{
    collections::HashMap,
    io::{BufRead, BufReader, ErrorKind, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use azlin_tls_server::pki::{self, Pki};
use azul::web::{
    config::{parse_web_config, WebConfig, WebConfigError},
    html_render::render_initial_page,
    http1::*,
    server::{room_for, serve, Limits, RenderedRoute, WebServerState, SPARE_FILES},
    tls::{unix_now, Refresh, WebTls},
};
use azul_core::{
    callbacks::{CoreCallback, LayoutCallback, LayoutCallbackInfo, Update},
    dom::{AttributeNameValue, AttributeType, Dom, NodeType},
    refany::{OptionRefAny, RefAny},
    resources::{AppConfig, ImageRef, NamedFont, RawImage, RawImageData, RawImageFormat},
};
use azul_layout::callbacks::CallbackInfo;
use rustls::{pki_types::ServerName, ClientConfig, ClientConnection, StreamOwned};

#[path = "../src/web/http1_test.rs"]
mod http1_cases;

static PAGE: &str = "<html><body>the page of the app</body></html>";
const DAY: u64 = 86_400;

extern "C" fn layout(_: RefAny, _: LayoutCallbackInfo) -> Dom {
    Dom::create_body()
}

/// A folder of this test, gone at the end.
struct Files(PathBuf);

impl Files {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("azul-web-server-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
    fn cert(&self) -> PathBuf {
        self.0.join("cert.pem")
    }
    fn key(&self) -> PathBuf {
        self.0.join("key.pem")
    }
    fn put(&self, pki: &Pki) {
        std::fs::write(self.cert(), &pki.chain_pem).unwrap();
        std::fs::write(self.key(), &pki.key_pem).unwrap();
    }
    fn open(&self) -> Result<WebTls, String> {
        WebTls::open(&self.cert(), &self.key(), unix_now())
    }
    fn config(&self, more: &str) -> WebConfig {
        parse_web_config(&format!(
            "web://127.0.0.1:0?tls_cert={}&tls_key={}{more}",
            self.cert().display(),
            self.key().display()
        ))
        .unwrap()
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn state(web_config: WebConfig, tls: Option<Arc<WebTls>>, limits: Limits) -> WebServerState {
    let layout_callback = LayoutCallback::create(layout as azul_core::callbacks::LayoutCallbackType);
    let route = RenderedRoute {
        pattern: "/".to_string(),
        html: PAGE.to_string(),
        layout_callback: layout_callback.clone(),
        callback_index: HashMap::new(),
    };
    WebServerState {
        app_data: Arc::new(Mutex::new(RefAny::new(0u32))),
        config: AppConfig::create(),
        web_config,
        tls,
        fc_cache: Arc::default(),
        font_registry: None,
        window_state: Default::default(),
        mini_wasm: vec![7; 5000],
        mini_wasm_br: None,
        cb_wasms: Vec::new(),
        layout_wasms: Vec::new(),
        boundary_wasms: Vec::new(),
        layout_callback,
        rendered_routes: HashMap::from([("/".to_string(), route)]),
        images: Vec::new(),
        fonts: Vec::new(),
        limits,
    }
}

fn start(web_config: WebConfig, tls: Option<Arc<WebTls>>, limits: Limits) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || serve(&listener, state(web_config, tls, limits)).unwrap());
    address
}

fn start_clear(more: &str) -> SocketAddr {
    start_clear_with(more, Limits::default())
}

fn start_clear_with(more: &str, limits: Limits) -> SocketAddr {
    start(parse_web_config(&format!("web://127.0.0.1:0{more}")).unwrap(), None, limits)
}

fn start_tls(files: &Files, more: &str) -> (SocketAddr, Arc<WebTls>) {
    start_tls_with(files, more, Limits::default())
}

fn start_tls_with(files: &Files, more: &str, limits: Limits) -> (SocketAddr, Arc<WebTls>) {
    let tls = Arc::new(files.open().unwrap());
    (start(files.config(more), Some(Arc::clone(&tls)), limits), tls)
}

fn connect(address: SocketAddr) -> TcpStream {
    let sock = TcpStream::connect(address).unwrap();
    sock.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    sock
}

type Secure = StreamOwned<ClientConnection, TcpStream>;

fn client(pki: &Pki) -> Arc<ClientConfig> {
    pki::client_config(pki, rustls_rustcrypto::provider_hybrid(), &[&rustls::version::TLS13])
}

/// A TLS connection of a client that trusts the authority of `pki` and nothing else.
fn secure(address: SocketAddr, pki: &Pki, name: &str) -> std::io::Result<Secure> {
    let mut sock = connect(address);
    let name = ServerName::try_from(name.to_string()).unwrap();
    let mut conn = ClientConnection::new(client(pki), name).unwrap();
    while conn.is_handshaking() {
        conn.complete_io(&mut sock)?;
    }
    Ok(StreamOwned::new(conn, sock))
}

/// One answer: its head and its body.
fn read_answer(stream: &mut impl Read, has_body: bool) -> (String, Vec<u8>) {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        assert_eq!(stream.read(&mut byte).unwrap(), 1, "the answer ended in its head: {head:?}");
        head.push(byte[0]);
    }
    let head = String::from_utf8(head).unwrap();
    let length = head
        .lines()
        .find_map(|line| line.strip_prefix("Content-Length: "))
        .map_or(0, |length| length.parse().unwrap());
    let mut body = vec![0u8; if has_body { length } else { 0 }];
    stream.read_exact(&mut body).unwrap();
    (head, body)
}

fn ask(stream: &mut (impl Read + Write), request: &str) -> (String, Vec<u8>) {
    stream.write_all(request.as_bytes()).unwrap();
    read_answer(stream, !request.starts_with("HEAD"))
}

/// Whether the server has closed the connection (after everything it sent was read). When the time
/// of the test runs out instead, the server holds the connection open.
fn is_closed(stream: &mut impl Read) -> bool {
    match stream.read(&mut [0u8; 1]) {
        Ok(count) => count == 0,
        Err(e) => !matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock),
    }
}

fn get(host: &str) -> String {
    format!("GET / HTTP/1.1\r\nHost: {host}\r\n\r\n")
}

fn long(hosts: &[&str], seed: u8) -> Pki {
    pki::make(hosts, pki::LONG, seed)
}

#[test]
fn a_configured_certificate_serves_https_and_keeps_the_connection() {
    let files = Files::new("https");
    let pki = long(&["example.test"], 1);
    files.put(&pki);
    let (address, _tls) = start_tls(&files, "");
    let mut stream = secure(address, &pki, "example.test").unwrap();
    for _ in 0..3 {
        let (head, body) = ask(&mut stream, &get("example.test"));
        assert!(head.starts_with("HTTP/1.1 200 OK\r\n"), "{head}");
        assert!(head.contains("Strict-Transport-Security: max-age=15552000\r\n"), "{head}");
        assert_eq!(body, PAGE.as_bytes());
    }
    let group = stream.conn.negotiated_key_exchange_group().unwrap().name();
    assert_eq!(u16::from(group), 0x11ED, "P-384 with ML-KEM-1024");
    // A client without a post-quantum group is served too.
    let mut sock = connect(address);
    let config = pki::client_config(&pki, rustls_rustcrypto::provider(), &[&rustls::version::TLS13]);
    let mut conn = ClientConnection::new(config, ServerName::try_from("example.test").unwrap()).unwrap();
    while conn.is_handshaking() {
        conn.complete_io(&mut sock).unwrap();
    }
}

#[test]
fn a_client_that_does_not_trust_the_certificate_gets_nothing() {
    let files = Files::new("trust");
    let pki = long(&["example.test"], 1);
    files.put(&pki);
    let (address, _tls) = start_tls(&files, "");
    assert!(secure(address, &long(&["example.test"], 40), "example.test").is_err(), "another authority");
    assert!(secure(address, &pki, "other.test").is_err(), "another name");
}

#[test]
fn hsts_goes_only_where_it_blocks_no_other_program_of_the_host() {
    let files = Files::new("address");
    let pki = long(&["127.0.0.1", "localhost", "example.test"], 1);
    files.put(&pki);
    let (address, _tls) = start_tls(&files, "");
    // The header counts for every port of a host: an app on a port of its own does not send it.
    for (name, host, sent) in [
        ("127.0.0.1", "127.0.0.1", false),
        ("localhost", "localhost", false),
        ("example.test", "example.test:8443", false),
        ("example.test", "example.test:443", true),
        ("example.test", "example.test", true),
    ] {
        let mut stream = secure(address, &pki, name).unwrap();
        let (head, body) = ask(&mut stream, &get(host));
        assert_eq!(body, PAGE.as_bytes());
        assert_eq!(head.contains("Strict-Transport-Security"), sent, "{host}: {head}");
    }
}

#[test]
fn clear_http_on_the_https_port_never_gets_the_app() {
    let files = Files::new("clear");
    files.put(&long(&["example.test"], 1));
    let (address, _tls) = start_tls(&files, "");
    let (head, body) = ask(&mut connect(address), "GET /a?b=c HTTP/1.1\r\nHost: Example.test:8443\r\n\r\n");
    assert!(head.starts_with("HTTP/1.1 308 "), "{head}");
    assert!(head.contains("Location: https://example.test:8443/a?b=c\r\n"), "{head}");
    assert!(head.contains("Connection: close"), "{head}");
    assert_ne!(body, PAGE.as_bytes());
    for request in [
        get("other.test"),
        "GET / HTTP/1.1\r\n\r\n".to_string(),
        "POST /az/exec/1 HTTP/1.1\r\nHost: example.test\r\nContent-Length: 0\r\n\r\n".to_string(),
        "nonsense\r\n\r\n".to_string(),
    ] {
        let mut stream = connect(address);
        let (head, body) = ask(&mut stream, &request);
        assert!(head.starts_with("HTTP/1.1 400 "), "{request}: {head}");
        assert!(!head.contains("Location"), "{head}");
        assert_eq!(body, b"This address speaks HTTPS only");
        assert!(is_closed(&mut stream));
    }
}

#[test]
fn a_certificate_that_cannot_be_used_stops_the_start() {
    let files = Files::new("refused");
    let good = long(&["example.test"], 1);
    let refused = |what: &str| {
        let config = files.config("");
        let problem = WebTls::of(&config, unix_now()).err().unwrap_or_else(|| panic!("{what}: taken"));
        assert!(problem.contains("tls_cert=") || problem.contains("tls_key="), "{what}: {problem}");
        problem
    };
    assert!(refused("no files").contains("cert.pem"));
    files.put(&good);
    WebTls::of(&files.config(""), unix_now()).unwrap().unwrap();
    // the key of another certificate
    std::fs::write(files.key(), &long(&["example.test"], 9).key_pem).unwrap();
    assert!(refused("a wrong key").contains("not the key of the certificate"));
    // a certificate that has run out, and one that has not begun
    let now = unix_now();
    files.put(&pki::make(&["example.test"], (now - 9 * DAY, now - DAY), 1));
    assert!(refused("an old certificate").contains("ran out"));
    files.put(&pki::make(&["example.test"], (now + 9 * DAY, now + 99 * DAY), 1));
    assert!(refused("a future certificate").contains("not valid before"));
    files.put(&pki::make(&[], pki::LONG, 1));
    assert!(refused("no name").contains("names no host"));
    std::fs::write(files.cert(), "hello").unwrap();
    refused("no certificate");
    files.put(&good);
    std::fs::write(files.key(), vec![b'x'; 1 << 20]).unwrap();
    assert!(refused("a big key file").contains("the most is"));
    std::fs::remove_file(files.key()).unwrap();
    std::fs::create_dir(files.key()).unwrap();
    refused("a folder");
}

#[test]
fn a_server_without_its_certificate_does_not_listen_in_the_clear() {
    let files = Files::new("none");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let problem = serve(&listener, state(files.config(""), None, Limits::default())).unwrap_err();
    assert!(problem.contains("does not start"), "{problem}");
}

#[test]
fn a_renewed_certificate_is_served_without_a_restart() {
    let files = Files::new("renew");
    let first = long(&["example.test"], 1);
    let second = long(&["example.test"], 50);
    files.put(&first);
    let (address, tls) = start_tls(&files, "");
    assert_eq!(tls.refresh(unix_now()), Refresh::Same);
    let mut open = secure(address, &first, "example.test").unwrap();
    ask(&mut open, &get("example.test"));
    // Half of the renewal: the new certificate with the old key.
    std::fs::write(files.cert(), &second.chain_pem).unwrap();
    let Refresh::Kept(problem) = tls.refresh(unix_now()) else { panic!("half a renewal was taken") };
    assert!(problem.contains("not the key"), "{problem}");
    secure(address, &first, "example.test").expect("the certificate from before is served");
    // The other half.
    std::fs::write(files.key(), &second.key_pem).unwrap();
    assert!(matches!(tls.refresh(unix_now()), Refresh::New(_)));
    secure(address, &second, "example.test").expect("the new certificate is served");
    assert!(secure(address, &first, "example.test").is_err(), "the old one is not");
    let (_, body) = ask(&mut open, &get("example.test"));
    assert_eq!(body, PAGE.as_bytes(), "the open connection goes on");
    // The files are gone: still HTTPS with what was loaded.
    std::fs::remove_file(files.cert()).unwrap();
    assert!(matches!(tls.refresh(unix_now()), Refresh::Kept(_)));
    secure(address, &second, "example.test").unwrap();
}

#[test]
fn a_running_server_takes_a_renewed_certificate_by_itself() {
    let files = Files::new("watch");
    files.put(&long(&["example.test"], 1));
    let second = long(&["example.test"], 50);
    let limits = Limits { refresh: Duration::from_millis(20), ..Limits::default() };
    let (address, _tls) = start_tls_with(&files, "", limits);
    files.put(&second);
    for _ in 0..500 {
        if secure(address, &second, "example.test").is_ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("the new certificate was not served");
}

#[test]
fn the_log_says_a_problem_once_and_the_end_once_a_day() {
    let files = Files::new("log");
    let now = unix_now();
    files.put(&pki::make(&["example.test"], (now - DAY, now + 20 * DAY), 1));
    let tls = files.open().unwrap();
    assert!(tls.look(now).is_empty());
    std::fs::remove_file(files.key()).unwrap();
    assert_eq!(tls.look(now).len(), 1);
    assert!(tls.look(now).is_empty(), "the same problem again");
    let near = now + 15 * DAY;
    let lines = tls.look(near);
    assert!(lines.len() == 1 && lines[0].contains("runs out"), "{lines:?}");
    assert!(tls.look(near).is_empty());
    let after = now + 21 * DAY;
    let lines = tls.look(after);
    assert!(lines.iter().any(|line| line.contains("ran out")), "{lines:?}");
}

#[test]
fn a_token_is_asked_for_over_https_before_the_body_is_read() {
    let files = Files::new("token");
    let pki = long(&["example.test"], 1);
    files.put(&pki);
    let (address, _tls) = start_tls(&files, "&auth_token=s3cr3t");
    let mut stream = secure(address, &pki, "example.test").unwrap();
    let (head, _) = ask(
        &mut stream,
        "POST /az/exec/1 HTTP/1.1\r\nHost: example.test\r\nContent-Length: 9000000\r\n\r\n",
    );
    assert!(head.starts_with("HTTP/1.1 401 ") && head.contains("Connection: close"), "{head}");
}

#[test]
fn a_clear_server_stays_one_and_keeps_connections() {
    let address = start_clear("");
    let mut stream = connect(address);
    // Two requests in one write are two answers, in order.
    let two = format!("{}{}", get("localhost"), "HEAD / HTTP/1.1\r\nHost: localhost\r\n\r\n");
    stream.write_all(two.as_bytes()).unwrap();
    let (head, body) = read_answer(&mut stream, true);
    assert_eq!(body, PAGE.as_bytes());
    assert!(!head.contains("Strict-Transport-Security"), "{head}");
    let (head, _) = read_answer(&mut stream, false);
    assert!(head.starts_with("HTTP/1.1 200") && head.contains(&format!("Content-Length: {}", PAGE.len())), "{head}");
    // A HEAD has no body, so the next answer begins right after the head.
    let (head, _) = ask(&mut stream, "GET /favicon.ico HTTP/1.1\r\nHost: localhost\r\n\r\n");
    assert!(head.starts_with("HTTP/1.1 204"), "{head}");
    let (head, body) = ask(&mut stream, "GET /az/mini.0.wasm HTTP/1.1\r\nHost: localhost\r\nAccept-Encoding: br\r\n\r\n");
    assert!(head.contains("Content-Encoding: br") && head.contains("Vary: Accept-Encoding"), "{head}");
    assert!(body.len() < 5000);
    let (head, _) = ask(&mut stream, "GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
    assert!(head.contains("Connection: close"), "{head}");
    assert!(is_closed(&mut stream));
}

#[test]
fn a_body_is_never_read_as_the_next_request() {
    let address = start_clear("?max_body=1000&auth_token=s3cr3t");
    let inner = get("localhost");
    let sent = |first: &str| {
        let mut stream = connect(address);
        stream.write_all(format!("{first}\r\nHost: localhost\r\nAuthorization: Bearer s3cr3t\r\n\r\n{inner}").as_bytes()).unwrap();
        let (head, _) = read_answer(&mut stream, true);
        (head, stream)
    };
    // The callback route reads its body, and the connection goes on after it.
    let (head, mut stream) =
        sent(&format!("POST /az/exec/1 HTTP/1.1\r\nContent-Length: {}", inner.len()));
    assert!(head.starts_with("HTTP/1.1 200") && head.contains("keep-alive"), "{head}");
    let (_, body) = ask(&mut stream, &get("localhost"));
    assert_eq!(body, PAGE.as_bytes());
    for (first, status) in [
        (format!("GET / HTTP/1.1\r\nContent-Length: {}", inner.len()), 404),
        ("POST /az/exec/1 HTTP/1.1\r\nContent-Length: 1001".to_string(), 413),
        ("POST /az/exec/x HTTP/1.1\r\nContent-Length: 5".to_string(), 400),
        ("POST /az/exec/1 HTTP/1.1\r\nTransfer-Encoding: chunked".to_string(), 501),
        ("POST /az/exec/1 HTTP/1.1\r\nContent-Length: 1\r\nContent-Length: 2".to_string(), 400),
    ] {
        let (head, mut stream) = sent(&first);
        assert!(head.starts_with(&format!("HTTP/1.1 {status} ")), "{first}: {head}");
        assert!(head.contains("Connection: close"), "{first}: {head}");
        assert!(is_closed(&mut stream), "{first}: a second answer");
    }
}

#[test]
fn a_head_over_the_cap_is_refused() {
    let address = start_clear("");
    let mut stream = connect(address);
    let big = format!("GET / HTTP/1.1\r\nHost: localhost\r\nX: {}\r\n\r\n", "x".repeat(MAX_HEAD_BYTES));
    let (head, _) = ask(&mut stream, &big);
    assert!(head.starts_with("HTTP/1.1 431 "), "{head}");
}

#[test]
fn one_connection_over_the_limit_is_told_so() {
    let address = start_clear("?max_connections=1");
    let mut first = connect(address);
    ask(&mut first, &get("localhost"));
    let (head, _) = ask(&mut connect(address), &get("localhost"));
    assert!(head.starts_with("HTTP/1.1 503 "), "{head}");
    drop(first);
    for _ in 0..200 {
        std::thread::sleep(Duration::from_millis(20));
        if ask(&mut connect(address), &get("localhost")).0.starts_with("HTTP/1.1 200") {
            return;
        }
    }
    panic!("the place of the closed connection was not given back");
}

/// Short times: what a client holds that does nothing.
fn short() -> Limits {
    let time = Duration::from_millis(300);
    Limits { head: time, idle: time, stall: time, ..Limits::default() }
}

/// The time until the server has closed a connection on which the client has sent `sent`.
fn held(address: SocketAddr, sent: &str) -> Duration {
    let mut stream = connect(address);
    let since = Instant::now();
    stream.write_all(sent.as_bytes()).unwrap();
    let mut answer = Vec::new();
    match stream.read_to_end(&mut answer) {
        Err(e) if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock) => panic!("held open"),
        _ => since.elapsed(),
    }
}

#[test]
fn a_client_that_does_nothing_loses_its_place() {
    let files = Files::new("silent");
    files.put(&long(&["example.test"], 1));
    let (over_tls, _tls) = start_tls_with(&files, "", short());
    let clear = start_clear_with("?auth_token=s3cr3t", short());
    let body = "POST /az/exec/1 HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer s3cr3t\r\nContent-Length: 16777216\r\n\r\n";
    for (address, sent, what) in [
        (over_tls, "", "nothing on the HTTPS port"),
        (over_tls, "\u{16}\u{3}\u{1}", "the beginning of a handshake"),
        (over_tls, "GET / HT", "half a clear request on the HTTPS port"),
        (clear, "", "nothing"),
        (clear, "GET / HT", "half a request"),
        (clear, get("localhost").as_str(), "nothing after an answer"),
        (clear, body, "a big body that does not come"),
    ] {
        let held = held(address, sent);
        assert!(held < Duration::from_secs(8), "{what}: {held:?}");
    }
    // Half a request is told why.
    let mut stream = connect(clear);
    let (head, _) = ask(&mut stream, "GET / HT");
    assert!(head.starts_with("HTTP/1.1 408 "), "{head}");
}

#[test]
fn a_body_that_comes_in_drops_gets_no_more_than_the_time_of_its_bytes() {
    let address = start_clear_with("?auth_token=s3cr3t", short());
    let mut stream = connect(address);
    let head = "POST /az/exec/1 HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer s3cr3t\r\nContent-Length: 16777216\r\n\r\n";
    stream.write_all(head.as_bytes()).unwrap();
    let since = Instant::now();
    // Each byte comes in time for `stall`, and all of them stand for no second of their own.
    while stream.write_all(b"x").is_ok() {
        std::thread::sleep(Duration::from_millis(100));
        assert!(since.elapsed() < Duration::from_secs(10), "held open");
    }
}

#[test]
fn an_old_connection_ends_with_its_next_answer() {
    let limits = Limits { age: Duration::ZERO, ..Limits::default() };
    let mut stream = connect(start_clear_with("", limits));
    let (head, body) = ask(&mut stream, &get("localhost"));
    assert!(head.contains("Connection: close") && body == PAGE.as_bytes(), "{head}");
    assert!(is_closed(&mut stream));
    let limits = Limits { requests: 2, ..Limits::default() };
    let mut stream = connect(start_clear_with("", limits));
    assert!(ask(&mut stream, &get("localhost")).0.contains("keep-alive"));
    assert!(ask(&mut stream, &get("localhost")).0.contains("Connection: close"));
    assert!(is_closed(&mut stream));
}

#[test]
fn a_client_that_waits_for_a_word_before_its_body_gets_it() {
    let mut stream = connect(start_clear("?max_body=1000&auth_token=s3cr3t"));
    let post = |length: usize| {
        format!("POST /az/exec/1 HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer s3cr3t\r\nExpect: 100-continue\r\nContent-Length: {length}\r\n\r\n")
    };
    let (head, _) = ask(&mut stream, &post(3));
    assert_eq!(head, "HTTP/1.1 100 Continue\r\n\r\n");
    let (head, _) = ask(&mut stream, "abc");
    assert!(head.starts_with("HTTP/1.1 200 "), "{head}");
    // A body that is not wanted is not asked for.
    let (head, _) = ask(&mut stream, &post(1001));
    assert!(head.starts_with("HTTP/1.1 413 "), "{head}");
}

#[test]
fn the_connections_leave_files_for_the_app() {
    // Raised as far as needed, or as far as the hard limit lets it.
    assert_eq!(room_for(1024, 1024, 1 << 20), (1024 + SPARE_FILES, 1024));
    assert_eq!(room_for(1024, 256, u64::MAX), (1024 + SPARE_FILES, 1024));
    assert_eq!(room_for(1024, 65_536, 65_536), (65_536, 1024));
    assert_eq!(room_for(1024, 1024, 1024), (1024, 768));
    assert_eq!(room_for(1024, 256, 256), (256, 128));
    assert_eq!(room_for(usize::MAX, 1024, 4096), (4096, 3840));
    assert_eq!(room_for(1, 1, 1), (1, 1));
}

#[test]
fn the_text_of_a_configuration_holds_no_token() {
    let secret = "s3cr3t";
    let config = parse_web_config(&format!("web://127.0.0.1:0?auth_token={secret}")).unwrap();
    assert!(!format!("{config:?}").contains(secret), "{config:?}");
    // The rest of a token with a & in it is read as an option.
    for options in [format!("auth_token=a&{secret}"), format!("auth_token=a&{secret}=1"), format!("{secret}&{secret}")] {
        let refused = parse_web_config(&format!("web://127.0.0.1:0?{options}")).unwrap_err();
        assert!(!refused.to_string().contains(secret), "{refused}");
    }
    let refused = parse_web_config("web://0.0.0.0:80?tls_cert=a&tls_key=b").unwrap_err();
    assert!(refused.to_string().contains("allow_public=1"), "{refused}");
}

#[test]
fn an_empty_token_is_refused_and_does_not_open_the_server() {
    for options in ["auth_token=", "auth_token", "auth_token=%20", "auth_token=+"] {
        let refused = parse_web_config(&format!("web://127.0.0.1:0?{options}"));
        assert_eq!(refused, Err(WebConfigError::EmptyAuthToken), "{options}");
    }
}

/// To open a pipe nobody writes into would wait for good.
#[cfg(unix)]
#[test]
fn a_named_pipe_in_the_place_of_a_file_is_refused_at_once() {
    let files = Files::new("pipe");
    files.put(&long(&["example.test"], 1));
    std::fs::remove_file(files.key()).unwrap();
    azul_testroom::named_pipe(&files.key());
    let (tell, told) = std::sync::mpsc::channel();
    let (cert, key) = (files.cert(), files.key());
    std::thread::spawn(move || tell.send(WebTls::open(&cert, &key, unix_now()).err()));
    let problem = told.recv_timeout(Duration::from_secs(10)).expect("the start waits for the pipe");
    assert!(problem.unwrap().contains("not a file"));
}

#[test]
fn the_paths_of_the_config_are_the_files_that_are_read() {
    let config = parse_web_config("web://127.0.0.1:0?tls_cert=/a/c.pem&tls_key=/a/k.pem").unwrap();
    assert_eq!(config.tls_cert.as_deref(), Some(Path::new("/a/c.pem")));
    assert!(WebTls::of(&config, 0).is_err());
    let config = parse_web_config("web://127.0.0.1:0").unwrap();
    assert!(WebTls::of(&config, 0).unwrap().is_none());
}

extern "C" fn state_as_json(_: RefAny) -> azul_core::json::Json {
    azul_core::json::Json::integer(0)
}

/// Set in the process that is [`the_app`].
const IS_THE_APP: &str = "AZ_TEST_IS_THE_APP";

/// No test: a whole app in a process of its own, as a person starts it: `AZ_BACKEND` says that it is a server.
/// Does nothing in a run of the tests.
#[test]
fn the_app() {
    if std::env::var_os(IS_THE_APP).is_none() {
        return;
    }
    let mut data = RefAny::new(0u32);
    data.set_serialize_fn(state_as_json as usize);
    let window = azul_layout::window_state::WindowCreateOptions::create(
        layout as azul_core::callbacks::LayoutCallbackType,
    );
    azul::desktop::app::App::create(data, AppConfig::create()).run(window);
}

/// A picture of one pixel; `shade` tells it from the others.
fn picture(shade: u8) -> Dom {
    let raw = RawImage {
        pixels: RawImageData::U8(vec![shade, 0, 0, 255].into()),
        width: 1,
        height: 1,
        premultiplied_alpha: false,
        data_format: RawImageFormat::RGBA8,
        tag: Vec::new().into(),
    };
    Dom::create_image(ImageRef::new_rawimage(raw).unwrap())
}

/// A page with these pictures.
fn gallery(shades: impl Iterator<Item = u8>) -> Dom {
    shades.fold(Dom::create_body(), |page, shade| page.with_child(picture(shade)))
}

extern "C" fn layout_of_two_pictures(_: RefAny, _: LayoutCallbackInfo) -> Dom {
    gallery(1..3)
}

/// More than ten: the address of the second picture began like that of the eleventh.
extern "C" fn layout_of_twelve_pictures(_: RefAny, _: LayoutCallbackInfo) -> Dom {
    gallery(100..112)
}

type Layout = extern "C" fn(RefAny, LayoutCallbackInfo) -> Dom;

fn callback(layout: Layout) -> LayoutCallback {
    LayoutCallback::create(layout as azul_core::callbacks::LayoutCallbackType)
}

/// No test, as [`the_app`], with two pages.
#[test]
fn the_app_of_two_pages() {
    if std::env::var_os(IS_THE_APP).is_none() {
        return;
    }
    let mut data = RefAny::new(0u32);
    data.set_serialize_fn(state_as_json as usize);
    let mut config = AppConfig::create();
    config.add_route("/", callback(layout_of_two_pictures));
    config.add_route("/more", callback(layout_of_twelve_pictures));
    let window = azul_layout::window_state::WindowCreateOptions::create(
        layout_of_two_pictures as azul_core::callbacks::LayoutCallbackType,
    );
    azul::desktop::app::App::create(data, config).run(window);
}

/// The process of [`the_app`], ended with the test.
struct App(Child);

impl App {
    fn start(address: &str) -> Self {
        Self::start_with(address, "error")
    }

    /// `log` is the value of `AZ_LOG`.
    fn start_with(address: &str, log: &str) -> Self {
        Self::start_as("the_app", address, log)
    }

    /// `app` is the name of the function that is the app.
    fn start_as(app: &str, address: &str, log: &str) -> Self {
        let child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", app, "--nocapture"])
            .env(IS_THE_APP, "1")
            .env("AZ_BACKEND", address)
            .env("AZ_LOG", log)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        Self(child)
    }

    /// What the app says until a line holds `until`, or until it ends.
    fn said(&mut self, until: &str) -> String {
        let mut said = String::new();
        for line in BufReader::new(self.0.stderr.as_mut().unwrap()).lines() {
            let line = line.unwrap();
            said.push_str(&line);
            said.push('\n');
            if line.contains(until) {
                break;
            }
        }
        said
    }
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn free_port() -> SocketAddr {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap()
}

#[test]
fn an_app_with_a_certificate_answers_over_https() {
    let files = Files::new("app");
    let pki = long(&["example.test"], 1);
    files.put(&pki);
    let at = free_port();
    let mut app = App::start(&format!(
        "web://{at}?tls_cert={}&tls_key={}",
        files.cert().display(),
        files.key().display()
    ));
    let said = app.said("Listening on");
    assert!(said.contains(&format!("Listening on https://{at}")), "{said}");
    let mut stream = (0..200)
        .find_map(|_| {
            std::thread::sleep(Duration::from_millis(50));
            TcpStream::connect(at).ok()?;
            secure(at, &pki, "example.test").ok()
        })
        .expect("the server answers");
    let (head, body) = ask(&mut stream, &get("example.test"));
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");
    assert!(String::from_utf8_lossy(&body).contains("<html"), "a page of the app");
}

/// The start ends with an error and an exit code, before anything listens.
#[test]
fn an_app_with_a_certificate_that_cannot_be_used_does_not_start() {
    let files = Files::new("app-refused");
    files.put(&long(&["example.test"], 1));
    std::fs::write(files.key(), &long(&["example.test"], 9).key_pem).unwrap();
    let at = free_port();
    let mut app = App::start(&format!(
        "web://{at}?tls_cert={}&tls_key={}",
        files.cert().display(),
        files.key().display()
    ));
    let said = app.said("does not start");
    assert!(said.contains("the private key is not the key of the certificate"), "{said}");
    assert!(!said.contains("Listening"), "{said}");
    assert_eq!(app.0.wait().unwrap().code(), Some(1));
    assert!(TcpStream::connect(at).is_err(), "nothing listens");
}

/// The whole log of a start, at its loudest, holds neither the token nor a part of it.
#[test]
fn an_app_that_logs_everything_does_not_log_the_token() {
    let files = Files::new("app-log");
    files.put(&long(&["example.test"], 1));
    let at = free_port();
    let mut app = App::start_with(
        &format!(
            "web://{at}?tls_cert={}&tls_key={}&auth_token=s3cr3t-token",
            files.cert().display(),
            files.key().display()
        ),
        "trace",
    );
    let said = app.said("Listening on");
    assert!(said.contains("Listening on https://"), "{said}");
    assert!(said.contains("AZ_BACKEND"), "the log is on: {said}");
    assert!(!said.contains("s3cr3t"), "the token is in the log");
}

/// `web-prelift://` fills the cache of the lifter. It never serves: a step of a container build has to end.
#[test]
fn a_prelift_ends_and_opens_no_port() {
    let at = free_port();
    let mut app = App::start(&format!("web-prelift://{at}"));
    let said = app.said("prelift complete");
    assert!(said.contains("prelift complete") && !said.contains("Listening"), "{said}");
    assert_eq!(app.0.wait().unwrap().code(), Some(0));
    assert!(TcpStream::connect(at).is_err(), "nothing listens");
}

#[test]
fn a_server_whose_port_is_taken_says_so_and_ends_with_an_error() {
    let taken = TcpListener::bind("127.0.0.1:0").unwrap();
    let at = taken.local_addr().unwrap();
    let mut app = App::start(&format!("web://{at}"));
    let said = app.said("FATAL");
    assert!(said.contains("Failed to bind") && !said.contains("Listening"), "{said}");
    assert_eq!(app.0.wait().unwrap().code(), Some(1));
}

#[test]
fn the_right_token_is_let_in_and_a_near_one_is_not() {
    let mut stream = connect(start_clear("?auth_token=s3cr3t"));
    let mut post = |authorization: &str| {
        let request = format!("POST /az/exec/1 HTTP/1.1\r\nHost: localhost\r\n{authorization}Content-Length: 0\r\n\r\n");
        ask(&mut stream, &request).0
    };
    for (authorization, status) in [
        ("", 401),
        ("Authorization: Bearer s3cr3t\r\n", 200),
        ("Authorization: bearer s3cr3t\r\n", 200),
        ("Authorization: Bearer s3cr3\r\n", 401),
        ("Authorization: Bearer s3cr3tt\r\n", 401),
        ("Authorization: Basic s3cr3t\r\n", 401),
    ] {
        let head = post(authorization);
        assert!(head.starts_with(&format!("HTTP/1.1 {status} ")), "{authorization:?}: {head}");
    }
}

/// A callback of the app that counts how often it ran.
extern "C" fn count(mut data: RefAny, _: CallbackInfo) -> Update {
    if let Some(mut presses) = data.downcast_mut::<u32>() {
        *presses += 1;
    }
    Update::DoNothing
}

/// A web page that the person looks at sends a form to the port of the app: a browser asks nobody before it does. Another account of this
/// computer needs no browser for it. Neither has the token, and without a token of the server nobody presses its buttons.
#[test]
fn a_page_of_another_site_presses_no_button() {
    let presses = |more: &str, headers: &str| {
        let mut state = state(parse_web_config(&format!("web://127.0.0.1:0{more}")).unwrap(), None, Limits::default());
        let button = CoreCallback { cb: count as usize, ctx: OptionRefAny::None };
        state.rendered_routes.get_mut("/").unwrap().callback_index.insert(1, button);
        let data = Arc::clone(&state.app_data);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::spawn(move || serve(&listener, state).unwrap());
        let (head, _) = ask(&mut connect(address), &format!("POST /az/exec/1 HTTP/1.1\r\n{headers}Content-Length: 0\r\n\r\n"));
        let ran = *data.lock().unwrap().downcast_ref::<u32>().unwrap();
        (head.split(' ').nth(1).unwrap().to_string(), ran)
    };
    let refused = |status: &str| (status.to_string(), 0);
    assert_eq!(presses("", "Host: 127.0.0.1\r\nOrigin: https://evil.example\r\n"), refused("403"));
    assert_eq!(presses("", "Host: 127.0.0.1\r\n"), refused("403"));
    assert_eq!(presses("?auth_token=s3cr3t", "Host: 127.0.0.1\r\nOrigin: https://evil.example\r\n"), refused("401"));
    assert_eq!(presses("?auth_token=s3cr3t", "Host: evil.example\r\n"), refused("403"));
    // whoever has the token does
    assert_eq!(presses("?auth_token=s3cr3t", "Host: 127.0.0.1\r\nAuthorization: Bearer s3cr3t\r\n"), ("200".to_string(), 1));
}

/// The owner of a site lets its name point to 127.0.0.1. For the browser his page and the app are then one site, and his page could read
/// the state of the app.
#[test]
fn a_site_whose_name_points_here_reads_nothing() {
    let mut stream = connect(start_clear(""));
    let (head, body) = ask(&mut stream, &get("evil.example:8080"));
    assert!(head.starts_with("HTTP/1.1 403 ") && body != PAGE.as_bytes(), "{head}");
    for host in ["localhost:8080", "127.0.0.1:8080", "[::1]:8080"] {
        assert_eq!(ask(&mut stream, &get(host)).1, PAGE.as_bytes(), "{host}");
    }
}

/// A state with a text from someone else, for example the title of a shared calendar entry.
extern "C" fn note_as_json(_: RefAny) -> azul_core::json::Json {
    azul_core::json::Json::string("</script><script>steal()</script>")
}

/// A mail that an app shows: its elements and its attributes come from the sender.
extern "C" fn layout_of_a_mail(_: RefAny, _: LayoutCallbackInfo) -> Dom {
    let custom = |name: &str, value: &str| AttributeType::Custom(AttributeNameValue { attr_name: name.into(), value: value.into() });
    let text = |tag: NodeType, text: &str| Dom::create_node(tag).with_child(Dom::create_text_do_not_use_without_block_level_wrapper(text));
    Dom::create_body()
        .with_child(text(NodeType::P, "<script>steal()</script>"))
        .with_child(text(NodeType::Script, "steal()"))
        .with_child(Dom::create_node(NodeType::Base).with_attribute(AttributeType::Href("https://evil.example/".into())))
        .with_child(Dom::create_node(NodeType::A).with_attribute(AttributeType::Href("javascript:steal()".into())))
        .with_child(Dom::create_node(NodeType::A).with_attribute(AttributeType::Href("https://example.org/a".into())))
        .with_child(Dom::create_node(NodeType::Div).with_attribute(custom("onclick", "steal()")))
        .with_child(Dom::create_node(NodeType::Div).with_attribute(custom("x><script>steal()</script><b", "1")))
        .with_child(Dom::create_node(NodeType::Div).with_attribute(custom("data-az-cb", "0")))
}

#[test]
fn a_text_of_the_app_is_never_a_script_of_its_page() {
    let page = |make: extern "C" fn(RefAny, LayoutCallbackInfo) -> Dom, data: &RefAny| {
        let layout = LayoutCallback::create(make as azul_core::callbacks::LayoutCallbackType);
        render_initial_page(data, &layout, &Default::default(), &Arc::default(), None, &[], None, &[]).html
    };
    let mut data = RefAny::new([0xabu8; 32]);
    data.set_serialize_fn(note_as_json as usize);
    let empty = page(layout, &data);
    let mail = page(layout_of_a_mail, &data);
    // the state and the loader, which the library writes itself
    assert_eq!((empty.matches("<script").count(), empty.matches("</script").count()), (2, 2), "{empty}");
    assert_eq!((mail.matches("<script").count(), mail.matches("</script").count()), (2, 2), "{mail}");
    for harm in ["javascript:", "onclick=\"steal", "<base", "data-az-cb"] {
        let (there, already) = (mail.matches(harm).count(), empty.matches(harm).count());
        assert_eq!(there, already, "{harm}: {mail}");
    }
    assert!(mail.contains("href=\"https://example.org/a\""), "{mail}");
    // The client reads the text as the app wrote it, and nothing of the memory behind it.
    let block = mail.split_once("type=\"application/json\">").unwrap().1.split_once("</script>").unwrap().0;
    let state: serde_json::Value = serde_json::from_str(block).unwrap();
    assert_eq!(state["json"], "</script><script>steal()</script>");
    assert!(!mail.contains("abababab"), "the page shows the memory of the state: {block}");
}

/// Where the pictures of a page are, in the order of the page.
fn pictures(page: &str) -> Vec<String> {
    let of = |rest: &str| rest.split_once("src=\"").and_then(|(_, rest)| rest.split_once('"')).unwrap().0.to_string();
    page.split("<img ").skip(1).map(of).collect()
}

/// The pictures that this page of an app has to show, in the order of the page.
fn shown_by(layout: Layout, data: &RefAny) -> Vec<Vec<u8>> {
    let page = render_initial_page(data, &callback(layout), &Default::default(), &Arc::default(), None, &[], None, &[]);
    let of = |address: &String| page.images.iter().find(|image| *address == format!("/az/img/{}", image.id)).unwrap().data.clone();
    pictures(&page.html).iter().map(of).collect()
}

fn get_from(address: SocketAddr, path: &str) -> (String, Vec<u8>) {
    ask(&mut connect(address), &format!("GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n"))
}

/// The numbers of the second page are moved behind those of the first one. A picture that was moved twice was one of another page.
#[test]
fn each_page_of_an_app_shows_its_own_pictures() {
    let at = free_port();
    let mut app = App::start_as("the_app_of_two_pages", &format!("web://{at}"), "error");
    let said = app.said("Listening on");
    assert!(said.contains("Listening on"), "{said}");
    let answers = (0..200).any(|_| {
        std::thread::sleep(Duration::from_millis(50));
        TcpStream::connect(at).is_ok()
    });
    assert!(answers, "the server answers");
    let data = RefAny::new(0u32);
    for (path, layout, count) in [("/", layout_of_two_pictures as Layout, 2), ("/more", layout_of_twelve_pictures as Layout, 12)] {
        let page = String::from_utf8(get_from(at, path).1).unwrap();
        let shown: Vec<Vec<u8>> = pictures(&page).iter().map(|address| get_from(at, address).1).collect();
        assert_eq!(shown.len(), count, "{path}");
        assert!(shown == shown_by(layout, &data), "{path} shows the pictures of another page: {:?}", pictures(&page));
    }
}

/// How often the button was pressed, as a picture, and one that stays.
extern "C" fn layout_of_a_counter(mut data: RefAny, _: LayoutCallbackInfo) -> Dom {
    let presses = *data.downcast_ref::<u32>().unwrap();
    gallery([presses as u8, 200].into_iter())
}

#[test]
fn the_page_after_a_press_shows_its_own_pictures_and_the_new_one() {
    let token = "?auth_token=s3cr3t";
    let mut state = state(parse_web_config(&format!("web://127.0.0.1:0{token}")).unwrap(), None, Limits::default());
    let font = NamedFont::new("Own".into(), vec![1u8, 2, 3].into());
    state.layout_callback = callback(layout_of_a_counter);
    let first = render_initial_page(&RefAny::new(0u32), &state.layout_callback, &Default::default(), &Arc::default(), None, &[], None, &[font.clone()]);
    // the server has the files of another page before these, so it moved their numbers by one
    state.images = first.images.clone();
    state.fonts = first.fonts.clone();
    state.images.iter_mut().for_each(|image| image.id += 1);
    state.fonts.iter_mut().for_each(|font| font.id += 1);
    state.config.bundled_fonts = vec![font].into();
    let button = CoreCallback { cb: count as usize, ctx: OptionRefAny::None };
    state.rendered_routes.get_mut("/").unwrap().callback_index.insert(1, button);
    let served = (state.images[1].clone(), state.fonts[0].id);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || serve(&listener, state).unwrap());

    let press = "POST /az/exec/1 HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer s3cr3t\r\nContent-Length: 0\r\n\r\n";
    let page = String::from_utf8(ask(&mut connect(address), press).1).unwrap();
    let wanted = shown_by(layout_of_a_counter, &RefAny::new(1u32));
    let new = format!("data:{};base64,{}", served.0.content_type, azul_layout::callbacks::base64_encode(&wanted[0]));
    assert_eq!(pictures(&page), [new, format!("/az/img/{}", served.0.id)]);
    assert!(served.0.data == wanted[1]);
    assert!(page.contains(&format!("url(\"/az/font/{}\")", served.1)), "the font has the address of the server");
}

/// The answer was the first page of the app, whichever page the press came from.
#[test]
fn a_press_is_answered_with_the_page_that_it_came_from() {
    let mut state = state(parse_web_config("web://127.0.0.1:0?auth_token=s3cr3t").unwrap(), None, Limits::default());
    for (pattern, layout) in [("/", layout_of_two_pictures as Layout), ("/more", layout_of_twelve_pictures as Layout)] {
        state.config.add_route(pattern, callback(layout));
        let route = RenderedRoute {
            pattern: pattern.to_string(),
            html: PAGE.to_string(),
            layout_callback: callback(layout),
            callback_index: HashMap::new(),
        };
        state.rendered_routes.insert(pattern.to_string(), route);
    }
    state.layout_callback = callback(layout_of_two_pictures);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || serve(&listener, state).unwrap());
    for (path, count) in [("/", 2), ("/more", 12)] {
        let press = format!("POST /az/exec/1 HTTP/1.1\r\nHost: localhost\r\nReferer: http://localhost{path}\r\nAuthorization: Bearer s3cr3t\r\nContent-Length: 0\r\n\r\n");
        let page = String::from_utf8(ask(&mut connect(address), &press).1).unwrap();
        assert_eq!(pictures(&page).len(), count, "{path}");
    }
}

/// Which page came was a matter of chance, another one after each start of the server.
#[test]
fn an_app_without_a_start_page_shows_its_first_one() {
    let mut state = state(parse_web_config("web://127.0.0.1:0?auth_token=s3cr3t").unwrap(), None, Limits::default());
    state.rendered_routes.clear();
    let others = (0..20).map(|number| format!("/other/{number}"));
    for pattern in ["/more".to_string(), "/:kind/:id".to_string(), "/note/:id".to_string()].into_iter().chain(others) {
        let layout = if pattern == "/more" { layout_of_twelve_pictures as Layout } else { layout_of_two_pictures as Layout };
        state.config.add_route(pattern.clone(), callback(layout));
        let route = RenderedRoute {
            pattern: pattern.clone(),
            html: format!("the page of {pattern}"),
            layout_callback: callback(layout),
            callback_index: HashMap::new(),
        };
        state.rendered_routes.insert(pattern, route);
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || serve(&listener, state).unwrap());
    let read = |request: &str| String::from_utf8(ask(&mut connect(address), request).1).unwrap();
    let get = |path: &str| read(&format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer s3cr3t\r\n\r\n"));
    assert_eq!(get("/"), "the page of /more");
    assert_eq!(get("/other/7"), "the page of /other/7");
    // the more exact pattern
    assert_eq!(get("/note/7"), "the page of /note/:id");
    let page = read("POST /az/exec/1 HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer s3cr3t\r\nContent-Length: 0\r\n\r\n");
    assert_eq!(pictures(&page).len(), 12, "no Referer");
}

/// A browser keeps a file for a year, so a picture that changed needs another address.
#[test]
fn a_picture_has_the_address_of_its_content() {
    let addresses = |presses: u32| {
        let page = render_initial_page(&RefAny::new(presses), &callback(layout_of_a_counter), &Default::default(), &Arc::default(), None, &[], None, &[]);
        (pictures(&page.html), page.images.len())
    };
    let ((one, _), (two, _)) = (addresses(1), addresses(2));
    assert!(one[0] != two[0] && one[1] == two[1], "{one:?} {two:?}");
    // the same picture twice is one file
    let (same, files) = addresses(200);
    assert_eq!((&same[0], files), (&same[1], 1));
    // all are of one length, and moving one never makes it another one
    let number = |address: &str| address.strip_prefix("/az/img/").unwrap().parse::<usize>().unwrap();
    assert!(one.iter().chain(&two).all(|address| address.len() == "/az/img/".len() + 18 && number(address) % 1_000_000 == 0), "{one:?}");
}

/// `tls_key=$KEY` with the key in KEY and not a path: the message about the path must not print it.
#[test]
fn a_key_in_the_place_of_its_path_is_refused_without_a_word_of_it() {
    let files = Files::new("text");
    let pki = long(&["example.test"], 1);
    files.put(&pki);
    let key = String::from_utf8(pki.key_pem.clone()).unwrap();
    for text in [key.clone(), key.replace('\n', "%0A"), key.replace('\n', " ")] {
        let refused = parse_web_config(&format!("web://127.0.0.1:0?tls_cert={}&tls_key={text}", files.cert().display())).unwrap_err();
        assert_eq!(refused, WebConfigError::NotAPath);
        let secret: String = key.lines().nth(1).unwrap().chars().take(12).collect();
        assert!(!format!("{refused} {refused:?}").contains(&secret), "{refused}");
    }
}
