use std::{collections::HashSet, time::Duration};

use azul_storage::testing::TempDir;

use super::{
    super::{
        ask::Ask,
        bed::{app_version, ask, at, html, id, kept, rules, told, Told},
        crowd::{MOST_OF_A_VISITOR, POPULAR_FROM, SHARED_FROM, WINDOW_SECONDS},
        render::{page, Haste},
        rules::{Again, Rules},
        serve::{first, page_for, Found},
    },
    *,
};
use crate::{
    asked::{lines, load},
    site::Site,
};

const T: u64 = 1_800_000_000 / WINDOW_SECONDS * WINDOW_SECONDS;
/// So many that chance makes no fewer than [`POPULAR_FROM`] places of them.
const MANY: u32 = 60;

fn bed(rules: Rules) -> (TempDir, Arc<Site>, Kept) {
    let dir = TempDir::new("kept");
    let site = app_version(&dir, 1);
    let kept = kept(&site, rules);
    (dir, site, kept)
}

fn visitor(kept: &Kept, number: u32) -> Option<Visitor> {
    kept.visitor(Some(IpAddr::from((0x0a00_0000 + number).to_be_bytes())))
}

fn to(path: &str) -> Ask<'_> {
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    Ask { path, query, ..ask("/") }
}

/// A request of a visitor, as the server answers it: the body, or `None` when the app has to be asked for him alone.
fn visit(kept: &Kept, site: &Arc<Site>, app: &Told, ask: &Ask<'_>, number: u32, now: u64) -> Option<String> {
    let id = page_for(kept, site, ask, false, visitor(kept, number), now)?;
    match first(kept, app, &id, ask, visitor(kept, number), Duration::from_secs(5), at(now)) {
        Found::Copy { copy, .. } => Some(String::from_utf8(copy.parts.plain.to_vec()).unwrap()),
        Found::Bytes(_) | Found::Ask | Found::OverTime => None,
    }
}

fn is_there(kept: &Kept, site: &Site, text: &str) -> bool {
    kept.has_page(&id(site, text))
}

/// Every page as if a write had touched it.
fn due(kept: &Kept, now: u64) -> Vec<(String, Reason)> {
    kept.due(now, now * 1000, 1_000).into_iter().map(|due| (due.id.text.to_string(), due.reason)).collect()
}

fn why(kept: &Kept, text: &str, now: u64) -> Option<From> {
    kept.most_asked(now).rows.into_iter().find(|row| row.page == text).map(|row| row.from)
}

#[test]
fn an_address_that_nobody_links_to_is_a_page_as_soon_as_several_visitors_asked_for_it() {
    let (_dir, site, kept) = bed(rules(Again::Every(100)));
    let app = told(|_, count| html(&format!("page {count}")));
    let item = to("/item?id=7");
    assert!((0..1_000).all(|_| visit(&kept, &site, &app, &item, 1, T).is_none()), "one visitor, a thousand times");
    assert!((1..SHARED_FROM).all(|number| visit(&kept, &site, &app, &item, number, T).is_none()));
    assert_eq!((app.count(), kept.size()), (0, (0, 0)));
    let since = (SHARED_FROM..20).find(|number| visit(&kept, &site, &app, &item, *number, T).is_some());
    assert!(since.is_some_and(|number| number < 15), "{since:?}");
    assert_eq!((visit(&kept, &site, &app, &item, 99, T + 1).as_deref(), app.count()), (Some("page 1"), 1));
    // Of this address alone: no name of a query is a page because of it, and none that belongs to one visitor.
    assert_eq!(visit(&kept, &site, &app, &to("/item?id=8"), 99, T), None);
    for text in ["/item?s=words", "/never/x?id=7", "/cart?id=7", "/item?id=7&id=8", "/item?_wpnonce=1"] {
        assert!((0..200).all(|number| visit(&kept, &site, &app, &to(text), number, T).is_none()), "{text}");
    }
    assert_eq!(app.count(), 1);
    // When they are gone it is no page any more.
    assert!(due(&kept, T + 3 * WINDOW_SECONDS).is_empty());
    assert_eq!((kept.size(), visit(&kept, &site, &app, &item, 99, T + 3 * WINDOW_SECONDS)), ((0, 0), None));
}

