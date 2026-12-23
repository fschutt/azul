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
    let read = refusal(Some("de"), &Sent::Nothing, false, 0);
    assert_eq!((read.status, read.header("Cache-Control"), read.header("Retry-After")), (503, Some("no-store"), Some("30")));
    assert!(text(&read).contains("lang=\"de\"") && !text(&read).contains("abgeschickt"));
    let write = refusal(None, &Sent::NotSaved(Typed::NotShown), true, 0);
    assert!(text(&write).contains("What you sent was not saved.") && !text(&write).contains("<form") && !write.send_body);
    let form = Typed::Form { target: "/a".to_string(), fields: vec![("comment".to_string(), "two words".to_string())] };
    let again = text(&refusal(Some("de"), &Sent::NotSaved(form), false, 0));
    assert!(again.contains("Es steht noch hier.") && again.contains("two words</textarea>") && again.contains("<button>Noch einmal absenden</button>"), "{again}");
}

/// What a visitor gets for `answer` of the app; `loses`: a question of the app got no answer meanwhile.
fn through(method: &str, answer: &str, loses: bool) -> (String, u16) {
    let request = Request { method: method.to_string(), target: "/wp-admin/".to_string(), version: "HTTP/1.1".to_string(), headers: vec![("Accept-Language".to_string(), "en".to_string())] };
    let count = std::cell::Cell::new(7);
    let mut out = Vec::new();
    let added = [("Strict-Transport-Security", "max-age=9"), ("Set-Cookie", "azp-bucket=1")].map(|(name, value)| (name.to_string(), value.to_string()));
    let mut outlet = Outlet::new(&mut out, &request, &added, || count.get());
    count.set(if loses { 8 } else { 7 });
    for part in ["HTTP/1.1 100 Continue\r\n\r\n", answer, "the rest"] {
        outlet.write_all(part.as_bytes()).unwrap();
    }
    let relayed = outlet.end(Relayed { status: 200, bytes: 8, refused: false, content: azrun::bridge::Content::Made, body_read: true, version: Some(3), whole: true });
    (String::from_utf8(out).unwrap().split_off(25), relayed.status)
}

#[test]
fn the_error_of_an_app_that_just_lost_its_database_is_the_page_of_the_proxy() {
    static ERROR: &str = "HTTP/1.1 500 Internal Server Error\r\nContent-Type: text/html\r\n\r\nError establishing a database connection";
    static INSTALLS: &str = "HTTP/1.1 302 Found\r\nlocation: https://shop.example.org/wp-admin/install.php\r\n\r\n";
    static INSTALLS_TOO: &str = "HTTP/1.1 303 See Other\r\nLocation: /core/install.php?langcode=de\r\n\r\n";
    static MOVES: &str = "HTTP/1.1 302 Found\r\nLocation: /wp-login.php\r\n\r\n";
    static PAGE: &str = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\nwp-admin/install.php";
    for answer in [ERROR, INSTALLS, INSTALLS_TOO] {
        let (seen, status) = through("GET", answer, true);
        assert!(seen.starts_with("HTTP/1.1 503") && seen.contains("no-store") && seen.contains("Please try again") && !seen.contains("establishing") && !seen.contains("the rest"), "{seen}");
        assert!(!seen.contains("what you sent") && seen.contains("Strict-Transport-Security: max-age=9") && !seen.contains("azp-bucket") && status == 503);
        // With its database it is the word of the app.
        assert_eq!(through("GET", answer, false), (format!("{answer}the rest"), 200));
    }
    static SCRIPT: &str = "HTTP/1.1 500 Internal Server Error\r\nContent-Type: application/json\r\n\r\n{}";
    static WORKS_ON_IT: &str = "HTTP/1.1 503 Service Unavailable\r\nContent-Type: text/html\r\n\r\nBriefly unavailable";
    for answer in [MOVES, PAGE, SCRIPT, WORKS_ON_IT] {
        assert_eq!(through("GET", answer, true), (format!("{answer}the rest"), 200));
    }
    // The app got the form and may have saved it: nobody says that it did not.
    let (seen, _) = through("POST", ERROR, true);
    assert!(seen.contains("not certain that what you sent was saved") && !seen.contains("was not saved"), "{seen}");
}
