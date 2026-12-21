use std::io::Cursor;

use super::*;

fn rule() -> Rule {
    Rule {
        ttl: 60,
        stale_while_revalidate: 600,
        stale_if_error: 3600,
        max_entry_kb: 1,
        max_mb: 1,
        max_variants_per_path: 2,
        ignore_query: vec!["utm_*".to_string(), "fbclid".to_string()],
        bypass: vec!["/wp-admin/*".to_string(), "/wp-login.php".to_string()],
        bypass_query: vec!["s".to_string(), "preview".to_string()],
        allow_cookies: vec!["azp-bucket".to_string(), "_ga*".to_string()],
        warm: Vec::new(),
    }
}

fn request(text: &str) -> Request {
    let mut bytes = text.replace('\n', "\r\n").into_bytes();
    bytes.extend_from_slice(b"\r\n");
    azrun::http::read_request(&mut Cursor::new(bytes), 65536).unwrap()
}

fn key_of(text: &str) -> Option<Key> {
    key(&rule(), &request(text), 7, true)
}

fn page(body: &str) -> Vec<u8> {
    format!("HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: text/html\r\n\r\n{body}").into_bytes()
}

#[test]
fn the_key_drops_ignored_query_keys_and_sorts_the_rest() {
    let one = key_of("GET /blog/?b=2&utm_source=x&a=1 HTTP/1.1\nHost: Blog.Example.org\n").unwrap();
    assert_eq!(one.text(), "https|blog.example.org|7|/blog/?a=1&b=2");
    let two = key_of("GET /blog/?a=1&fbclid=z&b=2 HTTP/1.1\nHost: blog.example.org\nCookie: azp-bucket=4; _ga_X=1\n").unwrap();
    assert_eq!(one, two);
    assert_ne!(key(&rule(), &request("GET /blog/ HTTP/1.1\nHost: blog.example.org\n"), 7, false).unwrap().text(), key_of("GET /blog/ HTTP/1.1\nHost: blog.example.org\n").unwrap().text(), "the scheme is part of the key");
}

#[test]
fn a_request_of_one_visitor_has_no_key() {
    for text in [
        "POST / HTTP/1.1\nHost: h\n",
        "HEAD / HTTP/1.1\nHost: h\n",
        "GET / HTTP/1.1\nHost: h\nAuthorization: Basic eDp5\n",
        "GET / HTTP/1.1\nHost: h\nCookie: azp-bucket=1; wordpress_logged_in_abc=me\n",
        "GET / HTTP/1.1\nHost: h\nCookie: comment_author_x=me\n",
        "GET /wp-admin/edit.php HTTP/1.1\nHost: h\n",
        "GET /wp-login.php HTTP/1.1\nHost: h\n",
        "GET /?s=hello HTTP/1.1\nHost: h\n",
        "GET /?p=1&preview=true HTTP/1.1\nHost: h\n",
    ] {
        assert_eq!(key_of(text), None, "{text}");
    }
}

#[test]
fn only_a_plain_200_for_everybody_is_storable() {
    assert!(storable(&page("hi")));
    assert!(storable(b"HTTP/1.1 200 OK\r\nVary: Accept-Encoding\r\nCache-Control: public, max-age=60\r\n\r\nhi"));
    for refused in [
        &b"HTTP/1.1 404 Not Found\r\n\r\nno"[..],
        b"HTTP/1.1 200 OK\r\nSet-Cookie: a=1\r\n\r\nhi",
        b"HTTP/1.1 200 OK\r\nCache-Control: private\r\n\r\nhi",
        b"HTTP/1.1 200 OK\r\ncache-control: no-cache, must-revalidate\r\n\r\nhi",
        b"HTTP/1.1 200 OK\r\nCache-Control: no-store\r\n\r\nhi",
        b"HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\n\r\nhi",
        b"HTTP/1.1 200 OK\r\nVary: Cookie\r\n\r\nhi",
        b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n",
        b"\xff\xfe\r\n\r\n",
    ] {
        assert!(!storable(refused), "{}", String::from_utf8_lossy(refused));
    }
}

#[test]
fn the_age_goes_after_the_status_line() {
    assert_eq!(with_age(&page("hi"), 42), b"HTTP/1.1 200 OK\r\nAge: 42\r\nConnection: close\r\nContent-Type: text/html\r\n\r\nhi".to_vec());
}

