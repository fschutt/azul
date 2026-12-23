use std::io::Cursor;

use super::*;

fn read(text: &str) -> Option<Ask<'_>> {
    Ask::read(text.as_bytes())
}

#[test]
fn a_request_of_a_browser_is_read_without_a_copy() {
    let head = "GET /blog/caf%C3%A9/?b=2&a=1 HTTP/1.1\r\nHost: Blog.example:8443\r\nUser-Agent: Mozilla/5.0 (iPhone) Mobile/15\r\nAccept-Encoding: gzip, deflate, br, zstd\r\nAccept-Language: de-DE,de;q=0.9,en;q=0.8\r\nIf-None-Match: \"abc\"\r\nCookie: _ga=1; x=2\r\nSec-Fetch-Mode: navigate";
    let ask = read(head).unwrap();
    assert_eq!((ask.path, ask.query, ask.host, ask.port), ("/blog/caf%C3%A9/", "b=2&a=1", "Blog.example", 8443));
    assert!(ask.keep_alive && !ask.head_only && ask.on_a_phone());
    assert_eq!((languages_text(&ask.language()), ask.wants(), ask.if_none_match, ask.cookie), ("de-de,de,en", Wants::BrOrGzip, "\"abc\"", "_ga=1; x=2"));
    let ask = read("HEAD / HTTP/1.1\r\nHost: a\r\nConnection: close").unwrap();
    assert!(ask.head_only && !ask.keep_alive);
    assert_eq!((ask.port, languages_text(&ask.language()), ask.wants(), ask.query), (0, "", Wants::Plain, ""));
}

#[test]
fn everything_that_two_readers_could_read_in_two_ways_goes_the_long_way() {
    for head in [
        "",
        "GET",
        "GET / HTTP/1.1",
        "GET / HTTP/1.0\r\nHost: a",
        "GET /  HTTP/1.1\r\nHost: a",
        "POST / HTTP/1.1\r\nHost: a",
        "GET //a/b HTTP/1.1\r\nHost: a",
        "GET http://a/ HTTP/1.1\r\nHost: a",
        "GET /a#b HTTP/1.1\r\nHost: a",
        "GET /a\\b HTTP/1.1\r\nHost: a",
        "GET /\u{e9} HTTP/1.1\r\nHost: a",
        "GET / HTTP/1.1\r\nHost: a\r\nHost: a",
        "GET / HTTP/1.1\r\nHost: a:b",
        "GET / HTTP/1.1\r\nHost: a:0",
        "GET / HTTP/1.1\r\nHost: a:99999",
        "GET / HTTP/1.1\r\nHost: [::1]",
        "GET / HTTP/1.1\r\nHost: a b",
        "GET / HTTP/1.1\r\nHost:",
        "GET / HTTP/1.1\r\nHost: a\r\n folded",
        "GET / HTTP/1.1\r\nHost: a\r\nX : y",
        "GET / HTTP/1.1\r\nHost: a\r\nno colon",
        "GET / HTTP/1.1\r\nHost: a\nX: y",
        "GET / HTTP/1.1\r\nHost: a\r\nX: y\rz",
        "GET / HTTP/1.1\r\nHost: a\r\nX: y\0",
        "GET / HTTP/1.1\r\nHost: a\r\nAuthorization: Basic eDp5",
        "GET / HTTP/1.1\r\nHost: a\r\nContent-Length: 0",
        "GET / HTTP/1.1\r\nHost: a\r\ntransfer-encoding: chunked",
        "GET / HTTP/1.1\r\nHost: a\r\nUpgrade: websocket",
        "GET / HTTP/1.1\r\nHost: a\r\nConnection: Upgrade",
        "GET / HTTP/1.1\r\nHost: a\r\nExpect: 100-continue",
        "GET / HTTP/1.1\r\nHost: a\r\nRange: bytes=0-1",
        "GET / HTTP/1.1\r\nHost: a\r\nIf-Range: x",
        "GET / HTTP/1.1\r\nHost: a\r\nCookie: a=1\r\nCookie: b=2",
        "GET /a.css HTTP/1.1\r\nHost: a\r\nAzl-Version: 0123456789abcdef0123456789abcdef",
    ] {
        assert_eq!(read(head), None, "{head:?}");
    }
    let mut many = String::from("GET / HTTP/1.1\r\nHost: a");
    (0..100).for_each(|n| many.push_str(&format!("\r\nX-{n}: 1")));
    assert_eq!(read(&many), None, "more headers than the other readers take");
}

