//! The loopback client against a server on a port of this computer.

use std::{
    io::{Cursor, Read, Write},
    net::TcpListener,
    thread,
    time::Duration,
};

use crate::http::{is_loopback_url, parse_url, read_reply, send, HttpError};

/// A server that reads one request (head and body), answers `reply` and returns the request.
fn one_shot(reply: Vec<u8>) -> (String, thread::JoinHandle<Vec<u8>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let handle = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut request = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            let n = stream.read(&mut buf).unwrap_or(0);
            if n == 0 {
                break;
            }
            request.extend_from_slice(&buf[..n]);
            if let Some(end) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&request[..end]).to_ascii_lowercase();
                let length = head
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length:"))
                    .and_then(|v| v.trim().parse::<usize>().ok())
                    .unwrap_or(0);
                if request.len() >= end + 4 + length {
                    break;
                }
            }
        }
        let _ = stream.write_all(&reply);
        request
    });
    (url, handle)
}

fn get(url: &str, max: usize) -> Result<crate::http::Reply, HttpError> {
    send(
        &parse_url(&format!("{url}/x?y=1")).unwrap(),
        "GET",
        &[],
        &[],
        max,
        Duration::from_secs(5),
    )
}

#[test]
fn only_a_loopback_address_is_a_target() {
    for ok in [
        "http://127.0.0.1:8080/x",
        "http://127.9.9.9/x",
        "http://[::1]:8080/x",
        "http://localhost:8080",
        "http://LOCALHOST/a?b=c",
    ] {
        assert!(is_loopback_url(ok), "{ok}");
    }
    for bad in [
        "https://127.0.0.1/x",
        "http://192.0.2.1/x",
        "http://example.org/x",
        "http://0.0.0.0/x",
        "http://user@127.0.0.1/x",
        "http://127.0.0.1:99999/x",
        "ftp://127.0.0.1",
        "",
        "http://",
        "http://[::1/x",
    ] {
        assert!(!is_loopback_url(bad), "{bad}");
    }
    let target = parse_url("http://127.0.0.1:8080?q=1").unwrap();
    assert_eq!(target.path, "/?q=1");
    assert_eq!(target.addr.port(), 8080);
}

