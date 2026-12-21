use super::*;

fn parse(text: &str) -> Result<Request, Refusal> {
    parse_head(text.as_bytes())
}

fn status(text: &str) -> u16 {
    parse(text).unwrap_err().status
}

#[test]
fn head_end_finds_an_end_that_came_in_two_pieces() {
    let whole = b"GET / HTTP/1.1\r\nHost: a\r\n\r\nrest";
    let end = whole.len() - 4;
    assert_eq!(head_end(whole, 0), Some(end));
    for cut in 0..end {
        assert_eq!(head_end(&whole[..cut], 0), None, "{cut}");
        assert_eq!(head_end(whole, cut), Some(end), "{cut}");
    }
}

#[test]
fn a_request_is_read() {
    let request = parse(
        "POST /az/exec/3?x=1 HTTP/1.1\r\nHOST: Example.test:8443\r\nContent-Length: 12\r\nReferer: \
         https://example.test/a\r\nAuthorization: Bearer AbC\r\nAccept-Encoding: GZIP\r\nAccept-Encoding: BR;q=1\r\n\r\n",
    )
    .unwrap();
    assert_eq!(request.method, Method::Post);
    assert_eq!(request.path, "/az/exec/3?x=1");
    assert_eq!(request.host.as_deref(), Some("example.test:8443"));
    assert_eq!(request.content_length, 12);
    assert_eq!(request.referer.as_deref(), Some("https://example.test/a"));
    assert_eq!(request.authorization.as_deref(), Some("Bearer AbC"));
    assert_eq!(request.accept_encoding.as_deref(), Some("gzip,br;q=1"));
    assert!(request.keep_alive);
}

#[test]
fn a_connection_is_kept_for_http_1_1_unless_the_client_ends_it() {
    assert!(parse("GET / HTTP/1.1\r\nHost: a\r\n\r\n").unwrap().keep_alive);
    assert!(!parse("GET / HTTP/1.0\r\n\r\n").unwrap().keep_alive);
    assert!(!parse("GET / HTTP/1.1\r\nHost: a\r\nConnection: x, Close\r\n\r\n").unwrap().keep_alive);
}

#[test]
fn a_body_that_two_servers_could_read_in_two_ways_is_refused() {
    let with = |headers: &str| format!("POST /az/exec/1 HTTP/1.1\r\nHost: a\r\n{headers}\r\n\r\n");
    assert_eq!(status(&with("Content-Length: 1\r\nContent-Length: 2")), 400);
    assert_eq!(status(&with("Content-Length: 1\r\nContent-Length: 1")), 400);
    assert_eq!(status(&with("Transfer-Encoding: chunked")), 501);
    assert_eq!(status(&with("Content-Length: 3\r\nTransfer-Encoding: chunked")), 501);
    // A blank of another alphabet around the number is no blank: another server would see no length.
    for length in ["+1", "-1", "0x1", "1,1", "", "1 1", "99999999999999999999999", "\u{a0}5", "5\u{2003}"] {
        assert_eq!(status(&with(&format!("Content-Length: {length}"))), 400, "{length:?}");
    }
    assert_eq!(status(&with("Content-Length : 1")), 400, "a space before the colon");
    assert_eq!(status(&with("X: 1\r\n Content-Length: 1")), 400, "a folded line");
}

#[test]
fn a_line_end_alone_is_no_line_end() {
    assert_eq!(status("GET / HTTP/1.1\r\nX: 1\nContent-Length: 5\r\n\r\n"), 400);
    assert_eq!(status("GET / HTTP/1.1\r\nX: 1\rY: 2\r\n\r\n"), 400);
    assert_eq!(status("GET / HTTP/1.1\nHost: a\r\n\r\n"), 400);
}

#[test]
fn what_is_no_request_is_refused() {
    for text in [
        "",
        "GET /",
        "GET  / HTTP/1.1",
        "GET http://a/ HTTP/1.1",
        "GET /\u{1} HTTP/1.1",
        "GET /ä HTTP/1.1",
        "G(T / HTTP/1.1",
        "GET / HTTP/1.1\r\nno colon",
        "GET / HTTP/1.1\r\nHost: a\r\nHost: b",
        "GET / HTTP/1.1",
        "GET / HTTP/1.1\r\nHost: ",
        "GET / HTTP/1.1\r\nHost: a/b",
        "GET / HTTP/1.1\r\nHost: a@b",
    ] {
        assert_eq!(status(text), 400, "{text:?}");
    }
    assert_eq!(status("GET / HTTP/2.0"), 505);
    let many = "X: 1\r\n".repeat(MAX_HEADERS + 1);
    assert_eq!(status(&format!("GET / HTTP/1.1\r\n{many}\r\n")), 431);
}

#[test]
fn a_client_may_ask_for_a_word_before_it_sends_a_body() {
    let with = |line: &str| format!("POST /az/exec/1 {line}\r\nContent-Length: 3\r\n\r\n");
    assert!(parse(&with("HTTP/1.1\r\nHost: a\r\nExpect: 100-Continue")).unwrap().expects_continue);
    assert!(!parse(&with("HTTP/1.1\r\nHost: a")).unwrap().expects_continue);
    assert!(!parse(&with("HTTP/1.0\r\nExpect: 100-continue")).unwrap().expects_continue);
    assert_eq!(status(&with("HTTP/1.1\r\nHost: a\r\nExpect: more")), 417);
}

#[test]
fn the_name_of_a_host_header() {
    assert_eq!(host_name("a.test"), Some("a.test"));
    assert_eq!(host_name("a.test:8443"), Some("a.test"));
    assert_eq!(host_name("[::1]:8443"), None);
    assert_eq!(host_name("[::1]"), None);
    assert_eq!(host_name("a:b"), None);
    assert_eq!(host_name(":80"), None);
    assert_eq!(host_name(""), None);
}

#[test]
fn an_answer_says_how_the_connection_goes_on() {
    let page = Response::new(200, "text/html", &b"abc"[..]);
    let head = page.head(true, None);
    assert!(head.starts_with("HTTP/1.1 200 OK\r\n"), "{head}");
    assert!(head.contains("Content-Length: 3\r\n") && head.ends_with("Connection: keep-alive\r\n\r\n"), "{head}");
    assert!(!head.contains("Strict-Transport-Security"), "{head}");
    let head = page.head(false, Some(9));
    assert!(head.contains("Strict-Transport-Security: max-age=9\r\n"), "{head}");
    assert!(head.ends_with("Connection: close\r\n\r\n"), "{head}");
    let head = Response::text(204, "").head(true, None);
    assert!(!head.contains("Content-Length"), "{head}");
}
