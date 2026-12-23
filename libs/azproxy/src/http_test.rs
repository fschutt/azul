use azul_storage::testing::TempDir;

use super::*;
use crate::{
    fixtures::{authored, container, container_with, keyset, open, small_site, HOST, PROGRAM, SITE},
    limits::Limits,
};

fn get(path: &str) -> Request {
    Request { path: path.to_string(), ..Request::default() }
}

fn site(dir: &TempDir) -> Site {
    let keys = keyset();
    let (bytes, _) = container(&keys, SITE, 1, &small_site());
    crate::fixtures::decode(&open(bytes, &keys), &dir.path().join("v")).unwrap();
    Site::load(&dir.path().join("v")).unwrap()
}

fn sent(response: &Response, site: Option<&Site>) -> String {
    let mut out = Vec::new();
    write_response(&mut out, response, site).unwrap();
    String::from_utf8(out).unwrap()
}

#[test]
fn the_end_of_a_head_is_the_empty_line() {
    assert_eq!(head_end(b"GET / HTTP/1.1\r\nHost: a\r\n\r\nbody"), Some((23, 27)));
    assert_eq!(head_end(b"GET / HTTP/1.1\n\n"), Some((14, 16)));
    assert_eq!(head_end(b"GET / HTTP/1.1\r\nHost: a\r\n"), None);
    assert_eq!(head_end(b""), None);
}

#[test]
fn a_request_is_read_with_its_path_decoded_and_its_query_dropped() {
    let request = parse(b"GET /a%20b/%C3%A4.html?x=1#top HTTP/1.1\r\nHost: example\r\nIf-None-Match: \"abc\"").unwrap();
    assert_eq!(request, Request { path: "/a b/\u{e4}.html".to_string(), sent: "/a%20b/%C3%A4.html".to_string(), if_none_match: Some("\"abc\"".to_string()), host: Some("example".to_string()), query: Some("x=1".to_string()), keep_alive: true, ..Request::default() });
    assert_eq!(parse(b"HEAD / HTTP/1.0").unwrap().method, Method::Head);
    assert_eq!(parse(b"OPTIONS * HTTP/1.1").unwrap().path, "*");
    assert_eq!(parse(b"GET /x HTTP/1.1\nHost: a").unwrap().path, "/x");
    assert_eq!(parse(b"GET /a+b HTTP/1.1").unwrap().path, "/a+b");
}

#[test]
fn a_bad_request_is_refused_with_its_reason_and_another_method_is_a_405() {
    for bad in [&b"GET / HTTP/2"[..], b"GET /", b"GET  / HTTP/1.1", b"GET http://x/ HTTP/1.1", b"GET x HTTP/1.1", b"GET /%zz HTTP/1.1", b"GET /% HTTP/1.1", b"GET /%+a HTTP/1.1", b"GET /%00 HTTP/1.1", b"GET /%0a HTTP/1.1", b"GET /%ff HTTP/1.1", b"G\x01T / HTTP/1.1", b"GET * HTTP/1.1", b"GET / HTTP/1.1\r\nno colon", b"GET / HTTP/1.1\r\n bad: x", b"GET / HTTP/1.1\r\n: x", b"\xff\xfe"] {
        assert!(matches!(parse(bad), Err(Refusal::Bad(_))), "{:?}", String::from_utf8_lossy(bad));
    }
    for other in [&b"POST / HTTP/1.1"[..], b"PUT /x HTTP/1.1", b"DELETE / HTTP/1.1", b"CONNECT a:1 HTTP/1.1", b"TRACE / HTTP/1.1"] {
        assert_eq!(parse(other), Err(Refusal::Method));
    }
    let many: String = (0..=MAX_HEADERS).map(|n| format!("\r\nX-{n}: v")).collect();
    assert!(matches!(parse(format!("GET / HTTP/1.1{many}").as_bytes()), Err(Refusal::Bad(_))));
}

#[test]
fn dates_are_those_of_http() {
    assert_eq!(http_date(0), "Thu, 01 Jan 1970 00:00:00 GMT");
    assert_eq!(http_date(784_111_777), "Sun, 06 Nov 1994 08:49:37 GMT");
    assert_eq!(http_date(1_800_000_000), "Fri, 15 Jan 2027 08:00:00 GMT");
    assert_eq!(http_date(951_782_400), "Tue, 29 Feb 2000 00:00:00 GMT");
}

#[test]
fn a_location_keeps_the_unreserved_and_escapes_the_rest() {
    assert_eq!(encode_path("/docs/a b/\u{e4}"), "/docs/a%20b/%C3%A4");
    assert_eq!(encode_path("/x\r\nSet-Cookie: y"), "/x%0D%0ASet-Cookie%3A%20y");
}

#[test]
fn an_entity_tag_matches_as_a_list_a_weak_tag_or_a_star() {
    assert!(etag_matches("\"abc\"", "abc"));
    assert!(etag_matches("\"x\", W/\"abc\"", "abc"));
    assert!(etag_matches("*", "abc"));
    assert!(!etag_matches("\"abd\"", "abc"));
    assert!(!etag_matches("", "abc"));
}

