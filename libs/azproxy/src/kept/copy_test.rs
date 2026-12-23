use super::*;

/// An answer that says its length, unless `head` has one.
fn answer(head: &str, body: &str) -> Vec<u8> {
    let body = body.replace("\r\n", "\n").replace('\n', "\r\n");
    if head.contains("Content-Length") {
        return raw(head, &body);
    }
    // Right behind the status: what the proxy adds is always last.
    let (status, lines) = head.split_once('\n').map_or((head, String::new()), |(status, lines)| (status, format!("\n{lines}")));
    raw(&format!("{status}\nContent-Length: {}{lines}", body.len()), &body)
}

fn raw(head: &str, body: &str) -> Vec<u8> {
    format!("HTTP/1.1 {head}\r\n\r\n{body}").replace("\r\n", "\n").replace('\n', "\r\n").into_bytes()
}

fn made() -> Made {
    Made { at: 1000, due: 1060, gone: 2000, tick: 1, reads: Reads::default(), on_write: true, says: Says::Site }
}

fn page(body: &str) -> Copy {
    let mut parts = read(&answer("200 OK\nContent-Type: text/html; charset=UTF-8\nX-Powered-By: PHP", body), &[], &[]).unwrap();
    parts.pack(5);
    parts.copy(Class::default(), Kind::Page, made())
}

fn give(copy: &Copy, ask: &Ask<'_>, now: u64, keep: bool) -> (String, Option<Vec<u8>>) {
    let mut out = Vec::new();
    let body = copy.answer(ask, &DateLine::at(now), keep, false, &mut out).map(|body| body.to_vec());
    (String::from_utf8(out).unwrap(), body)
}

fn line<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.split("\r\n").find_map(|line| line.strip_prefix(name)?.strip_prefix(": "))
}

#[test]
fn a_page_goes_out_in_the_form_that_the_browser_takes_with_its_age() {
    let long = "<p>words and words</p>".repeat(200);
    let copy = page(&long);
    let (head, body) = give(&copy, &Ask { accept_encoding: "gzip, deflate, br", ..Ask::default() }, 1042, true);
    assert!(head.starts_with("HTTP/1.1 200 OK\r\nDate: Thu, 01 Jan 1970 00:17:22 GMT\r\nAge: 42\r\nConnection: keep-alive\r\nContent-Type: text/html; charset=UTF-8\r\n"), "{head}");
    assert!(head.ends_with("\r\n\r\n") && head.matches("\r\n\r\n").count() == 1);
    let body = body.unwrap();
    assert_eq!(line(&head, "Content-Length"), Some(body.len().to_string().as_str()));
    assert_eq!((line(&head, "Content-Encoding"), line(&head, "Vary"), line(&head, "Cache-Control"), line(&head, "X-Powered-By")), (Some("br"), Some("Accept-Encoding"), Some("no-cache"), Some("PHP")));
    assert!(body.len() < long.len() / 4);
    let mut unpacked = Vec::new();
    std::io::Read::read_to_end(&mut brotli_reader(&body), &mut unpacked).unwrap();
    assert_eq!(unpacked, long.as_bytes());

    let (gzip, _) = give(&copy, &Ask { accept_encoding: "gzip", ..Ask::default() }, 1000, false);
    assert_eq!((line(&gzip, "Content-Encoding"), line(&gzip, "Connection"), line(&gzip, "Age")), (Some("gzip"), Some("close"), Some("0")));
    let (plain, body) = give(&copy, &Ask::default(), 900, true);
    assert_eq!((line(&plain, "Content-Encoding"), line(&plain, "Age"), body.unwrap().len()), (None, Some("0"), long.len()));
    let tags: std::collections::HashSet<&str> = [&head, &gzip, &plain].into_iter().filter_map(|head| line(head, "ETag")).collect();
    assert_eq!(tags.len(), 3, "each form has a tag of its own");
}

fn brotli_reader(bytes: &[u8]) -> impl std::io::Read + '_ {
    azlin_sdt::pack::brotli_reader(bytes)
}

