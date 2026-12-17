use azul_storage::testing::TempDir;

use super::*;
use crate::fixtures::{container, keyset, open, small_site, SITE};

fn get(path: &str) -> Request {
    Request { method: Method::Get, path: path.to_string(), if_none_match: None, host: None, query: None }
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
    assert_eq!(request, Request { method: Method::Get, path: "/a b/\u{e4}.html".to_string(), if_none_match: Some("\"abc\"".to_string()), host: Some("example".to_string()), query: Some("x=1".to_string()) });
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
    let options = respond(None, &Request { method: Method::Options, path: "*".to_string(), if_none_match: None, host: None, query: None }, 0);
    assert_eq!((options.status, options.header("Allow")), (204, Some("GET, HEAD, OPTIONS")));
    let refused = refuse(&Refusal::Method, 0);
    assert_eq!((refused.status, refused.header("Allow")), (405, Some("GET, HEAD, OPTIONS")));
    let bad = refuse(&Refusal::Bad("why"), 0);
    assert_eq!(bad.status, 400);
    assert!(sent(&bad, None).contains("bad request: why"));
}

#[test]
fn the_host_is_read_in_lower_case_without_its_port() {
    let host = |text: &str| parse(format!("GET / HTTP/1.1\r\nHost: {text}").as_bytes()).unwrap().host;
    assert_eq!(host("Example.TEST"), Some("example.test".to_string()));
    assert_eq!(host("example.test:8443"), Some("example.test".to_string()));
    assert_eq!(host("  a-b_c.test "), Some("a-b_c.test".to_string()));
    for bad in ["", "[::1]:80", "[::1]", "a b", "a/b", "a:x", "a@b", "exa\u{e4}mple.test"] {
        assert_eq!(host(bad), None, "{bad:?}");
    }
    assert_eq!(host(&"a".repeat(254)), None);
    assert_eq!(parse(b"GET / HTTP/1.1").unwrap().host, None);
}

#[test]
fn the_first_host_header_counts() {
    let request = parse(b"GET / HTTP/1.1\r\nHost: first.test\r\nHost: second.test").unwrap();
    assert_eq!(request.host.as_deref(), Some("first.test"));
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