/// What belongs to a visitor stays his, however many ask for the address.
#[test]
fn nothing_that_belongs_to_one_visitor_becomes_a_page() {
    let (_dir, site, kept) = bed(rules(Again::Every(100)));
    let app = told(|request, _| match request.target.split_once("id=").map_or("", |(_, id)| id) {
        "1" => b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nSet-Cookie: session=17; HttpOnly\r\n\r\nx".to_vec(),
        "2" => b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: private\r\n\r\nx".to_vec(),
        "3" => b"HTTP/1.1 302 Found\r\nLocation: /cart\r\nSet-Cookie: wish=3\r\n\r\n".to_vec(),
        _ => html("x"),
    });
    for text in ["/item?id=1", "/item?id=2", "/item?id=3"] {
        assert!((0..MANY).all(|number| visit(&kept, &site, &app, &to(text), number, T).is_none()), "{text}");
    }
    assert_eq!((app.count(), kept.size()), (3, (0, 0)), "each is tried once");
    assert_eq!(why(&kept, "/item?id=1", T), Some(From::App(Why::sets_cookie("session=17"))));
    assert_eq!(why(&kept, "/item?id=2", T), Some(From::App(Why::IsPrivate)));
    // Visitors who may be signed in speak for no page and get none.
    let signed_in = Ask { cookie: "account=me", ..to("/item?id=4") };
    assert!((0..MANY).all(|number| visit(&kept, &site, &app, &signed_in, number, T).is_none()));
    assert_eq!((app.count(), why(&kept, "/item?id=4", T)), (3, None));
    assert!((0..MANY).all(|number| visit(&kept, &site, &app, &Ask { cookie: "account=me", ..to("/") }, number, T).is_none()));
    let cookies = kept.most_asked(T).cookies;
    assert!(cookies.len() == 1 && cookies[0].0 == "account" && cookies[0].1 >= POPULAR_FROM, "{cookies:?}");
}

/// Made-up addresses, of one visitor and of many: the app makes no page for them, and the page that everybody wants stays.
#[test]
fn made_up_addresses_push_nothing_out_and_keep_the_app_free() {
    let mut rules = rules(Again::Every(100));
    rules.most_bytes = 60_000;
    let (_dir, site, kept) = bed(rules);
    let app = told(|_, _| html(&"x".repeat(8_000)));
    let item = to("/item?id=7");
    (0..MANY).for_each(|number| _ = visit(&kept, &site, &app, &item, number, T));
    assert_eq!(app.count(), 1);
    // One visitor, then many, each with addresses of his own.
    assert!((0..5_000).all(|number| visit(&kept, &site, &app, &to(&format!("/item?id=a{number}")), 1_000, T).is_none()));
    assert!((0..20_000).all(|number| visit(&kept, &site, &app, &to(&format!("/item?id=b{number}")), 2_000 + number % 3_000, T).is_none()));
    assert_eq!((app.count(), kept.lock().sets[0].asked.len()), (1, 1), "nothing is made, and nothing is known of them");
    // Twelve who agree on the addresses: each brings so many, and it takes five of them for a page. None is worth more than the popular one.
    for number in 0..500 {
        (0..12).for_each(|visitor| _ = visit(&kept, &site, &app, &to(&format!("/item?id=c{number}")), 9_000 + visitor, T));
    }
    let made: HashSet<String> = app.asked().into_iter().collect();
    let most = 12 * usize::from(MOST_OF_A_VISITOR) / SHARED_FROM as usize;
    assert!((2..=1 + most).contains(&made.len()), "{}", made.len());
    assert!(kept.size().1 <= 60_000 && is_there(&kept, &site, "/item?id=7"));
    let before = app.count();
    assert!(visit(&kept, &site, &app, &item, 77, T + 50).is_some());
    assert_eq!(app.count(), before);
}

