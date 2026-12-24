use std::{
    io::{BufRead, Read},
    net::TcpListener,
    sync::Mutex,
    thread,
};

use super::*;
use crate::functions::reach::tests::hello;

/// `v3:door` in base64.
const LOGIN: &str = "Proxy-Authorization: Basic djM6ZG9vcg==";

struct Rig {
    desk: Desk,
    refused: Arc<Mutex<Vec<Refused>>>,
    asked: Arc<Mutex<Vec<String>>>,
}

/// A door whose version 3 may go to `api.example.org`, which is the listener at `port` of this computer, and to `inside.example.org`, which
/// leads to a private address.
fn rig(port: u16) -> Rig {
    let (refused, asked) = (Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(Vec::new())));
    let (said, names) = (Arc::clone(&refused), Arc::clone(&asked));
    let desk = Desk {
        login: Arc::new(|user, password| (password == "door").then(|| Some(crate::outside::doors::Caller { version: user.strip_prefix('v')?.parse().ok()?, started: crate::server::Stands::OnSite })).flatten()),
        listed: Arc::new(|version, host| match (version, host) {
            (3, "api.example.org" | "inside.example.org" | "gone.example.org") => Listed::Yes,
            (3, _) => Listed::No,
            _ => Listed::OldVersion,
        }),
        connect: Arc::new(move |host: &str, to: u16, wait: Duration| {
            names.lock().unwrap().push(format!("{host}:{to}"));
            match host {
                "inside.example.org" => Err(NoWay::NotPublic { host: host.to_string(), address: [169, 254, 169, 254].into(), what: "link-local" }),
                "gone.example.org" => Err(NoWay::NoAddress { host: host.to_string() }),
                _ => TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), wait).map_err(|_| NoWay::Silent { host: host.to_string(), port: to }),
            }
        }),
        refused: Arc::new(move |one| said.lock().unwrap().push(one.clone())),
    };
    Rig { desk, refused, asked }
}

fn open(desk: &Desk) -> (UnixStream, thread::JoinHandle<()>) {
    let (stream, other) = UnixStream::pair().unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    let desk = desk.clone();
    (stream, thread::spawn(move || serve(&other, &Guest::alone(), &desk)))
}

/// The answer to one request, to the end of the connection.
fn ask(desk: &Desk, request: &[u8]) -> String {
    let (mut stream, serving) = open(desk);
    stream.write_all(request).unwrap();
    stream.shutdown(std::net::Shutdown::Write).unwrap();
    let mut answer = Vec::new();
    if let Err(error) = stream.read_to_end(&mut answer) {
        // A door that closes before it has read everything resets the connection, behind its answer.
        assert_eq!(error.kind(), io::ErrorKind::ConnectionReset);
    }
    serving.join().unwrap();
    String::from_utf8(answer).unwrap()
}

fn connect(target: &str) -> String {
    format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n{LOGIN}\r\n\r\n")
}

#[test]
fn bytes_go_both_ways_to_a_host_of_the_list_also_the_ones_that_came_with_the_request() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let rig = rig(listener.local_addr().unwrap().port());
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut got = Vec::new();
        stream.read_to_end(&mut got).unwrap();
        stream.write_all(b"thanks").unwrap();
        got
    });
    let said = [hello(Some("api.example.org")), b"and more".to_vec()].concat();
    assert_eq!(ask(&rig.desk, &[connect("API.Example.org.:443").as_bytes(), &said].concat()), "HTTP/1.1 200 Connection established\r\n\r\nthanks");
    assert_eq!(server.join().unwrap(), said);
    assert_eq!(*rig.asked.lock().unwrap(), ["api.example.org:443"]);
    assert!(rig.refused.lock().unwrap().is_empty());
}

/// A server can answer for many names: the one in the TLS has to be the one of the list.
#[test]
fn nothing_goes_to_the_host_when_the_tls_is_for_another_one() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let rig = rig(listener.local_addr().unwrap().port());
    for (said, no) in [
        (hello(Some("evil.example.org")), No::OtherName(Some("evil.example.org".to_string()))),
        (hello(None), No::OtherName(None)),
        (b"GET / HTTP/1.1\r\nHost: evil.example.org\r\n\r\n".to_vec(), No::NotTls),
    ] {
        assert_eq!(ask(&rig.desk, &[connect("api.example.org:443").as_bytes(), &said].concat()), "HTTP/1.1 200 Connection established\r\n\r\n");
        let (mut host, _) = listener.accept().unwrap();
        assert_eq!(host.read(&mut [0u8; 8]).unwrap(), 0, "the host hears nothing");
        assert_eq!(*rig.refused.lock().unwrap().last().unwrap(), Refused { version: 3, host: "api.example.org".to_string(), no });
    }
}