#[test]
fn an_entity_tag_in_a_request_must_be_quoted_as_the_standard_says() {
    for lenient in ["abc", "\"abc", "abc\"", "\"\"abc\"\"", "W/abc", "'abc'", "\"abc\"x", "W/\"abd\""] {
        assert!(!etag_matches(lenient, "abc"), "{lenient}");
    }
    assert!(etag_matches("W/\"abc\"", "abc") && etag_matches("  \"x\" ,\t\"abc\"  ", "abc"));
    assert!(!etag_matches("\"\"", "abc") && !etag_matches("\"", "abc") && etag_matches("\"\"", ""));
}

#[test]
fn the_end_of_a_head_is_found_from_where_the_last_look_stopped_and_across_two_reads() {
    let head = b"GET / HTTP/1.1\r\nHost: a\r\n\r\nrest";
    for cut in 1..head.len() {
        let (first, whole) = (&head[..cut], &head[..]);
        let seen = if head_end_from(first, 0).is_some() { continue } else { cut };
        assert_eq!(head_end_from(whole, seen.saturating_sub(3)), head_end(whole), "cut at {cut}");
    }
    assert_eq!(head_end_from(b"abc", 99), None, "a start past the end looks at no bytes");
    assert_eq!(head_end_from(b"x\n\ny", 1), Some((1, 3)));
}

#[test]
fn a_file_is_answered_with_its_headers_and_bytes_and_a_head_without_the_bytes() {
    let dir = TempDir::new("azproxy-http");
    let site = site(&dir);
    let response = respond(Some(&site), &get("/style.css"), 784_111_777);
    assert_eq!(response.status, 200);
    assert_eq!(response.header("Content-Length"), Some("14"));
    assert!(response.header("Content-Type").unwrap().starts_with("text/css"));
    assert_eq!(response.header("Cache-Control"), Some("no-cache"));
    assert_eq!(response.header("X-Content-Type-Options"), Some("nosniff"));
    assert_eq!(response.header("Date"), Some("Sun, 06 Nov 1994 08:49:37 GMT"));
    let text = sent(&response, Some(&site));
    assert!(text.starts_with("HTTP/1.1 200 OK\r\n"), "{text}");
    assert!(text.ends_with("\r\n\r\nbody{margin:0}"), "{text}");
    let head = respond(Some(&site), &Request { method: Method::Head, ..get("/style.css") }, 0);
    assert_eq!(head.header("Content-Length"), Some("14"));
    assert!(sent(&head, Some(&site)).ends_with("\r\n\r\n"));
}

#[test]
fn a_matching_tag_is_a_304_without_a_body() {
    let dir = TempDir::new("azproxy-http");
    let site = site(&dir);
    let etag = site.get("index.html").unwrap().etag.clone();
    let request = Request { if_none_match: Some(format!("\"{etag}\"")), ..get("/") };
    let response = respond(Some(&site), &request, 0);
    assert_eq!(response.status, 304);
    assert_eq!(response.header("ETag"), Some(format!("\"{etag}\"").as_str()));
    assert!(sent(&response, Some(&site)).ends_with("\r\n\r\n"));
    let other = respond(Some(&site), &Request { if_none_match: Some("\"zzz\"".to_string()), ..get("/") }, 0);
    assert_eq!(other.status, 200);
}

#[test]
fn a_folder_without_its_slash_is_moved_and_a_missing_path_gets_the_page_of_the_site() {
    let dir = TempDir::new("azproxy-http");
    let site = site(&dir);
    let moved = respond(Some(&site), &get("/docs"), 0);
    assert_eq!((moved.status, moved.header("Location")), (301, Some("/docs/")));
    let missing = respond(Some(&site), &get("/nope"), 0);
    assert_eq!(missing.status, 404);
    assert!(sent(&missing, Some(&site)).ends_with("<h1>not here</h1>"));
}

#[test]
fn no_live_version_is_a_503_that_says_when_to_come_back_and_options_is_a_204() {
    let none = respond(None, &get("/"), 0);
    assert_eq!((none.status, none.header("Retry-After")), (503, Some("30")));
    let options = respond(None, &Request { method: Method::Options, path: "*".to_string(), ..Request::default() }, 0);
    assert_eq!((options.status, options.header("Allow")), (204, Some("GET, HEAD, OPTIONS")));
    let refused = refuse(&Refusal::Method, 0);
    assert_eq!((refused.status, refused.header("Allow")), (405, Some("GET, HEAD, OPTIONS")));
    let bad = refuse(&Refusal::Bad("why"), 0);
    assert_eq!(bad.status, 400);
    assert!(sent(&bad, None).contains("bad request: why"));
}

#[test]
fn the_host_is_read_in_lower_case_without_its_port() {
    let host = |text: &str| parse(format!("GET / HTTP/1.1\r\nHost: {text}").as_bytes()).map(|request| request.host);
    assert_eq!(host("Example.TEST"), Ok(Some("example.test".to_string())));
    assert_eq!(host("example.test:8443"), Ok(Some("example.test".to_string())));
    assert_eq!(host("  a-b_c.test "), Ok(Some("a-b_c.test".to_string())));
    assert_eq!(host("[::1]:80"), Ok(None), "an address in brackets names no site");
    assert_eq!(host("[::1]"), Ok(None));
    assert_eq!(parse(b"GET / HTTP/1.1").unwrap().host, None);
}

