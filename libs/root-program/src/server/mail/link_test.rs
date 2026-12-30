use std::{
    net::TcpListener,
    thread::{self, JoinHandle},
};

use azlin_known::Why;

use super::*;

const MAIL: u32 = 998;

/// Something that listens on a port of its own, gives one answer, and keeps what it got.
fn listens(answer: &'static str) -> (SocketAddr, JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let at = listener.local_addr().unwrap();
    let got = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut got = Vec::new();
        let mut piece = [0; 1024];
        // a request of the test ends with `}`
        while !got.ends_with(b"}") {
            match stream.read(&mut piece) {
                Ok(0) | Err(_) => break,
                Ok(read) => got.extend_from_slice(&piece[..read]),
            }
        }
        // drop: a program that hung up does not want the answer
        let _ = stream.write_all(answer.as_bytes());
        String::from_utf8(got).unwrap()
    });
    (at, got)
}

fn post(to: SocketAddr, end: &dyn Fn(SocketAddr, SocketAddr) -> Read<OtherEnd>) -> Posted {
    Link { to, user: MAIL, other_end: end, patience: PATIENCE }.post("/jmap", "Basic c2VjcmV0", b"{\"a\":1}")
}

fn held(_: SocketAddr, _: SocketAddr) -> Read<OtherEnd> {
    Read::Known(OtherEnd::User(MAIL))
}

#[test]
fn the_mail_server_gets_the_request_and_its_answer_comes_back() {
    let (at, got) = listens("HTTP/1.1 200 OK\r\nContent-Length: 7\r\nX: y\r\n\r\n{\"b\":2}");
    assert_eq!(post(at, &held), Posted::Answer(Zeroizing::new(b"{\"b\":2}".to_vec())));
    let got = got.join().unwrap();
    assert!(got.starts_with("POST /jmap HTTP/1.0\r\n") && got.ends_with("\r\nContent-Length: 7\r\nConnection: close\r\n\r\n{\"a\":1}"), "{got}");
}

#[test]
fn nobody_else_gets_a_single_byte() {
    for (end, no) in [
        (Read::Known(OtherEnd::User(1000)), No::OtherProgram),
        // root is no mail server either
        (Read::Known(OtherEnd::User(0)), No::OtherProgram),
        (Read::NotKnown(Why::Unreadable), No::ListenerNotKnown),
        (Read::NotThere, No::NotUp),
    ] {
        let (at, got) = listens("HTTP/1.1 200 OK\r\n\r\n{}");
        assert_eq!(post(at, &|_, _| end), Posted::No(no));
        assert_eq!(got.join().unwrap(), "", "{no:?}");
    }
}

#[test]
fn a_connection_that_nobody_has_taken_yet_is_waited_for() {
    let (at, got) = listens("HTTP/1.1 200 OK\r\n\r\n{}");
    let asked = std::cell::Cell::new(0);
    let end = |_, _| {
        asked.set(asked.get() + 1);
        Read::Known(if asked.get() < 3 { OtherEnd::Waits } else { OtherEnd::User(MAIL) })
    };
    assert_eq!(post(at, &end), Posted::Answer(Zeroizing::new(b"{}".to_vec())));
    assert_eq!(asked.get(), 3);
    got.join().unwrap();
}

#[test]
fn an_answer_that_never_ends_is_given_up() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let to = listener.local_addr().unwrap();
    let drips = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        // one byte at a time, until the other side is gone
        while stream.write_all(b"H").is_ok() {
            thread::sleep(Duration::from_millis(10));
        }
    });
    let link = Link { to, user: MAIL, other_end: &held, patience: Duration::from_millis(300) };
    assert_eq!(link.post("/jmap", "Basic c2VjcmV0", b"{}"), Posted::NotKnown);
    drips.join().unwrap();
}

#[test]
fn an_answer_that_is_not_whole_leaves_it_open_what_was_done() {
    for (answer, posted) in [
        ("", Posted::NotKnown),
        ("HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\n{\"b\":", Posted::NotKnown),
        ("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n{}\r\n0\r\n\r\n", Posted::NotKnown),
        ("HTTP/1.1 500 Oh\r\n\r\n{}", Posted::NotKnown),
        ("SSH-2.0-x\r\n\r\n", Posted::NotKnown),
        ("HTTP/1.1 401 No\r\n\r\n", Posted::No(No::NotLetIn)),
    ] {
        let (at, got) = listens(answer);
        assert_eq!(post(at, &held), posted, "{answer}");
        got.join().unwrap();
    }
    // nobody listens
    assert_eq!(post(azul_testroom::closed_address(), &held), Posted::No(No::NotUp));
}