#[test]
fn a_browser_that_has_the_page_gets_a_304_without_a_body() {
    let copy = page(&"<p>x</p>".repeat(200));
    let (head, _) = give(&copy, &Ask { accept_encoding: "br", ..Ask::default() }, 1000, true);
    let tag = line(&head, "ETag").unwrap().to_string();
    let (again, body) = give(&copy, &Ask { accept_encoding: "br", if_none_match: &format!("W/{tag}"), ..Ask::default() }, 1001, true);
    assert!(again.starts_with("HTTP/1.1 304 Not Modified\r\n") && body.is_none(), "{again}");
    assert_eq!((line(&again, "ETag"), line(&again, "Content-Length"), line(&again, "Vary")), (Some(tag.as_str()), None, Some("Accept-Encoding")));
    let (other, body) = give(&copy, &Ask { accept_encoding: "gzip", if_none_match: &tag, ..Ask::default() }, 1001, true);
    assert!(other.starts_with("HTTP/1.1 200") && body.is_some(), "the tag of the br form is not the one of the gzip form");
    let (head_only, body) = give(&copy, &Ask { head_only: true, ..Ask::default() }, 1001, true);
    assert!(line(&head_only, "Content-Length") == Some("1600") && body.is_none());
}

#[test]
fn what_belongs_to_one_visitor_is_not_kept_and_says_why() {
    let html = "200 OK\nContent-Type: text/html";
    let cases = [
        (answer(&format!("{html}\nSet-Cookie: a=1"), "x"), Not::Private(Why::sets_cookie("a=1"))),
        (answer(&format!("{html}\nCache-Control: Private, max-age=5"), "x"), Not::Private(Why::IsPrivate)),
        (answer(&format!("{html}\nCache-Control: max-age=0, no-store"), "x"), Not::Private(Why::NoStore)),
        (answer(&format!("{html}\nCache-Control: no-cache=\"x\""), "x"), Not::Private(Why::NoCache)),
        (answer(&format!("{html}\nPragma: no-cache"), "x"), Not::Private(Why::NoCache)),
        (answer(&format!("{html}\nVary: Accept-Encoding, X-Device"), "x"), Not::Private(Why::differs("x-device"))),
        (answer(&format!("{html}\nVary: *"), "x"), Not::Private(Why::differs("*"))),
        (answer(&format!("{html}\nContent-Encoding: gzip"), "x"), Not::Private(Why::PackedByApp)),
        (answer(html, "<form><input type=hidden name=\"csrf_token\" value=1>"), Not::Private(Why::FormToken)),
        (answer(html, "<meta name='csrf-token' content='1'>"), Not::Private(Why::FormToken)),
        (answer("302 Found\nLocation: /b", ""), Not::Other { status: 302, public: true }),
        (answer("404 Not Found\nSet-Cookie: a=1", "x"), Not::Other { status: 404, public: false }),
    ];
    for (bytes, wanted) in cases {
        assert_eq!(read(&bytes, &[], &[]).unwrap_err(), wanted, "{}", String::from_utf8_lossy(&bytes));
    }
    assert_eq!(Not::Other { status: 403, public: true }.sentence(), "needs a login");
    assert_eq!(Not::Other { status: 301, public: true }.sentence(), "answers 301");
}

#[test]
fn an_app_that_fails_or_breaks_off_is_no_answer_at_all() {
    for bytes in [
        answer("500 Internal Server Error", "x"),
        answer("503 Service Unavailable", ""),
        answer("429 Too Many Requests", ""),
        answer("200 OK\nContent-Length: 5", "1234"),
        answer("200 OK\nContent-Length: x", ""),
        b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n".to_vec(),
        b"nonsense\r\n\r\n".to_vec(),
        Vec::new(),
        answer("200 OK\nContent-Type: text/html", ""),
        answer("200 OK\nContent-Type: text/html", "<html><b>Fatal error</b>:  Uncaught Error"),
    ] {
        assert!(matches!(read(&bytes, &[], &[]), Err(Not::Failed { .. })), "{}", String::from_utf8_lossy(&bytes));
    }
    assert!(read(&answer("200 OK\nContent-Length: 4", "1234"), &[], &[]).is_ok());
}