/// What this reader takes, the two readers of the long way take too, and with the same path, query and host.
#[test]
fn the_other_two_readers_agree_with_everything_that_is_taken_here() {
    let targets = ["/", "/a", "/a/?x=1&y", "/%2e%2e/x", "/a%2Fb?c=%26", "/?", "/a??b=1", "/;a=b,c", "/a/../b", "/%zz", "/x\"y", "/{a}|b", "*", "/a%00b"];
    let headers = ["Host: site.example", "Host: SITE.example:81\r\nCookie: a=b", "Host: site.example\r\nIf-None-Match: W/\"x\", \"y\"", "Host: site.example\r\nConnection: close\r\nAccept-Encoding:gzip;q=0.5", "Host: \tsite.example \r\nX-Empty:"];
    let mut taken = 0;
    for target in targets {
        for header in headers {
            for method in ["GET", "HEAD"] {
                let head = format!("{method} {target} HTTP/1.1\r\n{header}");
                let Some(ask) = read(&head) else { continue };
                taken += 1;
                let full = format!("{head}\r\n\r\n");
                let raw = azrun::http::read_request(&mut Cursor::new(full.as_bytes()), 8192).unwrap();
                assert_eq!((raw.path(), raw.query()), (ask.path, ask.query), "{head:?}");
                assert_eq!(raw.header("Host").unwrap().split(':').next().unwrap(), ask.host);
                if let Ok(request) = crate::http::parse(head.as_bytes()) {
                    assert_eq!(request.host.as_deref(), Some(ask.host.to_ascii_lowercase().as_str()));
                    assert_eq!(request.keep_alive, ask.keep_alive);
                    assert_eq!(request.method == crate::http::Method::Head, ask.head_only);
                    assert_eq!(request.if_none_match.unwrap_or_default(), ask.if_none_match);
                }
            }
        }
    }
    assert!(taken > 80, "{taken}");
}

#[test]
fn the_form_of_the_body_is_the_one_that_the_files_get() {
    use crate::{http::copy_for, site::{Encoding, SiteFile}};
    let file = SiteFile { number: 0, size: 1, etag: String::new(), immutable: false, content_type: String::new(), path: String::new(), br: Some(1), gzip: Some(1) };
    for header in ["gzip, deflate, br, zstd", "gzip", "br", "", "identity", "gzip;q=1.0, br;q=0.5", "br;q=0, gzip", "*", "*;q=0.5, br;q=0", "GZIP, BR", "gzip ; q=0", "deflate", "br;Q=0.2,gzip;q=0.1", ", ,", "br;q=x"] {
        let expected = match wants_of(header) {
            Wants::Plain => None,
            Wants::Br | Wants::BrOrGzip => Some(Encoding::Br),
            Wants::Gzip | Wants::GzipOrBr => Some(Encoding::Gzip),
        };
        assert_eq!(copy_for(Some(header), &file), expected, "{header:?}");
    }
    assert_eq!(wants_of("gzip, br;q=0.5"), Wants::GzipOrBr);
}

#[test]
fn a_cookie_that_nobody_names_may_be_a_login() {
    let allowed = ["seen_banner", "theme*", "sbjs_*", "tk_ai"].map(str::to_string).to_vec();
    let with = |cookie: &'static str| Ask { cookie, ..Ask::default() }.only_cookies(&allowed);
    assert!(with("") && with("azp-bucket=4; _ga_X=1") && with(" ; ") && with("seen_banner=1; theme_dark=1"));
    // What the scripts of a shop give to everybody from his second page on.
    assert!(with("sbjs_migrations=1418474375998%3D1; sbjs_session=pgs%3D2; tk_ai=x; __stripe_mid=1"));
    assert!(!with("woocommerce_cart_hash=1") && !with("cookie_notice_accepted=true"));
    assert!(!with("azp-bucket=1; wordpress_logged_in_abc=me") && !with("flag") && !with("Azp-Bucket=1"));
}

#[test]
fn the_address_of_a_page_has_its_query_in_order_and_without_advertising() {
    let ignored = vec!["utm_*".to_string(), "fbclid".to_string()];
    let mut out = String::from("old");
    assert!(address(&ignored, "/blog/", "b=2&utm_source=x&a=1&&fbclid=9", &mut out));
    assert_eq!(out, "/blog/?a=1&b=2");
    assert!(address(&ignored, "/blog/", "utm_source=x", &mut out));
    assert_eq!(out, "/blog/");
    let many = (0..=MOST_PAIRS).map(|n| format!("a{n}=1")).collect::<Vec<_>>().join("&");
    assert!(!address(&ignored, "/", &many, &mut out));
}

#[test]
fn the_languages_of_a_visitor_are_a_short_text_in_their_order() {
    for (header, wanted) in [
        ("de-DE,de;q=0.9,en-US;q=0.8,en;q=0.7", "de-de,de,en-us,en"),
        ("en;q=0.5, pt-BR", "pt-br,en"),
        ("nb, da;q=0.9, *;q=0.1", "nb,da"),
        ("de;q=0, en", "en"),
        ("de,DE,de;q=0.2", "de"),
        ("", ""),
        ("*", ""),
        ("d\u{e9}, <b>", ""),
        ("en;q=x", ""),
        ("zh-hant-tw,zh-hans-cn,ja,ko", "zh-hant-tw,zh-hans-cn,ja"),
        ("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa,de", ""),
    ] {
        assert_eq!(languages_text(&languages_of(header)), wanted, "{header:?}");
    }
}
