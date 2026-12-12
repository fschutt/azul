//! The event stream: chunks, events, and a stream over a socket of this computer.

use std::{
    io::{Read, Write},
    net::TcpListener,
    thread,
};

use super::*;

fn feed_all(chunks: &[&[u8]]) -> (Vec<u8>, bool) {
    let mut dechunk = Dechunk::default();
    let mut out = Vec::new();
    for part in chunks {
        dechunk.feed(part, &mut out).unwrap();
    }
    (out, dechunk.is_done())
}

#[test]
fn chunks_are_decoded_however_the_bytes_are_cut() {
    let whole = b"5\r\nhello\r\n6;ext=1\r\n world\r\n0\r\n\r\n";
    let (all, done) = feed_all(&[whole]);
    assert_eq!((all.as_slice(), done), (b"hello world".as_slice(), true));
    // The same bytes one at a time.
    let singles: Vec<&[u8]> = whole.chunks(1).collect();
    let (each, done) = feed_all(&singles);
    assert_eq!((each.as_slice(), done), (b"hello world".as_slice(), true));
    // A body that is not over yet is not done.
    let (part, done) = feed_all(&[b"4\r\nab"]);
    assert_eq!((part.as_slice(), done), (b"ab".as_slice(), false));
}

#[test]
fn a_size_that_is_no_number_and_a_size_line_without_end_are_errors() {
    let mut dechunk = Dechunk::default();
    assert!(dechunk.feed(b"zz\r\nabc", &mut Vec::new()).is_err());
    let mut dechunk = Dechunk::default();
    assert!(dechunk.feed(&[b'1'; 100], &mut Vec::new()).is_err());
}

#[test]
fn events_are_cut_at_the_empty_line_with_their_name_and_their_lines_of_data() {
    let mut parser = SseParser::default();
    let events = parser
        .feed(b": a comment\r\nevent: state\r\ndata: {\"a\":1}\r\n\r\nevent: ping\ndata: {\"interval\":30}\n\ndata: one\ndata: two\n\n")
        .unwrap();
    assert_eq!(
        events,
        vec![
            SseEvent { name: String::from("state"), data: String::from("{\"a\":1}") },
            SseEvent { name: String::from("ping"), data: String::from("{\"interval\":30}") },
            SseEvent { name: String::from("message"), data: String::from("one\ntwo") },
        ]
    );
    // An event that is cut in the middle waits for the rest.
    let mut parser = SseParser::default();
    assert!(parser.feed(b"event: state\ndata: {\"x\"").unwrap().is_empty());
    let rest = parser.feed(b":2}\n\n").unwrap();
    assert_eq!(rest, vec![SseEvent { name: String::from("state"), data: String::from("{\"x\":2}") }]);
    // A line of no data is no event.
    assert!(SseParser::default().feed(b"event: state\n\n").unwrap().is_empty());
}

#[test]
fn a_line_and_an_event_that_are_far_too_long_are_refused() {
    let mut parser = SseParser::default();
    assert!(parser.feed(&vec![b'x'; MAX_LINE + 1]).is_err());
    let mut parser = SseParser::default();
    let long = format!("data: {}\n", "y".repeat(MAX_LINE - 100));
    let mut result = Ok(Vec::new());
    for _ in 0..(MAX_EVENT / (MAX_LINE - 100) + 2) {
        result = parser.feed(long.as_bytes());
        if result.is_err() {
            break;
        }
    }
    assert!(result.is_err(), "the sum of the lines of one event is capped");
}

