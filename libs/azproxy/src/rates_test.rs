use azlin_sdt::{
    sitemeta::{self, Mode, Options},
    sitemeta_run::LimitRule,
    Limits as SdtLimits,
};

use super::*;
use crate::fixtures::{authored, PROGRAM};

const LOGIN: &str = "/wp-login.php";
/// The first second of a minute.
const START: u64 = 1_800_000_000;

fn a_minute(count: u64) -> Option<Rate> {
    Some(Rate { count, per_seconds: 60 })
}

/// The login of the template: five tries in a minute for an address.
fn login() -> LimitRule {
    LimitRule { pattern: LOGIN.to_string(), method: Some("POST".to_string()), per_address: a_minute(5), per_site: None, app_only: false }
}

fn rules(limits: Vec<LimitRule>) -> Rules {
    let options = Options { mode: Mode::Author, program_version: PROGRAM.to_string() };
    let mut meta = sitemeta::parse(&authored(""), &options, &SdtLimits::default()).unwrap();
    meta.limits = limits;
    Rules::of(&meta)
}

fn ip(text: &str) -> Option<IpAddr> {
    Some(text.parse().unwrap())
}

/// The seconds that a try at the login has to wait, 0 when it goes on; a line for the log goes to `log`.
fn wait_logged(asked: &Asked, rules: &Rules, (method, path): (&str, &str), address: Option<IpAddr>, now: u64, log: &mut Vec<String>) -> u64 {
    match asked.may(rules, At::Door, method, path, address, now, &mut |line| log.push(line)) {
        May::Pass(_) => 0,
        May::Wait(wait) => wait,
    }
}

fn wait(asked: &Asked, rules: &Rules, what: (&str, &str), address: Option<IpAddr>, now: u64) -> u64 {
    wait_logged(asked, rules, what, address, now, &mut Vec::new())
}

#[test]
fn the_sixth_try_in_a_minute_waits_until_the_minute_is_over() {
    let (asked, rules, me) = (Asked::default(), rules(vec![login()]), ip("203.0.113.7"));
    for second in 0..5 {
        assert_eq!(wait(&asked, &rules, ("POST", LOGIN), me, START + second), 0, "try {second}");
    }
    assert_eq!(wait(&asked, &rules, ("POST", LOGIN), me, START + 5), 55);
    assert_eq!(wait(&asked, &rules, ("POST", LOGIN), me, START + 59), 1);
    assert_eq!(wait(&asked, &rules, ("GET", LOGIN), me, START + 59), 0, "to look at the page is no try");
    assert_eq!(wait(&asked, &rules, ("POST", "/"), me, START + 59), 0, "and another address of the site has no limit");
    assert_eq!(wait(&asked, &rules, ("POST", LOGIN), ip("203.0.113.8"), START + 59), 0, "another visitor has a count of his own");
    assert_eq!(wait(&asked, &rules, ("POST", LOGIN), me, START + 60), 0, "a refused try does not make the time longer");
}

/// The app opens the same page for each of them.
#[test]
fn another_spelling_of_the_login_is_the_login() {
    let rules = rules(vec![login()]);
    for path in ["//wp-login.php", "/./wp-login.php", "/x/../wp-login.php", "/wp-login.php/", "/wp-login.php/x", "/wp-login.php/x.css"] {
        let (asked, me) = (Asked::default(), ip("203.0.113.7"));
        for _ in 0..5 {
            assert_eq!(wait(&asked, &rules, ("POST", LOGIN), me, START), 0);
        }
        assert_eq!(wait(&asked, &rules, ("POST", path), me, START), 60, "{path}");
    }
}

