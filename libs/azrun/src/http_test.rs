use std::io::Cursor;

use super::*;

fn parse(text: &str) -> Result<Request, ReadError> {
    read_request(&mut Cursor::new(text.as_bytes().to_vec()), 4096)
}

#[test]
fn a_request_head_is_read_with_its_headers_and_leaves_the_body_unread() {
    let mut reader = Cursor::new(b"POST /wp-login.php?a=1 HTTP/1.1\r\nHost: blog.example.org\r\nContent-Length: 4\r\nX-Azrun-Site:  blog.example.org \r\n\r\nbody".to_vec());
    let request = read_request(&mut reader, 4096).unwrap();
    assert_eq!((request.method.as_str(), request.path(), request.query()), ("POST", "/wp-login.php", "a=1"));
    assert_eq!(request.header("host"), Some("blog.example.org"));
    assert_eq!(request.header("X-AZRUN-SITE"), Some("blog.example.org"), "the value is trimmed and the name is read without regard to case");
    let mut rest = String::new();
    reader.read_to_string(&mut rest).unwrap();
    assert_eq!(rest, "body");
}

#[test]
fn a_path_is_decoded_from_its_percent_escapes_and_a_bad_escape_gives_none() {
    assert_eq!(percent_decode("/files/a%20b/%C3%A4.png").as_deref(), Some("/files/a b/\u{e4}.png"));
    assert_eq!(percent_decode("/plain").as_deref(), Some("/plain"));
    assert_eq!(percent_decode("/a%2fb").as_deref(), Some("/a/b"));
    for bad in ["/a%", "/a%2", "/a%zz", "/a%00b", "/a%ff%fe"] {
        assert_eq!(percent_decode(bad), None, "{bad}");
    }
}

#[test]
fn the_head_of_an_answer_is_written_alone_and_a_304_has_no_length() {
    let mut out = Vec::new();
    write_head(&mut out, 304, &[("ETag", "W/\"1\"".to_string())]).unwrap();
    assert_eq!(String::from_utf8(out).unwrap(), "HTTP/1.1 304 Not Modified\r\nConnection: close\r\nETag: W/\"1\"\r\n\r\n");
}

#[test]
fn a_head_that_is_not_http_is_refused_with_a_reason_and_never_panics() {
    for (text, why) in [
        ("GET /\r\n\r\n", "request line"),
        ("GET / HTTP/2\r\n\r\n", "version"),
        ("GET unknown HTTP/1.1\r\n\r\n", "target"),
        ("GE T / HTTP/1.1\r\n\r\n", "request line"),
        ("GET / HTTP/1.1\r\nBad Header: x\r\n\r\n", "token"),
        ("GET / HTTP/1.1\r\nNo colon\r\n\r\n", "colon"),
        ("GET / HTTP/1.1\r\nA: b\r\n folded\r\n\r\n", "continues"),
        ("GET / HTTP/1.1\r\nA: b\r\n", "blank line"),
        ("GET / HTTP/1.1\r\nA: b\0c\r\n\r\n", "NUL"),
    ] {
        match parse(text) {
            Err(ReadError::Bad(reason)) => assert!(reason.contains(why), "{text:?}: {reason}"),
            other => panic!("{text:?}: {other:?}"),
        }
    }
}

#[test]
fn a_head_over_its_cap_or_with_too_many_headers_is_too_large() {
    let mut text = String::from("GET / HTTP/1.1\r\n");
    for number in 0..150 {
        text.push_str(&format!("X-{number}: y\r\n"));
    }
    text.push_str("\r\n");
    assert!(matches!(parse(&text), Err(ReadError::TooLarge)));
    assert!(matches!(read_request(&mut Cursor::new(b"GET /aaaaaaaaaaaaaaaaaaaaaaaaaaaa HTTP/1.1\r\n\r\n".to_vec()), 20), Err(ReadError::TooLarge)));
}

#[test]
fn an_empty_stream_is_closed_and_an_empty_line_before_the_request_is_skipped() {
    assert!(matches!(parse(""), Err(ReadError::Closed)));
    assert_eq!(parse("\r\nGET / HTTP/1.0\r\n\r\n").unwrap().version, "HTTP/1.0");
}

#[test]
fn an_answer_head_has_a_status_and_a_reason_and_refuses_a_wrong_status() {
    let answer = read_answer(&mut Cursor::new(b"HTTP/1.1 302 Found\r\nLocation: /x\r\nSet-Cookie: a=b\r\nSet-Cookie: c=d\r\n\r\n".to_vec()), 4096).unwrap();
    assert_eq!((answer.status, answer.reason.as_str(), answer.header("location")), (302, "Found", Some("/x")));
    assert_eq!(answer.headers.iter().filter(|(name, _)| name == "Set-Cookie").count(), 2, "both cookies stay");
    assert!(matches!(read_answer(&mut Cursor::new(b"HTTP/1.1 999 X\r\n\r\n".to_vec()), 4096), Err(ReadError::Bad(_))));
    assert!(matches!(read_answer(&mut Cursor::new(b"ICY 200 OK\r\n\r\n".to_vec()), 4096), Err(ReadError::Bad(_))));
    assert!(matches!(read_answer(&mut Cursor::new(Vec::new()), 4096), Err(ReadError::Closed)));
}

fn headers(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs.iter().map(|(name, value)| ((*name).to_string(), (*value).to_string())).collect()
}