#[test]
fn a_host_header_that_is_no_host_is_a_400_so_that_two_readers_cannot_read_it_two_ways() {
    let host = |text: &str| parse(format!("GET / HTTP/1.1\r\nHost: {text}").as_bytes());
    for bad in ["", "a b", "a/b", "a:x", "a@b", "exa\u{e4}mple.test", "[::1", "[]", "[zz]:80", "[::1]:x", "[::1]x", &"a".repeat(254)] {
        assert_eq!(host(bad), Err(Refusal::Bad("the Host header is not a host name")), "{bad:?}");
    }
}

#[test]
fn a_request_with_two_host_headers_is_a_400() {
    let request = parse(b"GET / HTTP/1.1\r\nHost: first.test\r\nHost: second.test");
    assert_eq!(request, Err(Refusal::Bad("more than one Host header")));
    let spelled = parse(b"GET / HTTP/1.1\r\nhost: first.test\r\nHOST: first.test");
    assert_eq!(spelled, Err(Refusal::Bad("more than one Host header")), "the same name twice is two headers too");
}

#[test]
fn a_query_is_kept_for_a_redirect_only_when_it_is_safe() {
    let query = |target: &str| parse(format!("GET {target} HTTP/1.1").as_bytes()).unwrap().query;
    assert_eq!(query("/a?x=1&y=%20z"), Some("x=1&y=%20z".to_string()));
    assert_eq!(query("/a?x=1#frag"), Some("x=1".to_string()));
    assert_eq!(query("/a"), None);
    assert_eq!(query("/a?"), None);
    assert_eq!(query("/a?x=<script>"), None);
    assert_eq!(query("/a?x=\"1\""), None);
    assert_eq!(query(&format!("/a?{}", "q".repeat(MAX_QUERY + 1))), None);
    assert_eq!(query(&format!("/a?{}", "q".repeat(MAX_QUERY))).map(|q| q.len()), Some(MAX_QUERY));
}

#[test]
fn a_redirect_to_https_keeps_the_path_and_the_query_and_the_method() {
    let request = parse(b"GET /docs/a%20b/?x=1 HTTP/1.1\r\nHost: example.test").unwrap();
    let response = redirect_to_https("example.test", 443, &request, 0);
    assert_eq!(response.status, 308);
    assert_eq!(response.header("Location"), Some("https://example.test/docs/a%20b/?x=1"));
    assert!(response.send_body);
    let other = redirect_to_https("example.test", 8443, &request, 0);
    assert_eq!(other.header("Location"), Some("https://example.test:8443/docs/a%20b/?x=1"));
    let head = parse(b"HEAD / HTTP/1.1\r\nHost: example.test").unwrap();
    assert!(!redirect_to_https("example.test", 443, &head, 0).send_body);
    let star = parse(b"OPTIONS * HTTP/1.1\r\nHost: example.test").unwrap();
    assert_eq!(redirect_to_https("example.test", 443, &star, 0).header("Location"), Some("https://example.test/"));
}

#[test]
fn a_redirect_cannot_be_made_to_carry_a_header_of_the_clients_choosing() {
    let request = parse(b"GET /a%0d%0aSet-Cookie:x HTTP/1.1\r\nHost: example.test");
    assert!(matches!(request, Err(Refusal::Bad(_))), "a control character in the path is refused before a redirect is made");
    let request = parse(b"GET /a?x=1%0d%0aSet-Cookie:x HTTP/1.1\r\nHost: example.test").unwrap();
    let location = redirect_to_https("example.test", 443, &request, 0).header("Location").unwrap().to_string();
    assert!(!location.contains(['\r', '\n']), "{location:?}");
}

#[test]
fn hsts_is_added_on_request() {
    let mut response = plain(200, "x", 0);
    assert_eq!(response.header("Strict-Transport-Security"), None);
    add_hsts(&mut response);
    assert_eq!(response.header("Strict-Transport-Security"), Some("max-age=15552000"));
}

/// A request as it comes over the wire: `path` and the lines of `headers`.
fn asked(path: &str, headers: &[&str]) -> Request {
    let mut head = format!("GET {path} HTTP/1.1\r\nHost: x");
    for header in headers {
        head.push_str("\r\n");
        head.push_str(header);
    }
    parse(head.as_bytes()).unwrap()
}

/// The version made from `text` and `files`, held both ways: read from the disk at each request, and kept in memory.
fn held_both_ways(dir: &TempDir, text: &str, files: &[(&str, &[u8])]) -> [Site; 2] {
    let keys = keyset();
    let (bytes, _) = container_with(&keys, text, SITE, 1, files);
    let folder = dir.path().join("v");
    crate::fixtures::decode(&open(bytes, &keys), &folder).unwrap();
    let disk = Site::load_with(&folder, None).unwrap();
    let memory = Site::load_with(&folder, Some(&Limits::default())).unwrap();
    assert_eq!(disk.pinned_bytes(), 0);
    assert!(memory.pinned_bytes() > 0, "the files of the test fit in the memory of the default settings");
    [disk, memory]
}

/// What is sent for `request`: the answer, and the bytes on the wire.
fn answer(site: &Site, request: &Request) -> (Response, String) {
    let response = respond(Some(site), request, 784_111_777);
    let text = sent(&response, Some(site));
    (response, text)
}