/// What the app says when it fails is given to those who wait for the same page, so it must be for all of them.
#[test]
fn an_answer_for_one_visitor_is_for_nobody_else_whatever_its_status() {
    let public = |bytes: &[u8]| match read(bytes, &[], &[]).unwrap_err() {
        Not::Failed { public, .. } | Not::Other { public, .. } => public,
        Not::Private(_) | Not::Doubt(_) => false,
    };
    for status in ["503 Service Unavailable", "500 Oops", "429 Too Many Requests", "404 Not Found", "302 Found"] {
        assert!(public(&answer(status, "x")), "{status}");
        for line in ["Set-Cookie: PHPSESSID=1", "Cache-Control: private", "Cache-Control: no-store", "Vary: Accept-Language", "Vary: User-Agent", "Vary: X-Mine"] {
            assert!(!public(&answer(&format!("{status}\n{line}"), "x")), "{status}, {line}");
        }
    }
}

/// An answer without a length ends with the connection, whether it is whole or was cut.
#[test]
fn an_answer_without_a_length_has_to_look_whole() {
    let kept = |body: &str| read(&raw("200 OK\nContent-Type: text/plain", body), &[], &[]).is_ok();
    for whole in ["<!doctype html><html><body>x</body></html>\n", "<?xml version='1.0'?><rss><channel></channel></rss>", "{\"a\":1}", "[1]", "<p>x</p>", "\u{feff}<!doctype html><html></html><!-- cached -->", "<?xml version='1.0'?>\n<!-- a -->\n<!DOCTYPE x>\n<urlset a='b'><url/></urlset >\n<!-- made in 0.2 s -->"] {
        assert!(kept(whole), "{whole}");
    }
    for cut in ["<!doctype html><html><body><p>x</p>", "<html><bo", "<rss><channel", "<rss><channel><item><title>a</title>", "<rss><rssx></rssx>", "<?xml", "<!-- x", "<", "<>", "< ></>", "{\"a\":", "{\"a\":{\"b\":1}", "[1,", "[[1]", "plain text", ""] {
        assert!(!kept(cut), "{cut}");
    }
    assert!(read(&answer("200 OK\nContent-Type: text/plain", "plain text"), &[], &[]).is_ok(), "with a length it is what it says");
}

#[test]
fn the_headers_of_the_site_go_with_a_304_and_the_ones_of_the_connection_do_not_stay() {
    let added = [("X-Frame-Options".to_string(), "DENY".to_string())];
    let bytes = answer("200 OK\nConnection: close\nDate: x\nETag: \"theirs\"\nLast-Modified: y\nAge: 9\nCache-Control: public, max-age=60\nVary: Cookie, User-Agent\nContent-Type: text/plain\nX-Frame-Options: DENY", "hello");
    let parts = read(&bytes, &added, &[]).unwrap();
    assert_eq!((parts.varies, parts.headers.len(), parts.added.len()), (Varies { phone: true, language: false }, 0, 1));
    let copy = parts.copy(Class::default(), Kind::Page, made());
    let (head, _) = give(&copy, &Ask::default(), 1000, true);
    assert_eq!(head.matches("X-Frame-Options").count(), 1, "{head}");
    assert_eq!((line(&head, "Cache-Control"), line(&head, "Vary"), head.matches("Date: ").count()), (Some("public, max-age=60"), Some("User-Agent"), 1));
    let (unchanged, _) = give(&copy, &Ask { if_none_match: "*", ..Ask::default() }, 1000, true);
    assert_eq!(line(&unchanged, "X-Frame-Options"), Some("DENY"));
}

#[test]
fn a_header_cannot_bring_another_line() {
    let parts = Parts { content_type: "text/plain".to_string(), headers: vec![("X".to_string(), "a\r\nSet-Cookie: b".to_string()), ("Y: z".to_string(), "1".to_string())], plain: Arc::from(&b"x"[..]), ..Parts::default() };
    let (head, _) = give(&parts.copy(Class::default(), Kind::File, made()), &Ask::default(), 1000, true);
    assert!(!head.contains("Set-Cookie") && !head.contains("Y: z") && !head.contains("Age:"), "{head}");
}

