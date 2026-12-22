use std::io::{BufReader, Read};

use super::*;

fn head(text: &str) -> Result<Option<Head>, Fault> {
    read_head(&mut BufReader::new(text.as_bytes()))
}

#[test]
fn a_request_is_read_with_its_headers_and_the_next_one_after_its_body() {
    let text = "POST /repos/o/r?per_page=2 HTTP/1.1\r\nHost: api.github.com\r\naccept:  a/b \r\nContent-Length: 3\r\n\r\nabcGET / HTTP/1.1\r\nConnection: close\r\n\r\n";
    let mut from = BufReader::new(text.as_bytes());
    let first = read_head(&mut from).unwrap().unwrap();
    assert_eq!((first.method.as_str(), first.path(), first.query(), first.length, first.keep), ("POST", "/repos/o/r", "per_page=2", Length::Known(3), true));
    assert_eq!((first.header("ACCEPT"), first.header("host"), first.header("cookie")), (Some("a/b"), Some("api.github.com"), None));
    let mut body = Body::new(&mut from, first.length);
    let mut said = String::new();
    body.read_to_string(&mut said).unwrap();
    assert!(body.ended() && said == "abc");
    let second = read_head(&mut from).unwrap().unwrap();
    assert!(second.path() == "/" && !second.keep && second.length == Length::None);
    assert_eq!(read_head(&mut from), Ok(None));
}

#[test]
fn a_request_that_two_programs_could_read_in_two_ways_is_refused() {
    let get = |headers: &str| head(&format!("GET / HTTP/1.1\r\n{headers}\r\n"));
    for headers in [
        "Content-Length: 3\r\nTransfer-Encoding: chunked\r\n",
        "Content-Length: 3\r\nContent-Length: 3\r\n",
        "Content-Length: +3\r\n",
        "Content-Length: 3, 3\r\n",
        "Content-Length: 99999999999999999999999\r\n",
        "Transfer-Encoding: gzip, chunked\r\n",
        "Transfer-Encoding: chunked\r\nTransfer-Encoding: chunked\r\n",
        "Host : a\r\n",
        "Host: a\r\n more\r\n",
        "Host: a\0b\r\n",
        "Host: a\rb\r\n",
        "no header\r\n",
    ] {
        assert_eq!(get(headers).unwrap_err().0, 400, "{headers:?}");
    }
    for text in ["GET / HTTP/1.1\nHost: a\n\n", "GET /a b HTTP/1.1\r\n\r\n", "GET  HTTP/1.1\r\n\r\n", "G(T / HTTP/1.1\r\n\r\n", "GET /#a HTTP/1.1\r\n\r\n", "\u{16}\u{3}\u{1}\r\n"] {
        assert_eq!(head(text).unwrap_err().0, 400, "{text:?}");
    }
    assert_eq!(head("PRI * HTTP/2.0\r\n\r\n").unwrap_err().0, 505);
    assert_eq!(head("GET / HTTP/1.1\r\nHost: a\r\n").unwrap_err().0, 0, "cut in the head");
}

#[test]
fn a_head_without_an_end_stops_at_a_size() {
    assert_eq!(head(&format!("GET /{} HTTP/1.1\r\n\r\n", "a".repeat(MOST_HEAD_BYTES))).unwrap_err().0, 431);
    assert_eq!(head(&format!("GET / HTTP/1.1\r\n{}\r\n", "a: b\r\n".repeat(MOST_HEADERS + 1))).unwrap_err().0, 431);
    // without a line break nothing is kept in memory past the size
    let mut endless = BufReader::new(std::io::repeat(b'a'));
    assert_eq!(read_head(&mut endless).unwrap_err().0, 431);
}

#[test]
fn a_body_in_pieces_is_put_together_and_a_cut_one_is_an_error() {
    let read = |text: &str| {
        let mut from = BufReader::new(text.as_bytes());
        let mut body = Body::new(&mut from, Length::Chunked);
        let mut said = String::new();
        body.read_to_string(&mut said).map(|_| (said, body.ended()))
    };
    assert_eq!(read("3\r\nabc\r\nA;x=1\r\n0123456789\r\n0\r\nTrailer: a\r\n\r\n").unwrap(), ("abc0123456789".to_string(), true));
    for text in ["3\r\nab", "3\r\nabcd\r\n0\r\n\r\n", "3\r\nabc\r\n", "x\r\n", "-3\r\nabc\r\n0\r\n\r\n", "fffffffffffffffff\r\n", "0\r\n", ""] {
        assert!(read(text).is_err(), "{text:?}");
    }
    let mut short = BufReader::new(&b"ab"[..]);
    assert!(Body::new(&mut short, Length::Known(3)).read_to_end(&mut Vec::new()).is_err(), "a body that ends early is no body");
}

#[test]
fn an_answer_has_its_length_and_no_header_ends_its_line() {
    let mut out = Vec::new();
    write_answer(&mut out, "GET", &Answer::error(501, "not here").with("X-Bad", "a\r\nSet-Cookie: b"), true).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(text.starts_with("HTTP/1.1 501 Not Implemented\r\n") && !text.contains("Cookie"), "{text}");
    assert!(text.contains("Content-Length: 37\r\n") && text.ends_with(r#"{"message":"not here","status":"501"}"#), "{text}");
    let mut out = Vec::new();
    write_answer(&mut out, "HEAD", &Answer::json(200, &serde_json::json!([1, 2])), false).unwrap();
    assert!(String::from_utf8(out).unwrap().ends_with("Content-Length: 5\r\nConnection: close\r\n\r\n"));
    let mut out = Vec::new();
    assert_eq!(write_pieces(&mut &b"hello"[..], &mut out).unwrap(), 5);
    assert_eq!(out, b"5\r\nhello\r\n0\r\n\r\n");
}

#[test]
fn an_encoded_path_is_read_and_a_broken_one_is_not() {
    assert_eq!(decoded("v1%2F0+a%20b", false).as_deref(), Some("v1/0+a b"));
    assert_eq!(decoded("a+b%2B", true).as_deref(), Some("a b+"));
    for text in ["%", "%2", "%zz", "%+1", "%ff"] {
        assert_eq!(decoded(text, false), None, "{text}");
    }
}