/// One page asked for a thousand times stays, whatever comes that is asked for once; and a page without room is given to who waits, made once.
#[test]
fn the_page_that_many_ask_for_goes_last() {
    let mut rules = rules(Again::Every(100));
    rules.most_bytes = 60_000;
    let (_dir, site, kept) = bed(rules);
    // The last one is larger than what may be left beside the others.
    let app = told(|request, _| html(&"x".repeat(if request.target == "/once/100" { 20_000 } else { 8_000 })));
    (0..MANY).for_each(|number| _ = visit(&kept, &site, &app, &to("/wanted"), number, T));
    for number in 0..100 {
        assert!(visit(&kept, &site, &app, &to(&format!("/once/{number}")), 500 + number, T + 1 + u64::from(number)).is_some());
        assert!(is_there(&kept, &site, "/wanted"), "after {number}");
    }
    assert!(is_there(&kept, &site, "/once/99") && !is_there(&kept, &site, "/once/0"));
    // The memory is full of pages that many ask for.
    for page in 0..20 {
        let text = format!("/wanted/{}", page % 10);
        (0..MANY).for_each(|number| _ = visit(&kept, &site, &app, &to(&text), number, T + 200 + 10 * page));
    }
    let (count, size) = (app.count(), kept.size());
    assert!(visit(&kept, &site, &app, &to("/once/100"), 700, T + 500).is_some(), "he gets it");
    assert_eq!((app.count(), kept.size(), is_there(&kept, &site, "/once/100")), (count + 1, size, false));
    // The next ones ask the app themselves, and it is made for the memory once more when it is one that several ask for.
    assert_eq!((0..10).filter(|number| visit(&kept, &site, &app, &to("/once/100"), *number, T + 501).is_some()).count(), 1);
    assert_eq!((app.count(), why(&kept, "/once/100", T + 501)), (count + 2, Some(From::App(Why::NoRoom))));
    // The other queries of a path have nothing to do with it.
    kept.learn_links(&site.root, &[(pick::By::Link, "/once/100?page=2".to_string())]);
    assert_eq!(kept.refused(&id(&site, "/once/100?page=2"), T + 501), None);
}

/// A newsletter names a page of a path that is full: it gets its place while the readers come, and not a minute after them.
#[test]
fn a_page_that_becomes_popular_gets_its_place_at_once() {
    let mut rules = rules(Again::Every(1_000));
    rules.most_variants = 3;
    let (_dir, site, kept) = bed(rules);
    kept.learn_links(&site.root, &[(pick::By::Link, "/item?id=1".to_string())]);
    let app = told(|_, _| html("x"));
    for page in 0..3 {
        (0..12).for_each(|number| _ = visit(&kept, &site, &app, &to(&format!("/item?id={page}")), number, T));
    }
    let count = app.count();
    (0..MANY).for_each(|number| _ = visit(&kept, &site, &app, &to("/item?id=9"), number, T + 10));
    assert!(is_there(&kept, &site, "/item?id=9") && app.count() <= count + 3, "{}", app.count() - count);
}

/// A visitor with a language that nobody else has: there is no room for his copy, and the one of the others stays.
#[test]
fn a_copy_without_room_leaves_the_ones_of_other_visitors_alone() {
    let mut rules = rules(Again::Every(1_000));
    rules.most_bytes = 20_000;
    let (_dir, site, kept) = bed(rules);
    let app = told(|request, _| {
        let language = request.header("Accept-Language").unwrap_or("-").to_string();
        let length = if language.contains("zz") { 15_000 } else { 5_000 };
        format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nVary: Accept-Language\r\n\r\n{language}{}", "x".repeat(length)).into_bytes()
    });
    let of = |language: &'static str| Ask { accept_language: language, ..to("/a") };
    assert!(visit(&kept, &site, &app, &of("de"), 1, T).is_some());
    let german = || kept.copy_of(&id(&site, "/a"), &of("de")).is_some();
    assert!(german());
    _ = visit(&kept, &site, &app, &of("zz"), 2, T + 1);
    assert!(german() && kept.refused(&id(&site, "/a"), T + 1).is_none());
}