#[test]
fn everything_else_is_refused_and_named() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let rig = rig(listener.local_addr().unwrap().port());
    for (request, status, kind) in [
        (connect("other.example.org:443"), "403 ", Kind::NotListed),
        (connect("127.0.0.1:443"), "403 ", Kind::NotListed),
        (connect("[::1]:443"), "403 ", Kind::NotListed),
        (connect("169.254.169.254:443"), "403 ", Kind::NotListed),
        (connect("api.example.org:25"), "403 ", Kind::Port),
        (connect("inside.example.org:443"), "403 ", Kind::NotPublic),
        (connect("gone.example.org:443"), "502 ", Kind::NoAddress),
        (connect("api.example.org"), "400 ", Kind::NotUnderstood),
        (connect("api.example.org:99999"), "400 ", Kind::NotUnderstood),
        (connect("a b:443"), "400 ", Kind::NotUnderstood),
        (connect("api.example.org:443").replace("HTTP/1.1", "SPEAK/9"), "400 ", Kind::NotUnderstood),
        (format!("GET http://api.example.org/ HTTP/1.1\r\n{LOGIN}\r\n\r\n"), "405 ", Kind::NotConnect),
        (connect("api.example.org:443").replace("djM6ZG9vcg==", "djQ6ZG9vcg=="), "403 ", Kind::OldVersion),
    ] {
        let answer = ask(&rig.desk, request.as_bytes());
        assert!(answer.starts_with(&format!("HTTP/1.1 {status}")) && answer.contains("\r\nConnection: close\r\n"), "{request:?}: {answer}");
        assert_eq!(rig.refused.lock().unwrap().last().unwrap().no.kind(), kind, "{request:?}");
    }
    // Only the names of the list were looked up, and an address of the inside is not told to the app.
    assert_eq!(*rig.asked.lock().unwrap(), ["inside.example.org:443", "gone.example.org:443"]);
    assert!(!ask(&rig.desk, connect("inside.example.org:443").as_bytes()).contains("169.254"));
    assert!(listener.accept().is_err(), "nobody was connected");
}

#[test]
fn a_program_that_waits_to_be_asked_signs_in_on_the_same_connection() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let rig = rig(listener.local_addr().unwrap().port());
    let (mut stream, serving) = open(&rig.desk);
    let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
    stream.write_all(b"CONNECT api.example.org:443 HTTP/1.1\r\n\r\n").unwrap();
    let (mut head, mut length) = (Vec::new(), 0);
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        if let Some(value) = line.strip_prefix("Content-Length: ") {
            length = value.trim().parse().unwrap();
        }
        if line == "\r\n" {
            break;
        }
        head.push(line);
    }
    assert!(head[0].starts_with("HTTP/1.1 407 ") && head.iter().any(|line| line.starts_with("Proxy-Authenticate: Basic ")), "{head:?}");
    let mut body = vec![0u8; length];
    reader.read_exact(&mut body).unwrap();
    stream.write_all(connect("api.example.org:443").as_bytes()).unwrap();
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    assert_eq!(line, "HTTP/1.1 200 Connection established\r\n");
    drop((stream, reader));
    serving.join().unwrap();
    assert!(rig.refused.lock().unwrap().is_empty(), "it is no refusal, and a stranger writes nothing into the log");
}

#[test]
fn who_never_signs_in_and_who_never_ends_is_sent_away() {
    let rig = rig(1);
    let without = "CONNECT api.example.org:443 HTTP/1.1\r\n\r\n";
    let answer = ask(&rig.desk, without.repeat(MOST_ASKED + 2).as_bytes());
    assert_eq!(answer.matches("HTTP/1.1 407 ").count(), MOST_ASKED);
    for login in ["Basic djM6d3Jvbmc=", "Basic %%%", "Basic", "Bearer djM6ZG9vcg=="] {
        assert!(ask(&rig.desk, connect("api.example.org:443").replace("Basic djM6ZG9vcg==", login).as_bytes()).starts_with("HTTP/1.1 407 "), "{login}");
    }
    assert!(ask(&rig.desk, format!("CONNECT api.example.org:443 HTTP/1.1\r\nX: {}", "a".repeat(MOST_HEAD)).as_bytes()).starts_with("HTTP/1.1 400 "));
    assert_eq!(ask(&rig.desk, b"CONNECT api.exa"), "", "it left in the middle");
    assert!(rig.asked.lock().unwrap().is_empty() && rig.refused.lock().unwrap().is_empty());
}

#[test]
fn every_kind_has_a_word_of_its_own() {
    for kind in Kind::ALL {
        assert_eq!(Kind::of_word(kind.word()), Some(kind));
    }
    assert_eq!(Kind::of_word("somewhere"), None);
}
