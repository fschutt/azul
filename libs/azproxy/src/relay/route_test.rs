use std::{net::TcpStream, sync::Mutex, thread};

use super::*;
use crate::{
    clock::Clock,
    limits::Limits,
    relay::{
        backend::{BackendKind, BindValue, Column, QueryResult, RelayError, SqlBackend},
        service::SiteRelay,
        store::RelayConfig,
        Relay,
    },
    server::Server,
    sqlgate::{
        allowlist::{Allowlist, Entry},
        normalize::{normalize, Dialect, Limits as TextLimits},
    },
};

const HOST: &str = "wp.example.org";

struct One(Mutex<Vec<Vec<BindValue>>>);

impl SqlBackend for One {
    fn kind(&self) -> BackendKind {
        BackendKind::Mock
    }
    fn check(&self) -> Result<(), RelayError> {
        Ok(())
    }
    fn prepare(&self, _sql: &str) -> Result<(), RelayError> {
        Ok(())
    }
    fn execute(&self, _sql: &str, args: &[BindValue], _row_cap: usize) -> Result<QueryResult, RelayError> {
        self.0.lock().unwrap().push(args.to_vec());
        Ok(QueryResult { columns: vec![Column { name: "id".into(), org_name: "id".into(), sql_type: "INT".into() }], rows: vec![vec![BindValue::Int(7)]], affected: 0, last_insert_id: None, truncated: false, found: None, held: Vec::new() })
    }
}

/// A site with a relay of one statement; its handle.
fn shared(browser: BrowserAccess) -> (Arc<Shared>, String) {
    let shared = Arc::new(Shared::new(None));
    let entry = Entry::from_source(&normalize("SELECT id FROM t WHERE a = ?", Dialect::default(), TextLimits::default()).unwrap(), "one", "main", "test", &[1; 32]).unwrap();
    let handle = entry.handle.clone();
    let mut list = Allowlist::new(false, 10);
    list.insert(entry).unwrap();
    let relay = Relay::new(RelayConfig { browser, ..RelayConfig::default() }, list, Arc::new(One(Mutex::default())), None);
    shared.set_relay(Some(Arc::new(SiteRelay::for_visitors(Arc::new(relay)))));
    (shared, handle)
}

