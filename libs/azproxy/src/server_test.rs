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