#[test]
fn an_ipv6_visitor_is_his_network_and_the_unknown_ones_are_one() {
    let (asked, rules) = (Asked::default(), rules(vec![login()]));
    for last in 1..=5 {
        assert_eq!(wait(&asked, &rules, ("POST", LOGIN), ip(&format!("2001:db8:1:2::{last}")), START), 0);
    }
    assert_eq!(wait(&asked, &rules, ("POST", LOGIN), ip("2001:db8:1:2:ffff::9"), START), 60, "the same /64");
    assert_eq!(wait(&asked, &rules, ("POST", LOGIN), ip("2001:db8:1:3::1"), START), 0, "the next /64");
    for _ in 0..5 {
        assert_eq!(wait(&asked, &rules, ("POST", LOGIN), ip("192.0.2.4"), START), 0);
    }
    assert_eq!(wait(&asked, &rules, ("POST", LOGIN), ip("::ffff:192.0.2.4"), START), 60, "an IPv4 address in the form of IPv6");
    for _ in 0..5 {
        assert_eq!(wait(&asked, &rules, ("POST", LOGIN), None, START), 0);
    }
    assert_eq!(wait(&asked, &rules, ("POST", LOGIN), None, START), 60);
}

/// More addresses than there are places: who was counted stays counted, and a new one is counted too.
#[test]
fn nobody_pushes_a_count_out() {
    let (asked, rules, me) = (Asked::default(), rules(vec![login()]), ip("203.0.113.7"));
    for _ in 0..5 {
        assert_eq!(wait(&asked, &rules, ("POST", LOGIN), me, START), 0);
    }
    let other = |number: usize| Some(IpAddr::from(u32::try_from(number).unwrap().to_be_bytes()));
    for number in 0..MOST_ADDRESSES + 100 {
        let _ = wait(&asked, &rules, ("POST", LOGIN), other(number), START + 1);
    }
    let sizes = |asked: &Asked| {
        let counts = asked.counts.lock().unwrap();
        (counts.addresses.len(), counts.shared.len())
    };
    assert_eq!(sizes(&asked), (MOST_ADDRESSES, SHARED_PLACES));
    assert_eq!(wait(&asked, &rules, ("POST", LOGIN), me, START + 2), 58, "his count is still there");
    let late = other(MOST_ADDRESSES + 5_000);
    let refused = (0..6).filter(|_| wait(&asked, &rules, ("POST", LOGIN), late, START + 2) > 0).count();
    assert!(refused >= 1, "an address without a place of its own has a limit as well");
    assert_eq!(sizes(&asked), (MOST_ADDRESSES, SHARED_PLACES), "and there are never more");
    assert_eq!(wait(&asked, &rules, ("POST", LOGIN), other(1), START + 61), 0);
    assert_eq!(wait(&asked, &rules, ("POST", LOGIN), late, START + 62), 0);
    assert!(sizes(&asked).0 < 10, "the places whose time is over are free again: {:?}", sizes(&asked));
}

#[test]
fn a_limit_for_the_site_counts_all_visitors_together() {
    let rule = LimitRule { per_site: a_minute(3), ..login() };
    let (asked, rules) = (Asked::default(), rules(vec![rule]));
    for last in 1..=3 {
        assert_eq!(wait(&asked, &rules, ("POST", LOGIN), ip(&format!("192.0.2.{last}")), START), 0);
    }
    let mut log = Vec::new();
    assert_eq!(wait_logged(&asked, &rules, ("POST", LOGIN), ip("192.0.2.9"), START + 10, &mut log), 50);
    assert_eq!(log, ["limits: all visitors together asked for POST /wp-login.php more than 3 times a minute: 429 until that time is over"]);
}

/// Two rules about one path: both count, the longer wait is the answer, and a request that one of them refuses is counted by neither.
#[test]
fn every_rule_about_a_path_counts() {
    let all = LimitRule { pattern: "/*".to_string(), method: None, per_address: Some(Rate { count: 7, per_seconds: 3_600 }), per_site: None, app_only: false };
    let (asked, rules, me) = (Asked::default(), rules(vec![login(), all]), ip("203.0.113.7"));
    for _ in 0..5 {
        assert_eq!(wait(&asked, &rules, ("POST", LOGIN), me, START), 0);
    }
    for _ in 0..9 {
        assert_eq!(wait(&asked, &rules, ("POST", LOGIN), me, START), 60);
    }
    assert_eq!((wait(&asked, &rules, ("GET", "/a"), me, START), wait(&asked, &rules, ("GET", "/b"), me, START)), (0, 0), "five of seven were counted");
    assert_eq!(wait(&asked, &rules, ("GET", "/c"), me, START), 3_600);
    assert_eq!(wait(&asked, &rules, ("POST", LOGIN), me, START), 3_600);
}

