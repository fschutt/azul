//! The HTTP client of the loopback against real servers on real ports: what it sends, what it
//! reads, the caps and the time of a call, and what it refuses to call at all.

use std::{
    net::TcpListener,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use azul_storage::transport::{CallLimits, ExpectedBody, HttpCall, Method, RequestTimeout, Transport};
use azworkspace_signer::http::{Handler, Request, Response};
use serde_json::{json, Value};

use crate::{loopback::LoopbackTransport, socket_site::serve_handler};

/// Answers with what it received.
struct Echo;

impl Handler for Echo {
    fn handle(&self, request: &Request, _now_secs: u64) -> Response {
        Response::json(
            200,
            &json!({
                "method": request.method,
                "path": request.path,
                "query": request.query,
                "host": request.header("host"),
                "content_type": request.header("content-type"),
                "x_test": request.header("x-test"),
                "body": String::from_utf8_lossy(&request.body),
            }),
        )
    }
}

fn call(method: Method, url: &str, body: &str, max: u64) -> HttpCall {
    HttpCall {
        method,
        url: url.to_string(),
        headers: Vec::new(),
        body: body.as_bytes().to_vec(),
        content_type: if body.is_empty() { String::new() } else { "application/json".to_string() },
        limits: CallLimits { timeout: RequestTimeout::Overall(Duration::from_secs(5)), answer: ExpectedBody::Json { max } },
    }
}

fn answer(reply: &azul_storage::transport::HttpReply) -> Value {
    serde_json::from_slice(&reply.body).unwrap()
}

#[test]
fn a_call_to_the_loopback_arrives_with_its_method_path_query_headers_and_body() {
    let server = serve_handler(Arc::new(Echo)).unwrap();
    let port = server.address().port();
    let mut post = call(Method::Post, &format!("http://127.0.0.1:{port}/a/b?x=1&y=%20z"), "{\"k\":1}", 4096);
    post.headers.push(("X-Test".to_string(), "yes".to_string()));
    let reply = LoopbackTransport::new().send(&post).unwrap();
    assert_eq!(reply.status, 200);
    let seen = answer(&reply);
    assert_eq!(seen["method"], "POST");
    assert_eq!(seen["path"], "/a/b");
    assert_eq!(seen["query"], "x=1&y=%20z");
    assert_eq!(seen["content_type"], "application/json");
    assert_eq!(seen["x_test"], "yes");
    assert_eq!(seen["body"], "{\"k\":1}");
    assert_eq!(seen["host"], format!("127.0.0.1:{port}"));
}

#[test]
fn an_address_with_no_path_asks_for_the_root() {
    let server = serve_handler(Arc::new(Echo)).unwrap();
    let url = format!("http://localhost:{}", server.address().port());
    let seen = answer(&LoopbackTransport::new().send(&call(Method::Get, &url, "", 4096)).unwrap());
    assert_eq!(seen["path"], "/");
}

#[test]
fn a_routed_name_goes_to_its_port_with_the_name_in_the_host_header_whatever_the_scheme() {
    let server = serve_handler(Arc::new(Echo)).unwrap();
    let transport = LoopbackTransport::new().with_route("API.Example.test", server.address()).unwrap();
    for url in ["https://api.example.test/v2/x", "http://api.example.test/v2/x"] {
        let seen = answer(&transport.send(&call(Method::Get, url, "", 4096)).unwrap());
        assert_eq!(seen["host"], "api.example.test", "{url}");
        assert_eq!(seen["path"], "/v2/x");
    }
}

#[test]
fn a_name_that_was_not_routed_is_not_called() {
    let transport = LoopbackTransport::new();
    for url in ["https://api.example.test/", "http://api.example.test/", "https://127.0.0.1:9/", "http://192.0.2.1/", "ftp://127.0.0.1/", "127.0.0.1:80", "http://user@127.0.0.1/"] {
        let error = transport.send(&call(Method::Get, url, "", 4096)).unwrap_err();
        assert!(!error.is_empty(), "{url}");
    }
}

#[test]
fn a_route_to_an_address_outside_the_loopback_is_refused_when_it_is_made() {
    let outside = "192.0.2.5:80".parse().unwrap();
    assert!(LoopbackTransport::new().with_route("api.example.test", outside).is_err());
}

#[test]
fn a_header_with_a_line_break_is_refused_before_anything_is_sent() {
    let server = serve_handler(Arc::new(Echo)).unwrap();
    let mut bad = call(Method::Get, &format!("http://127.0.0.1:{}/", server.address().port()), "", 4096);
    bad.headers.push(("X-Test".to_string(), "a\r\nInjected: 1".to_string()));
    assert!(LoopbackTransport::new().send(&bad).is_err());
}

#[test]
fn an_answer_longer_than_the_cap_is_an_error_and_never_cut_short() {
    let server = serve_handler(Arc::new(Echo)).unwrap();
    let url = format!("http://127.0.0.1:{}/", server.address().port());
    let error = LoopbackTransport::new().send(&call(Method::Post, &url, &"x".repeat(2000), 100)).unwrap_err();
    assert!(error.contains("longer than"), "{error}");
    // the same call with room for it works
    assert!(LoopbackTransport::new().send(&call(Method::Post, &url, &"x".repeat(2000), 8192)).is_ok());
}

#[test]
fn a_server_that_never_answers_ends_with_a_timeout_in_about_the_time_asked() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let holder = thread::spawn(move || {
        let held = listener.accept();
        thread::sleep(Duration::from_millis(1500));
        drop(held);
    });
    let mut slow = call(Method::Get, &format!("http://127.0.0.1:{port}/"), "", 4096);
    slow.limits.timeout = RequestTimeout::Overall(Duration::from_millis(300));
    let started = Instant::now();
    let error = LoopbackTransport::new().send(&slow).unwrap_err();
    assert!(error.contains("timed out"), "{error}");
    assert!(started.elapsed() < Duration::from_millis(1400), "{:?}", started.elapsed());
    holder.join().unwrap();
}