fn body_of(text: &str) -> &str {
    text.split_once("\r\n\r\n").map_or("", |(_, body)| body)
}

#[test]
fn a_file_with_copies_is_answered_with_the_copy_the_browser_likes_best_under_a_tag_of_its_own() {
    let dir = TempDir::new("azproxy-http");
    let files: [(&str, &[u8]); 3] = [("index.html", b"<h1>front</h1>"), ("variants/br/index.html", b"BR-COPY"), ("variants/gzip/index.html", b"GZIP-COPY-X")];
    for site in held_both_ways(&dir, &authored(""), &files) {
        let etag = site.get("index.html").unwrap().etag.clone();
        let with = |encoding: &str| answer(&site, &asked("/", &[&format!("Accept-Encoding: {encoding}")]));
        let (plain, text) = answer(&site, &asked("/", &[]));
        assert_eq!((plain.status, plain.header("Content-Length"), plain.header("Content-Encoding")), (200, Some("14"), None));
        assert_eq!((plain.header("ETag"), plain.header("Vary")), (Some(format!("\"{etag}\"").as_str()), Some("Accept-Encoding")));
        assert_eq!(body_of(&text), "<h1>front</h1>");
        assert_eq!(matches!(plain.body, Body::Memory { .. }), site.pinned_bytes() > 0, "a body that is kept is sent from memory, any other from the disk");
        for (header, copy, length, body) in [("gzip, deflate, br", "br", "7", "BR-COPY"), ("BR", "br", "7", "BR-COPY"), ("*", "br", "7", "BR-COPY"), ("gzip", "gzip", "11", "GZIP-COPY-X"), ("br;q=0, gzip", "gzip", "11", "GZIP-COPY-X"), ("gzip;q=1, br;q=0.4", "gzip", "11", "GZIP-COPY-X"), ("gzip;q=0.5, br;q=0.5", "br", "7", "BR-COPY")] {
            let (response, text) = with(header);
            assert_eq!((response.status, response.header("Content-Encoding"), response.header("Content-Length")), (200, Some(copy), Some(length)), "{header}");
            assert_eq!(response.header("ETag"), Some(format!("\"{etag}-{copy}\"").as_str()), "{header}");
            assert_eq!(response.header("Vary"), Some("Accept-Encoding"));
            assert_eq!(body_of(&text), body, "{header}");
        }
        for header in ["identity", "br;q=0", "deflate", "gzip;q=0, br;q=0", ""] {
            let (response, text) = with(header);
            assert_eq!((response.header("Content-Encoding"), response.header("Content-Length")), (None, Some("14")), "{header:?}");
            assert_eq!(body_of(&text), "<h1>front</h1>");
        }
    }
}

#[test]
fn a_copy_has_a_tag_of_its_own_so_a_304_is_for_the_same_copy_only() {
    let dir = TempDir::new("azproxy-http");
    let files: [(&str, &[u8]); 2] = [("index.html", b"<h1>front</h1>"), ("variants/br/index.html", b"BR-COPY")];
    for site in held_both_ways(&dir, &authored(""), &files) {
        let etag = site.get("index.html").unwrap().etag.clone();
        let ask = |tag: &str, encoding: &str| answer(&site, &asked("/", &[&format!("If-None-Match: \"{tag}\""), &format!("Accept-Encoding: {encoding}")]));
        let (same, text) = ask(&format!("{etag}-br"), "br");
        assert_eq!((same.status, same.header("ETag"), same.header("Vary")), (304, Some(format!("\"{etag}-br\"").as_str()), Some("Accept-Encoding")));
        assert!(text.ends_with("\r\n\r\n") && !text.contains("Content-Length"), "{text}");
        let (other, text) = ask(&etag, "br");
        assert_eq!(other.status, 200, "a browser that holds the plain file is sent the copy it asks for now");
        assert_eq!(body_of(&text), "BR-COPY");
        assert_eq!(ask(&format!("{etag}-br"), "identity").0.status, 200);
        assert_eq!(ask(&etag, "identity").0.status, 304);
        let head = respond(Some(&site), &Request { method: Method::Head, accept_encoding: Some("br".to_string()), ..get("/") }, 0);
        assert_eq!(head.header("Content-Length"), Some("7"));
        assert!(sent(&head, Some(&site)).ends_with("\r\n\r\n"));
    }
}

#[test]
fn a_file_without_copies_says_nothing_about_encodings() {
    let dir = TempDir::new("azproxy-http");
    let site = site(&dir);
    let (response, _) = answer(&site, &asked("/style.css", &["Accept-Encoding: br, gzip"]));
    assert_eq!((response.header("Vary"), response.header("Content-Encoding")), (None, None));
}

