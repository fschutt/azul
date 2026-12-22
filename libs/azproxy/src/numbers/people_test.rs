use std::net::IpAddr;

use zeroize::Zeroizing;

use super::*;

fn key(byte: u8) -> SiteKey {
    SiteKey { key: Zeroizing::new([byte; 32]), mark: [byte; 8] }
}

fn at(text: &str) -> IpAddr {
    text.parse().unwrap()
}

static FIREFOX: &str = "Mozilla/5.0 (X11; Linux x86_64; rv:146.0) Gecko/20100101 Firefox/146.0";

#[test]
fn a_visitor_is_an_address_and_a_browser_and_an_ipv6_network() {
    let of = |address: &str, agent: &str| face(&key(1), at(address), agent).unwrap();
    let one = of("192.0.2.7", FIREFOX);
    assert_eq!(one, of("192.0.2.7", FIREFOX));
    assert_eq!(one, of("::ffff:192.0.2.7", FIREFOX), "a listener on :: sees the same visitor");
    for other in [of("192.0.2.8", FIREFOX), of("192.0.2.7", "Mozilla/5.0 other")] {
        assert_ne!((one.mark, one.tag), (other.mark, other.tag));
    }
    let home = of("2001:db8:1:2:aaaa::1", FIREFOX);
    assert_eq!(home, of("2001:db8:1:2:bbbb:1:2:3", FIREFOX), "the rest of an IPv6 address changes by itself");
    let next = of("2001:db8:1:3::1", FIREFOX);
    assert_ne!(home.mark, next.mark);
    // For the names it is the line that counts: neither another browser nor another network of the same line is somebody else.
    assert_eq!([home.tag, one.tag], [next.tag, of("192.0.2.7", "Mozilla/5.0 other").tag]);
    assert_ne!(home.tag, of("2001:db8:2:2::1", FIREFOX).tag);
    assert_ne!(one.tag, of("192.0.2.8", FIREFOX).tag);
}

#[test]
fn another_day_or_site_has_nothing_in_common() {
    let of = |byte: u8| (0..200u8).map(|last| face(&key(byte), at(&format!("198.51.100.{last}")), FIREFOX).unwrap()).collect::<Vec<_>>();
    let same = of(1).iter().zip(of(2)).filter(|(one, two)| one.mark.register == two.mark.register).count();
    assert!(same <= 2, "{same} of 200 visitors have the same register under another key");
}

#[test]
fn robots_say_so_and_browsers_are_people() {
    for agent in [
        "",
        "curl/8.17.0",
        "Go-http-client/2.0",
        "python-requests/2.32",
        "Mozilla/5.0 (compatible; Googlebot/2.1; +http://www.google.com/bot.html)",
        "Mozilla/5.0 AppleWebKit/537.36 (KHTML, like Gecko; compatible; GPTBot/1.2; +https://openai.com/gptbot)",
        "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) HeadlessChrome/143.0.0.0 Safari/537.36",
        "Mozilla/5.0 (compatible; UptimeRobot/2.0; http://www.uptimerobot.com/)",
    ] {
        assert!(is_robot(agent.as_bytes()), "{agent}");
    }
    for agent in [
        FIREFOX,
        "Mozilla/5.0 (iPhone; CPU iPhone OS 19_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/19.1 Mobile/15E148 Safari/604.1",
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Safari/537.36 Edg/143.0.0.0",
        "Mozilla/5.0 (Linux; Android 14; CUBOT KINGKONG 9) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/142.0.0.0 Mobile Safari/537.36",
    ] {
        assert!(!is_robot(agent.as_bytes()), "{agent}");
    }
}

#[test]
fn pages_are_html_that_was_found() {
    assert!(is_page(true, 200, Some("text/html; charset=utf-8"), "/x.png"));
    assert!(is_page(true, 200, Some("Text/HTML"), "/"));
    assert!(is_page(true, 304, None, "/blog/a"));
    assert!(is_page(true, 304, None, "/index.php"));
    for (get, status, kind, path) in [
        (false, 200, Some("text/html"), "/"),
        (true, 404, Some("text/html"), "/wp-login.php"),
        (true, 302, Some("text/html"), "/"),
        (true, 200, Some("application/json"), "/wp-json/x"),
        (true, 304, None, "/a.css"),
        (true, 200, Some("text/html"), "/_azl/line"),
        (true, 200, Some("text/html"), "/.well-known/x"),
    ] {
        assert!(!is_page(get, status, kind, path), "{status} {kind:?} {path}");
    }
}

