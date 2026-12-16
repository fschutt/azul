use super::*;

use std::{
    io::{Read, Write},
    net::TcpListener,
    thread,
};

/// A server on this machine that answers each connection with `answer` and keeps what it read.
fn serve(answer: &'static str) -> (String, thread::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1/x", listener.local_addr().unwrap());
    let handle = thread::spawn(move || {
        let mut seen = Vec::new();
        let (mut stream, _) = listener.accept().unwrap();
        // the head and the body can come in two pieces: read until the body is whole
        let mut text = String::new();
        loop {
            let mut buffer = [0u8; 4096];
            let n = stream.read(&mut buffer).unwrap();
            text.push_str(&String::from_utf8_lossy(&buffer[..n]));
            if n == 0 {
                break;
            }
            let Some(end) = text.find("\r\n\r\n") else { continue };
            let wanted = text
                .to_ascii_lowercase()
                .lines()
                .find_map(|line| line.strip_prefix("content-length: ").and_then(|n| n.trim().parse::<usize>().ok()))
                .unwrap_or(0);
            if text.len() >= end + 4 + wanted {
                break;
            }
        }
        seen.push(text);
        stream.write_all(answer.as_bytes()).unwrap();
        seen
    });
    (url, handle)
}

fn call<'a>(method: &'a str, url: &'a str, headers: &'a [(&'a str, String)], body: Option<&'a [u8]>) -> Call<'a> {
    Call { method, url, headers, body, seconds: 10, most: 1 << 16, redirects: 0 }
}

#[test]
fn a_get_sends_its_headers_and_reads_status_and_retry_after() {
    let (url, seen) = serve("HTTP/1.1 429 Too Many Requests\r\nRetry-After: 7\r\nContent-Length: 2\r\nConnection: close\r\n\r\nno");
    let headers = [("Range", "bytes=1-5".to_string())];
    let reply = send(&call("GET", &url, &headers, None)).unwrap();
    assert_eq!((reply.status, reply.retry_after, reply.body.as_slice()), (429, Some(7), &b"no"[..]));
    let request = seen.join().unwrap().remove(0).to_ascii_lowercase();
    assert!(request.starts_with("get /v1/x http/1.1"), "{request}");
    assert!(request.contains("range: bytes=1-5"), "{request}");
}

#[test]
fn a_post_sends_its_body() {
    let (url, seen) = serve("HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
    let headers = [("Content-Type", "application/json".to_string())];
    let reply = send(&call("POST", &url, &headers, Some(b"{\"a\":1}"))).unwrap();
    assert_eq!((reply.status, reply.body.as_slice()), (200, &b"ok"[..]));
    let request = seen.join().unwrap().remove(0);
    assert!(request.starts_with("POST /v1/x HTTP/1.1"), "{request}");
    assert!(request.ends_with("{\"a\":1}"), "{request}");
}

#[test]
fn an_answer_that_is_longer_than_the_most_is_refused_and_a_method_that_is_not_sent_says_so() {
    let (url, _seen) = serve("HTTP/1.1 200 OK\r\nContent-Length: 10\r\nConnection: close\r\n\r\n0123456789");
    let mut limited = call("GET", &url, &[], None);
    limited.most = 4;
    let why = send(&limited).err().unwrap();
    assert!(why.contains("at most 4 bytes"), "{why}");
    assert_eq!(send(&call("TRACE", &url, &[], None)).err().unwrap(), "a TRACE request is not sent");
}

/// Needs the network: `cargo test ... -- --ignored the_strict_client_reaches_the_tool_store`.
#[test]
#[ignore]
fn the_strict_client_reaches_the_tool_store() {
    let reply = send(&Call { method: "GET", url: "https://tools.azlin.io/v1/index.json", headers: &[], body: None, seconds: 30, most: 8 << 20, redirects: 0 }).unwrap();
    assert_eq!(reply.status, 200);
    assert!(String::from_utf8_lossy(&reply.body).trim_start().starts_with('{'));
}

/// Needs the network: a host with no hybrid group is refused, with its name and the groups it would need.
#[test]
#[ignore]
fn the_strict_client_refuses_a_host_that_has_no_hybrid_group() {
    let why = send(&Call { method: "GET", url: "https://archive.ubuntu.com/ubuntu/dists/noble/Release", headers: &[], body: None, seconds: 30, most: 1 << 20, redirects: 0 }).err().expect("refused");
    assert!(why.contains("archive.ubuntu.com"), "{why}");
}