#[test]
fn a_range_is_answered_from_the_bytes_of_the_file_and_what_cannot_be_read_as_one_gets_the_whole_file() {
    let dir = TempDir::new("azproxy-http");
    let big: Vec<u8> = (0..100u8).map(|n| b'0' + n % 10).collect();
    let files: [(&str, &[u8]); 4] = [("index.html", b"<h1>front</h1>"), ("big.bin", &big), ("variants/br/big.bin", b"BRBR"), ("404.html", b"<h1>not here</h1>")];
    for site in held_both_ways(&dir, &authored(""), &files) {
        let range = |value: &str| answer(&site, &asked("/big.bin", &[&format!("Range: {value}")]));
        for (header, span, length, body) in [("bytes=10-19", "bytes 10-19/100", "10", "0123456789"), ("bytes=95-", "bytes 95-99/100", "5", "56789"), ("bytes=-5", "bytes 95-99/100", "5", "56789"), ("bytes=90-200", "bytes 90-99/100", "10", "0123456789"), ("bytes=0-0", "bytes 0-0/100", "1", "0")] {
            let (response, text) = range(header);
            assert_eq!((response.status, response.header("Content-Range"), response.header("Content-Length")), (206, Some(span), Some(length)), "{header}");
            assert_eq!(body_of(&text), body, "{header}");
            assert_eq!(response.header("Accept-Ranges"), Some("bytes"));
        }
        let (whole, text) = answer(&site, &asked("/big.bin", &[]));
        assert_eq!((whole.status, whole.header("Accept-Ranges"), whole.header("Content-Length"), whole.header("Content-Range")), (200, Some("bytes"), Some("100"), None));
        assert_eq!(body_of(&text).len(), 100);
        for header in ["bytes=5-2", "bytes=0-1,5-6", "items=1-2", "bytes=", "bytes=-0", "bytes=a-b", "10-20"] {
            let (response, text) = range(header);
            assert_eq!((response.status, body_of(&text).len()), (200, 100), "{header}");
        }
        let (outside, text) = range("bytes=100-");
        assert_eq!((outside.status, outside.header("Content-Range")), (416, Some("bytes */100")));
        assert_eq!(body_of(&text), "the range starts after the end of the file\n");
        let (conditional, _) = answer(&site, &asked("/big.bin", &["Range: bytes=0-1", "If-Range: \"anything\""]));
        assert_eq!(conditional.status, 200, "a range that is conditional is answered with the whole file");
        let (copy, text) = answer(&site, &asked("/big.bin", &["Range: bytes=2-3", "Accept-Encoding: br"]));
        assert_eq!((copy.status, copy.header("Content-Encoding"), body_of(&text)), (206, None, "23"), "a range counts the bytes of the file, not of a copy");
        let head = respond(Some(&site), &Request { method: Method::Head, range: Some("bytes=0-9".to_string()), ..get("/big.bin") }, 0);
        assert_eq!((head.status, head.header("Content-Length")), (206, Some("10")));
        assert!(sent(&head, Some(&site)).ends_with("\r\n\r\n"));
        let (missing, text) = answer(&site, &asked("/nope", &["Range: bytes=0-3"]));
        assert_eq!((missing.status, body_of(&text)), (404, "<h1>not here</h1>"), "the page for a missing path is not cut");
    }
}

#[test]
fn a_range_is_read_for_the_size_of_the_file() {
    assert_eq!(span_of(Some("bytes=0-9"), 100), Span::Part(0, 9));
    assert_eq!(span_of(Some("bytes=99-"), 100), Span::Part(99, 99));
    assert_eq!(span_of(Some("bytes=-1000"), 100), Span::Part(0, 99), "a suffix longer than the file is the file");
    assert_eq!(span_of(Some(" bytes=3-4 "), 100), Span::Part(3, 4));
    assert_eq!(span_of(Some("bytes=0-0"), 0), Span::Outside);
    assert_eq!(span_of(Some("bytes=-3"), 0), Span::Outside);
    assert_eq!(span_of(Some("bytes=0-99999999999999999999999"), 100), Span::Whole, "a number that is no number of ours is not a range");
    assert_eq!(span_of(None, 100), Span::Whole);
}

#[test]
fn the_rules_of_the_version_redirect_rewrite_and_leave_the_page_of_a_missing_path_without_a_tag() {
    let dir = TempDir::new("azproxy-http");
    let more = "\n[[redirect]]\nfrom = \"/old/*\"\nto = \"/new/*\"\nstatus = 301\n\n[[rewrite]]\nfrom = \"/app/*\"\nto = \"/shell.html\"\nonly_if_missing = false\n\n[[rewrite]]\nfrom = \"/spa/*\"\nto = \"/index.html\"\nonly_if_missing = true\n";
    let files: [(&str, &[u8]); 5] = [("index.html", b"<h1>front</h1>"), ("shell.html", b"<h1>shell</h1>"), ("404.html", b"<h1>not here</h1>"), ("new/a.html", b"<h1>new a</h1>"), ("spa/real.html", b"<h1>real</h1>")];
    for site in held_both_ways(&dir, &authored(more), &files) {
        let (moved, text) = answer(&site, &asked("/old/a.html?x=1", &[]));
        assert_eq!((moved.status, moved.header("Location")), (301, Some("/new/a.html?x=1")));
        assert_eq!(body_of(&text), "this address has moved\n");
        let head = respond(Some(&site), &Request { method: Method::Head, ..asked("/old/a.html", &[]) }, 0);
        assert_eq!((head.status, head.header("Location")), (301, Some("/new/a.html")));
        assert!(sent(&head, Some(&site)).ends_with("\r\n\r\n"));
        let (shell, text) = answer(&site, &asked("/app/deep/path", &[]));
        assert_eq!((shell.status, body_of(&text)), (200, "<h1>shell</h1>"), "a rewrite without a condition comes before the files");
        assert_eq!(shell.header("ETag"), answer(&site, &asked("/shell.html", &[])).0.header("ETag"));
        assert_eq!(body_of(&answer(&site, &asked("/spa/real.html", &[])).1), "<h1>real</h1>", "a file is there, so the rewrite that waits for none does not apply");
        assert_eq!(body_of(&answer(&site, &asked("/spa/other", &[])).1), "<h1>front</h1>");
        let (missing, text) = answer(&site, &asked("/nowhere", &[]));
        assert_eq!((missing.status, body_of(&text), missing.header("Cache-Control"), missing.header("ETag"), missing.header("Accept-Ranges")), (404, "<h1>not here</h1>", Some("no-cache"), None, None));
        let tag = site.get("404.html").unwrap().etag.clone();
        let (again, _) = answer(&site, &asked("/nowhere", &[&format!("If-None-Match: \"{tag}\"")]));
        assert_eq!(again.status, 404, "a 304 would tell the browser that the page it holds is the page of this path");
        for path in ["/nowhere.js", "/spa/gone.js"] {
            let (missing, text) = answer(&site, &asked(path, &[]));
            assert_eq!((missing.status, body_of(&text)), (404, "<h1>not here</h1>"), "{path}: the page of the app is no script");
            let kept: Vec<&str> = missing.headers.iter().filter(|(name, _)| *name == "Cache-Control").map(|(_, value)| value.as_str()).collect();
            assert_eq!(kept, ["no-store"], "{path}");
        }
    }
}