/// Many visitors with many paths: what only visitors speak for holds half of the memory and no more.
#[test]
fn pages_for_which_only_visitors_speak_hold_half_of_the_memory_at_most() {
    let mut rules = rules(Again::Every(1_000));
    rules.most_bytes = 60_000;
    let (_dir, site, kept) = bed(rules);
    let app = told(|_, _| html(&"x".repeat(8_000)));
    (0..3).for_each(|page| _ = visit(&kept, &site, &app, &to(&format!("/of-the-site/{page}")), 1, T));
    for page in 0..20 {
        (0..2 * MANY).for_each(|number| _ = visit(&kept, &site, &app, &to(&format!("/path{page}?x=1")), number, T + 1));
    }
    assert!((0..3).all(|page| is_there(&kept, &site, &format!("/of-the-site/{page}"))));
    let made = (0..20).filter(|page| is_there(&kept, &site, &format!("/path{page}?x=1"))).count();
    assert!((1..=3).contains(&made), "{made}");
}

/// Whoever has many addresses makes a page popular. A path has so many of these pages all the same, and they come behind the ones of the site.
#[test]
fn pages_for_which_only_visitors_speak_fill_no_path_and_are_made_after_the_ones_of_the_site() {
    let mut rules = rules(Again::Every(1_000));
    rules.most_variants = 3;
    let (_dir, site, kept) = bed(rules);
    let app = told(|_, _| html("x"));
    (0..MANY).for_each(|number| _ = visit(&kept, &site, &app, &to("/"), number, T));
    for page in 0..10 {
        (0..2 * MANY).for_each(|number| _ = visit(&kept, &site, &app, &to(&format!("/?x={page}")), number, T + 100 * page));
    }
    assert!(kept.size().0 <= 4 && is_there(&kept, &site, "/"), "{:?}", kept.size());
    kept.changed();
    assert_eq!(due(&kept, T + 1_100).first(), Some(&("/".to_string(), Reason::Many)));
}

/// Whatever turns the word of the visitors down, no copy stays that is due and never made.
#[test]
fn a_page_that_is_none_any_more_goes_and_holds_up_no_other() {
    let (_dir, site, kept) = bed(rules(Again::Every(100)));
    let app = told(|_, _| html("x"));
    let item = to("/item?id=7");
    (0..MANY).for_each(|number| _ = visit(&kept, &site, &app, &item, number, T));
    assert!(is_there(&kept, &site, "/item?id=7"));
    // A request to a port that nobody listens at says nothing of the address.
    let elsewhere = Ask { port: 8443, ..to("/item?id=7") };
    assert_eq!(visit(&kept, &site, &app, &elsewhere, 900, T + 1), None);
    let id = id(&site, "/item?id=7");
    assert!(matches!(page(&kept, &app, &id, Class::default(), Haste::Nobody, at(T + 2)).end, End::Kept(_)));
    // A page of the site turns out to link to the name with nofollow.
    kept.learn_left_alone(&site.root, &["/item?id=9".to_string()]);
    assert!(matches!(page(&kept, &app, &id, Class::default(), Haste::Nobody, at(T + 3)).end, End::Private(Why::LeftAlone(_))));
    assert_eq!((kept.size(), due(&kept, T + 500)), ((0, 0), Vec::new()));
}

#[test]
fn a_name_in_a_link_that_does_something_stays_one_beside_a_plain_link_with_its_first_part() {
    let (_dir, site, kept) = bed(rules(Again::Every(1_000)));
    let app = told(|_, _| html("x"));
    kept.learn_links(&site.root, &[(pick::By::Link, "/item?cart=1".to_string())]);
    kept.learn_left_alone(&site.root, &["/item?cart%5Bremove%5D=5".to_string()]);
    for text in ["/item?cart[remove]=5", "/item?cart%5Bremove%5D=5"] {
        (0..MANY).for_each(|number| _ = visit(&kept, &site, &app, &to(text), number, T));
        assert!(!is_there(&kept, &site, text), "{text}");
    }
    assert_eq!(app.count(), 0);
}

