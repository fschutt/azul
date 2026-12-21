use super::*;

use std::{
    io::{Read, Write},
    net::TcpListener,
    thread,
};

/// A server on this machine that answers one request with `answer` and returns the request it read.
fn serve(status: u16, answer: String) -> (String, thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let handle = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut text = String::new();
        loop {
            let mut buffer = [0u8; 65536];
            let n = stream.read(&mut buffer).unwrap();
            text.push_str(&String::from_utf8_lossy(&buffer[..n]));
            let Some(end) = text.find("\r\n\r\n") else { continue };
            let wanted = text
                .to_ascii_lowercase()
                .lines()
                .find_map(|line| line.strip_prefix("content-length: ").and_then(|n| n.trim().parse::<usize>().ok()))
                .unwrap_or(0);
            if n == 0 || text.len() >= end + 4 + wanted {
                break;
            }
        }
        let head = format!("HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", answer.len());
        stream.write_all(head.as_bytes()).unwrap();
        stream.write_all(answer.as_bytes()).unwrap();
        text
    });
    (url, handle)
}

#[test]
fn base64_is_the_standard_text_with_padding_and_reads_back() {
    assert_eq!(base64(b""), "");
    assert_eq!(base64(b"f"), "Zg==");
    assert_eq!(base64(b"fo"), "Zm8=");
    assert_eq!(base64(b"foo"), "Zm9v");
    assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    for data in [&b""[..], b"f", b"fo", b"foo", b"foob", b"\x00\xff\xfe\x80"] {
        assert_eq!(unbase64(&base64(data)).unwrap(), data);
    }
    assert_eq!(unbase64("Zm9vYg").unwrap(), b"foob");
    assert!(unbase64("Zm9v*g==").is_none());
}

#[test]
fn the_address_is_https_or_a_port_on_this_machine() {
    assert_eq!(server_of("libsql://x.turso.io/").unwrap(), "https://x.turso.io");
    assert_eq!(server_of(" https://x.turso.io ").unwrap(), "https://x.turso.io");
    assert_eq!(server_of("http://127.0.0.1:8080").unwrap(), "http://127.0.0.1:8080");
    assert!(server_of("http://example.com").unwrap_err().contains("not https"));
    assert!(server_of("https://a b").is_err());
    assert!(Db::new("https://x.turso.io", "  ").is_err());
    assert!(Db::new("https://x.turso.io", "to ken").is_err());
}

#[test]
fn another_host_with_the_start_of_this_machine_is_no_database() {
    for bad in [
        "http://127.0.0.1:80@evil.example/",
        "http://localhost:80@evil.example",
        "http://localhost.evil.example:80",
        "http://127.0.0.1:80x",
        "http://127.0.0.10:80",
    ] {
        assert!(server_of(bad).unwrap_err().contains("not https"), "{bad}");
        assert!(Db::new(bad, "token").is_err(), "{bad}");
    }
    assert_eq!(server_of("http://localhost:8080/").unwrap(), "http://localhost:8080");
    assert_eq!(server_of("http://[::1]:8080").unwrap(), "http://[::1]:8080");
}

#[test]
fn a_statement_goes_out_with_typed_parameters_and_the_rows_come_back() {
    let answer = json!({ "results": [
        { "type": "ok", "response": { "type": "execute", "result": {
            "cols": [{ "name": "n" }, { "name": "t" }, { "name": "b" }, { "name": "z" }],
            "rows": [[{ "type": "integer", "value": "7" }, { "type": "text", "value": "hi" }, { "type": "blob", "base64": "Zm9v" }, { "type": "null" }]],
            "rows_read": 5, "rows_written": 0, "affected_row_count": 0 } } },
        { "type": "ok", "response": { "type": "execute", "result": { "cols": [], "rows": [], "affected_row_count": 2 } } },
        { "type": "ok", "response": { "type": "close" } },
    ] })
    .to_string();
    let (url, seen) = serve(200, answer);
    let db = Db::new(&url, "the-secret-token").unwrap();
    let statements = [
        Stmt::new("SELECT n, t, b, z FROM x WHERE a = ?1", vec![Arg::Int(-3), Arg::text("a\"b"), Arg::Blob(b"foo".to_vec())]),
        Stmt::new("DELETE FROM x", vec![]),
    ];
    let answers = db.run(&statements).unwrap();
    assert_eq!(answers.len(), 2);
    assert_eq!(answers[0].rows[0], [Cell::Int(7), Cell::Text("hi".to_string()), Cell::Blob(b"foo".to_vec()), Cell::Null]);
    assert_eq!((answers[0].rows_read, answers[0].rows_written), (5, 0));
    // a database that does not count: the rows that came back, and the rows changed
    assert_eq!((answers[1].rows_read, answers[1].rows_written), (0, 2));
    assert_eq!(answers[0].first(), Some(&Cell::Int(7)));
    let request = seen.join().unwrap();
    assert!(request.starts_with("POST /v2/pipeline HTTP/1.1"), "{request:.80}");
    assert!(request.to_ascii_lowercase().contains("authorization: bearer the-secret-token"));
    // the order of the keys of an object is not part of the protocol (and depends on the features of the build): read the body
    let body: serde_json::Value = serde_json::from_str(request.split("\r\n\r\n").nth(1).expect("a body")).expect("a JSON body");
    let args = &body["requests"][0]["stmt"]["args"];
    assert_eq!(args[0], json!({ "type": "integer", "value": "-3" }));
    assert_eq!(args[1], json!({ "type": "text", "value": "a\"b" }));
    assert_eq!(args[2], json!({ "type": "blob", "base64": "Zm9v" }));
    assert_eq!(body["requests"][2], json!({ "type": "close" }));
}

#[test]
fn an_error_names_the_statement_and_never_the_token() {
    let answer = json!({ "results": [{ "type": "error", "error": { "message": "attempt to write a readonly database" } }] }).to_string();
    let (url, _) = serve(200, answer);
    let db = Db::new(&url, "the-secret-token").unwrap();
    let why = db.one("INSERT INTO settings VALUES (?1, ?2)", vec![Arg::text("a"), Arg::text("b")]).unwrap_err();
    assert!(why.contains("INSERT INTO settings VALUES") && why.contains("readonly"), "{why}");
    assert!(!why.contains("the-secret-token"));
    let (url, _) = serve(401, "{}".to_string());
    let why = Db::new(&url, "the-secret-token").unwrap().one("SELECT 1", vec![]).unwrap_err();
    assert!(why.contains("refused the token") && !why.contains("the-secret-token"), "{why}");
    assert!(!format!("{:?}", Db::new("https://x.turso.io", "the-secret-token").unwrap()).contains("the-secret-token"));
    let many: Vec<Stmt> = (0..=MOST_STATEMENTS).map(|_| Stmt::new("SELECT 1", vec![])).collect();
    assert!(Db::new("https://x.turso.io", "t").unwrap().run(&many).unwrap_err().contains("at most"));
}
