use azul_storage::testing::TempDir;

use super::{
    super::{
        bed::{app_version, ask, html, id, kept, told, Told},
        rules::Again,
    },
    *,
};

fn setup<'a>(app: &'a Told, clock: &'a (dyn Fn() -> Times + Sync)) -> Setup<'a> {
    Setup { app, door: Door::default(), hands: 3, clock }
}

fn times() -> Times {
    Times { now: 1_800_000_000, now_ms: 1 }
}

fn rules(listed: &[&str], pick: usize) -> Rules {
    Rules::rows(&[("/konto/*", Again::Never, false)], Again::Every(3600), listed, pick)
}

fn blog(request: &azrun::http::Request, _: usize) -> Vec<u8> {
    match request.target.as_str() {
        "/" => html("<nav><a href='/about'>a</a><a href='/konto/x'>k</a></nav><a href='/new'>n</a><a href='/broken'>b</a><a href='/form'>f</a>"),
        "/robots.txt" => b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n\r\nUser-agent: *\nSitemap: http://site.example.org/wp-sitemap.xml\n".to_vec(),
        "/sitemap.xml" => b"HTTP/1.1 404 Not Found\r\n\r\n".to_vec(),
        "/wp-sitemap.xml" => html("<sitemapindex><sitemap><loc>http://site.example.org/posts.xml</loc></sitemap></sitemapindex>"),
        "/posts.xml" => html("<urlset><url><loc>http://site.example.org/old</loc><lastmod>2020-01-01</lastmod></url><url><loc>http://site.example.org/new</loc><lastmod>2026-01-01</lastmod></url></urlset>"),
        "/broken" => b"HTTP/1.1 500 Oops\r\n\r\n".to_vec(),
        "/form" => html("<input name='csrf_token'>"),
        target => html(&format!("page {target}")),
    }
}

#[test]
fn a_deploy_makes_the_pages_that_it_finds_and_says_what_became_of_each() {
    let dir = TempDir::new("kept");
    let site = app_version(&dir, 1);
    let kept = kept(&site, rules(&["/imprint", "/konto/y"], 200));
    let app = told(blog);
    let report = prepare(&kept, &site, &setup(&app, &times));
    let lines: Vec<(&str, &str, Option<&str>)> = report.lines.iter().map(|line| (line.by.word(), line.page.as_str(), line.why.as_deref())).collect();
    assert_eq!(lines, [("listed", "/imprint", None), ("listed", "/konto/y", Some("is not kept by the rules")), ("front", "/", None), ("menu", "/about", None), ("link", "/broken", Some("answered 500")), ("link", "/form", Some("has a form token")), ("link", "/new", None), ("sitemap", "/old", None)]);
    assert_eq!((report.kept(), report.left, report.differs.len()), (5, 0, 0));
    assert_eq!(kept.size().0, 5);
    assert!(kept.is_listed(&id(&site, "/new")));
    let sentence = report.sentence();
    assert!(sentence.starts_with("pages: version 1: 5 of 8 made in ") && sentence.contains("/form has a form token"), "{sentence}");
    let file = dir.path().join("pages.json");
    report.save(&file).unwrap();
    let read: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!((read["kept"].as_u64(), read["pages"][4]["why"].as_str()), (Some(5), Some("answered 500")));
}

#[test]
fn no_more_pages_than_the_rules_allow_and_only_the_listed_ones_when_nothing_is_picked() {
    let dir = TempDir::new("kept");
    let site = app_version(&dir, 1);
    let app = told(blog);
    let few = kept(&site, rules(&[], 2));
    let report = prepare(&few, &site, &setup(&app, &times));
    assert_eq!((report.lines.len(), report.left), (2, 4));
    let listed = kept(&site, rules(&["/a", "/a", "/b?x=1"], 0));
    let app = told(blog);
    let report = prepare(&listed, &site, &setup(&app, &times));
    assert_eq!(report.kept(), 2);
    assert_eq!(app.count(), 2, "{:?}", app.asked());
}