#[test]
fn nothing_listening_is_a_connect_error_not_a_hang() {
    // a port that was free a moment ago
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let started = Instant::now();
    let error = LoopbackTransport::new().send(&call(Method::Get, &format!("http://127.0.0.1:{port}/"), "", 4096)).unwrap_err();
    assert!(error.contains("connect failed"), "{error}");
    assert!(started.elapsed() < Duration::from_secs(4));
}

#[test]
fn something_that_is_not_http_is_an_error() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let talker = thread::spawn(move || {
        use std::io::{Read, Write};
        if let Ok((mut stream, _)) = listener.accept() {
            let mut buffer = [0u8; 1024];
            let _ = stream.read(&mut buffer);
            let _ = stream.write_all(b"SSH-2.0-OpenSSH_9.2\r\n\r\n");
        }
    });
    let error = LoopbackTransport::new().send(&call(Method::Get, &format!("http://127.0.0.1:{port}/"), "", 4096)).unwrap_err();
    assert!(error.contains("not an HTTP/1 answer"), "{error}");
    talker.join().unwrap();
}

#[test]
fn a_chunked_answer_is_read_and_its_cap_holds() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let talker = thread::spawn(move || {
        use std::io::{Read, Write};
        for _ in 0..2 {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buffer = [0u8; 1024];
                let _ = stream.read(&mut buffer);
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n");
            }
        }
    });
    let url = format!("http://127.0.0.1:{port}/");
    let reply = LoopbackTransport::new().send(&call(Method::Get, &url, "", 4096)).unwrap();
    assert_eq!(reply.body, b"hello world");
    let error = LoopbackTransport::new().send(&call(Method::Get, &url, "", 8)).unwrap_err();
    assert!(error.contains("longer than"), "{error}");
    talker.join().unwrap();
}