#[test]
fn only_a_state_change_that_names_the_account_with_a_type_is_a_change() {
    let change = r#"{"@type":"StateChange","changed":{"u1":{"Email":"s2","Mailbox":"s9"}}}"#;
    assert!(changes_account(change, "u1"));
    assert!(!changes_account(change, "u2"), "another account's change");
    assert!(!changes_account(r#"{"@type":"StateChange","changed":{"u1":{}}}"#, "u1"), "no type");
    assert!(!changes_account(r#"{"@type":"Ping","changed":{"u1":{"Email":"s"}}}"#, "u1"));
    assert!(!changes_account("not json", "u1"));
}

/// A server on this computer that answers one request with `head` and then `body`, in the pieces and with the
/// pauses given, and closes (or not). Returns its port and what the client wrote.
fn serve(head: &'static str, pieces: Vec<(u64, &'static str)>, close: bool) -> (u16, thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = thread::spawn(move || {
        let (mut tcp, _) = listener.accept().unwrap();
        let mut request = Vec::new();
        let mut buf = [0u8; 1024];
        while !request.windows(4).any(|w| w == b"\r\n\r\n") {
            let n = tcp.read(&mut buf).unwrap();
            if n == 0 {
                break;
            }
            request.extend_from_slice(&buf[..n]);
        }
        tcp.write_all(head.as_bytes()).unwrap();
        for (pause, piece) in pieces {
            thread::sleep(Duration::from_millis(pause));
            if tcp.write_all(piece.as_bytes()).is_err() {
                break;
            }
        }
        if !close {
            // Held open until the client is gone.
            let mut rest = [0u8; 16];
            let _ = tcp.read(&mut rest);
        }
        String::from_utf8_lossy(&request).into_owned()
    });
    (port, handle)
}

fn leak(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

fn address(port: u16) -> Address {
    jmap::parse_address(&format!("http://127.0.0.1:{port}/jmap/eventsource/?types=Email&closeafter=no&ping=30")).unwrap()
}

const OK: &str = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n";
const STATE: &str = "event: state\ndata: {\"@type\":\"StateChange\",\"changed\":{\"u1\":{\"Email\":\"s5\"}}}\n\n";

fn chunk(text: &str) -> String {
    format!("{:x}\r\n{text}\r\n", text.len())
}

#[test]
fn the_stream_says_changed_when_the_server_says_so_and_quiet_when_it_does_not() {
    let ping = leak(chunk("event: ping\ndata: {\"interval\":30}\n\n"));
    let state = leak(chunk(STATE));
    let (port, server) = serve(OK, vec![(50, ping), (700, state)], false);
    let mut stream = EventStream::open(&address(port), "Basic abc", "u1", None, None).unwrap();
    // A ping and then a quiet time: nothing changed.
    assert_eq!(stream.wait(Duration::from_millis(400)).unwrap(), Said::Quiet);
    // The state change comes later in the same connection.
    assert_eq!(stream.wait(Duration::from_secs(5)).unwrap(), Said::Changed);
    drop(stream);
    let request = server.join().unwrap();
    assert!(request.starts_with("GET /jmap/eventsource/?types=Email&closeafter=no&ping=30 HTTP/1.1\r\n"), "{request}");
    assert!(request.contains("Authorization: Basic abc\r\n") && request.contains("Accept: text/event-stream\r\n"), "{request}");
}

#[test]
fn a_change_of_another_account_is_no_change() {
    let other = leak(chunk(&STATE.replace("u1", "u2")));
    let (port, _server) = serve(OK, vec![(10, other)], false);
    let mut stream = EventStream::open(&address(port), "Basic abc", "u1", None, None).unwrap();
    assert_eq!(stream.wait(Duration::from_millis(500)).unwrap(), Said::Quiet);
}

#[test]
fn a_body_that_is_not_in_chunks_runs_to_the_end_of_the_connection() {
    let (port, _server) = serve(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\n\r\n",
        vec![(10, STATE)],
        false,
    );
    let mut stream = EventStream::open(&address(port), "Bearer t", "u1", None, None).unwrap();
    assert_eq!(stream.wait(Duration::from_secs(5)).unwrap(), Said::Changed);
}

#[test]
fn an_event_that_came_with_the_head_is_not_lost() {
    let head = leak(format!("{OK}{}", chunk(STATE)));
    let (port, _server) = serve(head, Vec::new(), false);
    let mut stream = EventStream::open(&address(port), "Bearer t", "u1", None, None).unwrap();
    assert_eq!(stream.wait(Duration::from_secs(5)).unwrap(), Said::Changed);
}

#[test]
fn a_server_that_closes_the_stream_is_an_error_and_so_is_one_that_refuses_or_sends_something_else() {
    // The last chunk may come with the head or after it: either way the stream is over.
    let (port, _server) = serve(OK, vec![(10, "0\r\n\r\n")], true);
    let ended = EventStream::open(&address(port), "Bearer t", "u1", None, None).and_then(|mut s| s.wait(Duration::from_secs(5)));
    assert!(matches!(ended, Err(SyncError::Connect(_))), "{ended:?}");
    // A server that closes the connection without a last chunk.
    let (port, _server) = serve(OK, Vec::new(), true);
    let ended = EventStream::open(&address(port), "Bearer t", "u1", None, None).and_then(|mut s| s.wait(Duration::from_secs(5)));
    assert!(matches!(ended, Err(SyncError::Connect(_))), "{ended:?}");
    let (port, _server) = serve("HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n", Vec::new(), true);
    assert!(matches!(EventStream::open(&address(port), "Bearer bad", "u1", None, None), Err(SyncError::Auth(_))));
    let (port, _server) = serve("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n", Vec::new(), true);
    assert!(matches!(EventStream::open(&address(port), "Bearer t", "u1", None, None), Err(SyncError::Protocol(_))));
}

#[test]
fn a_sign_in_with_a_line_break_is_not_sent() {
    // Nothing listens: the check comes before the connection.
    let address = jmap::parse_address("http://127.0.0.1:1/x").unwrap();
    let refused = EventStream::open(&address, "Bearer a\r\nX-Evil: 1", "u1", None, None);
    assert!(matches!(refused, Err(SyncError::Protocol(_))));
}

#[test]
fn a_stream_that_says_nothing_for_too_long_is_given_up_and_one_that_pings_is_not() {
    let ping = leak(chunk("event: ping\ndata: {\"interval\":30}\n\n"));
    let (port, _server) = serve(OK, vec![(150, ping), (150, ping), (150, ping)], false);
    let mut stream = EventStream::open(&address(port), "Bearer t", "u1", None, None).unwrap();
    stream.silent_after = Duration::from_millis(400);
    // The pings come before the limit: the waits are quiet.
    assert_eq!(stream.wait(Duration::from_millis(300)).unwrap(), Said::Quiet);
    assert_eq!(stream.wait(Duration::from_millis(300)).unwrap(), Said::Quiet);
    // The pings stopped: after the limit the wait is an error, not quiet.
    let mut verdict = Ok(Said::Quiet);
    for _ in 0..10 {
        verdict = stream.wait(Duration::from_millis(200));
        if verdict.is_err() {
            break;
        }
    }
    assert!(matches!(verdict, Err(SyncError::Connect(_))), "{verdict:?}");
}