fn call(shared: &Shared, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> RelayHttpResponse {
    let mut all: Vec<(String, String)> = vec![("Host".into(), HOST.into()), ("Content-Length".into(), body.len().to_string())];
    all.extend(headers.iter().map(|(name, value)| ((*name).to_string(), (*value).to_string())));
    let head = Head { method, path, host: HOST, headers: &all, secure: true, address: Some("192.0.2.1".parse().unwrap()) };
    answer(shared, &head, &mut body.as_bytes(), &|token| visitor_of(shared, token, None, 1_800_000_000))
}

const JSON: (&str, &str) = ("Content-Type", "application/json");
const OWN: (&str, &str) = ("Origin", "https://wp.example.org");

#[test]
fn only_a_page_of_the_site_itself_reaches_the_statements() {
    let (shared, handle) = shared(BrowserAccess::Read);
    let body = format!("{{\"handle\":\"{handle}\",\"args\":[1]}}");
    let good = call(&shared, "POST", SQL_PATH, &[JSON, OWN, ("Sec-Fetch-Site", "same-origin")], &body);
    assert_eq!((good.status, String::from_utf8(good.body).unwrap().contains("[[7]]")), (200, true));
    assert_eq!(call(&shared, "POST", SQL_PATH, &[("content-type", "application/json; charset=utf-8"), OWN], &body).status, 200);
    let cases: [(&str, &[(&str, &str)], u16); 12] = [
        ("no origin", &[JSON], 403),
        ("another site", &[JSON, ("Origin", "https://evil.example")], 403),
        ("a longer name", &[JSON, ("Origin", "https://wp.example.org.evil.example")], 403),
        ("http", &[JSON, ("Origin", "http://wp.example.org")], 403),
        ("another port", &[JSON, ("Origin", "https://wp.example.org:8443")], 403),
        ("null", &[JSON, ("Origin", "null")], 403),
        ("two origins", &[JSON, OWN, ("Origin", "https://evil.example")], 403),
        ("a sister site", &[JSON, OWN, ("Sec-Fetch-Site", "same-site")], 403),
        ("a form", &[("Content-Type", "text/plain"), OWN], 415),
        ("a token of nobody", &[JSON, OWN, ("Authorization", "Bearer abc")], 401),
        ("no token at all in it", &[JSON, OWN, ("Authorization", "Basic abc")], 401),
        ("chunks", &[JSON, OWN, ("Transfer-Encoding", "chunked")], 411),
    ];
    for (what, headers, status) in cases {
        assert_eq!(call(&shared, "POST", SQL_PATH, headers, &body).status, status, "{what}");
    }
    assert_eq!(call(&shared, "GET", SQL_PATH, &[JSON, OWN], "").status, 405);
    assert_eq!(call(&shared, "POST", SQL_PATH, &[JSON, OWN], r#"{"sql":"SELECT 1"}"#).status, 403);
    assert_eq!(call(&shared, "POST", SQL_PATH, &[JSON, OWN], "[1").status, 400);
}

#[test]
fn a_site_without_a_database_or_with_browsers_off_has_no_such_path() {
    assert_eq!(call(&Shared::new(None), "POST", SQL_PATH, &[JSON, OWN], "{}").status, 404);
    let (shared, _) = shared(BrowserAccess::Off);
    assert_eq!(call(&shared, "POST", SQL_PATH, &[JSON, OWN], "{}").status, 404);
}

#[test]
fn a_body_that_is_too_long_or_never_comes_is_refused_before_it_is_held() {
    let (shared, _) = shared(BrowserAccess::Read);
    let head = |length: &str| {
        let headers = vec![("Host".to_string(), HOST.to_string()), ("Origin".to_string(), OWN.1.to_string()), ("Content-Type".to_string(), JSON.1.to_string()), ("Content-Length".to_string(), length.to_string())];
        answer(&shared, &Head { method: "POST", path: SQL_PATH, host: HOST, headers: &headers, secure: true, address: None }, &mut io::empty(), &|token| visitor_of(&shared, token, None, 1_800_000_000)).status
    };
    assert_eq!((head("99999999999"), head(&(MAX_REQUEST_BYTES + 1).to_string()), head("10"), head("-1"), head("x")), (413, 413, 408, 411, 411));
}

fn talk(stream: &mut TcpStream, text: &str) -> String {
    stream.write_all(text.as_bytes()).unwrap();
    let mut out = Vec::new();
    let mut buffer = [0u8; 8192];
    loop {
        let text = String::from_utf8_lossy(&out).to_string();
        if let Some(at) = text.find("\r\n\r\n") {
            let length = text.lines().find_map(|line| line.strip_prefix("Content-Length: ")).and_then(|length| length.parse::<usize>().ok()).unwrap_or(0);
            if out.len() >= at + 4 + length {
                return text;
            }
        }
        match stream.read(&mut buffer).unwrap() {
            0 => return text,
            count => out.extend_from_slice(&buffer[..count]),
        }
    }
}

/// Through the listener: the connection is kept from one statement to the next, and what is under `/_azl/` is never a file of the site.
#[test]
fn the_listener_keeps_the_connection_and_the_folder_of_the_proxy_is_its_own() {
    let (shared, handle) = shared(BrowserAccess::Read);
    let sites = Arc::new(Sites::new());
    sites.add(HOST, shared);
    sites.add("other.example.org", Arc::new(Shared::new(None)));
    let clock: Clock = Arc::new(|| 1_800_000_000);
    let server = Server::bind("127.0.0.1", 0, sites, Limits::default(), clock).unwrap();
    let (addr, stop) = (server.addr(), server.stop_handle());
    let running = thread::spawn(move || server.run());
    let mut stream = TcpStream::connect(addr).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let body = format!("{{\"handle\":\"{handle}\",\"args\":[1]}}");
    let post = format!("POST /_azl/sql HTTP/1.1\r\nHost: {HOST}\r\nOrigin: http://{HOST}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len());
    for _ in 0..3 {
        let said = talk(&mut stream, &post);
        assert!(said.starts_with("HTTP/1.1 200 OK") && said.contains("Connection: keep-alive") && said.contains("Cache-Control: no-store"), "{said}");
    }
    // Two requests in one write: the second one is not lost with the body of the first.
    stream.write_all(format!("{post}{post}").as_bytes()).unwrap();
    let mut both = String::new();
    while both.matches("[[7]]").count() < 2 {
        let mut buffer = [0u8; 4096];
        let count = stream.read(&mut buffer).unwrap();
        assert!(count > 0, "{both}");
        both.push_str(&String::from_utf8_lossy(&buffer[..count]));
    }
    let get = |path: &str| {
        let mut stream = TcpStream::connect(addr).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        talk(&mut stream, &format!("GET {path} HTTP/1.1\r\nHost: {HOST}\r\nConnection: close\r\n\r\n"))
    };
    let script = get(&client::path());
    assert!(script.starts_with("HTTP/1.1 200") && script.contains("immutable") && script.contains("azl.sql = function"), "{script}");
    assert!(get("/_azl/client.js").contains(&format!("Location: {}", client::path())));
    for path in ["/_azl/statements.toml", "/%5Fazl/statements.toml", "/_azl/", "/_azl/nothing"] {
        assert!(get(path).starts_with("HTTP/1.1 404 Not Found") && get(path).contains("AZ_NOT_FOUND"), "{path}: {}", get(path));
    }
    // A refusal ends the connection: its body was not read.
    let mut stream = TcpStream::connect(addr).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let refused = talk(&mut stream, &post.replace(&format!("Origin: http://{HOST}"), "Origin: http://evil"));
    assert!(refused.starts_with("HTTP/1.1 403") && refused.contains("Connection: close"), "{refused}");
    stop.stop();
    running.join().unwrap();
}

/// What the connection gives until it ends or is silent.
fn everything(addr: std::net::SocketAddr, raw: &str) -> String {
    let mut stream = TcpStream::connect(addr).unwrap();
    stream.set_read_timeout(Some(Duration::from_millis(800))).unwrap();
    stream.write_all(raw.as_bytes()).unwrap();
    let mut out = Vec::new();
    let mut buffer = [0u8; 8192];
    while let Ok(count @ 1..) = stream.read(&mut buffer) {
        out.extend_from_slice(&buffer[..count]);
    }
    String::from_utf8_lossy(&out).to_string()
}

/// Security review of 978f180c9f, row 3: a body that nobody reads is never the next request. Behind a balancer that shares its connections
/// one visitor would choose the answer of the next one.
#[test]
fn a_body_behind_a_path_that_reads_none_ends_the_connection() {
    let (shared, handle) = shared(BrowserAccess::Read);
    let sites = Arc::new(Sites::new());
    sites.add(HOST, shared);
    let clock: Clock = Arc::new(|| 1_800_000_000);
    let server = Server::bind("127.0.0.1", 0, sites, Limits::default(), clock).unwrap();
    let (addr, stop) = (server.addr(), server.stop_handle());
    let running = thread::spawn(move || server.run());
    let body = format!("{{\"handle\":\"{handle}\",\"args\":[1]}}");
    let inner = format!("POST /_azl/sql HTTP/1.1\r\nHost: {HOST}\r\nOrigin: http://{HOST}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len());
    let script = client::path();
    for (path, head) in [(script.as_str(), format!("Content-Length: {}", inner.len())), (script.as_str(), "Transfer-Encoding: chunked".to_string()), ("/_azl/client.js", format!("content-length: {}", inner.len())), ("/_azl/nothing", format!("Content-Length: {}", inner.len()))] {
        let said = everything(addr, &format!("GET {path} HTTP/1.1\r\nHost: {HOST}\r\n{head}\r\n\r\n{inner}"));
        assert!(said.matches("HTTP/1.1 ").count() == 1 && said.contains("Connection: close") && !said.contains("[[7]]"), "{path} {head}: {said}");
    }
    // Without a body the connection stays, also when the length says so.
    let two = format!("GET {script} HTTP/1.1\r\nHost: {HOST}\r\nContent-Length: 0\r\n\r\n");
    assert_eq!(everything(addr, &format!("{two}{inner}")).matches("HTTP/1.1 200").count(), 2);
    stop.stop();
    running.join().unwrap();
}

/// Security review of 978f180c9f, row 12: the list names handles, claims and places in the source.
#[test]
fn the_list_of_statements_is_given_to_nobody_however_he_asks() {
    let dir = azul_storage::testing::TempDir::new("route");
    let keys = crate::fixtures::keyset();
    let (bytes, _) = crate::fixtures::container(&keys, crate::fixtures::SITE, 1, &[("index.html", b"hi"), ("_azl/statements.toml", b"name = \"SECRET-NAME\"\n")]);
    crate::fixtures::decode(&crate::fixtures::open(bytes, &keys), &dir.path().join("v")).unwrap();
    let sites = Arc::new(Sites::new());
    sites.add(HOST, Arc::new(Shared::new(Some(crate::site::Site::load(&dir.path().join("v")).unwrap()))));
    let clock: Clock = Arc::new(|| 1_800_000_000);
    let server = Server::bind("127.0.0.1", 0, sites, Limits::default(), clock).unwrap();
    let (addr, stop) = (server.addr(), server.stop_handle());
    let running = thread::spawn(move || server.run());
    let host = format!("Host: {HOST}\r\n");
    assert!(everything(addr, &format!("GET / HTTP/1.1\r\n{host}Connection: close\r\n\r\n")).ends_with("hi"));
    for (path, host, version) in [("/_azl/statements.toml".to_string(), host.as_str(), "1.1"), ("/_azl/statements.toml".to_string(), "", "1.1"), ("/_azl/statements.toml".to_string(), "", "1.0"), (format!("{}_azl/statements.toml", "/".repeat(4200)), host.as_str(), "1.1"), ("/x/../_azl/statements.toml".to_string(), host.as_str(), "1.1"), ("/%5fazl/statements.toml".to_string(), "", "1.1")] {
        let said = everything(addr, &format!("GET {path} HTTP/{version}\r\n{host}Connection: close\r\n\r\n"));
        assert!(!said.contains("SECRET-NAME") && !said.starts_with("HTTP/1.1 200"), "{path} {host}: {said}");
    }
    stop.stop();
    running.join().unwrap();
}

/// Over TLS a request belongs to the site of the handshake: another name in it reaches no relay.
#[test]
fn the_site_of_a_statement_is_the_one_of_the_handshake() {
    use crate::{pki, tls};
    let (shared, handle) = shared(BrowserAccess::Read);
    let made = pki::make(&[HOST], pki::LONG, 1);
    let certificates = Arc::new(tls::Certificates::new());
    certificates.set(HOST, tls::load(&made.chain_pem, &made.key_pem, &Limits::default(), tls::Policy::Hybrid, 1_800_000_000).unwrap());
    let sites = Arc::new(Sites::new());
    sites.add(HOST, shared);
    let config = tls::server_config(Arc::clone(&certificates), tls::Policy::Hybrid).unwrap();
    let clock: Clock = Arc::new(|| 1_800_000_000);
    let server = Server::bind_mode("127.0.0.1", 0, Mode::Tls { config, certificates }, sites, Limits::default(), clock).unwrap();
    let (addr, stop) = (server.addr(), server.stop_handle());
    let running = thread::spawn(move || server.run());
    let client = pki::client_config(&made, rustls_rustcrypto::provider_hybrid(), &[&rustls::version::TLS13]);
    for (host, answered) in [(HOST, true), ("other.example.org", false)] {
        let sock = TcpStream::connect(addr).unwrap();
        sock.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut stream = rustls::StreamOwned::new(rustls::ClientConnection::new(Arc::clone(&client), rustls::pki_types::ServerName::try_from(HOST).unwrap()).unwrap(), sock);
        let body = format!("{{\"handle\":\"{handle}\",\"args\":[1]}}");
        stream.write_all(format!("POST /_azl/sql HTTP/1.1\r\nHost: {host}\r\nOrigin: https://{host}\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len()).as_bytes()).unwrap();
        let mut said = Vec::new();
        let _ = stream.read_to_end(&mut said);
        assert_eq!(String::from_utf8_lossy(&said).contains("[[7]]"), answered, "{host}: {}", String::from_utf8_lossy(&said));
    }
    stop.stop();
    running.join().unwrap();
}

#[test]
fn the_folder_of_the_proxy_is_known_in_every_spelling_and_the_files_that_run_a_site_are_not_in_it() {
    for path in ["/_azl/", "/_azl", "/_azl/statements.toml", "//_azl/sql", "/x/../_azl/statements.toml", "/./_azl/x", "/_azl/rt/../statements.toml", "/_azl/rt/list.toml", "/_azl/rt/list.toml/"] {
        assert!(is_own(path), "{path}");
    }
    for path in ["/", "/azl/x", "/x/_azl/y", "/_azlx", "/_azl/rt/0123456789abcdef/php.wasm", "/_azl/app/a.js", "/_azl/sw.js"] {
        assert!(!is_own(path), "{path}");
    }
}

/// Ledger N58. Strict-Transport-Security is a promise for months: not while the certificate of the site is its own issuer
/// ([`crate::certs::vouched`]), as on the answers of the app.
#[test]
fn the_answers_of_the_relay_have_hsts_only_with_a_certificate_that_somebody_vouches_for() {
    use crate::{pki, tls};
    let dir = azul_storage::testing::TempDir::new("route");
    let keys = crate::fixtures::keyset();
    let (bytes, _) = crate::fixtures::container(&keys, crate::fixtures::SITE, 1, &[("index.html", b"hi")]);
    // As a server has it: the versions of a site and its state lie beside each other.
    let site = dir.path().join("sites").join(HOST);
    let version = site.join("versions").join("1-test");
    std::fs::create_dir_all(site.join("state")).unwrap();
    crate::fixtures::decode(&crate::fixtures::open(bytes, &keys), &version).unwrap();
    let mark = site.join("state").join("self-issued");
    let made = pki::make(&[HOST], pki::LONG, 1);
    let certificates = Arc::new(tls::Certificates::new());
    certificates.set(HOST, tls::load(&made.chain_pem, &made.key_pem, &Limits::default(), tls::Policy::Hybrid, 1_800_000_000).unwrap());
    let sites = Arc::new(Sites::new());
    sites.add(HOST, Arc::new(Shared::new(Some(crate::site::Site::load(&version).unwrap()))));
    let config = tls::server_config(Arc::clone(&certificates), tls::Policy::Hybrid).unwrap();
    let clock: Clock = Arc::new(|| 1_800_000_000);
    let server = Server::bind_mode("127.0.0.1", 0, Mode::Tls { config, certificates }, sites, Limits::default(), clock).unwrap();
    let (addr, stop) = (server.addr(), server.stop_handle());
    let running = thread::spawn(move || server.run());
    let browser = pki::client_config(&made, rustls_rustcrypto::provider_hybrid(), &[&rustls::version::TLS13]);
    let ask = |path: &str| {
        let sock = TcpStream::connect(addr).unwrap();
        sock.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut stream = rustls::StreamOwned::new(rustls::ClientConnection::new(Arc::clone(&browser), rustls::pki_types::ServerName::try_from(HOST).unwrap()).unwrap(), sock);
        stream.write_all(format!("GET {path} HTTP/1.1\r\nHost: {HOST}\r\nConnection: close\r\n\r\n").as_bytes()).unwrap();
        let mut said = Vec::new();
        let _ = stream.read_to_end(&mut said);
        String::from_utf8_lossy(&said).to_string()
    };
    let paths = [(client::path(), "200"), ("/_azl/client.js".to_string(), "302"), ("/_azl/sql".to_string(), "404")];
    for (marked, promised) in [(false, true), (true, false), (false, true)] {
        if marked { std::fs::write(&mark, "").unwrap() } else { let _ = std::fs::remove_file(&mark); }
        for (path, status) in &paths {
            let said = ask(path);
            assert!(said.starts_with(&format!("HTTP/1.1 {status}")) && said.contains("Strict-Transport-Security") == promised, "{path}, marked {marked}: {said}");
        }
    }
    stop.stop();
    running.join().unwrap();
}