/// What must never be written down: anything in a path that was made for one person.
#[test]
fn a_part_of_a_path_that_was_made_for_one_person_is_a_star() {
    for (path, want) in [
        ("/", "/"),
        ("/blog/zehn-tipps-2024/", "/blog/zehn-tipps-2024/"),
        ("/2026/12/22/covid-19-zahlen", "/2026/12/22/covid-19-zahlen"),
        ("/artikel/bericht-1234567.html", "/artikel/bericht-1234567.html"),
        ("/über-uns", "/über-uns"),
        ("/reset/9f8a7d6c5b4a39281706", "/reset/*"),
        ("/invite/550e8400-e29b-41d4-a716-446655440000/ok", "/invite/*/ok"),
        ("/share/aB3dEf6hIj9kLm2nOpQr", "/share/*"),
        ("/s/eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0In0.x", "/s/*"),
        ("/user/felix@example.org", "/user/*"),
        ("/user/felix%40example.org", "/user/*"),
        ("/tel/01701234567", "/tel/*"),
        ("/shop;jsessionid=ABC?x=1", "/shop"),
        ("/search?q=krankheit", "/search"),
        // A key in URL-safe base64 has the marks of a word list in it.
        ("/x/Xk3-9fQ2_aLmP0vRtZ81cw", "/x/*"),
        ("/de/x/kQ-ZxVb_nMwE7rTyUiOpAs/ok", "/de/x/*/ok"),
        ("/index.php/s/Ab3dEf6hIj9kLmN", "/index.php/s/*"),
        ("/x/dQw4w9WgXcQ", "/x/*"),
        ("/tel/0151-234-5678", "/tel/*"),
        ("/dokumente/RE-2024-00123", "/dokumente/*"),
        // What is short is known by the word before it.
        ("/invite/a8Kx2P", "/invite/*"),
        ("/de/Bestellung/48213/pdf", "/de/Bestellung/*/pdf"),
        ("/user/anna.mueller", "/user/*"),
        ("/profil/Jörg", "/profil/*"),
        ("/search/krebs+therapie/page/2/", "/search/*/page/2/"),
        ("/suche/", "/suche/"),
        // Names of pages with capitals and numbers are none.
        ("/wiki/GettingStartedWithAzul", "/wiki/GettingStartedWithAzul"),
        ("/iPhone-15-Pro-Max-Review", "/iPhone-15-Pro-Max-Review"),
        ("/html5-css3-javascript", "/html5-css3-javascript"),
        ("/Windows11-23H2-Update", "/Windows11-23H2-Update"),
        ("/2026-12-22-rueckblick", "/2026-12-22-rueckblick"),
    ] {
        assert_eq!(page_name(path).as_deref(), Some(want), "{path}");
    }
    assert_eq!(page_name("*"), None);
    assert_eq!(page_name("/a\nb"), None);
    assert_eq!(page_name(&"/ab".repeat(80)), None);
}

#[test]
fn a_visitor_came_from_a_site_and_from_nothing_more() {
    for (referrer, want) in [
        ("https://www.google.com/search?q=krankheit", Some("www.google.com")),
        ("https://News.example:8443/a/b#c", Some("news.example")),
        ("https://felix:secret@shop.example/", Some("shop.example")),
        ("https://blog.example/other-page", None),
        ("https://www.blog.example/", None),
        ("http://192.168.1.20/admin", None),
        ("http://[2001:db8::1]/", None),
        ("http://felix-laptop/", None),
        ("http://nas.fritz.local/", None),
        ("http://nas.fritz.box/", None),
        ("http://annas-macbook.tail1234.ts.net/", None),
        ("https://9f8a7d6c5b4a39281706.tunnel.example/", None),
        ("android-app://com.google.android.gm/", None),
        ("about:blank", None),
        ("", None),
        ("https:///", None),
    ] {
        assert_eq!(came_from(referrer, "blog.example").as_deref(), want, "{referrer}");
    }
}