#[test]
fn a_request_that_cost_nothing_is_taken_out_again() {
    let rule = LimitRule { pattern: "/*".to_string(), method: None, per_address: a_minute(2), per_site: a_minute(100), app_only: true };
    let (asked, rules, me) = (Asked::default(), rules(vec![rule]), ip("203.0.113.7"));
    let may = |at: At, now: u64| asked.may(&rules, at, "GET", "/a", me, now, &mut |_| {});
    for _ in 0..10 {
        let May::Pass(counted) = may(At::App, START) else { panic!("it is under the limit") };
        asked.give_back(&counted);
    }
    assert_eq!(may(At::Door, START), May::Pass(Counted::default()), "a limit of the app is not asked at the door");
    let May::Pass(before) = may(At::App, START) else { panic!("it is under the limit") };
    assert!(matches!(may(At::App, START), May::Pass(_)));
    assert_eq!(may(At::App, START), May::Wait(60));
    assert!(matches!((may(At::App, START + 60), may(At::App, START + 60)), (May::Pass(_), May::Pass(_))));
    asked.give_back(&before);
    assert_eq!(may(At::App, START + 61), May::Wait(59), "one of the minute before takes nothing from this one");
}

#[test]
fn the_log_names_an_address_once_a_minute_and_not_every_address() {
    let (asked, rules, me) = (Asked::default(), rules(vec![login()]), ip("203.0.113.7"));
    let mut log = Vec::new();
    for second in 0..120 {
        let _ = wait_logged(&asked, &rules, ("POST", LOGIN), me, START + second / 2, &mut log);
        let _ = wait_logged(&asked, &rules, ("POST", LOGIN), me, START + second / 2, &mut log);
    }
    assert_eq!(log, ["limits: 203.0.113.7 asked for POST /wp-login.php more than 5 times a minute: 429 until that time is over"]);
    for _ in 0..6 {
        let _ = wait_logged(&asked, &rules, ("POST", LOGIN), me, START + 70, &mut log);
    }
    assert_eq!(log.len(), 2, "and again a minute later");
    for number in 0..1_000_u32 {
        for _ in 0..6 {
            let _ = wait_logged(&asked, &rules, ("POST", LOGIN), Some(IpAddr::from((0x0a00_0000 + number).to_be_bytes())), START + 121, &mut log);
        }
    }
    assert_eq!(log.len(), 2 + MOST_LINES as usize);
}

/// The clock of a server may be set back; nobody is shut out for as long as that was.
#[test]
fn a_count_from_the_future_is_over() {
    let (asked, rules, me) = (Asked::default(), rules(vec![login()]), ip("203.0.113.7"));
    for _ in 0..5 {
        assert_eq!(wait(&asked, &rules, ("POST", LOGIN), me, START + 86_400), 0);
    }
    assert_eq!(wait(&asked, &rules, ("POST", LOGIN), me, START), 0);
}

#[test]
fn the_page_of_a_refusal_speaks_the_language_of_the_visitor() {
    let answer = |language: Option<&str>, head_only: bool| refusal(42, language, head_only, START);
    let text = |response: &http::Response| match &response.body {
        http::Body::Bytes(bytes) => String::from_utf8_lossy(bytes).to_string(),
        http::Body::None | http::Body::Memory { .. } | http::Body::File { .. } => String::new(),
    };
    let german = answer(Some("de-AT,de;q=0.9,en;q=0.5"), false);
    assert_eq!((german.status, german.header("Retry-After"), german.header("Cache-Control")), (429, Some("42"), Some("no-store")));
    assert!(text(&german).contains("lang=\"de\"") && text(&german).contains("in 42 Sekunden"), "{}", text(&german));
    for language in [Some("fr"), Some("den"), None] {
        assert!(text(&answer(language, false)).contains("lang=\"en\"") && text(&answer(language, false)).contains("in 42 seconds"));
    }
    assert!(!answer(None, true).send_body);
}