#[test]
fn a_request_goes_out_whole_and_a_sized_answer_comes_back() {
    let (url, server) =
        one_shot(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nX-Test: yes\r\n\r\nhello".to_vec());
    let headers = vec![("Authorization".to_string(), "Basic abc".to_string())];
    let reply = send(
        &parse_url(&format!("{url}/jmap")).unwrap(),
        "POST",
        &headers,
        b"{\"a\":1}",
        1024,
        Duration::from_secs(5),
    )
    .unwrap();
    assert_eq!(
        (reply.status, reply.body.as_slice(), reply.header("x-test")),
        (200, &b"hello"[..], Some("yes"))
    );
    let request = String::from_utf8(server.join().unwrap()).unwrap();
    assert!(
        request.starts_with("POST /jmap HTTP/1.1\r\nHost: 127.0.0.1:"),
        "{request}"
    );
    assert!(
        request.contains("Authorization: Basic abc\r\n")
            && request.contains("Content-Length: 7\r\n"),
        "{request}"
    );
    assert!(request.ends_with("\r\n\r\n{\"a\":1}"), "{request}");
}

#[test]
fn a_chunked_answer_and_one_that_ends_with_the_connection_are_read() {
    let (url, _s) = one_shot(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n4;ext=1\r\ndefg\r\n0\r\nTrailer: x\r\n\r\n".to_vec());
    assert_eq!(get(&url, 1024).unwrap().body, b"abcdefg");
    let (url, _s) = one_shot(b"HTTP/1.0 200 OK\r\n\r\nuntil the end".to_vec());
    assert_eq!(get(&url, 1024).unwrap().body, b"until the end");
}

#[test]
fn an_answer_over_its_cap_is_refused_in_every_form() {
    let (url, _s) = one_shot(b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\n0123456789".to_vec());
    assert_eq!(get(&url, 9).err(), Some(HttpError::TooLarge(9)));
    let (url, _s) = one_shot(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\n01234\r\n5\r\n56789\r\n0\r\n\r\n".to_vec());
    assert_eq!(get(&url, 9).err(), Some(HttpError::TooLarge(9)));
    let (url, _s) = one_shot(b"HTTP/1.0 200 OK\r\n\r\n0123456789".to_vec());
    assert_eq!(get(&url, 9).err(), Some(HttpError::TooLarge(9)));
    // A declared length of the size of memory reserves nothing.
    let (url, _s) =
        one_shot(b"HTTP/1.1 200 OK\r\nContent-Length: 99999999999999\r\n\r\nx".to_vec());
    assert_eq!(get(&url, 1 << 20).err(), Some(HttpError::TooLarge(1 << 20)));
}

#[test]
fn a_cut_answer_and_a_server_that_is_not_http_are_errors() {
    let (url, _s) = one_shot(b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nshort".to_vec());
    assert_eq!(
        get(&url, 1024).err(),
        Some(HttpError::Protocol("short-body"))
    );
    let (url, _s) = one_shot(b"SSH-2.0-OpenSSH\r\n".to_vec());
    assert_eq!(get(&url, 1024).err(), Some(HttpError::Protocol("not-http")));
    let (url, _s) = one_shot(Vec::new());
    assert!(get(&url, 1024).is_err());
    let (url, _s) =
        one_shot(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n".to_vec());
    assert_eq!(
        get(&url, 1024).err(),
        Some(HttpError::Protocol("chunk-size"))
    );
}

#[test]
fn a_status_with_a_body_is_an_answer_and_a_nobody_status_has_none() {
    let (url, _s) =
        one_shot(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 4\r\n\r\nnope".to_vec());
    let reply = get(&url, 1024).unwrap();
    assert_eq!((reply.status, reply.body.as_slice()), (401, &b"nope"[..]));
    let (url, _s) = one_shot(b"HTTP/1.1 204 No Content\r\n\r\n".to_vec());
    assert_eq!(get(&url, 1024).unwrap().body.len(), 0);
}

#[test]
fn a_head_that_is_endless_is_refused() {
    let mut endless = b"HTTP/1.1 200 OK\r\n".to_vec();
    for i in 0..5000 {
        endless.extend_from_slice(format!("X-{i}: {}\r\n", "v".repeat(40)).as_bytes());
    }
    let mut cursor = Cursor::new(endless);
    assert!(matches!(
        read_reply(&mut cursor, false, 1024),
        Err(HttpError::TooLarge(_))
    ));
}

#[test]
fn nothing_listening_is_a_connect_error_and_a_header_with_a_line_break_is_not_sent() {
    let target = parse_url("http://127.0.0.1:1/x").unwrap();
    assert!(matches!(
        send(&target, "GET", &[], &[], 10, Duration::from_secs(1)),
        Err(HttpError::Connect(_))
    ));
    let (url, _s) = one_shot(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n".to_vec());
    let bad = vec![("X-A".to_string(), "b\r\nX-Evil: 1".to_string())];
    assert_eq!(
        send(
            &parse_url(&url).unwrap(),
            "GET",
            &bad,
            &[],
            10,
            Duration::from_secs(1)
        )
        .err(),
        Some(HttpError::Protocol("bad-request-header"))
    );
}

#[test]
fn a_server_that_says_nothing_times_out() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (_until, over) = std::sync::mpsc::channel::<()>();
    let _keep = thread::spawn(move || {
        let (_stream, _) = listener.accept().unwrap();
        // until the test has ended
        let _ = over.recv_timeout(Duration::from_secs(120));
    });
    let started = std::time::Instant::now();
    let result = send(
        &parse_url(&url).unwrap(),
        "GET",
        &[],
        &[],
        10,
        Duration::from_millis(300),
    );
    assert!(matches!(result, Err(HttpError::Io(_))));
    assert!(started.elapsed() < Duration::from_secs(60));
}