#[test]
fn a_page_that_came_out_the_same_shares_its_bodies_and_keeps_its_tag() {
    let long = "<p>x</p>".repeat(200);
    let one = page(&long);
    one.touch(1010);
    let bytes = |body: &str, runs: u32| answer(&format!("200 OK\nContent-Type: text/html; charset=UTF-8\nX-Powered-By: PHP\nX-Runtime: {runs}\nX-Count: {runs}"), body);
    let mut parts = read(&bytes(&long, 7), &[], &[]).unwrap();
    assert!(parts.same_as(&one));
    assert_eq!(parts.quality, one.parts.quality, "how well it is packed is known of the page that stays");
    let two = parts.copy(Class::default(), Kind::Page, Made { at: 1060, ..made() });
    two.follows(&one);
    assert!(Arc::ptr_eq(&one.parts.plain, &two.parts.plain) && two.parts.br.as_ref().is_some_and(|br| Arc::ptr_eq(br, one.parts.br.as_ref().unwrap())));
    assert_eq!((two.digest, two.asked()), (one.digest, 1010));
    let head = give(&two, &Ask::default(), 1060, true).0;
    assert!(head.contains("X-Count: 7") && !head.contains("X-Runtime"), "the headers are the new ones: {head}");
    assert!(!read(&bytes("other", 7), &[], &[]).unwrap().same_as(&one));
    let typed = |content_type: &str| read(&answer(&format!("200 OK\nContent-Type: {content_type}"), "x"), &[], &[]).unwrap().digest();
    assert_ne!(typed("text/html"), typed("text/plain"), "another type of the same bytes is another page");
}

#[test]
fn the_time_of_the_last_request_is_written_every_eight_seconds() {
    let copy = page("x");
    copy.touch(1000);
    copy.touch(1005);
    assert_eq!(copy.asked(), 1000);
    copy.touch(1009);
    assert_eq!(copy.asked(), 1009);
}

#[test]
fn over_https_every_answer_says_to_come_back_by_it() {
    let copy = page("x");
    for (ask, secure) in [(Ask::default(), true), (Ask { if_none_match: "*", ..Ask::default() }, true), (Ask::default(), false)] {
        let mut out = Vec::new();
        copy.answer(&ask, &DateLine::at(1000), true, secure, &mut out);
        let head = String::from_utf8(out).unwrap();
        let wanted = format!("max-age={}", crate::http::HSTS_SECONDS);
        assert_eq!(line(&head, "Strict-Transport-Security"), secure.then_some(wanted.as_str()), "{head}");
    }
}

#[test]
fn numbers_are_written_as_numbers() {
    for number in [0, 7, 10, 65_535, u64::MAX] {
        let mut out = Vec::new();
        digits(&mut out, number);
        assert_eq!(String::from_utf8(out).unwrap(), number.to_string());
    }
}

/// The owner says of a cookie that it changes no page: the page is kept, and nobody who gets it gets the cookie of another visitor.
#[test]
fn a_cookie_of_which_the_owner_says_that_it_changes_nothing_is_left_out_of_the_page() {
    let named = ["seen*".to_string()];
    let page = |cookies: &str| answer(&format!("200 OK\nContent-Type: text/html\nX-A: b{cookies}"), "<html>x</html>");
    let parts = read(&page("\nSet-Cookie: seen[0]=17; Path=/\nset-cookie: seen_last=4"), &[], &named).unwrap();
    assert_eq!(parts.headers, [("X-A".to_string(), "b".to_string())]);
    let kept = parts.copy(Class::default(), Kind::Page, Made { at: 1000, due: 1060, gone: 2000, tick: 1, reads: Reads::default(), on_write: true, says: Says::Site });
    assert!(!give(&kept, &Ask::default(), 1000, true).0.to_ascii_lowercase().contains("cookie"));
    // One more that nobody spoke for, or the same words from a site that says nothing.
    assert_eq!(read(&page("\nSet-Cookie: seen[0]=17\nSet-Cookie: session=1; HttpOnly"), &[], &named).unwrap_err(), Not::Private(Why::sets_cookie("session=1")));
    assert_eq!(read(&page("\nSet-Cookie: seen[0]=17"), &[], &[]).unwrap_err().sentence(), "sets the cookie seen[0]");
    // What is no page goes to those who wait as it is, with its cookies: this one is for one visitor.
    assert_eq!(read(&answer("404 Not Found\nSet-Cookie: seen=1", "x"), &[], &named).unwrap_err(), Not::Other { status: 404, public: false });
    assert!(matches!(read(&answer("503 Service Unavailable\nSet-Cookie: seen=1", "x"), &[], &named).unwrap_err(), Not::Failed { public: false, .. }));
}