#[test]
fn an_app_that_shows_phones_another_page_and_does_not_say_so_is_found_out() {
    let dir = TempDir::new("kept");
    let site = app_version(&dir, 1);
    let kept = kept(&site, rules(&[], 5));
    let app = told(|request, count| {
        let phone = request.header("User-Agent").unwrap().contains("Mobi");
        html(&format!("{} made in 0.{count} s {}", if phone { "small" } else { "wide" }, request.header("Accept-Language").map_or("hallo", |language| if language == "en" { "hello" } else { "hallo" })))
    });
    let report = prepare(&kept, &site, &setup(&app, &times));
    assert_eq!(report.differs, ["phone", "language"], "a time in the page is no difference");
    assert_eq!(kept.differs(&site.root), Varies { phone: true, language: true });
    assert!(report.sentence().contains("differ by the phone and the language"));
}

#[test]
fn a_version_waits_until_its_pages_are_made() {
    let dir = TempDir::new("kept");
    let (one, two) = (app_version(&dir, 1), app_version(&dir, 2));
    let kept = Kept::default();
    kept.set_host(crate::fixtures::HOST);
    kept.open(&one);
    kept.set_rules(&one.root, rules(&["/a"], 0));
    assert!(kept.may_go_live(&one, None, true, false), "the first version of a site: nothing else could answer");
    kept.go_live(Some(&one), &[]);
    kept.open(&two);
    kept.set_rules(&two.root, rules(&["/a"], 0));
    assert!(kept.may_go_live(&two, Some(&one), false, false), "a server without a runner has no app to ask");
    assert!(!kept.may_go_live(&two, Some(&one), true, false));
    assert_eq!(kept.next().map(|(site, stage)| (site.version, stage)), Some((2, Stage::Waits)));
    // The pages of the live version are made too, once its app is ready.
    assert!(kept.claim_pages().is_none());
    let steps = kept.steps();
    kept.app_is(&two.root, true);
    assert_ne!(kept.steps(), steps);
    let site = kept.claim_pages().unwrap();
    assert!(site.version == 2 && kept.claim_pages().is_none(), "one makes them");
    assert!(!kept.may_go_live(&two, Some(&one), true, false));
    kept.go_live(Some(&one), &[]);
    let app = told(|_, _| html("two"));
    prepare(&kept, &site, &setup(&app, &times));
    assert_eq!(kept.view().root, one.root);
    assert!(kept.may_go_live(&two, Some(&one), true, false) && kept.next().is_none());
    kept.go_live(Some(&two), &[]);
    let copy = kept.copy_of(&id(&two, "/a"), &ask("/a")).expect("the first visitor finds the page");
    assert_eq!(&*copy.parts.plain, b"two");
}

#[test]
fn the_loop_of_the_site_is_woken_once_and_a_way_back_waits_for_the_app_alone() {
    let dir = TempDir::new("kept");
    let (one, two) = (app_version(&dir, 1), app_version(&dir, 2));
    let kept = kept(&one, rules(&["/a"], 0));
    let before = kept.steps();
    (0..5).for_each(|_| kept.app_is(&one.root, true));
    assert_eq!(kept.steps(), before, "nothing is held back");
    kept.open(&two);
    kept.set_rules(&two.root, rules(&["/a"], 0));
    assert!(!kept.may_go_live(&two, Some(&one), true, true));
    (0..5).for_each(|_| kept.app_is(&two.root, true));
    assert_eq!(kept.steps(), before + 1);
    assert!(kept.may_go_live(&two, Some(&one), true, true), "the pages of the older version are made while it answers");
}

#[test]
fn a_version_whose_app_does_not_start_is_not_held_back_for_ever() {
    let dir = TempDir::new("kept");
    let (one, two) = (app_version(&dir, 1), app_version(&dir, 2));
    let kept = kept(&one, rules(&["/a"], 0));
    kept.open(&two);
    kept.set_rules(&two.root, rules(&["/a"], 0));
    assert!(!kept.may_go_live(&two, Some(&one), true, false));
    kept.app_is(&two.root, false);
    assert!(kept.may_go_live(&two, Some(&one), true, false));
}

#[test]
fn numbers_and_random_words_are_no_difference() {
    assert_eq!(still(b"made in 0.12 s, nonce a1b2c3"), still(b"made in 7.9 s, nonce ffff0"));
    assert_ne!(still(b"hello"), still(b"hallo"));
    assert_eq!(still(b""), b"");
}
