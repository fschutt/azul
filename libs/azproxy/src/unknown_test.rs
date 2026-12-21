use std::sync::atomic::AtomicUsize;

use super::*;

const HERE: &str = "203.0.113.10";

fn counting(answer: Result<Vec<IpAddr>, String>) -> (HostCheck, Arc<AtomicUsize>) {
    let count = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&count);
    (HostCheck::new(Arc::new(move |_: &str| { seen.fetch_add(1, Ordering::SeqCst); answer.clone() })), count)
}

fn asked<'a>(host: Option<&'a str>, client: &str, now: u64) -> Asked<'a> {
    Asked { host, reached: Reached::Plain(80), local: Some(HERE.parse().unwrap()), client: Some(client.parse().unwrap()), now }
}

fn body(response: &http::Response) -> String {
    match &response.body {
        http::Body::Bytes(bytes) => String::from_utf8(bytes.clone()).unwrap(),
        _ => String::new(),
    }
}

#[test]
fn a_name_that_points_here_is_ok_and_the_next_step_is_the_deploy() {
    let (check, count) = counting(Ok(vec![HERE.parse().unwrap(), "2001:db8::1".parse().unwrap()]));
    let page = page(&check, &asked(Some("www.example.org"), "198.51.100.1", 1000));
    let text = body(&page);
    assert_eq!(page.status, 421);
    assert!(text.contains("<title>No site for www.example.org on this server</title>"), "{text}");
    assert!(text.contains("No site on it answers to www.example.org.") && text.contains("<code>azproxy deploy --site www.example.org</code>"), "{text}");
    assert!(text.contains("<h2>Self-check</h2>") && text.contains("DNS: www.example.org resolves to 203.0.113.10, 2001:db8::1; ok: it includes this server"), "{text}");
    assert!(text.contains("reached by: plain HTTP, port 80") && text.contains("next step: azproxy deploy --site www.example.org"), "{text}");
    assert!(text.contains("<a href=\"https://proxy.azlin.io\">") && !text.contains("<script"), "{text}");
    assert_eq!(count.load(Ordering::SeqCst), 1);
}

#[test]
fn a_name_that_points_elsewhere_names_the_record_to_set() {
    let (check, _) = counting(Ok(vec!["192.0.2.7".parse().unwrap()]));
    let text = body(&page(&check, &asked(Some("shop.example.org"), "198.51.100.1", 1000)));
    assert!(text.contains("resolves to 192.0.2.7; not ok: set the record A shop.example.org 203.0.113.10"), "{text}");
    assert!(text.contains("next step: set the record, then azproxy deploy --site shop.example.org"), "{text}");
    let (none, _) = counting(Err("no such name".to_string()));
    let text = body(&page(&none, &asked(Some("shop.example.org"), "198.51.100.1", 1000)));
    assert!(text.contains("could not be resolved (no such name)"), "{text}");
}

#[test]
fn the_bare_address_is_200_and_never_looked_up() {
    let (check, count) = counting(Ok(Vec::new()));
    for host in [None, Some("203.0.113.10"), Some("localhost")] {
        let page = page(&check, &asked(host, "198.51.100.1", 1000));
        let text = body(&page);
        assert_eq!(page.status, 200, "{host:?}");
        assert!(text.contains("<h1>No site for this address on this server</h1>") && text.contains("No site on it answers to this address."), "{text}");
        assert!(text.contains("point its DNS at this server (203.0.113.10)") && !text.contains("Self-check"), "{text}");
    }
    assert_eq!(count.load(Ordering::SeqCst), 0);
}

#[test]
fn an_answer_is_kept_a_minute_and_a_client_has_ten_checks_a_minute() {
    let (check, count) = counting(Ok(vec![HERE.parse().unwrap()]));
    for _ in 0..3 {
        page(&check, &asked(Some("a.example.org"), "198.51.100.1", 1000));
    }
    assert_eq!(count.load(Ordering::SeqCst), 1, "kept");
    page(&check, &asked(Some("a.example.org"), "198.51.100.1", 1000 + CACHE_SECONDS));
    assert_eq!(count.load(Ordering::SeqCst), 2, "asked again after a minute");
    let start = 6000;
    for n in 0..CHECKS_PER_MINUTE {
        let text = body(&page(&check, &asked(Some(&format!("n{n}.example.org")), "2001:db8:1:2::5", start)));
        assert!(text.contains("Self-check"), "{n}");
    }
    // The same /64 is the same client: the page comes without the check.
    let text = body(&page(&check, &asked(Some("late.example.org"), "2001:db8:1:2::99", start)));
    assert!(!text.contains("Self-check") && text.contains("No site for late.example.org"), "{text}");
    let other = body(&page(&check, &asked(Some("late.example.org"), "198.51.100.2", start)));
    assert!(other.contains("Self-check"), "another client is not held up");
    let next = body(&page(&check, &asked(Some("later.example.org"), "2001:db8:1:2::5", start + 60)));
    assert!(next.contains("Self-check"), "the next minute");
}

#[test]
fn a_lookup_that_hangs_is_given_up_and_names_that_are_no_host_names_are_not_asked() {
    let check = HostCheck::new(Arc::new(|_: &str| {
        thread::sleep(Duration::from_secs(LOOKUP_SECONDS + 2));
        Ok(Vec::new())
    }));
    let begun = std::time::Instant::now();
    let text = body(&page(&check, &asked(Some("slow.example.org"), "198.51.100.1", 1000)));
    assert!(begun.elapsed() < Duration::from_secs(LOOKUP_SECONDS + 1), "waited {:?}", begun.elapsed());
    assert!(text.contains("could not be resolved (no answer in 2 seconds)"), "{text}");
    for bad in ["-a.example.org", "a..example.org", "nodot", "a_b.example.org"] {
        assert!(!is_name(bad), "{bad}");
    }
    assert!(is_name("a-b.example.org") && is_name("xn--bcher-kva.example"));
}

#[test]
fn over_https_the_421_is_text_with_the_same_words_and_no_lookup() {
    let request = Asked { host: Some("nobody.example.org"), reached: Reached::Tls { sni_matched: false }, local: Some(HERE.parse().unwrap()), client: None, now: 1000 };
    let answer = tls_text(&request);
    let text = body(&answer);
    assert_eq!(answer.status, 421);
    assert!(text.starts_with("No site for nobody.example.org on this server\nThis server runs azproxy, the web server of Azlin pages."), "{text}");
    assert!(text.contains("\n  azproxy deploy --site nobody.example.org\n") && text.ends_with("About azproxy: https://proxy.azlin.io\n"), "{text}");
    let bare = body(&tls_text(&Asked { host: None, ..request }));
    assert!(bare.starts_with("No site for this address on this server\n") && bare.contains("Reached by: HTTPS"), "{bare}");
}

#[test]
fn the_name_is_escaped_and_capped() {
    assert_eq!(escape("<a href=\"x\">&'"), "&lt;a href=&quot;x&quot;&gt;&amp;&#39;");
    assert_eq!(escape(&"a".repeat(400)).len(), NAME_MOST);
}
