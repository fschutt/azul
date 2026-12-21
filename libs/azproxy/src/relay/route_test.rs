use std::{net::TcpStream, sync::Mutex, thread};

use super::*;
use crate::{
    limits::Limits,
    relay::{
        backend::{BackendKind, BindValue, Column, QueryResult, RelayError, SqlBackend},
        service::SiteRelay,
        store::RelayConfig,
        Relay,
    },
    server::{Clock, Server},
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
    fn execute(&self, _sql: &str, args: &[BindValue], _row_cap: usize) -> Result<QueryResult, RelayError> {
        self.0.lock().unwrap().push(args.to_vec());
        Ok(QueryResult { columns: vec![Column { name: "id".into(), org_name: "id".into(), sql_type: "INT".into() }], rows: vec![vec![BindValue::Int(7)]], affected: 0, last_insert_id: None, truncated: false })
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
    answer(shared, &head, &mut body.as_bytes(), &no_sign_in)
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
        answer(&shared, &Head { method: "POST", path: SQL_PATH, host: HOST, headers: &headers, secure: true, address: None }, &mut io::empty(), &no_sign_in).status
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