#[test]
fn a_denied_path_is_a_403_with_the_page_the_version_names_or_without_one() {
    let dir = TempDir::new("azproxy-http");
    let app = |routes: &str| format!("format = 2\nmin_azproxy = \"{PROGRAM}\"\n\n[site]\nname = \"App\"\nhosts = [\"{HOST}\"]\nkind = \"wasix\"\n\n[routes]\n{routes}\n[run]\nruntime = {{ tool = \"php\", version = \"8.3.2102\", sha256 = \"sha256-{}\" }}\ncommand = [\"php\", \"-S\", \"127.0.0.1:${{PORT}}\"]\n", "f2".repeat(32));
    let files: [(&str, &[u8]); 4] = [("index.html", b"<h1>front</h1>"), ("403.html", b"<h1>forbidden</h1>"), ("private/a.txt", b"secret"), ("404.html", b"<h1>not here</h1>")];
    for site in held_both_ways(&dir, &app("error_403 = \"/403.html\"\ndeny = [\"/private/*\", \"/.git*\"]\n"), &files) {
        let (denied, text) = answer(&site, &asked("/private/a.txt", &[]));
        assert_eq!((denied.status, body_of(&text), denied.header("Cache-Control"), denied.header("ETag")), (403, "<h1>forbidden</h1>", Some("no-cache"), None));
        assert_eq!(answer(&site, &asked("/.gitignore", &[])).0.status, 403);
        assert_eq!(answer(&site, &asked("/index.html", &[])).0.status, 404, "a file of a site with an app is given by the app, or by no one");
    }
    let dir = TempDir::new("azproxy-http-plain");
    for site in held_both_ways(&dir, &app("deny = [\"/private/*\"]\n"), &files) {
        let (denied, text) = answer(&site, &asked("/private/a.txt", &[]));
        assert_eq!((denied.status, body_of(&text)), (403, "forbidden\n"));
    }
}

#[test]
fn a_page_that_needs_isolation_carries_the_two_headers_on_every_answer() {
    let dir = TempDir::new("azproxy-http");
    let app = |requires: &str| format!("format = 2\nmin_azproxy = \"{PROGRAM}\"\n\n[site]\nname = \"App\"\nhosts = [\"{HOST}\"]\nkind = \"client-run\"\n\n[client]\nrequires = {requires}\n\n[client.app]\nshell = \"/index.html\"\nstate = {{ persist = \"opfs\", quota_mb = 100 }}\nnetwork = \"none\"\n");
    let files: [(&str, &[u8]); 3] = [("index.html", b"<h1>app</h1>"), ("docs/index.html", b"<h1>docs</h1>"), ("big.bin", &[7u8; 64])];
    for site in held_both_ways(&dir, &app("[\"opfs\", \"cross-origin-isolation\"]"), &files) {
        let tag = site.get("index.html").unwrap().etag.clone();
        for (request, status) in [
            (asked("/", &[]), 200),
            (asked("/", &[&format!("If-None-Match: \"{tag}\"")]), 304),
            (asked("/docs", &[]), 301),
            (asked("/nope", &[]), 404),
            (asked("/big.bin", &["Range: bytes=1-2"]), 206),
        ] {
            let (response, _) = answer(&site, &request);
            assert_eq!(response.status, status, "{}", request.path);
            assert_eq!(response.header("Cross-Origin-Opener-Policy"), Some("same-origin"), "{} {status}", request.path);
            assert_eq!(response.header("Cross-Origin-Embedder-Policy"), Some("require-corp"), "{} {status}", request.path);
        }
    }
    let dir = TempDir::new("azproxy-http-no-isolation");
    for site in held_both_ways(&dir, &app("[\"opfs\"]"), &files) {
        let (response, _) = answer(&site, &asked("/", &[]));
        assert_eq!((response.header("Cross-Origin-Opener-Policy"), response.header("Cross-Origin-Embedder-Policy")), (None, None), "the other words are features of the browser");
    }
    let dir = TempDir::new("azproxy-http-static");
    let site = site(&dir);
    assert_eq!(answer(&site, &asked("/", &[])).0.header("Cross-Origin-Opener-Policy"), None);
}

