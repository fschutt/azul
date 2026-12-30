//! A peer that is slow or that opens too many connections costs this server no more than its limits.

use std::time::{Duration, Instant};

use azinit::util::serve::ConnLimits;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::{take_connections, Limits, TokRequest};

const SHORT: Duration = Duration::from_millis(200);
/// How long a test waits for something that comes after [`SHORT`].
const LONG: Duration = Duration::from_secs(20);

/// A server that answers "ok" to everything, held to `connections` at once. Its address.
async fn server(connections: usize) -> std::net::SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
    let at = listener.local_addr().expect("its address");
    let limits = Limits {
        conn: ConnLimits::http1(SHORT, LONG),
        body: SHORT,
        connections,
    };
    let answer = |_: TokRequest| async { azlin_token::Response::text(200, "ok", "text/plain") };
    tokio::spawn(take_connections(listener, answer, limits));
    at
}

/// What the server says until it closes the connection, and how long that took.
async fn until_closed(stream: &mut TcpStream) -> (String, Duration) {
    let since = Instant::now();
    let mut said = Vec::new();
    // a connection that was cut ends in an error, which is an end too
    let read = tokio::time::timeout(LONG, stream.read_to_end(&mut said)).await;
    assert!(read.is_ok(), "the server holds the connection open");
    (String::from_utf8_lossy(&said).into_owned(), since.elapsed())
}

#[tokio::test]
async fn a_slow_head_ends_after_its_limit() {
    let at = server(8).await;
    // no byte at all, and a head that never ends
    for sent in ["", "GET /health HTTP/1.1\r\nhost: x\r\n"] {
        let mut slow = TcpStream::connect(at).await.expect("connected");
        slow.write_all(sent.as_bytes()).await.expect("sent");
        let (said, took) = until_closed(&mut slow).await;
        assert!(took >= SHORT / 2, "{sent:?}: closed after {took:?}");
        assert!(!said.contains("200"), "{sent:?}: {said}");
    }
    let mut quick = TcpStream::connect(at).await.expect("connected");
    let whole = "GET /health HTTP/1.1\r\nhost: x\r\nconnection: close\r\n\r\n";
    quick.write_all(whole.as_bytes()).await.expect("sent");
    let (said, _) = until_closed(&mut quick).await;
    assert!(said.starts_with("HTTP/1.1 200"), "{said}");
}

#[tokio::test]
async fn a_body_that_never_ends_is_answered_after_its_limit() {
    let at = server(8).await;
    let mut slow = TcpStream::connect(at).await.expect("connected");
    let head = "POST /x HTTP/1.1\r\nhost: x\r\nconnection: close\r\ncontent-length: 10\r\n\r\nabc";
    slow.write_all(head.as_bytes()).await.expect("sent");
    let (said, _) = until_closed(&mut slow).await;
    assert!(said.starts_with("HTTP/1.1 408"), "{said}");
}

#[tokio::test]
async fn a_connection_too_many_is_closed_at_once_and_a_free_place_is_taken_again() {
    let at = server(1).await;
    let first = TcpStream::connect(at).await.expect("connected");
    // the first has its place once the second is closed for it
    let mut second = TcpStream::connect(at).await.expect("connected");
    let (said, _) = until_closed(&mut second).await;
    assert_eq!(said, "");
    drop(first);
    let since = Instant::now();
    loop {
        let mut third = TcpStream::connect(at).await.expect("connected");
        let whole = "GET /health HTTP/1.1\r\nhost: x\r\nconnection: close\r\n\r\n";
        let _ = third.write_all(whole.as_bytes()).await;
        let (said, _) = until_closed(&mut third).await;
        if said.starts_with("HTTP/1.1 200") {
            break;
        }
        assert!(since.elapsed() < LONG, "the place stays taken");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}
