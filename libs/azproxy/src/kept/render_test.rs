use super::{super::{ask::Door, marks::Reads}, *};

#[test]
fn the_request_of_the_renderer_is_one_of_nobody() {
    let class = Class { door: Door { secure: true, port: 8443 }, phone: true, language: super::super::ask::languages_of("de-AT,de;q=0.8,en;q=0.1") };
    let request = request("blog.example", "/a?b=1", class);
    assert_eq!((request.method.as_str(), request.target.as_str(), request.header("Host")), ("GET", "/a?b=1", Some("blog.example:8443")));
    assert_eq!(request.header("Accept-Language"), Some("de-at,de;q=0.9,en;q=0.8"));
    assert!(request.header("User-Agent").unwrap().contains("Mobi"));
    for name in ["Cookie", "Authorization", "Referer", "X-Forwarded-For", "If-None-Match", "Range"] {
        assert_eq!(request.header(name), None);
    }
    let plain = super::request("blog.example", "/", Class::default());
    assert_eq!((plain.header("Host"), plain.header("Accept-Language")), (Some("blog.example"), None));
    assert!(!plain.header("User-Agent").unwrap().contains("Mobi"));
}

#[test]
fn a_page_is_packed_harder_when_nobody_waits() {
    assert_eq!((Haste::Visitor.quality(1_000), Haste::Nobody.quality(1_000), Haste::Deploy.quality(1_000)), (5, 9, 11));
    assert_eq!(Haste::Deploy.quality(4 << 20), 9);
}

#[test]
fn a_page_that_stays_the_same_is_made_again_more_and_more_rarely() {
    let of = |at: u64, seconds: u64| Made { at, due: at + seconds, gone: at + 1_000, tick: 0, reads: Reads::default(), on_write: true, listed: false };
    assert_eq!((next_time(60, 300, None), next_time(60, 300, Some(of(100, 50))), next_time(60, 300, Some(of(100, 100)))), (60, 100, 200));
    assert_eq!((next_time(60, 300, Some(of(100, 280))), next_time(60, 300, Some(of(100, 10)))), (300, 60));
    // A rule that is longer stays as it is.
    assert_eq!(next_time(3_600, 300, Some(of(100, 3_000))), 3_600);
}
