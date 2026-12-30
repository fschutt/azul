use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixListener,
    thread,
};

use super::*;
use crate::testkit::Scratch;

/// A server that reads one request head and answers with `answer`.
fn answering(scratch: &Scratch, answer: &'static [u8]) -> std::path::PathBuf {
    let path = scratch.path().join("c");
    let listener = UnixListener::bind(&path).unwrap();
    thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut line = String::new();
        while reader.read_line(&mut line).unwrap_or(0) > 0 && line != "\r\n" {
            line.clear();
        }
        let mut stream = stream;
        let _ = stream.write_all(answer);
    });
    path
}

#[test]
fn the_answer_with_a_length_is_read_whole() {
    let scratch = Scratch::new("client");
    let path = answering(&scratch, b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\nX-A: b\r\n\r\n{\"ok\":true}");
    let reply = get_of_all(&path, "/v1/health").unwrap();
    assert_eq!((reply.status, reply.header("x-a"), reply.json().unwrap()["ok"].as_bool()), (200, Some("b"), Some(true)));
}

#[test]
fn a_chunked_answer_and_an_answer_that_ends_with_the_connection_are_read_whole() {
    let scratch = Scratch::new("client-chunked");
    let path = answering(&scratch, b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2\r\nde\r\n0\r\n\r\n");
    assert_eq!(get_of_all(&path, "/").unwrap().text(), "abcde");
    let scratch = Scratch::new("client-close");
    let path = answering(&scratch, b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\nuntil the end");
    assert_eq!(get_of_all(&path, "/").unwrap().text(), "until the end");
}

/// Who has no place for a request answers without reading it.
#[test]
fn an_answer_from_before_the_request_was_read_counts() {
    let scratch = Scratch::new("client-early");
    let path = scratch.path().join("c");
    let listener = UnixListener::bind(&path).unwrap();
    thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let _ = stream.write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 4\r\n\r\nfull");
    });
    let reply = call(&path, "POST", "/", &[], &vec![b'a'; 4 << 20], Duration::from_secs(10)).unwrap();
    assert_eq!((reply.status, reply.text()), (503, "full".to_string()));
}

#[test]
fn an_answer_that_came_before_the_request_was_written_counts() {
    let scratch = Scratch::new("client-refused");
    let path = scratch.path().join("c");
    let listener = UnixListener::bind(&path).unwrap();
    let stream = connect(&path).unwrap();
    let (mut refusing, _) = listener.accept().unwrap();
    refusing.write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 4\r\n\r\nfull").unwrap();
    drop(refusing);
    let reply = call_on(stream, &path, "GET", "/", &[], &[], Duration::from_secs(10)).unwrap();
    assert_eq!((reply.status, reply.text().as_str()), (503, "full"));
    // Closed without a word: the sentence names the socket.
    let stream = connect(&path).unwrap();
    drop(listener.accept().unwrap());
    let error = call_on(stream, &path, "GET", "/", &[], &[], Duration::from_secs(10)).unwrap_err();
    assert!(error.contains(&path.display().to_string()), "{error}");
}

#[test]
fn a_socket_that_is_not_there_gives_a_sentence_that_names_it() {
    let scratch = Scratch::new("client-missing");
    let error = get_of_all(&scratch.path().join("absent"), "/").unwrap_err();
    assert!(error.contains("absent") && error.contains("is azrun running"), "{error}");
}

#[test]
fn an_answer_that_is_no_json_says_so() {
    let reply = Reply { status: 200, headers: vec![], body: b"plain".to_vec() };
    assert!(reply.json().unwrap_err().contains("not JSON"));
}