/// WordPress does it with "cancel reply" below every post: the page of a poster must not end itself by it, and no other value becomes one.
#[test]
fn a_page_that_repeats_its_own_address_in_its_links_says_nothing_by_it() {
    let (_dir, site, kept) = bed(rules(Again::Every(1_000)));
    let app = told(|request, _| {
        let own = &request.target;
        html(&format!(r##"<html><a rel="nofollow" href="{own}#reply">r</a><a rel="nofollow" href="{own}&buy=7">b</a><a href="{own}&page=2">2</a><a href="/about?stand=fair">a</a></html>"##))
    });
    (0..MANY).for_each(|number| _ = visit(&kept, &site, &app, &to("/item?stand=fair"), number, T));
    assert!(is_there(&kept, &site, "/item?stand=fair"));
    assert!(matches!(page(&kept, &app, &id(&site, "/item?stand=fair"), Class::default(), Haste::Nobody, at(T + 1)).end, End::Kept(_)), "made again");
    let not = |path: &str, query: &str| kept.keeps(&site.root, path, query).err();
    assert_eq!([not("/item", "stand=x"), not("/about", "stand=fair")], [Some(Why::NobodyLinks), Some(Why::NobodyLinks)]);
    assert_eq!([not("/item", "buy=7"), not("/item", "page=2")], [Some(Why::left_alone("buy")), None], "what the page adds counts");
    // On a page that the site itself links to, the site says it: a list hands its own choice on to every page behind it.
    kept.learn_links(&site.root, &[(pick::By::Link, "/list?stand=fair".to_string())]);
    assert!(visit(&kept, &site, &app, &to("/list?stand=fair"), 1, T + 2).is_some());
    assert_eq!(not("/about", "stand=fair"), None);
}

/// The first tries of a server that comes back find nobody who runs the app. As soon as somebody does, they are made: until then visitors get old pages.
#[test]
fn a_page_that_failed_is_tried_at_once_when_the_app_can_be_asked_again() {
    let (_dir, site, kept) = bed(rules(Again::Every(1_000)));
    let app = told(|_, _| html("x"));
    visit(&kept, &site, &app, &to("/a"), 1, T);
    kept.changed();
    kept.failed(&id(&site, "/a"), Class::default(), "the app does not run", (T + 59) * 1000);
    assert!(due(&kept, T + 60).is_empty(), "it waits");
    kept.tries_again();
    assert_eq!(due(&kept, T + 60).len(), 1);
    kept.failed(&id(&site, "/a"), Class::default(), "it broke off", (T + 60) * 1000);
    assert!(!kept.doubted(&id(&site, "/a"), Class::default()));
    kept.tries_again();
    assert!(due(&kept, T + 61).is_empty(), "a page that may have been cut keeps its pauses");
}

#[test]
fn after_a_write_the_pages_that_most_ask_for_are_made_first_and_before_anybody_asks() {
    let (_dir, site, kept) = bed(rules(Again::Every(1_000)));
    let app = told(|_, _| html("x"));
    for (text, many) in [("/some", 3), ("/most", 4 * MANY), ("/many", MANY)] {
        (0..many).for_each(|number| _ = visit(&kept, &site, &app, &to(text), number, T));
        page(&kept, &app, &id(&site, text), Class::default(), Haste::Nobody, at(T + 1));
    }
    assert!(due(&kept, T + 2).is_empty());
    kept.changed();
    assert_eq!(due(&kept, T + 60), [("/most".to_string(), Reason::Many), ("/many".to_string(), Reason::Many), ("/some".to_string(), Reason::Rest)]);
}

#[test]
fn the_links_of_a_page_that_many_ask_for_are_made_ahead_when_there_is_nothing_else_to_do() {
    let (_dir, site, kept) = bed(rules(Again::Every(100_000)));
    let app = told(|request, _| match request.target.as_str() {
        "/hub" => html(r#"<html><a href="/a">a</a><a href="/shop?color=1">1</a><a href="/shop?color=2">2</a><a href="/never/x">n</a><a rel="nofollow" href="/b?wish=1">w</a></html>"#),
        target if target.starts_with("/shop") => b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nSet-Cookie: chosen=1\r\n\r\nx".to_vec(),
        _ => html("x"),
    });
    kept.app_is(&site.root, true);
    visit(&kept, &site, &app, &to("/hub"), 1, T);
    kept.read_links(T, T * 1000);
    assert!(due(&kept, T).is_empty(), "a page that one visitor asked for");
    (0..MANY).for_each(|number| _ = visit(&kept, &site, &app, &to("/hub"), number, T));
    let mut made = Vec::new();
    for step in 0..20 {
        let now = T + 10 * step;
        kept.read_links(now, now * 1000);
        for (text, reason) in due(&kept, now) {
            assert_eq!(reason, Reason::Ahead);
            let id = id(&site, &text);
            let rendered = page(&kept, &app, &id, Class::default(), Haste::Nobody, at(now));
            kept.went_ahead(&id, &rendered.end);
            kept.rested(1, now * 1000);
            made.push(text);
        }
    }
    assert_eq!(made, ["/a", "/shop?color=1"], "the second of a kind that sets a cookie is not asked for");
    assert!(is_there(&kept, &site, "/a") && !is_there(&kept, &site, "/shop?color=1"));
    // Nobody came for the page that was made ahead: it is not made again after a write.
    kept.changed();
    let after = due(&kept, T + 300);
    assert!(after.iter().all(|(text, _)| text == "/hub") && !is_there(&kept, &site, "/a"), "{after:?}");
}

#[test]
fn addresses_of_one_kind_do_the_same() {
    assert_eq!((kind_of("/shop?a=1&b=2"), kind_of("/shop/x/"), kind_of("/shop/y"), kind_of("/")), ("/shop?a&b".to_string(), "/shop/".to_string(), "/shop/".to_string(), String::new()));
    let mut links = Links::default();
    let off = End::Failed { answer: Arc::default(), why: "the app does not run".to_string() };
    for number in 0..5 {
        assert_eq!(links.tried(&Arc::from(format!("/shop/{number}")), &off), None, "a restart of the app ends nothing");
    }
    assert_eq!([links.tried(&Arc::from("/shop/a"), &End::Private(Why::IsPrivate)), links.tried(&Arc::from("/shop/b"), &End::Private(Why::NoStore))], [None, None]);
    assert!(links.may("/shop/y") && !links.may("/shop/a") && !links.may("/shop/1"), "none of them a second time");
    assert_eq!(links.tried(&Arc::from("/shop/c"), &End::OverTime).as_deref(), Some("was not answered in time by the app"), "the log says it once");
    assert_eq!(links.tried(&Arc::from("/shop/d"), &End::OverTime), None);
    assert!(!links.may("/shop/y") && links.may("/other/y"));
    assert!(links.tried(&Arc::from("/shop?a=1"), &End::Private(Why::sets_cookie("a=1"))).is_some());
    assert!(!links.may("/shop?a=2") && links.may("/shop?b=2"));
}

/// A deploy does not begin from nothing: the new version has the pages first that many ask for.
#[test]
fn a_new_version_knows_what_was_asked_for() {
    let (dir, site, kept) = bed(rules(Again::Every(100)));
    let app = told(|_, _| html("x"));
    (0..MANY).for_each(|number| _ = visit(&kept, &site, &app, &to("/item?id=7"), number, T));
    (0..2).for_each(|number| _ = visit(&kept, &site, &app, &to("/rare"), number, T));
    let second = app_version(&dir, 2);
    kept.open(&second);
    kept.set_rules(&second.root, rules(Again::Every(100)));
    assert_eq!(kept.popular_for(&second.root, T + 1).iter().map(ToString::to_string).collect::<Vec<_>>(), ["/item?id=7"]);
    kept.go_live(Some(&second), &[]);
    assert!(due(&kept, T + 1).is_empty(), "its app is on the way up");
    kept.app_is(&second.root, true);
    assert_eq!(due(&kept, T + 1), [("/item?id=7".to_string(), Reason::Ahead)], "before anybody asks");
    assert!(visit(&kept, &second, &app, &to("/item?id=7"), 900, T + 2).is_some(), "the first visitor of the new version");
    assert_eq!(why(&kept, "/item?id=7", T + 2), Some(From::Memory));
}

/// A plugin that counts views sets a cookie with every page. The owner reads which one, and says that it changes nothing.
#[test]
fn the_owner_sees_which_cookie_keeps_a_page_out_and_can_name_it() {
    let answer = |_: &azrun::http::Request, _: usize| b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nSet-Cookie: views[7]=1; Path=/\r\n\r\npost".to_vec();
    let (_dir, site, kept) = bed(rules(Again::Every(100)));
    let app = told(answer);
    assert!((0..MANY).all(|number| visit(&kept, &site, &app, &to("/post"), number, T).is_none()));
    assert_eq!(app.count(), 1);
    let said = kept.most_asked(T).to_json(T);
    assert_eq!((&said["pages"][0]["from"], &said["pages"][0]["why"], &said["pages"][0]["name"], &said["pages"][0]["standing"]), (&json!("app"), &json!("sets-cookie"), &json!("views[7]"), &json!("popular")));
    let words = lines(&said);
    assert!(words.len() == 1 && words[0].starts_with("/post (") && words[0].ends_with(" visitors), from the app: sets the cookie views[7]"), "{words:?}");

    let mut named = rules(Again::Every(100));
    named.cookies = vec!["views*".to_string()];
    let (dir, site, kept) = bed(named);
    let app = told(answer);
    // Also for who has it already.
    assert!((0..MANY).all(|number| visit(&kept, &site, &app, &Ask { cookie: "views[7]=1", ..to("/post") }, number, T).as_deref() == Some("post")));
    assert_eq!((app.count(), why(&kept, "/post", T)), (1, Some(From::Memory)));
    let copy = kept.copy_of(&id(&site, "/post"), &to("/post")).unwrap();
    assert!(copy.parts.headers.iter().all(|(name, _)| !name.eq_ignore_ascii_case("set-cookie")), "{:?}", copy.parts.headers);

    // The file of the status: written at most every half minute.
    let file = dir.path().join("asked.json");
    kept.save_most_asked(&file, T).unwrap();
    assert_eq!(load(&file).unwrap()["pages"][0]["from"], json!("memory"));
    std::fs::remove_file(&file).unwrap();
    kept.save_most_asked(&file, T + 5).unwrap();
    assert_eq!(load(&file), None);
    kept.save_most_asked(&file, T + 60).unwrap();
    assert!(load(&file).is_some());
}

#[test]
fn the_status_shows_no_value_that_was_made_for_one_person() {
    assert_eq!(shown("/item?sku=7&from=fair"), "/item?sku=7&from=fair");
    assert_eq!(shown("/item?invite=ab&mail=ann@example.org&k=4f1c8a90bd3e4f1c8a90bd3e4f1c8a90"), "/item?invite=*&mail=*&k=*");
    assert_eq!(shown("/order/17/"), "/order/*/");
}

#[test]
fn what_another_server_keeps_for_its_visitors_is_a_page_here() {
    let (_dir, site, kept) = bed(rules(Again::Every(100)));
    let app = told(|_, _| html("x"));
    kept.vouch(&site.root, "/item?id=7", T);
    assert!(visit(&kept, &site, &app, &to("/item?id=7"), 1, T).is_some());
    assert!(visit(&kept, &site, &app, &to("/item?id=8"), 1, T).is_none());
}
