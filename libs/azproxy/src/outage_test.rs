use super::*;
use crate::http::Body;

fn text(response: &Response) -> String {
    match &response.body {
        Body::Bytes(bytes) => String::from_utf8(bytes.clone()).unwrap(),
        _ => String::new(),
    }
}

#[test]
fn a_kept_page_says_on_top_that_it_is_an_old_one() {
    let page = "<!doctype html><html><head><title>Shop</title></head><BODY class=\"a>b\" data-x='>'><h1>Shop</h1></BODY></html>";
    let headers = [("Content-Security-Policy".to_string(), "default-src 'self'".to_string()), ("ETag".to_string(), "\"1\"".to_string()), ("Cache-Control".to_string(), "public".to_string())];
    let response = copy(page.as_bytes(), "text/html; charset=UTF-8", &headers, Some("de-DE,de;q=0.9,en;q=0.8"), false, 0).unwrap();
    let body = text(&response);
    assert!(body.contains("data-x='>'><table") && body.contains("lässt sich nichts speichern") && body.ends_with("<h1>Shop</h1></BODY></html>"), "{body}");
    assert_eq!((response.status, response.header("Cache-Control"), response.header("ETag"), response.header("Content-Security-Policy")), (200, Some("no-store"), None, Some("default-src 'self'")));
    assert_eq!(response.header("Content-Length"), Some(body.len().to_string().as_str()));
    // A policy that forbids styles and scripts has nothing against the line.
    let line = banner("x");
    assert!(!line.contains("style") && !line.contains("<script") && !line.contains("class"));
    assert!(text(&copy(page.as_bytes(), "text/html", &[], Some("fr"), false, 0).unwrap()).contains("Nothing can be saved"));
}

#[test]
fn a_page_without_a_place_for_the_line_is_not_given_and_a_feed_goes_as_it_is() {
    for page in ["no page", "<p>part</p>", "<bodyguard>", "<body class=\"open"] {
        assert!(copy(page.as_bytes(), "text/html", &[], None, false, 0).is_none(), "{page}");
    }
    let feed = copy(b"<rss><body>x</body></rss>", "application/rss+xml", &[], None, false, 0).unwrap();
    assert_eq!((text(&feed).as_str(), feed.header("Content-Type"), feed.header("Cache-Control")), ("<rss><body>x</body></rss>", Some("application/rss+xml"), Some("no-store")));
}

#[test]
fn what_needs_the_database_is_a_503_that_nothing_keeps() {
    let read = refusal(Some("de"), false, false, 0);
    assert_eq!((read.status, read.header("Cache-Control"), read.header("Retry-After")), (503, Some("no-store"), Some("30")));
    assert!(text(&read).contains("lang=\"de\"") && !text(&read).contains("abgeschickt"));
    let write = refusal(None, true, true, 0);
    assert!(text(&write).contains("What you sent was not saved.") && !write.send_body);
}
