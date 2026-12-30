use azul_storage::testing::TempDir;

use super::*;
use crate::pki;

const NOW: u64 = 1_800_000_000;
const HOST: &str = "a.test";
const THUMB: &str = "0123456789abcdefghijklmnopqrstuvwxyzABCDEFG";

fn limits() -> Limits {
    Limits::default()
}

/// A certificate that lives `lifetime_days` and has `left_days` left at [`NOW`].
fn held(lifetime_days: u64, left_days: u64) -> Held {
    let not_after = NOW + left_days * DAY;
    Held { not_before: not_after - lifetime_days * DAY, not_after, serial: vec![2], authority_key: Some(vec![7; 20]), self_issued: false }
}

fn settings() -> Settings {
    Settings { directory: acme::LETS_ENCRYPT.to_string(), contact: None, terms: Some("https://letsencrypt.org/documents/LE-SA-v1.5-February-24-2025.pdf".to_string()), way: crate::acme_site::Way::Http, names: Vec::new() }
}

fn seed(n: u8) -> Vec<u8> {
    vec![n; 32]
}

#[test]
fn the_settings_of_a_site_are_written_and_read_again() {
    let with = Settings { directory: acme::LETS_ENCRYPT_STAGING.to_string(), contact: Some("me@example.org".to_string()), terms: Some("https://example.org/terms".to_string()), way: crate::acme_site::Way::Http, names: Vec::new() };
    assert_eq!(Settings::parse(&with.to_text()).unwrap(), with);
    assert!(with.staging());
    let without = Settings { directory: acme::LETS_ENCRYPT.to_string(), contact: None, terms: None, way: crate::acme_site::Way::Http, names: Vec::new() };
    let text = without.to_text();
    assert!(text.starts_with("azproxy-acme 1\ndirectory https://acme-v02.api.letsencrypt.org/directory\ncontact -\nterms -\nchallenge http-01\n"), "{text}");
    assert_eq!(Settings::parse(&text).unwrap(), without);
    assert!(!without.staging());
}

#[test]
fn settings_that_are_not_the_file_are_refused_with_code_78() {
    let good = settings().to_text();
    for (what, text) in [
        ("another version", good.replace("azproxy-acme 1", "azproxy-acme 2")),
        ("a directory that is not https", good.replace("https://acme-v02", "http://acme-v02")),
        ("another challenge", good.replace("http-01", "tls-alpn-01")),
        ("a wildcard with the proof over HTTP", format!("{good}names *.example.org\n")),
        ("a name that is none", format!("{good}names a.example.org,b c\n")),
        ("a line too many", format!("{good}extra x\n")),
        ("lines out of order", "azproxy-acme 1\ncontact -\ndirectory https://x.test/d\nterms -\nchallenge http-01\n".to_string()),
        ("an address that is none", good.replace("contact -", "contact not-an-address")),
        ("nothing", String::new()),
    ] {
        let failure = Settings::parse(&text).unwrap_err();
        assert_eq!(failure.exit, 78, "{what}: {}", failure.message);
    }
}

#[test]
fn the_wait_after_failed_tries_is_an_hour_doubling_up_to_a_day() {
    let waits: Vec<u64> = (1..=8).map(backoff).collect();
    assert_eq!(waits, [3600, 7200, 14_400, 28_800, 57_600, DAY, DAY, DAY]);
    assert_eq!(backoff(0), 3600);
    assert_eq!(backoff(u32::MAX), DAY);
}