#[test]
fn the_framing_of_a_body_refuses_the_mixes_that_smuggle() {
    assert_eq!(framing(&headers(&[])), Ok(Framing::None));
    assert_eq!(framing(&headers(&[("Content-Length", "12")])), Ok(Framing::Fixed(12)));
    assert_eq!(framing(&headers(&[("content-length", "7"), ("Content-Length", "7")])), Ok(Framing::Fixed(7)));
    assert_eq!(framing(&headers(&[("Transfer-Encoding", "Chunked")])), Ok(Framing::Chunked));
    for bad in [
        headers(&[("Content-Length", "1"), ("Content-Length", "2")]),
        headers(&[("Content-Length", "12x")]),
        headers(&[("Content-Length", "-1")]),
        headers(&[("Content-Length", "99999999999999999999")]),
        headers(&[("Content-Length", "1"), ("Transfer-Encoding", "chunked")]),
        headers(&[("Transfer-Encoding", "gzip, chunked")]),
    ] {
        assert!(framing(&bad).is_err(), "{bad:?}");
    }
}

#[test]
fn a_chunked_body_is_joined_and_capped() {
    let body = b"5\r\nhello\r\n6;ext=1\r\n world\r\n0\r\nTrailer: x\r\n\r\nNEXT";
    let mut reader = Cursor::new(body.to_vec());
    let mut sink = Vec::new();
    assert_eq!(read_chunked(&mut reader, 100, &mut sink).unwrap(), 11);
    assert_eq!(sink, b"hello world");
    let mut rest = String::new();
    reader.read_to_string(&mut rest).unwrap();
    assert_eq!(rest, "NEXT", "the bytes after the body stay for the next request");
    let mut sink = Vec::new();
    assert!(matches!(read_chunked(&mut Cursor::new(body.to_vec()), 8, &mut sink), Err(ReadError::BodyTooLarge)));
    for bad in ["zz\r\nx\r\n0\r\n\r\n", "5\r\nhelloXX0\r\n\r\n", "5\r\nhel", "99999999999999999999\r\n"] {
        assert!(read_chunked(&mut Cursor::new(bad.as_bytes().to_vec()), 100, &mut Vec::new()).is_err(), "{bad:?}");
    }
}

#[test]
fn a_fixed_body_is_copied_to_its_length_and_a_short_one_is_an_error() {
    let mut sink = Vec::new();
    copy_fixed(&mut Cursor::new(b"abcdef".to_vec()), 4, &mut sink).unwrap();
    assert_eq!(sink, b"abcd");
    assert!(copy_fixed(&mut Cursor::new(b"ab".to_vec()), 4, &mut Vec::new()).is_err());
}

#[test]
fn an_answer_has_the_length_and_close_and_a_retry_after_when_it_is_asked() {
    let mut out = Vec::new();
    write_text(&mut out, 503, "the app is starting", Some(5)).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(text.starts_with("HTTP/1.1 503 Service Unavailable\r\n"), "{text}");
    assert!(text.contains("Connection: close\r\n") && text.contains("Content-Length: 20\r\n") && text.contains("Retry-After: 5\r\n"), "{text}");
    assert!(text.ends_with("\r\n\r\nthe app is starting\n"), "{text}");
}

#[test]
fn a_query_value_is_found_by_its_key() {
    let request = parse("GET /v1/state?site=a.test&lines=20 HTTP/1.1\r\n\r\n").unwrap();
    assert_eq!((request.query_value("site"), request.query_value("lines"), request.query_value("x")), (Some("a.test"), Some("20"), None));
}

/// One byte at a time, and a rest before each.
struct Drops(u32, Duration);

impl Read for Drops {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.0 == 0 {
            return Ok(0);
        }
        self.0 -= 1;
        std::thread::sleep(self.1);
        buffer[0] = b'a';
        Ok(1)
    }
}

/// A sink that takes its time.
struct Rests(Duration);

impl Write for Rests {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        std::thread::sleep(self.0);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_body_that_comes_in_drops_ends_and_one_that_waits_for_the_other_side_does_not() {
    let mut drops = io::BufReader::new(Drops(10_000, Duration::from_millis(5)));
    let error = copy_fixed(&mut Paced::new(&mut drops, Duration::from_millis(100), Instant::now), 10_000, &mut Vec::new()).unwrap_err();
    assert!(error.is_timeout(), "{error:?}");
    assert!(drops.get_ref().0 > 9_900, "it ended after a moment");
    let mut quick = io::Cursor::new(vec![0u8; 100_000]);
    copy_fixed(&mut Paced::new(&mut quick, Duration::from_millis(100), Instant::now), 100_000, &mut Rests(Duration::from_millis(30))).unwrap();
}

#[test]
fn what_came_fast_does_not_pay_for_a_trickle_behind_it() {
    let mut pace = Pace::new(Duration::from_secs(10));
    pace.came(Duration::from_millis(1), 1024 * 1024);
    assert_eq!(pace.left(), Duration::from_secs(10), "never more than the first time");
    pace.came(Duration::from_secs(4), 8 * 1024);
    assert!((Duration::from_millis(6990)..=Duration::from_secs(7)).contains(&pace.left()), "{:?}", pace.left());
    pace.came(Duration::from_secs(9), 1);
    assert_eq!(pace.left(), Duration::ZERO);
    pace.came(Duration::ZERO, 1024 * 1024);
    assert_eq!(pace.left(), Duration::ZERO, "it is over");

    let mut both = io::BufReader::new(Cursor::new(vec![0u8; 1024 * 1024]).chain(Drops(10_000, Duration::from_millis(5))));
    let error = copy_fixed(&mut Paced::new(&mut both, Duration::from_millis(100), Instant::now), 1024 * 1024 + 10_000, &mut Vec::new()).unwrap_err();
    assert!(error.is_timeout(), "{error:?}");
    assert!(both.get_ref().get_ref().1.0 > 9_900, "it ended after a moment");
}
