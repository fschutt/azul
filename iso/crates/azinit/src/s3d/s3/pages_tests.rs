use super::*;

const SIGNED: &str = "X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Credential=a&X-Amz-Signature=ab12";

fn ask(method: &str, query: &str, wants: Option<&str>) -> Option<s3s::HttpResponse> {
    let mut req = http::Request::builder().method(method).uri(format!("/b/k?{query}"));
    req = req.header("origin", "https://open.example.test");
    if let Some(wants) = wants {
        req = req.header("access-control-request-method", wants).header("access-control-request-headers", "range");
    }
    preflight(&req.body(()).unwrap())
}

#[test]
fn a_page_reads_through_a_signed_address_and_in_no_other_way() {
    assert!(may_read(&Method::GET, Some(SIGNED)));
    assert!(may_read(&Method::HEAD, Some(SIGNED)));
    for (method, query) in [
        (Method::GET, None),
        (Method::GET, Some("list-type=2&prefix=a")),
        (Method::PUT, Some(SIGNED)),
        (Method::DELETE, Some(SIGNED)),
        (Method::POST, Some(SIGNED)),
    ] {
        assert!(!may_read(&method, query), "{method} {query:?}");
    }
    let mut headers = HeaderMap::new();
    let_read(&mut headers);
    assert_eq!(headers["access-control-allow-origin"], "*");
    assert!(!headers.contains_key("access-control-allow-credentials"), "no page reads with somebody's cookies");
}

#[test]
fn a_browser_that_asks_first_hears_that_it_may_get_a_range() {
    let answer = ask("OPTIONS", SIGNED, Some("GET")).unwrap();
    assert_eq!(answer.status(), 204);
    assert_eq!(answer.headers()["access-control-allow-origin"], "*");
    assert_eq!(answer.headers()["access-control-allow-headers"], "range");
    assert_eq!(answer.headers()["access-control-allow-methods"], "GET, HEAD");
    for (method, query, wants) in [
        ("OPTIONS", SIGNED, Some("PUT")),
        ("OPTIONS", SIGNED, Some("DELETE")),
        ("OPTIONS", SIGNED, None),
        ("OPTIONS", "list-type=2", Some("GET")),
        ("GET", SIGNED, Some("GET")),
        ("PUT", SIGNED, Some("GET")),
    ] {
        assert!(ask(method, query, wants).is_none(), "{method} {query} {wants:?}");
    }
}