#[test]
fn the_state_of_a_site_is_written_and_read_again_and_the_words_of_the_authority_are_one_clean_line() {
    let mut state = State::never();
    assert_eq!(State::parse(&state.to_text()).unwrap(), state);
    state.failed(NOW, "the authority\r\nsaid:\tno\u{7f}\u{0} \u{202e} much more than one line\n");
    let text = state.to_text();
    assert_eq!(text.lines().count(), 9, "{text}");
    assert!(text.lines().all(|line| !line.chars().any(char::is_control)) && !text.contains('\u{202e}'), "{text:?}");
    assert_eq!(State::parse(&text).unwrap(), state);
    state.said = "x ".repeat(500);
    state.failed(NOW, &state.said.clone());
    assert!(state.said.len() <= SAID_MAX, "{}", state.said.len());
    state.failed(NOW, "");
    assert_eq!(state.said, "-");
    for bad in ["", "azproxy-acme-state 2\n", "azproxy-acme-state 1\noutcome maybe\n"] {
        assert!(State::parse(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn failed_tries_grow_the_wait_and_a_certificate_clears_them_and_a_limit_is_no_failure() {
    let mut state = State::never();
    state.failed(NOW, "no");
    assert_eq!((state.failures, state.since, state.next, state.outcome), (1, NOW, NOW + 3600, Outcome::Failed));
    state.failed(NOW + 3600, "no");
    assert_eq!((state.failures, state.since, state.next), (2, NOW, NOW + 3600 + 7200), "the first failure stays the start of the trouble");
    state.limited(NOW + 7200, Some(5 * DAY), "five certificates");
    assert_eq!((state.outcome, state.failures, state.next), (Outcome::Limit, 2, NOW + 7200 + 5 * DAY), "the count of failures stays and the authority's wait is kept");
    state.limited(NOW, Some(1), "");
    assert_eq!(state.next, NOW + 3600, "the least wait is an hour");
    state.limited(NOW, Some(365 * DAY), "");
    assert_eq!(state.next, NOW + 7 * DAY, "the most wait is a week");
    state.limited(NOW, None, "");
    assert_eq!(state.next, NOW + DAY, "a day when the authority names none");
    state.succeeded(NOW + 10);
    assert_eq!(state, State { outcome: Outcome::Issued, tried: NOW + 10, issued: NOW + 10, ..State::never() });
}

#[test]
fn the_renewal_point_is_a_third_of_the_lifetime_of_the_certificate_itself() {
    let none = limits();
    assert_eq!(none.renew_days, 0, "the default is the rule of the certificate's own lifetime");
    for lifetime in [90, 64, 45, 6] {
        assert_eq!(renew_point(&none, &held(lifetime, lifetime)), lifetime * DAY / 3, "{lifetime} days");
    }
    let mut thirty = limits();
    thirty.renew_days = 30;
    assert_eq!(renew_point(&thirty, &held(45, 45)), 30 * DAY, "renew-days is the person's own word");
    let short = held(15, 15);
    let first = first_try(&seed(1), &thirty, &short, &State::never());
    assert!((short.not_after - 10 * DAY..=short.not_after - 5 * DAY).contains(&first), "an order comes at two thirds of the lifetime at the earliest: {first}");
}

#[test]
fn the_first_tries_of_six_servers_are_spread_and_none_is_later_than_a_week_before_the_end() {
    for (lifetime, room_days) in [(90u64, 14u64), (64, 14), (45, 8)] {
        let certificate = held(lifetime, lifetime);
        let point = certificate.not_after - lifetime * DAY / 3;
        let mut due: Vec<u64> = (0..6).map(|n| first_try(&seed(n), &limits(), &certificate, &State::never())).collect();
        for time in &due {
            assert!(*time >= point && *time < point + room_days * DAY, "{lifetime}: {time}");
            assert!(*time <= certificate.not_after - RETRY_DAYS * DAY, "{lifetime}: a failed try still has a week");
        }
        due.sort_unstable();
        due.dedup();
        assert!(due.len() >= 4, "{lifetime}: the servers ask at different times: {due:?}");
        assert_eq!(first_try(&seed(1), &limits(), &certificate, &State::never()), first_try(&seed(1), &limits(), &certificate, &State::never()), "the same server has the same place");
    }
    let short = held(6, 6);
    assert_eq!(first_try(&seed(1), &limits(), &short, &State::never()), short.not_after - 2 * DAY, "a certificate of six days has no week to spare: it is renewed at a third of its lifetime");
}

#[test]
fn renew_days_and_the_window_of_the_authority_decide_the_time_when_they_are_given() {
    let certificate = held(90, 90);
    let mut thirty = limits();
    thirty.renew_days = 30;
    let due = first_try(&seed(3), &thirty, &certificate, &State::never());
    assert!(due >= certificate.not_after - 30 * DAY && due < certificate.not_after - 30 * DAY + 14 * DAY, "{due}");
    let mut windowed = State::never();
    windowed.windowed(NOW + 10 * DAY, NOW + 12 * DAY, NOW + DAY);
    let due = first_try(&seed(3), &limits(), &certificate, &windowed);
    assert!((NOW + 10 * DAY..=NOW + 12 * DAY).contains(&due), "{due}");
    assert_eq!(first_try(&seed(3), &thirty, &certificate, &windowed), first_try(&seed(3), &thirty, &certificate, &State::never()), "renew-days wins over the window");
    windowed.windowed(NOW + 200 * DAY, NOW + 201 * DAY, NOW);
    assert_eq!(first_try(&seed(3), &limits(), &certificate, &windowed), certificate.not_after - RETRY_DAYS * DAY, "a window after the end is cut to a week before it");
}

#[test]
fn a_server_asks_when_it_has_no_certificate_and_not_before_the_renewal_point_when_it_has_one() {
    let state = State::never();
    assert_eq!(decide(&seed(1), NOW, None, &state, &limits(), false), Decision::Order(Why::First));
    let fresh = held(90, 89);
    let Decision::Wait(until) = decide(&seed(1), NOW, Some(&fresh), &state, &limits(), false) else { panic!("a certificate with 89 days left is not renewed") };
    assert!(until > NOW + 50 * DAY, "{until}");
    let due = first_try(&seed(1), &limits(), &fresh, &state);
    assert_eq!(decide(&seed(1), due - 1, Some(&fresh), &state, &limits(), false), Decision::Wait(due));
    assert_eq!(decide(&seed(1), due, Some(&fresh), &state, &limits(), false), Decision::Order(Why::Renewal));
    let gone = held(90, 0);
    assert_eq!(decide(&seed(1), NOW, Some(&gone), &state, &limits(), false), Decision::Order(Why::Expired));
    let ran_out_yesterday = Held { not_after: NOW - DAY, not_before: NOW - 91 * DAY, ..held(90, 0) };
    assert_eq!(decide(&seed(1), NOW, Some(&ran_out_yesterday), &state, &limits(), false), Decision::Order(Why::Expired));
}

#[test]
fn a_failed_try_holds_the_next_back_and_a_limit_is_waited_out_and_a_person_may_ask_again() {
    let certificate = held(90, 10);
    let mut failed = State::never();
    failed.failed(NOW, "no");
    assert_eq!(decide(&seed(1), NOW + 100, Some(&certificate), &failed, &limits(), false), Decision::Wait(NOW + 3600));
    assert_eq!(decide(&seed(1), NOW + 3600, Some(&certificate), &failed, &limits(), false), Decision::Order(Why::Renewal));
    assert_eq!(decide(&seed(1), NOW + 100, None, &failed, &limits(), false), Decision::Wait(NOW + 3600), "no certificate and a failure an hour ago: wait");
    assert_eq!(decide(&seed(1), NOW + 100, Some(&certificate), &failed, &limits(), true), Decision::Order(Why::Asked), "a person's request is not held back by a failure");
    let mut limited = State::never();
    limited.limited(NOW, Some(2 * DAY), "five certificates");
    assert_eq!(decide(&seed(1), NOW + DAY, None, &limited, &limits(), false), Decision::Wait(NOW + 2 * DAY));
    assert_eq!(decide(&seed(1), NOW + DAY, None, &limited, &limits(), true), Decision::Wait(NOW + 2 * DAY), "asking again would only be refused again");
    assert_eq!(decide(&seed(1), NOW + 2 * DAY, None, &limited, &limits(), false), Decision::Order(Why::First));
}

#[test]
fn a_server_that_takes_the_certificate_waits_for_the_last_chance_and_asks_as_any_server_when_it_has_none() {
    let state = State::never();
    let fresh = held(90, 89);
    assert_eq!(last_chance(&fresh), fresh.not_after - RETRY_DAYS * DAY);
    let chance = taking_due(&seed(1), &fresh);
    assert!(chance > first_try(&seed(1), &limits(), &fresh, &state), "the place in the window is before the last chance");
    assert_eq!(decide_taking(&seed(1), NOW, Some(&fresh), &state, &limits(), false, true), Decision::Wait(chance));
    assert_eq!(decide_taking(&seed(1), chance - 1, Some(&fresh), &state, &limits(), false, true), Decision::Wait(chance));
    assert_eq!(decide_taking(&seed(1), chance, Some(&fresh), &state, &limits(), false, true), Decision::Order(Why::Renewal), "no certificate came in time: this server asks");
    let own = first_try(&seed(1), &limits(), &fresh, &state);
    assert_eq!(decide_taking(&seed(1), own, Some(&fresh), &state, &limits(), false, true), Decision::Wait(chance), "its place in the window is not its turn");
    assert_eq!(decide_taking(&seed(1), own, Some(&fresh), &state, &limits(), false, false), Decision::Order(Why::Renewal));
    assert_eq!(decide(&seed(1), NOW, Some(&fresh), &state, &limits(), false), decide_taking(&seed(1), NOW, Some(&fresh), &state, &limits(), false, false), "a server that orders for itself is as it was");
    assert_eq!(decide_taking(&seed(1), NOW, None, &state, &limits(), false, true), Decision::Order(Why::First), "with no certificate it asks, as after the hold ran out");
    assert_eq!(decide_taking(&seed(1), NOW, Some(&held(90, 0)), &state, &limits(), false, true), Decision::Order(Why::Expired));
    assert_eq!(decide_taking(&seed(1), NOW, Some(&fresh), &state, &limits(), true, true), Decision::Order(Why::Asked), "a person's request is a request");
    let note = note_with(&seed(1), NOW, Some(&fresh), &state, &settings(), &limits(), Some("web2"));
    assert!(note.contains(&format!("this proxy asks the authority itself from {}", der::utc_text(chance))), "the day and the minute at which it does: {note}");
    let short = held(6, 6);
    assert_eq!(last_chance(&short), short.not_after - 2 * DAY, "a certificate of six days has no week to spare: a third of it");
    assert_eq!(last_chance(&held(21, 21)), held(21, 21).not_after - RETRY_DAYS * DAY);
    let mut failed = State::never();
    failed.failed(chance - 100, "no");
    assert_eq!(decide_taking(&seed(1), chance, Some(&fresh), &failed, &limits(), false, true), Decision::Wait(failed.next), "a failure is waited out as for any server");
}

#[test]
fn the_server_that_orders_is_the_name_in_the_file_of_the_site_and_no_other_text_is() {
    let dir = TempDir::new("azproxy-acme-site");
    let proxy = proxy_with_account(&dir, THUMB);
    let site = proxy.site(HOST).unwrap();
    assert_eq!(orderer_of_site(&site), None, "no file: this server orders for itself");
    for (text, wanted) in [("web2\n", Some("web2")), ("us-east.1\n", Some("us-east.1")), ("  web2  \n", Some("web2")), ("", None), ("\n", None), ("web 2\n", None), ("web2;rm\n", None), ("$(x)\n", None), (&"a".repeat(65), None)] {
        perm::write_file(&site.acme_orderer_file(), text.as_bytes(), 0o600, true).unwrap();
        assert_eq!(orderer_of_site(&site).as_deref(), wanted, "{text:?}");
    }
}

#[test]
fn the_status_of_a_server_that_takes_the_certificate_names_the_one_that_orders() {
    let good = held(90, 60);
    let state = State::never();
    let text = note_with(&seed(1), NOW, Some(&good), &state, &settings(), &limits(), Some("web2"));
    assert!(text.starts_with("60 days left, serving. web2 orders this certificate and the computer that manages the proxies puts it here; if no new one came, this proxy asks the authority itself from "), "{text}");
    let late = held(90, 5);
    assert_eq!(note_with(&seed(1), NOW, Some(&late), &state, &settings(), &limits(), Some("web2")), "5 days left, serving. The certificate of web2 did not come in time: this proxy asks the authority now.");
    assert_eq!(note_with(&seed(1), NOW, Some(&good), &state, &settings(), &limits(), None), note(&seed(1), NOW, Some(&good), &state, &settings(), &limits()));
    let mut failed = State::never();
    failed.failed(NOW - 3600, "the authority said: connection refused");
    assert!(note_with(&seed(1), NOW, Some(&held(90, 40)), &failed, &settings(), &limits(), Some("web2")).starts_with("WARNING: 40 days left, serving. Renewal failed"), "a failure is said as for any server");
}

#[test]
fn the_sentence_of_the_status_says_what_the_server_will_do_and_what_went_wrong() {
    let mut state = State::never();
    let good = held(90, 60);
    let text = note(&seed(1), NOW, Some(&good), &state, &settings(), &limits());
    assert!(text.starts_with("60 days left, serving. This proxy renews it by itself, at a third of its lifetime, from "), "{text}");
    let mut thirty = limits();
    thirty.renew_days = 30;
    assert!(note(&seed(1), NOW, Some(&good), &state, &settings(), &thirty).contains("by renew-days"));
    state.windowed(NOW + 5 * DAY, NOW + 6 * DAY, NOW + DAY);
    assert!(note(&seed(1), NOW, Some(&good), &state, &settings(), &limits()).contains("in the window the authority suggests"));
    let due = held(90, 10);
    assert!(note(&seed(1), NOW, Some(&due), &State::never(), &settings(), &limits()).contains("Renewal is due: this proxy asks the authority now."));
    assert_eq!(note(&seed(1), NOW, None, &State::never(), &settings(), &limits()), "no certificate yet: this proxy asks the authority for one now.");

    let mut failed = State::never();
    failed.failed(NOW - 3 * 3600, "the authority said: connection refused");
    failed.failed(NOW - 3600, "the authority said: connection refused");
    let warning = note(&seed(1), NOW, Some(&held(90, 40)), &failed, &settings(), &limits());
    assert!(warning.starts_with("WARNING: 40 days left, serving. Renewal failed 2 times since "), "{warning}");
    assert!(warning.contains("last: \"the authority said: connection refused\"") && warning.contains("Next try in "), "{warning}");
    let urgent = note(&seed(1), NOW, Some(&held(90, 14)), &failed, &settings(), &limits());
    assert!(urgent.starts_with("URGENT: 14 days left"), "a sixth of 90 days is 15: {urgent}");
    assert!(note(&seed(1), NOW, None, &failed, &settings(), &limits()).starts_with("URGENT: no certificate."));
    let ran_out = note(&seed(1), NOW, Some(&held(90, 0)), &failed, &settings(), &limits());
    assert!(ran_out.starts_with("URGENT: the certificate has run out (") && ran_out.contains("has run out"), "{ran_out}");

    let mut limited = State::never();
    limited.limited(NOW, Some(2 * DAY), "too many certificates");
    assert!(note(&seed(1), NOW, None, &limited, &settings(), &limits()).starts_with("no certificate yet: waiting for the CA's weekly limit; last: \"too many certificates\". Next try in 2 d."));
    assert!(note(&seed(1), NOW, Some(&good), &limited, &settings(), &limits()).contains("serving; waiting for the CA's weekly limit"));

    let staging = Settings { directory: acme::LETS_ENCRYPT_STAGING.to_string(), ..settings() };
    assert!(note(&seed(1), NOW, Some(&good), &State::never(), &staging, &limits()).ends_with("This is a staging certificate: no browser trusts it."));
}

#[test]
fn the_short_words_of_the_overview_and_whether_the_renewal_is_failing() {
    let mut failed = State::never();
    failed.failed(NOW, "no");
    assert_eq!(short(NOW, Some(&held(90, 60)), &failed), ("WARNING: renewal failed 1 time".to_string(), true));
    assert_eq!(short(NOW, Some(&held(90, 10)), &failed), ("URGENT: renewal failed 1 time".to_string(), true));
    assert_eq!(short(NOW, None, &failed), ("URGENT: no certificate, 1 time failed".to_string(), true));
    let mut limited = State::never();
    limited.limited(NOW, None, "");
    assert_eq!(short(NOW, None, &limited), ("waiting for the CA's weekly limit".to_string(), false));
    assert_eq!(short(NOW, None, &State::never()), ("asking for the first certificate".to_string(), false));
    assert_eq!(short(NOW, Some(&held(90, 60)), &State::never()), ("renews by itself".to_string(), false));
}

#[test]
fn the_name_of_a_certificate_for_the_renewal_information_is_the_key_and_the_serial() {
    let certificate = held(90, 60);
    assert_eq!(certificate.id(), Some(acme::certificate_id(&[7; 20], &[2])));
    assert_eq!(Held { authority_key: None, ..certificate }.id(), None);
}

#[test]
fn only_a_path_with_a_token_of_the_alphabet_and_at_most_128_characters_is_a_challenge() {
    assert_eq!(challenge("/"), Challenge::NotOne);
    assert_eq!(challenge("/index.html"), Challenge::NotOne);
    assert_eq!(challenge("/.well-known/security.txt"), Challenge::NotOne);
    assert_eq!(challenge("/.well-known/acme-challenge/abc_DEF-123"), Challenge::Token("abc_DEF-123"));
    assert_eq!(challenge(&format!("{PATH_PREFIX}{}", "a".repeat(128))), Challenge::Token(&"a".repeat(128)));
    for bad in ["", "a/b", "a.b", "..", "a b", "a%0d%0a", "a\r\nb", "a\u{e9}", "a?b", "a=b"] {
        assert_eq!(challenge(&format!("{PATH_PREFIX}{bad}")), Challenge::Bad, "{bad:?}");
    }
    assert_eq!(challenge(&format!("{PATH_PREFIX}{}", "a".repeat(129))), Challenge::Bad, "129 characters are no token");
}

/// A proxy with the site `a.test` that has settings, and an account.
fn proxy_with_account(dir: &TempDir, thumbprint: &str) -> Store {
    let proxy = Store::new(dir.path().join("state"));
    let site = proxy.ensure_site(HOST).unwrap();
    keep_account(&proxy, &main_account(), "", thumbprint).unwrap();
    use_account(&site, &main_account()).unwrap();
    perm::write_file(&site.acme_file(), settings().to_text().as_bytes(), 0o600, true).unwrap();
    proxy
}

fn main_account() -> AccountName {
    AccountName::of("main", acme::LETS_ENCRYPT).unwrap()
}

/// The hostile act: a server of the network `other` that somebody took over asks the authority for a certificate of `a.test`, which is a site
/// of the network `main`. The authority then asks the server that is in both networks. With one account for both it answered with the
/// thumbprint of `other`, and the certificate was issued.
#[test]
fn a_server_of_two_networks_answers_for_a_site_with_the_account_of_the_network_of_that_site_only() {
    const OTHER: &str = "ZYXWVUTSRQPONMLKJIHGFEDCBA9876543210-_abcde";
    let dir = TempDir::new("azproxy-acme-site");
    let proxy = proxy_with_account(&dir, THUMB);
    // `cert b.test --acme --network other` comes later, on the same server and at the same authority.
    let (other, second) = (AccountName::of("other", acme::LETS_ENCRYPT).unwrap(), proxy.ensure_site("b.test").unwrap());
    keep_account(&proxy, &other, "", OTHER).unwrap();
    use_account(&second, &other).unwrap();
    perm::write_file(&second.acme_file(), Settings { names: vec!["www.b.test".to_string()], ..settings() }.to_text().as_bytes(), 0o600, true).unwrap();
    let responder = Responder::new(&proxy);
    assert_eq!(responder.answer(HOST, "tok"), Some(format!("tok.{THUMB}")));
    assert_eq!(responder.answer("b.test", "tok"), Some(format!("tok.{OTHER}")));
    assert_eq!(responder.answer("www.b.test", "tok"), Some(format!("tok.{OTHER}")), "a further name goes with the site that names it");
    // A site whose account is not known gets no answer with the one that is there.
    std::fs::remove_file(second.acme_account_name_file()).unwrap();
    assert_eq!(responder.answer("b.test", "tok"), None);
    for bad in ["../../link/key", "account-", "account-a/b", "account-main-x\naccount-other-x", ""] {
        perm::write_file(&second.acme_account_name_file(), bad.as_bytes(), 0o600, true).unwrap();
        assert_eq!(responder.answer("b.test", "tok"), None, "{bad:?}");
    }
}

#[test]
fn the_answer_to_the_authority_is_the_token_a_dot_and_the_thumbprint_and_nothing_else() {
    let dir = TempDir::new("azproxy-acme-site");
    let proxy = proxy_with_account(&dir, THUMB);
    let responder = Responder::new(&proxy);
    assert_eq!(responder.answer(HOST, "tok-EN_1"), Some(format!("tok-EN_1.{THUMB}")));
    assert_eq!(responder.answer(HOST, &"t".repeat(128)), Some(format!("{}.{THUMB}", "t".repeat(128))));
}

#[test]
fn a_token_that_is_not_one_is_not_answered_and_nothing_of_it_is_echoed() {
    let dir = TempDir::new("azproxy-acme-site");
    let responder = Responder::new(&proxy_with_account(&dir, THUMB));
    let long = "t".repeat(129);
    for bad in ["", "a\r\nSet-Cookie: x=1", "a\nb", "a\rb", long.as_str(), "a.b", "../etc/passwd", "a b", "a\0b", "<script>"] {
        assert_eq!(responder.answer(HOST, bad), None, "{bad:?}");
    }
}

#[test]
fn a_host_that_is_no_site_with_settings_and_a_proxy_without_an_account_answer_nothing() {
    let dir = TempDir::new("azproxy-acme-site");
    let proxy = proxy_with_account(&dir, THUMB);
    let responder = Responder::new(&proxy);
    assert_eq!(responder.answer("b.test", "tok"), None, "no such site");
    proxy.ensure_site("c.test").unwrap();
    assert_eq!(responder.answer("c.test", "tok"), None, "a site that is not kept by ACME");
    for bad in ["A.test", "a.test/..", "", "a b.test", "../a.test"] {
        assert_eq!(responder.answer(bad, "tok"), None, "{bad:?}");
    }
    std::fs::remove_file(proxy.acme_thumbprint_file(&main_account())).unwrap();
    assert_eq!(responder.answer(HOST, "tok"), None, "no account key: no answer");
}

#[test]
fn a_website_without_an_account_is_told_from_one_whose_account_cannot_be_read() {
    let dir = TempDir::new("azproxy-acme-site");
    let site = proxy_with_account(&dir, THUMB).site(HOST).unwrap();
    assert_eq!(account_of_site(&site).unwrap(), main_account());
    perm::write_file(&site.acme_account_name_file(), b"\xff\xfe", 0o600, true).unwrap();
    assert_eq!(account_of_site(&site).unwrap_err().code, "file-line");
    std::fs::remove_file(site.acme_account_name_file()).unwrap();
    assert_eq!(account_of_site(&site).unwrap_err().code, "acme-account");
}

#[test]
fn a_thumbprint_file_that_is_damaged_gives_no_answer_and_the_answer_of_another_account_does_not_pass_for_this_one() {
    let dir = TempDir::new("azproxy-acme-site");
    let proxy = proxy_with_account(&dir, THUMB);
    for bad in ["short", "0123456789abcdefghijklmnopqrstuvwxyzABCDEFG\nmore", "0123456789abcdefghijklmnopqrstuvwxyzABCDEF!", "0123456789abcdefghijklmnopqrstuvwxyzABCDEFGH"] {
        perm::write_file(&proxy.acme_thumbprint_file(&main_account()), bad.as_bytes(), 0o600, true).unwrap();
        assert_eq!(Responder::new(&proxy).answer(HOST, "tok"), None, "{bad:?}");
    }
    let second = "ZYXWVUTSRQPONMLKJIHGFEDCBA9876543210-_abcde";
    perm::write_file(&proxy.acme_thumbprint_file(&main_account()), format!("{second}\n").as_bytes(), 0o600, true).unwrap();
    let answer = Responder::new(&proxy).answer(HOST, "tok").unwrap();
    assert_eq!(answer, format!("tok.{second}"));
    assert_ne!(answer, format!("tok.{THUMB}"), "the authority asks for the key authorization of the account that ordered: another account's thumbprint fails");
}

#[test]
fn the_seed_of_a_server_is_its_own_and_the_certificate_in_use_is_read_from_its_file() {
    let dir = TempDir::new("azproxy-acme-site");
    let proxy = proxy_with_account(&dir, THUMB);
    let site = proxy.site(HOST).unwrap();
    assert_ne!(seed_of(&proxy, HOST), seed_of(&proxy, "b.test"));
    assert_eq!(held_of_site(&site, HOST, &limits(), NOW), None, "no file, no certificate");
    let pki = pki::make(&[HOST], (NOW - 10 * DAY, NOW + 80 * DAY), 9);
    perm::make_private_dir(&site.tls_dir()).unwrap();
    perm::write_file(&site.bundle_file(), &certs::join_bundle(&pki.chain_pem, &pki.key_pem), 0o600, true).unwrap();
    let found = held_of_site(&site, HOST, &limits(), NOW).unwrap();
    assert_eq!((found.not_after, found.serial.clone(), found.authority_key.clone()), (NOW + 80 * DAY, vec![2], Some(pki::authority_key_of(9))));
    assert_eq!(held_of_site(&site, HOST, &limits(), NOW + 81 * DAY), None, "a certificate that ran out does not serve");
    assert_eq!(held_of_site(&site, "b.test", &limits(), NOW), None, "a certificate for another host is not this site's");
    let (words, failing) = short_of_site(&site, NOW).unwrap();
    assert_eq!((words.as_str(), failing), ("renews by itself", false));
    perm::write_file(&site.acme_orderer_file(), b"web2\n", 0o600, true).unwrap();
    assert_eq!(short_of_site(&site, NOW), Some(("takes the certificate of web2".to_string(), false)));
    assert!(note_of_site(&site, &limits(), NOW, Some(&found)).unwrap().contains("web2 orders this certificate"));
    let _ = std::fs::remove_file(site.acme_orderer_file());
    let sentence = note_of_site(&site, &limits(), NOW, Some(&found)).unwrap();
    assert!(sentence.starts_with("80 days left, serving."), "{sentence}");
    let other = proxy.ensure_site("c.test").unwrap();
    assert_eq!(note_of_site(&other, &limits(), NOW, None), None);
    assert_eq!(short_of_site(&other, NOW), None);
}

#[test]
fn the_proof_and_the_further_names_are_in_the_settings_and_a_file_of_an_earlier_version_reads_as_before() {
    let old = "azproxy-acme 1\ndirectory https://ca.test/d\ncontact -\nterms -\nchallenge http-01\n";
    let read = Settings::parse(old).unwrap();
    assert_eq!((read.way, read.names.len(), read.to_text().as_str()), (Way::Http, 0, old));
    let wild = Settings { way: Way::Dns, names: vec!["*.example.org".to_string(), "example.net".to_string()], ..read };
    assert!(wild.to_text().ends_with("challenge dns-01\nnames *.example.org,example.net\n"));
    assert_eq!(Settings::parse(&wild.to_text()).unwrap(), wild);
}

#[test]
fn a_host_that_another_site_names_is_answered_and_one_that_is_proven_over_dns_is_not() {
    let dir = TempDir::new("azproxy-acme-site");
    let proxy = proxy_with_account(&dir, THUMB);
    let answer = || Responder::new(&proxy).answer("www.a.test", "tok");
    let put = |way: Way| perm::write_file(&proxy.site(HOST).unwrap().acme_file(), Settings { way, names: vec!["www.a.test".to_string()], ..settings() }.to_text().as_bytes(), 0o600, true).unwrap();
    assert_eq!(answer(), None);
    put(Way::Http);
    let responder = Responder::new(&proxy);
    assert_eq!(responder.answer("www.a.test", "tok"), Some(format!("tok.{THUMB}")));
    put(Way::Dns);
    assert_eq!(answer(), None);
    // Everybody can ask, so the settings of all sites are not read again for each request, and they are read again after a second.
    let read = responder.named.lock().unwrap().read;
    responder.answer("www.a.test", "tok");
    responder.answer("other.test", "tok");
    assert!(read.unwrap().elapsed() >= NAMED_EVERY || responder.named.lock().unwrap().read == read);
    responder.named.lock().unwrap().read = None;
    assert_eq!(responder.answer("www.a.test", "tok"), None);
    let asked = Settings { names: vec!["www.a.test".to_string(), HOST.to_string()], ..settings() };
    assert_eq!(unanswered(&proxy, &asked), ["www.a.test"], "no site stands for it yet");
    assert!(unanswered(&proxy, &Settings { way: Way::Dns, ..asked }).is_empty());
}

#[test]
fn a_site_that_leaves_acme_keeps_its_certificate_and_loses_everything_that_renews_it() {
    let dir = TempDir::new("azproxy-acme-site");
    let proxy = proxy_with_account(&dir, THUMB);
    let site = proxy.site(HOST).unwrap();
    crate::acme_dns::Config::cloudflare(b"tok".to_vec(), 0).unwrap().save(&site).unwrap();
    let gone = [site.acme_file(), crate::acme_dns::file(&site), site.acme_account_name_file(), site.acme_orderer_file(), site.acme_now_file(), Request::open_file(&site), site.acme_hold_file(), site.acme_state_file()];
    perm::make_private_dir(&site.tls_dir()).unwrap();
    for path in gone.iter().skip(2).chain([&site.bundle_file()]) {
        std::fs::write(path, "x").unwrap();
    }
    assert!(leave(&site).unwrap());
    assert!(gone.iter().all(|path| !path.exists()) && site.bundle_file().exists());
    assert_eq!(note_of_site(&site, &limits(), 1, None), None);
    assert!(!leave(&site).unwrap(), "a second time says that the site was not kept by ACME");
}

/// Puts a bundle in place as an authority would have given it, for `names`.
fn bundle(site: &Store, names: &[&str], seed: u8) {
    let pki = crate::pki::make(names, (NOW - DAY, NOW + 80 * DAY), seed);
    perm::write_file(&site.bundle_file(), &certs::join_bundle(&pki.chain_pem, &pki.key_pem), 0o600, true).unwrap();
}

#[test]
fn a_request_asks_the_authority_only_when_the_site_does_not_have_what_is_asked_for() {
    let dir = TempDir::new("azproxy-acme-site");
    let site = proxy_with_account(&dir, THUMB).site(HOST).unwrap();
    let wanted = |settings: &Settings| Wanted::of(&site, HOST, settings, &limits(), NOW);
    let more = Settings { names: vec!["b.test".to_string()], ..settings() };
    assert_eq!(wanted(&settings()), Wanted::Again, "the same settings and no certificate");
    bundle(&site, &[HOST], 1);
    assert_eq!(wanted(&settings()), Wanted::Nothing);
    assert_eq!(wanted(&Settings { contact: Some("me@example.org".to_string()), terms: None, ..settings() }), Wanted::Nothing, "another contact is no other certificate");
    for (what, other) in [("names", more.clone()), ("the proof", Settings { way: Way::Dns, ..settings() }), ("the authority", Settings { directory: acme::LETS_ENCRYPT_STAGING.to_string(), ..settings() })] {
        assert_eq!(wanted(&other), Wanted::Changed, "{what}");
    }
    // The settings are there and the certificate is not (a command that was cut off, a file that was put back).
    perm::write_file(&site.acme_file(), more.to_text().as_bytes(), 0o600, true).unwrap();
    assert_eq!(wanted(&more), Wanted::Again);
    bundle(&site, &["b.test", HOST], 1);
    assert_eq!(wanted(&more), Wanted::Nothing);
    let mut state = State::never();
    state.failed(NOW - 60, "no");
    state.save(&site).unwrap();
    assert_eq!(wanted(&more), Wanted::Again, "a person who asks again after a failure is not told that all is well");
    std::fs::remove_file(site.acme_state_file()).unwrap();
    // A request before this one that is not fulfilled: the certificate in place is not the one that was asked for, whatever names it has.
    for path in [site.acme_now_file(), Request::open_file(&site)] {
        assert_eq!(wanted(&more), Wanted::Nothing);
        std::fs::write(&path, "").unwrap();
        assert_eq!(wanted(&more), Wanted::Again, "{}", path.display());
        std::fs::remove_file(path).unwrap();
    }
    std::fs::remove_file(site.acme_file()).unwrap();
    assert_eq!(wanted(&settings()), Wanted::Changed, "a site that was not kept by ACME");
}

#[test]
fn a_file_that_is_its_own_issuer_is_none_of_the_authority_and_is_not_counted() {
    let dir = TempDir::new("azproxy-acme-site");
    let site = proxy_with_account(&dir, THUMB).site(HOST).unwrap();
    let hand_made = crate::selfsigned::make(HOST, NOW, &mut azul_crypto::rng::testing::SeqRng::counting(1, 256)).unwrap();
    perm::write_file(&site.bundle_file(), &hand_made, 0o600, true).unwrap();
    assert_eq!(Wanted::of(&site, HOST, &settings(), &limits(), NOW), Wanted::Again);
    let held = held_of_site(&site, HOST, &limits(), NOW);
    assert!(held.as_ref().unwrap().self_issued && held_from_authority(held.clone()).is_none());
    let note = note_of_site(&site, &limits(), NOW, held.as_ref()).unwrap();
    assert!(note.starts_with("no certificate yet: this proxy asks the authority for one now"), "{note}");
    assert_eq!(short_of_site(&site, NOW), Some(("asking for the first certificate".to_string(), false)));
}

#[test]
fn a_new_request_takes_the_wait_of_the_old_one_away_and_the_same_one_keeps_what_was_found() {
    let dir = TempDir::new("azproxy-acme-site");
    let site = proxy_with_account(&dir, THUMB).site(HOST).unwrap();
    let mut state = State::never();
    state.limited(NOW, None, "too many");
    for (wanted, asked, kept) in [(Wanted::Nothing, false, true), (Wanted::Again, true, true), (Wanted::Changed, true, false)] {
        state.save(&site).unwrap();
        let _ = std::fs::remove_file(site.acme_now_file());
        wanted.leave(&site).unwrap();
        assert_eq!((site.acme_now_file().exists(), site.acme_state_file().exists()), (asked, kept), "{wanted:?}");
    }
}

#[test]
fn a_site_whose_name_was_dropped_or_that_was_given_another_file_does_not_say_that_it_is_renewed_elsewhere() {
    let dir = TempDir::new("azproxy-acme-site");
    let proxy = proxy_with_account(&dir, THUMB);
    let (first, shop) = (proxy.site(HOST).unwrap(), proxy.ensure_site("shop.test").unwrap());
    let name = |names: &[&str]| perm::write_file(&first.acme_file(), Settings { names: names.iter().map(|name| (*name).to_string()).collect(), ..settings() }.to_text().as_bytes(), 0o600, true).unwrap();
    name(&["shop.test"]);
    bundle(&first, &[HOST, "shop.test"], 1);
    std::fs::create_dir_all(shop.tls_dir()).unwrap();
    std::fs::copy(first.bundle_file(), shop.bundle_file()).unwrap();
    let copied = sha256(&std::fs::read(shop.bundle_file()).unwrap());
    std::fs::write(Origin::file(&shop), Origin { host: HOST.to_string(), bundles: vec![copied, [7; 32]] }.to_text()).unwrap();
    let held = held_of_site(&shop, "shop.test", &limits(), NOW);
    let said = || (note_of_site(&shop, &limits(), NOW, held.as_ref()).is_some(), short_of_site(&shop, NOW).is_some());
    assert_eq!(said(), (true, true));
    let mut state = State::never();
    state.failed(NOW - 60, "no");
    state.save(&first).unwrap();
    assert_eq!(short_of_site(&shop, NOW), Some((format!("comes with {HOST} (WARNING: renewal failed 1 time)"), true)));
    std::fs::remove_file(first.acme_state_file()).unwrap();
    name(&["other.test"]);
    assert_eq!(said(), (false, false), "the certificate is good for 80 days and nothing renews it: the row warns as it does for a file of a person");
    name(&["shop.test"]);
    bundle(&shop, &["shop.test"], 3);
    assert_eq!(said(), (false, false), "a file that did not come from there, put by a program that leaves the line about its origin");
}

#[test]
fn a_site_that_the_renewed_certificate_does_not_reach_says_so() {
    let dir = TempDir::new("azproxy-acme-site");
    let proxy = proxy_with_account(&dir, THUMB);
    let (first, shop) = (proxy.site(HOST).unwrap(), proxy.ensure_site("shop.test").unwrap());
    perm::write_file(&first.acme_file(), Settings { names: vec!["shop.test".to_string()], ..settings() }.to_text().as_bytes(), 0o600, true).unwrap();
    std::fs::create_dir_all(shop.tls_dir()).unwrap();
    let old = crate::pki::make(&[HOST, "shop.test"], (NOW - 80 * DAY, NOW + 10 * DAY), 1);
    let old = certs::join_bundle(&old.chain_pem, &old.key_pem);
    std::fs::write(shop.bundle_file(), &old).unwrap();
    std::fs::write(Origin::file(&shop), Origin { host: HOST.to_string(), bundles: vec![sha256(&old)] }.to_text()).unwrap();
    std::fs::create_dir_all(first.tls_dir()).unwrap();
    std::fs::write(first.bundle_file(), &old).unwrap();
    assert_eq!(short_of_site(&shop, NOW), Some((format!("comes with {HOST}"), false)));
    bundle(&first, &[HOST, "shop.test"], 2);
    assert_eq!(short_of_site(&shop, NOW), Some((format!("comes with {HOST} (URGENT: the renewed one did not come)"), true)));
}

#[test]
fn servers_that_take_a_certificate_ask_at_different_times_and_go_apart_after_a_failure() {
    let certificate = held(90, 60);
    let dues: std::collections::BTreeSet<u64> = (0..6).map(|n| taking_due(&seed(n), &certificate)).collect();
    assert_eq!(dues.len(), 6);
    let chance = last_chance(&certificate);
    assert!(dues.iter().all(|due| (chance..chance + DAY).contains(due)), "{dues:?}");
    let gaps: Vec<u64> = dues.iter().zip(dues.iter().skip(1)).map(|(a, b)| b - a).collect();
    assert!(gaps.iter().all(|gap| *gap > 60), "more than the time of an order lies between these six: {gaps:?}");
    let short = Held { not_before: NOW, not_after: NOW + 600, ..held(90, 0) };
    assert!((0..6).all(|n| (NOW + 400..NOW + 410).contains(&taking_due(&seed(n), &short))), "a certificate of ten minutes: at a third of it, and ten seconds for the places");
    let next = |n: u8, failures: u32| {
        let mut state = State::never();
        (0..failures).for_each(|_| state.failed(NOW, "no"));
        state.apart(&seed(n));
        state.next
    };
    for failures in [1, 2, 8] {
        let wait = backoff(failures);
        let nexts: std::collections::BTreeSet<u64> = (0..6).map(|n| next(n, failures)).collect();
        assert!(nexts.len() == 6 && nexts.iter().all(|at| (NOW + wait..NOW + wait + wait / 4).contains(at)), "{nexts:?}");
    }
    assert_ne!(next(1, 1) - backoff(1), next(1, 2) - backoff(2), "another place after each failure");
}
