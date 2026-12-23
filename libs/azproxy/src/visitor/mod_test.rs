use super::*;

#[test]
fn a_limited_place_is_given_back() {
    let count = AtomicUsize::new(0);
    let first = Place::take(&count, 1).unwrap();
    assert!(Place::take(&count, 1).is_none());
    drop(first);
    assert!(Place::take(&count, 1).is_some());
}

#[test]
fn a_one_time_id_is_taken_once_and_a_kind_that_is_full_does_not_stop_the_others() {
    let visitor = Visitor::default();
    assert!(visitor.once("mail", "a", 10, 1) && !visitor.once("mail", "a", 10, 1) && visitor.once("mail", "b", 10, 1) && visitor.once("key", "a", 10, 1));
    locked(&visitor.used).insert("passkey", (0..MOST_USED).map(|number| (number.to_string(), 10)).collect());
    assert!(!visitor.once("passkey", "new", 20, 1));
    assert!(visitor.once("provider", "new", 20, 1) && visitor.once("passkey", "new", 20, 11));
}

fn asked(target: &str) -> http::Request {
    http::parse(format!("GET {target} HTTP/1.1\r\nHost: a").as_bytes()).unwrap()
}

#[test]
fn a_page_is_behind_the_gate_in_every_spelling() {
    let patterns = |list: &[&str]| list.iter().map(|text| Pattern::parse(&text.to_lowercase()).unwrap()).collect::<Vec<_>>();
    let start = Pages { index: vec!["start.html".to_string()], app: false };
    for (pattern, paths) in [
        ("/account", &["/account", "/account/", "/ACCOUNT", "/account/index.html", "/account/index.php", "/account/Start.html", "/account.html", "/Account.HTM"][..]),
        ("/Members/*", &["/members", "/members/", "/members/x", "/MEMBERS/X/y", "/index.php/members/x", "/index.php/index.php/members/x", "/members.html", "/members/list.html"][..]),
        ("/shop", &["/index.php/shop/index.html", "/index.php/shop/"][..]),
        ("/shop/:id", &["/shop/1", "/shop/1/", "/Shop/1/index.html"][..]),
        ("/a/index.html", &["/a/index.html", "/A/INDEX.html"][..]),
        ("/report.php", &["/report.php", "/report.php/", "/report.php/x", "/Report.php/x/y.z"][..]),
        ("/a/list", &["/a/list/index.php/x", "/a/list/start.html/"][..]),
        ("/data.v1/x.php", &["/data.v1/x.php/rest"][..]),
        // What the builds write beside a page holds its text.
        ("/members", &["/members.txt", "/Members.data", "/members/index.txt", "/members/__data.json", "/members/_payload.json", "/members/__next._full.txt", "/page-data/members/page-data.json", "/_next/data/Xy12Zq/members.json", "/members.html.gz", "/members.br"][..]),
        ("/members.html", &["/members.txt", "/members/__data.json", "/members.html.br"][..]),
        ("/members/index.html", &["/members/index.txt", "/members/_payload.json", "/members/index.html.zst"][..]),
        ("/", &["/index.txt", "/_root.data", "/__data.json", "/page-data/index/page-data.json", "/_next/data/Xy12Zq/index.json"][..]),
        ("/*", &["/", "/x", "/index.html"][..]),
        ("*.pdf", &["/x/y.PDF"][..]),
    ] {
        for path in paths {
            assert!(covers(&patterns(&[pattern]), path, &start), "{pattern} {path}");
        }
    }
    for (pattern, path) in [("/account", "/accounts"), ("/account", "/account/other"), ("/members/*", "/membership"), ("/members/*", "/blog/members"), ("/shop/:id", "/shop/1/2"), ("/report.php", "/a/report.php"), ("/report", "/report.php/x"), ("/x", "/a.b/c"), ("/account", "/accounts.html"), ("/account", "/a/account.html"), ("/account", "/accounts.txt"), ("/account", "/a/account.data"), ("/account", "/page-data/other/page-data.json"), ("/", "/robots.txt"), ("/account", "/_next/data/Xy12Zq/other.json"), ("/account", "/accounts.html.gz")] {
        assert!(!covers(&patterns(&[pattern]), path, &start), "{pattern} {path}");
    }
    let many = |parts: usize| format!("{}/x", "/a.b".repeat(parts));
    assert!(!covers(&patterns(&["/secret"]), &many(MOST_BEGINNINGS), &start) && covers(&patterns(&["/secret"]), &many(MOST_BEGINNINGS + 1), &start), "what nobody can look through is behind the gate");
}

#[test]
fn what_closes_a_page_of_an_app_closes_everything_below_it() {
    let patterns = |list: &[&str]| list.iter().map(|text| Pattern::parse(text).unwrap()).collect::<Vec<_>>();
    let (app, files) = (Pages { index: vec!["index.html".to_string()], app: true }, Pages::default());
    // The PHP server runs /account/index.php for /account/x/y, and /index.php for /x.
    for (pattern, path) in [("/account", "/account/x"), ("/account", "/Account/x/y"), ("/account/", "/account/x"), ("/account/index.php", "/account/"), ("/account/index.php", "/account/x"), ("/shop/:id", "/shop/1/2"), ("/", "/x"), ("/index.php", "/x/y")] {
        assert!(covers(&patterns(&[pattern]), path, &app), "{pattern} {path}");
        assert!(!covers(&patterns(&[pattern]), path, &files) || pattern == "/account/index.php", "{pattern} {path}: a site of files has no such page");
    }
    for (pattern, path) in [("/account", "/accounts/x"), ("/account", "/a/account"), ("/account/index.php", "/x/account.php"), ("/shop/:id", "/shop"), ("/shop/:id", "/shop/")] {
        assert!(!covers(&patterns(&[pattern]), path, &app), "{pattern} {path}");
    }
}

#[test]
fn a_path_that_can_be_read_in_two_ways_is_odd() {
    for target in ["//x/members", "/a//b", "/a/", "/a/./b", "/a/../b", "/a/%2e%2e/b", "/a/%2E./b", "/a\\b", "/a%5cb", "/a%252e", "/a;x=1/b", "/a%2f%2fb", "/a/..", "/a#/../b"] {
        assert_eq!(odd(&asked(target)), target != "/a/", "{target}");
    }
    for target in ["/", "/a", "/a.b/c", "/a/..b", "/%C3%A4", "/a?x=//..", "/.well-known/x"] {
        assert!(!odd(&asked(target)), "{target}");
    }
}