#[test]
fn a_page_is_fresh_then_stale_for_one_refresher_then_gone() {
    let cache = Cache::default();
    let rule = rule();
    let key = key_of("GET / HTTP/1.1\nHost: h\n").unwrap();
    assert_eq!(cache.look(&rule, &key, 1000), Look::Miss);
    assert!(cache.store(&rule, &key, page("one"), 1000));
    assert!(matches!(cache.look(&rule, &key, 1059), Look::Fresh { age: 59, .. }));
    assert!(matches!(cache.look(&rule, &key, 1060), Look::Stale { age: 60, refresh: true, .. }));
    assert!(matches!(cache.look(&rule, &key, 1061), Look::Stale { refresh: false, .. }), "one refresh at a time");
    cache.release(&key);
    assert!(matches!(cache.look(&rule, &key, 1062), Look::Stale { refresh: true, .. }), "a failed refresh lets the next one try");
    assert!(cache.store(&rule, &key, page("two"), 1062));
    match cache.look(&rule, &key, 1062) {
        Look::Fresh { bytes, age: 0 } => assert!(bytes.ends_with(b"two")),
        other => panic!("{other:?}"),
    }
    assert_eq!(cache.look(&rule, &key, 1062 + 660), Look::Miss, "past stale_while_revalidate the page is gone");
    assert_eq!(cache.size(), (0, 0));
}

#[test]
fn a_new_version_and_a_purge_drop_every_page() {
    let cache = Cache::default();
    let rule = rule();
    let old = key_of("GET /a HTTP/1.1\nHost: h\n").unwrap();
    assert!(cache.store(&rule, &old, page("a"), 1000));
    assert!(cache.store(&rule, &key_of("GET /b HTTP/1.1\nHost: h\n").unwrap(), page("b"), 1000));
    assert_eq!(cache.purge(), 2);
    assert!(cache.store(&rule, &old, page("a"), 1000));
    let new = key(&rule, &request("GET /a HTTP/1.1\nHost: h\n"), 8, true).unwrap();
    assert_eq!(cache.look(&rule, &new, 1001), Look::Miss);
    assert_eq!(cache.size().0, 0, "a look for version 8 dropped the pages of version 7");
}

#[test]
fn a_late_page_of_another_version_does_not_drop_the_pages_of_the_live_one() {
    let cache = Cache::default();
    let rule = rule();
    let at = |version: u64| key(&rule, &request("GET /a HTTP/1.1\nHost: h\n"), version, true).unwrap();
    assert_eq!(cache.look(&rule, &at(8), 1000), Look::Miss);
    assert!(cache.store(&rule, &at(8), page("eight"), 1000));
    assert!(!cache.store(&rule, &at(7), page("seven"), 1001), "a refresh of version 7 that ended after the switch");
    assert!(!cache.store_live(&rule, &at(7), page("seven"), 1001), "no version is named live yet");
    assert_eq!(cache.size().0, 1);
    // A warm fetch keeps the page of the version that the loop names live, before any visitor has asked for it.
    cache.live(9);
    assert!(cache.is_live(9) && !cache.is_live(8));
    assert!(!cache.store_live(&rule, &at(8), page("eight"), 1002));
    assert!(cache.store_live(&rule, &at(9), page("nine"), 1002));
    assert!(matches!(cache.look(&rule, &at(9), 1003), Look::Fresh { age: 1, .. }));
    assert_eq!(cache.size().0, 1, "the pages of version 8 went with the switch");
}

#[test]
fn the_warm_paths_of_a_version_are_fetched_once_and_one_fetch_at_a_time() {
    let cache = Cache::default();
    assert!(cache.claim_warm(3));
    assert!(!cache.claim_warm(4), "a fetch runs");
    cache.warm_done("one".to_string());
    assert!(!cache.claim_warm(3), "version 3 was fetched");
    assert!(cache.claim_warm(4));
    for n in 0..20 {
        cache.warm_done(format!("note {n}"));
    }
    let notes = cache.take_notes();
    assert_eq!(notes.len(), MOST_NOTES, "the notes are capped");
    assert_eq!(notes[0], "one");
    assert!(cache.take_notes().is_empty());
}

