use super::*;
use crate::scratch::Scratch;

use std::{
    fs,
    io::{Read, Write},
    net::TcpListener,
    path::Path,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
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

/// Needs the network: `cargo test -p azlin-azci --features real-network-tests the_strict_client`.
#[test]
#[cfg_attr(not(feature = "real-network-tests"), ignore = "needs the network: cargo test -p azlin-azci --features real-network-tests")]
fn the_strict_client_reaches_the_tool_store() {
    let reply = send(&Call { method: "GET", url: "https://tools.azlin.io/v1/index.json", headers: &[], body: None, seconds: 30, most: 8 << 20, redirects: 0 }).unwrap();
    assert_eq!(reply.status, 200);
    assert!(String::from_utf8_lossy(&reply.body).trim_start().starts_with('{'));
}

/// Needs the network: a host with no hybrid group is refused, with its name and the groups it would need.
#[test]
#[cfg_attr(not(feature = "real-network-tests"), ignore = "needs the network: cargo test -p azlin-azci --features real-network-tests")]
fn the_strict_client_refuses_a_host_that_has_no_hybrid_group() {
    let why = send(&Call { method: "GET", url: "https://archive.ubuntu.com/ubuntu/dists/noble/Release", headers: &[], body: None, seconds: 30, most: 1 << 20, redirects: 0 }).err().expect("refused");
    assert!(why.contains("archive.ubuntu.com"), "{why}");
}

/// A server that keeps a connection open and answers every request on it, and counts the connections it accepted.
fn keep_alive_server() -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v2/x", listener.local_addr().unwrap());
    let accepted = Arc::new(AtomicUsize::new(0));
    let count = accepted.clone();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            count.fetch_add(1, Ordering::SeqCst);
            thread::spawn(move || {
                let mut text = String::new();
                loop {
                    let mut buffer = [0u8; 4096];
                    let n = stream.read(&mut buffer).unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    text.push_str(&String::from_utf8_lossy(&buffer[..n]));
                    while let Some(end) = text.find("\r\n\r\n") {
                        text.drain(..end + 4);
                        if stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nhi").is_err() {
                            return;
                        }
                    }
                }
            });
        }
    });
    (url, accepted)
}

#[test]
fn a_client_keeps_its_connection_for_the_next_request_and_every_request_leaves_a_line() {
    let (url, accepted) = keep_alive_server();
    let folder = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-https-client-{}", std::process::id())));
    let _ = fs::remove_dir_all(&folder);
    let log = folder.join("http.log");
    let call = Call { method: "GET", url: &url, headers: &[], body: None, seconds: 5, most: 1 << 20, redirects: 0 };
    let client = Client::new(0).logged(log.clone());
    for _ in 0..3 {
        assert_eq!(client.send(&call).unwrap().body, b"hi");
    }
    assert_eq!(accepted.load(Ordering::SeqCst), 1, "three requests of one client share one connection");
    let text = fs::read_to_string(&log).unwrap();
    let lines: Vec<Vec<&str>> = text.lines().map(|l| l.split('\t').collect()).collect();
    assert_eq!(lines.iter().map(|l| (l[1], l[2])).collect::<Vec<_>>(), [("200", "new"), ("200", "reused"), ("200", "reused")]);
    assert!(lines.iter().all(|l| l[7] == "GET" && l[8] == "/v2/x" && l.len() == 11 && l[10] == "-"));
    let port = url.split(':').nth(2).unwrap().split('/').next().unwrap();
    assert_eq!(lines.iter().map(|l| l[9]).collect::<Vec<_>>(), [format!("127.0.0.1:{port}").as_str(), "-", "-"], "a new connection names the address it tried");
    let sum = tally(&text);
    assert_eq!((sum.requests, sum.opened, sum.failed), (3, 1, 0));
    assert!(sum.first_byte_ms > 0.0 && sum.slowest_first_byte_ms <= sum.first_byte_ms);
    // a request sent with the free function makes an agent for itself: its connection is its own
    send(&call).unwrap();
    send(&call).unwrap();
    assert_eq!(accepted.load(Ordering::SeqCst), 3);
    let _ = fs::remove_dir_all(&folder);
}

#[test]
fn a_request_that_got_no_answer_is_a_line_with_status_zero_and_the_tally_leaves_out_cut_lines() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v2/x", listener.local_addr().unwrap());
    drop(listener);
    let folder = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-https-failed-{}", std::process::id())));
    let _ = fs::remove_dir_all(&folder);
    let client = Client::new(0).logged(folder.join("http.log"));
    let call = Call { method: "GET", url: &url, headers: &[], body: None, seconds: 2, most: 1 << 20, redirects: 0 };
    assert!(client.send(&call).is_err());
    let text = fs::read_to_string(folder.join("http.log")).unwrap();
    let first: Vec<&str> = text.lines().next().unwrap().split('\t').collect();
    assert_eq!(first[1], "0");
    assert_eq!(first.len(), 11);
    assert_eq!(first[9], url.trim_start_matches("http://").trim_end_matches("/v2/x"), "the line names the address that was tried");
    assert!(first[10] != "-" && !first[10].is_empty(), "the line names why the request got no answer: {}", first[10]);
    let sum = tally(&format!("{text}12\t200\tnew\n1\t200\treused\t1.0\t2.0\t3.0\t4.0\tGET\t/\n"));
    // the first line made a connection that was refused: an attempt to connect counts as a connection made for the request
    assert_eq!((sum.requests, sum.failed, sum.opened), (2, 1, 1));
    assert_eq!(tally("").requests, 0);
    let _ = fs::remove_dir_all(&folder);
}

#[test]
fn it_follows_what_the_person_has_blocked() {
    azlin_trust::testing::follows_the_shared_config(module_path!(), "it_follows_what_the_person_has_blocked", || Client::new(0).agents.unreadable().is_none());
}