#[test]
fn the_cache_and_header_rules_of_the_version_go_with_the_answer_and_a_hashed_name_is_kept_for_a_year() {
    let dir = TempDir::new("azproxy-http");
    let more = "\n[[cache]]\nmatch = \"/img/*\"\nttl = \"1d\"\n\n[[cache]]\nmatch = \"/app/*\"\nttl = \"1h\"\n\n[[rewrite]]\nfrom = \"/app/*\"\nto = \"/index.html\"\n\n[[header]]\nmatch = \"/*\"\nset = { Referrer-Policy = \"same-origin\" }\n\n[optimize]\nhashed_names = \"detect\"\n";
    let files: [(&str, &[u8]); 4] = [("index.html", b"<h1>front</h1>"), ("img/logo.png", b"PNG"), ("app.3f9c1e2a7b4d.js", b"js"), ("404.html", b"<h1>not here</h1>")];
    for site in held_both_ways(&dir, &authored(more), &files) {
        let cache = |path: &str| answer(&site, &asked(path, &[])).0.header("Cache-Control").map(str::to_string);
        assert_eq!(cache("/img/logo.png").as_deref(), Some("public, max-age=86400"));
        assert_eq!(cache("/app.3f9c1e2a7b4d.js").as_deref(), Some(crate::edge::IMMUTABLE));
        assert_eq!(cache("/").as_deref(), Some("no-cache"));
        assert_eq!(answer(&site, &asked("/", &[])).0.header("Referrer-Policy"), Some("same-origin"));
        assert_eq!(answer(&site, &asked("/index.html", &[])).0.header("Referrer-Policy"), Some("same-origin"));
        // A file that another address was rewritten to is dressed by the rules of the address that was asked for.
        assert_eq!(cache("/app/deep/link").as_deref(), Some("public, max-age=3600"));
        assert_eq!(answer(&site, &asked("/app/deep/link", &[])).0.header("Referrer-Policy"), Some("same-origin"));
    }
}

#[test]
fn a_path_that_starts_with_two_slashes_is_the_path_with_one_and_a_preview_redirect_cannot_leave_the_host() {
    let request = parse(b"GET //evil.example/?azp-preview=VALID HTTP/1.1\r\nHost: site.example.org").unwrap();
    assert_eq!((request.path.as_str(), request.query.as_deref()), ("/evil.example/", Some("azp-preview=VALID")));
    let response = preview_redirect(&request, "TOKEN", 100, false, 0);
    assert_eq!((response.status, response.header("Location")), (302, Some("/evil.example/")));
    assert_eq!(parse(b"GET ///a//b HTTP/1.1").unwrap().path, "/a//b");
    assert_eq!(parse(b"GET /%2F%2Fevil.example/ HTTP/1.1").unwrap().path, "/evil.example/", "the slashes of a path that was written %2F are the same slashes");
}

#[test]
fn a_request_keeps_the_connection_when_it_is_http_1_1_with_no_close_and_no_body() {
    let keeps = |head: &str| parse(head.as_bytes()).unwrap().keep_alive;
    assert!(keeps("GET / HTTP/1.1\r\nHost: x"));
    assert!(keeps("GET / HTTP/1.1\r\nHost: x\r\nConnection: keep-alive"));
    assert!(keeps("GET / HTTP/1.1\r\nHost: x\r\nContent-Length: 0"));
    assert!(!keeps("GET / HTTP/1.0\r\nHost: x"));
    assert!(!keeps("GET / HTTP/1.1\r\nHost: x\r\nConnection: close"));
    assert!(!keeps("GET / HTTP/1.1\r\nHost: x\r\nconnection: Keep-Alive, Close"));
    assert!(!keeps("GET / HTTP/1.1\r\nHost: x\r\nContent-Length: 30"));
    assert!(!keeps("GET / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked"));
}

/// A writer that counts its calls.
struct Counted {
    bytes: Vec<u8>,
    writes: usize,
}

