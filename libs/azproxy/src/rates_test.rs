use azlin_sdt::{
    sitemeta::{self, Mode, Options},
    sitemeta_run::{self, LimitRule},
    Limits as SdtLimits,
};

use super::*;
use crate::fixtures::{authored, PROGRAM};

const LOGIN: &str = "/wp-login.php";
/// More parts than a query is looked through for.
const MANY: usize = 300;

fn a_minute(count: u64) -> Option<sitemeta_run::Rate> {
    Some(sitemeta_run::Rate { count, per_seconds: 60 })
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

fn called<'a>(method: &'a str, path: &'a str, query: Option<&'a str>, instead: Option<&'a str>, address: Option<IpAddr>) -> Call<'a> {
    Call { what: edge::Call { method, instead, path, query }, address }
}

fn ip(text: &str) -> Option<IpAddr> {
    Some(text.parse().unwrap())
}

/// The seconds that a request at the second `at_s` has to wait, 0 when it goes on; a line for the log goes to `log`.
fn wait_logged(asked: &Asked, rules: &Rules, (method, path): (&str, &str), address: Option<IpAddr>, at_s: u64, log: &mut Vec<String>) -> u64 {
    match asked.may(rules, At::Door, &called(method, path, None, None, address), at_s * 1_000, &mut |line| log.push(line)) {
        May::Pass(_) => 0,
        May::Wait(wait) => wait,
    }
}

fn wait(asked: &Asked, rules: &Rules, what: (&str, &str), address: Option<IpAddr>, at_s: u64) -> u64 {
    wait_logged(asked, rules, what, address, at_s, &mut Vec::new())
}

#[test]
fn the_sixth_try_in_a_minute_waits_and_a_refused_one_makes_the_time_no_longer() {
    let (asked, rules, me) = (Asked::default(), rules(vec![login()]), ip("203.0.113.7"));
    for second in 0..5 {
        assert_eq!(wait(&asked, &rules, ("POST", LOGIN), me, second), 0, "try {second}");
    }
    assert_eq!(wait(&asked, &rules, ("POST", LOGIN), me, 5), 67);
    assert_eq!(wait(&asked, &rules, ("POST", LOGIN), me, 59), 13);
    assert_eq!(wait(&asked, &rules, ("GET", LOGIN), me, 59), 0, "to look at the page is no try");
    assert_eq!(wait(&asked, &rules, ("POST", "/"), me, 59), 0, "and another address of the site has no limit");
    assert_eq!(wait(&asked, &rules, ("POST", LOGIN), ip("203.0.113.8"), 59), 0, "another visitor has a count of his own");
    // The window slides: at the border nobody gets five more.
    assert_eq!(wait(&asked, &rules, ("POST", LOGIN), me, 60), 12);
    assert_eq!((wait(&asked, &rules, ("POST", LOGIN), me, 72), wait(&asked, &rules, ("POST", LOGIN), me, 73) > 0), (0, true));
    assert_eq!(wait(&asked, &rules, ("POST", LOGIN), me, 200), 0);
}

/// The app opens the same page for each of them.
#[test]
fn another_spelling_of_a_limited_path_is_that_path() {
    let front = LimitRule { pattern: "/login".to_string(), ..login() };
    let rules = rules(vec![login(), front]);
    let spelled = ["//wp-login.php", "/./wp-login.php", "/x/../wp-login.php", "/wp-login.php/", "/wp-login.php/x", "/wp-login.php/x.css"].map(|path| (LOGIN, path));
    for (first, path) in spelled.into_iter().chain(["/login/", "/index.php/login", "/index.php//login/", "/INDEX.PHP/login"].map(|path| ("/login", path))) {
        let (asked, me) = (Asked::default(), ip("203.0.113.7"));
        for _ in 0..5 {
            assert_eq!(wait(&asked, &rules, ("POST", first), me, 0), 0);
        }
        assert_eq!(wait(&asked, &rules, ("POST", path), me, 0), 72, "{path}");
    }
    assert!(rules.limits(At::Door, "POST", "/index.php/news/login").is_empty() && rules.limits(At::Door, "POST", "/loginx").is_empty());
}

/// Passwords are tried where nobody counts: an app that has its path in the query, one that takes a `GET` for a `POST`, one that does not look at capitals.
#[test]
fn a_try_at_a_password_is_counted_however_the_app_is_told_its_path_and_method() {
    let front = LimitRule { pattern: "/user/login".to_string(), ..login() };
    let many = "a=1&".repeat(MANY) + "q=user/login";
    let rules = rules(vec![front]);
    let goes = |asked: &Asked, method: &str, path: &str, query: Option<&str>, instead: Option<&str>| match asked.may(&rules, At::Door, &called(method, path, query, instead, ip("203.0.113.7")), 0, &mut |_| {}) {
        May::Pass(_) => true,
        May::Wait(_) => false,
    };
    for (method, path, query, instead) in [
        ("POST", "/", Some("q=user/login"), None),
        ("POST", "/index.php", Some("x=1&q=%2Fuser%2flogin&y"), None),
        ("POST", "/", Some("/user/login/"), None),
        ("POST", "/node", Some(many.as_str()), None),
        ("POST", "/User/Login", None, None),
        ("GET", "/user/login", Some("%5Fmethod=post"), None),
        ("GET", "/user/login", None, Some("POST")),
    ] {
        let asked = Asked::default();
        for _ in 0..5 {
            assert!(goes(&asked, "POST", "/user/login", None, None));
        }
        assert!(!goes(&asked, method, path, query, instead), "{method} {path} {query:?} {instead:?}");
        assert!(goes(&asked, "POST", "/", Some("q=node/5&_method=PUT"), None) && goes(&asked, "GET", "/", Some("q=user/login"), None), "another form, and a look at the page");
    }
}

/// Passwords are tried at a longer address that opens the same form, or behind the name of a language.
#[test]
fn every_address_of_the_form_for_a_password_is_counted() {
    use crate::package::frameworks::{DRUPAL, DRUPAL_6, DRUPAL_7};
    let both = ["/user/login", "/user/login/", "/User/Password", "/de/user/login", "/pt-br/user/password/", "/index.php/de/user/login"];
    // up to version 7 the app opens the nearest address that it knows
    let longer = ["/user", "/de/user", "/user/login/x", "/user/password/x/y", "/de/user/login/x", "/index.php/user/login/x"];
    for (platform, forms) in [(&DRUPAL_6, [both, longer].concat()), (&DRUPAL_7, [both, longer].concat()), (&DRUPAL, both.to_vec())] {
        let rules = rules(platform.login.iter().map(|pattern| LimitRule { pattern: (*pattern).to_string(), ..login() }).collect());
        let counted = |path: &str, query: Option<&str>| !rules.limits_of(At::Door, &edge::Call { method: "POST", instead: None, path, query }).is_empty();
        for form in forms {
            assert!(counted(form, None) && counted("/", Some(&format!("q={}", form.trim_start_matches('/')))), "{}: {form}", platform.id);
        }
        for other in ["/", "/user/5/edit", "/node/5", "/de/node/5"] {
            assert!(!counted(other, None), "{}: {other}", platform.id);
        }
    }
}

#[test]
fn an_ipv6_visitor_is_his_network_and_the_unknown_ones_are_one() {
    let (asked, rules) = (Asked::default(), rules(vec![login()]));
    let try_from = |address: Option<IpAddr>| wait(&asked, &rules, ("POST", LOGIN), address, 0);
    for last in 1..=5 {
        assert_eq!(try_from(ip(&format!("2001:db8:1:2::{last}"))), 0);
    }
    assert_eq!(try_from(ip("2001:db8:1:2:ffff::9")), 72, "the same /64");
    // A line at home has many /64. All of its /48 get what four addresses get.
    let passed = (0..100).filter(|number| try_from(ip(&format!("2001:db8:1:{:x}::1", 16 + number))) == 0).count();
    assert_eq!(passed, 15);
    assert_eq!(try_from(ip("2001:db8:2::1")), 0, "the next /48");
    for _ in 0..5 {
        assert_eq!(try_from(ip("192.0.2.4")), 0);
    }
    assert_eq!(try_from(ip("::ffff:192.0.2.4")), 72, "an IPv4 address in the form of IPv6");
    assert_eq!((0..600).filter(|_| try_from(None) == 0).count(), 500, "whose address nobody knows: all of them get what a hundred get");
}

/// Pictures cost the app nothing, so whoever looks at them from many addresses takes no places: everybody else goes on having his own.
#[test]
fn what_costs_nothing_takes_no_place() {
    let rule = LimitRule { pattern: "/*".to_string(), method: None, per_address: a_minute(600), per_site: None, app_only: true };
    let (asked, rules) = (Asked::default(), rules(vec![rule, login()]));
    for number in 0..40_000_u32 {
        let address = ip(&format!("2001:db8:1:{:x}::1", number));
        let May::Pass(counted) = asked.may(&rules, At::App, &called("GET", "/uploads/a.png", None, None, address), 0, &mut |_| {}) else { panic!("{number} is under the limit") };
        asked.give_back(&counted);
    }
    for _ in 0..5 {
        assert_eq!(wait(&asked, &rules, ("POST", LOGIN), ip("203.0.113.7"), 0), 0);
    }
    assert_eq!(wait(&asked, &rules, ("POST", LOGIN), ip("203.0.113.7"), 0), 72, "he has a count of his own");
}

/// More addresses than there are places: who was counted stays counted, and the new ones have a limit too.
#[test]
fn nobody_pushes_a_count_out() {
    let (asked, rules, me) = (Asked::default(), rules(vec![login()]), ip("203.0.113.7"));
    for _ in 0..5 {
        assert_eq!(wait(&asked, &rules, ("POST", LOGIN), me, 0), 0);
    }
    let other = |number: u32| Some(IpAddr::from((0x0a00_0000 + number).to_be_bytes()));
    let passed = (0..40_000).filter(|number| wait(&asked, &rules, ("POST", LOGIN), other(*number), 1) == 0).count();
    assert_eq!(passed, 32_767 + 500, "the ones who found no place share one count, and it has room for a hundred of them");
    assert_eq!(wait(&asked, &rules, ("POST", LOGIN), me, 2), 70, "his count is still there");
    assert_eq!(wait(&asked, &rules, ("POST", LOGIN), other(39_999), 200), 0, "a time that is over makes room");
}

#[test]
fn a_limit_for_the_site_counts_all_visitors_together() {
    let rule = LimitRule { per_site: a_minute(3), ..login() };
    let (asked, rules) = (Asked::default(), rules(vec![rule]));
    for last in 1..=3 {
        assert_eq!(wait(&asked, &rules, ("POST", LOGIN), ip(&format!("192.0.2.{last}")), 0), 0);
    }
    let mut log = Vec::new();
    assert_eq!(wait_logged(&asked, &rules, ("POST", LOGIN), ip("192.0.2.9"), 10, &mut log), 70);
    assert_eq!(log, ["limits: the site is over POST /wp-login.php, 3 in 60 s for all visitors: 429"]);
}

/// Two rules about one path: both count, and a request that one of them refuses is counted by neither. A rule that is there twice counts once.
#[test]
fn every_rule_about_a_path_counts() {
    let all = LimitRule { pattern: "/*".to_string(), method: None, per_address: Some(sitemeta_run::Rate { count: 7, per_seconds: 3_600 }), per_site: None, app_only: false };
    let (asked, rules, me) = (Asked::default(), rules(vec![login(), all, login()]), ip("203.0.113.7"));
    for _ in 0..5 {
        assert_eq!(wait(&asked, &rules, ("POST", LOGIN), me, 0), 0);
    }
    for _ in 0..9 {
        assert_eq!(wait(&asked, &rules, ("POST", LOGIN), me, 0), 72);
    }
    assert_eq!((wait(&asked, &rules, ("GET", "/a"), me, 0), wait(&asked, &rules, ("HEAD", "/b"), me, 0)), (0, 0), "five of seven were counted");
    assert_eq!(wait(&asked, &rules, ("GET", "/c"), me, 0), 3_600 + 515);
}

#[test]
fn a_request_that_cost_nothing_is_taken_out_again() {
    let rule = LimitRule { pattern: "/*".to_string(), method: None, per_address: a_minute(2), per_site: a_minute(100), app_only: true };
    let (asked, rules) = (Asked::default(), rules(vec![rule]));
    let may = |at: At| asked.may(&rules, at, &called("GET", "/a", None, None, ip("203.0.113.7")), asked.now_ms(), &mut |_| {});
    for _ in 0..10 {
        let May::Pass(counted) = may(At::App) else { panic!("it is under the limit") };
        asked.give_back(&counted);
    }
    assert_eq!(may(At::Door), May::Pass(Counted::default()), "a limit of the app is not asked at the door");
    assert!(matches!((may(At::App), may(At::App)), (May::Pass(_), May::Pass(_))));
    assert!(matches!(may(At::App), May::Wait(_)));
}

#[test]
fn the_log_names_an_address_once_a_minute_and_not_every_address() {
    let (asked, rules, me) = (Asked::default(), rules(vec![login()]), ip("203.0.113.7"));
    let mut log = Vec::new();
    for second in 0..60 {
        let _ = wait_logged(&asked, &rules, ("POST", LOGIN), me, second, &mut log);
    }
    assert_eq!(log, ["limits: 203.0.113.7 is over POST /wp-login.php, 5 in 60 s for one address: 429"]);
    for number in 0..1_000_u32 {
        for _ in 0..6 {
            let _ = wait_logged(&asked, &rules, ("POST", LOGIN), Some(IpAddr::from((0x0a00_0000 + number).to_be_bytes())), 300, &mut log);
        }
    }
    assert_eq!(log.len() as u64, 1 + MOST_LINES + 1);
    assert!(log.last().is_some_and(|line| line.contains("not named one by one")), "{log:?}");
}

#[test]
fn the_page_of_a_refusal_speaks_the_language_of_the_visitor() {
    let answer = |language: Option<&str>, head_only: bool| refusal(42, language, head_only, 1_800_000_000);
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