#[test]
fn the_caps_of_an_entry_of_a_path_and_of_the_site_hold() {
    let rule = Rule { max_entry_kb: 1, max_mb: 1, ..rule() };
    let cache = Cache::default();
    let key = key_of("GET /a HTTP/1.1\nHost: h\n").unwrap();
    assert!(!cache.store(&rule, &key, page(&"x".repeat(1100)), 1), "over max_entry_kb");
    assert!(!cache.store(&rule, &key, b"HTTP/1.1 200 OK\r\nSet-Cookie: a=1\r\n\r\nhi".to_vec(), 1));
    for n in 0..3 {
        assert!(cache.store(&rule, &key_of(&format!("GET /a?v={n} HTTP/1.1\nHost: h\n")).unwrap(), page("p"), 1));
    }
    assert_eq!(cache.size().0, 2, "max_variants_per_path keys of one path");
    assert_eq!(cache.look(&rule, &key_of("GET /a?v=0 HTTP/1.1\nHost: h\n").unwrap(), 1), Look::Miss, "the oldest variant went first");
    // 1 MiB in pages of about 1000 bytes: the oldest pages go and the total stays under the cap.
    for n in 0..1200 {
        assert!(cache.store(&rule, &key_of(&format!("GET /p{n} HTTP/1.1\nHost: h\n")).unwrap(), page(&"y".repeat(900)), 1));
    }
    let (count, bytes) = cache.size();
    assert!(bytes <= 1024 * 1024 && count < 1200 && count > 1000, "{count} pages, {bytes} bytes");
    assert_eq!(cache.look(&rule, &key_of("GET /p0 HTTP/1.1\nHost: h\n").unwrap(), 1), Look::Miss);
    assert!(matches!(cache.look(&rule, &key_of("GET /p1199 HTTP/1.1\nHost: h\n").unwrap(), 1), Look::Fresh { .. }));
}

#[test]
fn a_change_is_any_method_but_get_head_and_options() {
    assert!(changes("POST") && changes("PUT") && changes("DELETE") && changes("PATCH"));
    assert!(!changes("GET") && !changes("HEAD") && !changes("OPTIONS"));
}

#[test]
fn keep_passes_everything_on_and_gives_up_the_copy_past_its_cap() {
    let mut out: Vec<u8> = Vec::new();
    let mut keep = Keep::new(Some(&mut out as &mut dyn Write), 8);
    keep.write_all(b"12345").unwrap();
    assert_eq!(keep.copy, b"12345");
    keep.write_all(b"6789").unwrap();
    assert!(keep.over && keep.copy.is_empty());
    keep.write_all(b"0").unwrap();
    drop(keep);
    assert_eq!(out, b"1234567890");
    let mut alone = Keep::new(None, 64);
    alone.write_all(b"page").unwrap();
    assert_eq!((alone.copy.as_slice(), alone.over), (&b"page"[..], false));
}

#[test]
fn evict_bytes_removes_oldest_entries_and_budget_tracks_reserve_and_release() {
    use std::sync::{Arc, Mutex};
    struct MockBudget(Mutex<(u64, u64)>);
    impl Budget for MockBudget {
        fn reserve(&self, _host: &str, bytes: u64) -> bool {
            let mut st = self.0.lock().unwrap();
            if st.0 + bytes > st.1 {
                return false;
            }
            st.0 += bytes;
            true
        }
        fn release(&self, _host: &str, bytes: u64) {
            let mut st = self.0.lock().unwrap();
            st.0 = st.0.saturating_sub(bytes);
        }
    }
    let cache = Cache::default();
    let rule = Rule { max_entry_kb: 4, max_mb: 1, ..rule() };
    let budget = Arc::new(MockBudget(Mutex::new((0, 500))));
    cache.set_budget("a.test", budget.clone());
    let k1 = key_of("GET /1 HTTP/1.1\nHost: a.test\n").unwrap();
    let k2 = key_of("GET /2 HTTP/1.1\nHost: a.test\n").unwrap();
    let k3 = key_of("GET /3 HTTP/1.1\nHost: a.test\n").unwrap();
    let p1 = page(&"1".repeat(120));
    let p2 = page(&"2".repeat(120));
    let p3 = page(&"3".repeat(120));
    assert!(cache.store(&rule, &k1, p1.clone(), 1));
    assert!(cache.store(&rule, &k2, p2.clone(), 2));
    assert!(!cache.store(&rule, &k3, p3, 3), "budget refuses third entry");
    let (count, freed) = cache.evict_bytes(p1.len());
    assert_eq!((count, freed), (1, p1.len()));
    assert_eq!(cache.look(&rule, &k1, 4), Look::Miss);
    assert!(matches!(cache.look(&rule, &k2, 4), Look::Fresh { .. }));
    assert_eq!(cache.purge(), 1);
}