impl std::io::Write for Counted {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.writes += 1;
        self.bytes.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_small_body_goes_out_in_the_write_of_the_head_and_the_head_says_whether_the_connection_stays() {
    let mut response = plain(200, "hello", 0);
    set_connection(&mut response, true);
    let mut out = Counted { bytes: Vec::new(), writes: 0 };
    write_response(&mut out, &response, None).unwrap();
    let text = String::from_utf8(out.bytes).unwrap();
    assert_eq!(out.writes, 1, "{text}");
    assert!(text.contains("Connection: keep-alive\r\n") && !text.contains("Connection: close") && text.ends_with("\r\n\r\nhello\n"), "{text}");
    set_connection(&mut response, false);
    assert_eq!(response.header("Connection"), Some("close"));
    assert_eq!(response.headers.iter().filter(|(name, _)| *name == "Connection").count(), 1);
    let big = bytes(200, vec![7; JOINED_BODY_BYTES + 1], 0);
    let mut out = Counted { bytes: Vec::new(), writes: 0 };
    write_response(&mut out, &big, None).unwrap();
    assert_eq!(out.writes, 2);
}

#[test]
fn an_answer_for_one_visitor_is_private_whatever_the_rules_of_the_site_say() {
    for (rule, want) in [
        ("public, max-age=600", "private, max-age=600"),
        ("max-age=600", "private, max-age=600"),
        ("public, max-age=31536000, immutable", "private, max-age=31536000, immutable"),
        ("public, s-maxage=600, stale-while-revalidate=60", "private"),
        ("private, no-cache", "private, no-cache"),
        ("no-cache", "private, no-cache"),
        ("No-Store", "No-Store"),
        ("", "private"),
    ] {
        for own in [true, false] {
            let mut response = plain(200, "x", 0);
            response.headers.retain(|(name, _)| *name != "Cache-Control");
            if own { response.headers.push(("Cache-Control", rule.to_string())) } else { response.extra.push(("cache-control".to_string(), rule.to_string())) }
            response.extra.extend([("CDN-Cache-Control".to_string(), "max-age=600".to_string()), ("Surrogate-Control".to_string(), "max-age=600".to_string()), ("Expires".to_string(), "x".to_string()), ("X-Own".to_string(), "1".to_string())]);
            make_personal(&mut response);
            assert_eq!(response.header("Cache-Control"), Some(want), "{rule}");
            assert_eq!((response.header("CDN-Cache-Control"), response.header("Surrogate-Control"), response.header("Expires"), response.header("X-Own"), response.header("Vary")), (None, None, None, Some("1"), Some("Cookie")));
        }
    }
    let mut response = plain(200, "x", 0);
    response.headers.retain(|(name, _)| *name != "Cache-Control");
    make_personal(&mut response);
    assert_eq!(response.header("Cache-Control"), Some("private, no-cache"));
}

static CHROME: &str = "Accept: image/avif,image/webp,image/apng,image/svg+xml,image/*,*/*;q=0.8";
static SAFARI_14: &str = "Accept: image/webp,image/png,image/svg+xml,image/*;q=0.8,video/*;q=0.8,*/*;q=0.5";

#[test]
fn a_picture_goes_out_in_the_smallest_form_that_the_browser_names_at_the_same_address() {
    let dir = TempDir::new("azproxy-http");
    let files: [(&str, &[u8]); 7] = [
        ("index.html", b"<img src=a.jpg>"),
        ("a.jpg", b"THE-JPEG-AS-IT-IS"),
        ("b.png", b"PNG"),
        ("c.png", b"THE-PNG"),
        ("_azl/pic/avif/a.jpg", b"AVIF"),
        ("_azl/pic/webp/a.jpg", b"WEBP-FORM"),
        ("_azl/pic/webp/b.png", b"LARGER"),
    ];
    for site in held_both_ways(&dir, &authored(""), &files) {
        let tag = |path: &str| format!("\"{}\"", site.get(path).unwrap().etag);
        for (accept, kind, body, tag) in [
            (CHROME, "image/avif", "AVIF", tag("_azl/pic/avif/a.jpg")),
            (SAFARI_14, "image/webp", "WEBP-FORM", tag("_azl/pic/webp/a.jpg")),
            ("Accept: image/avif;q=0, image/webp;q=0.3", "image/webp", "WEBP-FORM", tag("_azl/pic/webp/a.jpg")),
            ("Accept: image/*, */*;q=0.8", "image/jpeg", "THE-JPEG-AS-IT-IS", tag("a.jpg")),
            ("X-None: 1", "image/jpeg", "THE-JPEG-AS-IT-IS", tag("a.jpg")),
        ] {
            let (response, text) = answer(&site, &asked("/a.jpg", &[accept]));
            assert_eq!((response.status, response.header("Content-Type"), body_of(&text)), (200, Some(kind), body), "{accept}");
            assert_eq!((response.header("Vary"), response.header("ETag")), (Some("Accept"), Some(tag.as_str())), "{accept}: a memory between the server and the browser keeps the forms apart");
            assert_eq!(response.header("Content-Length"), Some(body.len().to_string().as_str()));
            let (again, _) = answer(&site, &asked("/a.jpg", &[accept, &format!("If-None-Match: {tag}")]));
            assert_eq!((again.status, again.header("Vary")), (304, Some("Accept")), "{accept}");
        }
        let (other, _) = answer(&site, &asked("/a.jpg", &[SAFARI_14, &format!("If-None-Match: {}", tag("_azl/pic/avif/a.jpg"))]));
        assert_eq!(other.status, 200, "the tag of one form is no tag of another");
        let (part, text) = answer(&site, &asked("/a.jpg", &[CHROME, "Range: bytes=1-2"]));
        assert_eq!((part.status, part.header("Content-Range"), body_of(&text)), (206, Some("bytes 1-2/4"), "VI"));
        for path in ["/b.png", "/c.png"] {
            let (response, _) = answer(&site, &asked(path, &[CHROME]));
            assert_eq!((response.header("Content-Type"), response.header("Vary")), (Some("image/png"), None), "{path}: no form of it is smaller");
        }
    }
}
