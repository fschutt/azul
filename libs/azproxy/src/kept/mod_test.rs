use azul_storage::testing::TempDir;

use super::{
    bed::{app_version, ask, at, html, id, kept, rules, told, Told},
    render::{page, Haste},
    rules::Again,
    *,
};

const T: u64 = 1_800_000_000;

/// Makes a page as the renderer does, and returns what is kept of it.
fn make(kept: &Kept, app: &Told, id: &Id, now: u64) -> End {
    page(kept, app, id, Class::default(), Haste::Nobody, at(now)).end
}

fn body(kept: &Kept, id: &Id) -> Option<String> {
    kept.copy_of(id, &ask("/")).map(|copy| String::from_utf8(copy.parts.plain.to_vec()).unwrap())
}

fn due(kept: &Kept, now: u64) -> Vec<String> {
    kept.due(now, now * 1000, 100).into_iter().map(|due| format!("{}{}", due.id.text, if due.reason.is_idle() { " idle" } else { "" })).collect()
}

fn dir() -> TempDir {
    TempDir::new("kept")
}

#[test]
fn a_page_is_made_again_when_its_time_is_up_and_the_old_one_is_there_until_then() {
    let dir = dir();
    let site = app_version(&dir, 1);
    let kept = kept(&site, rules(Again::Every(100)));
    let app = told(|_, count| html(&format!("page {count}")));
    let a = id(&site, "/a");
    make(&kept, &app, &a, T);
    let made = kept.before(&a, Class::default()).unwrap().made;
    assert!((T + 80..=T + 100).contains(&made.due), "at most as old as the rule says: {}", made.due - T);
    assert!(due(&kept, T + 79).is_empty());
    kept.before(&a, Class::default()).unwrap().touch(T + 50);
    assert_eq!(due(&kept, T + 100), ["/a"]);
    assert_eq!(body(&kept, &a).as_deref(), Some("page 1"), "it is given while the new one is made");
    make(&kept, &app, &a, T + 100);
    assert_eq!(body(&kept, &a).as_deref(), Some("page 2"));
    assert!(due(&kept, T + 150).is_empty());
}

/// The pages of a site that nobody looks at ask the database nothing.
#[test]
fn a_page_whose_writes_are_known_waits_for_a_visitor_or_a_write_when_its_time_is_up() {
    let dir = dir();
    let site = app_version(&dir, 1);
    let kept = kept(&site, rules(Again::Every(100)));
    let app = told(|_, _| html("page"));
    let a = id(&site, "/a");
    make(&kept, &app, &a, T);
    assert_eq!(due(&kept, T + 200), ["/a idle"], "nobody tells what the app writes");
    kept.rested(0, 0);
    kept.set_rests(Rests::Known { after: T, seconds: RESTS_SECONDS });
    assert_eq!(due(&kept, T + 200), ["/a idle"], "a write may have come while it was made");
    kept.rested(0, 0);
    kept.set_rests(Rests::Known { after: T - 1, seconds: 540 });
    let copy = kept.before(&a, Class::default()).unwrap();
    assert_eq!(Rests::Known { after: T - 600, seconds: 540 }.times_of(&copy, T - 500).0, copy.made.due, "the clock was set back");
    assert!(due(&kept, T + 539).is_empty());
    assert_eq!(due(&kept, T + 540), ["/a idle"], "somebody else may have written");
    kept.rested(0, 0);
    kept.set_rests(Rests::Known { after: T - 1, seconds: RESTS_SECONDS });
    let gone = kept.before(&a, Class::default()).unwrap().made.gone;
    assert!(due(&kept, T + 200).is_empty() && due(&kept, gone.min(T + RESTS_SECONDS - 1)).is_empty());
    assert!(body(&kept, &a).is_some(), "it is there for the next visitor");
    kept.before(&a, Class::default()).unwrap().touch(T + 210);
    assert_eq!(due(&kept, T + 211), ["/a"]);
    make(&kept, &app, &a, T + 211);
    assert!(due(&kept, T + 500).is_empty());
    kept.changed();
    assert_eq!(due(&kept, T + 501), ["/a idle"], "a write is no matter of the clock");
}

#[test]
fn a_render_that_fails_takes_nothing_away_and_waits_longer_each_time() {
    let dir = dir();
    let site = app_version(&dir, 1);
    let kept = kept(&site, rules(Again::Every(100)));
    let app = told(|_, count| if count == 1 { html("good") } else if count == 2 { b"HTTP/1.1 500 Internal Server Error\r\n\r\nbad".to_vec() } else { Vec::new() });
    let a = id(&site, "/a");
    make(&kept, &app, &a, T);
    let mut now = T + 100;
    let mut waits = Vec::new();
    for _ in 0..4 {
        kept.before(&a, Class::default()).unwrap().touch(now);
        assert!(matches!(make(&kept, &app, &a, now), End::Failed { .. }));
        assert_eq!(body(&kept, &a).as_deref(), Some("good"));
        let wait = (1..10_000).find(|seconds| !due(&kept, now + seconds).is_empty()).unwrap();
        waits.push(wait);
        now += wait;
    }
    assert!((24..=36).contains(&waits[0]) && waits.windows(2).all(|pair| pair[1] > pair[0] * 5 / 4), "{waits:?}");
    // Long after the time an old page would go, it is still what a visitor gets: the app is down.
    assert!(due(&kept, T + 100 + 10 * 86_400).len() <= 1);
    assert_eq!(body(&kept, &a).as_deref(), Some("good"));
    assert_eq!(kept.take_notes().len(), 1, "said once");
}

#[test]
fn a_page_that_breaks_off_in_the_middle_does_not_replace_a_whole_one() {
    let dir = dir();
    let site = app_version(&dir, 1);
    let kept = kept(&site, rules(Again::Every(100)));
    let app = told(|_, count| html(if count == 1 { "<html>whole</HTML>\n<!-- 1 -->" } else { "<html>wh" }));
    let a = id(&site, "/a");
    make(&kept, &app, &a, T);
    assert!(matches!(make(&kept, &app, &a, T + 100), End::Failed { .. }));
    assert!(body(&kept, &a).unwrap().contains("whole"));
    // A theme without the last tag: after a few minutes this is how the page is.
    for step in 2..4 {
        assert!(matches!(make(&kept, &app, &a, T + 100 * step), End::Failed { .. }));
    }
    assert!(matches!(make(&kept, &app, &a, T + 400), End::Kept(_)));
    assert_eq!(body(&kept, &a).as_deref(), Some("<html>wh"));
}

/// PHP's own server does not say how long the answer of a script is. A page of which nobody can tell whether it is whole is asked of the app
/// by each visitor, without a render before it that is thrown away.
#[test]
fn a_page_without_a_length_that_does_not_look_whole_goes_to_the_app_and_no_copy_stands_in_its_way_for_ever() {
    let dir = dir();
    let site = app_version(&dir, 1);
    let kept = kept(&site, rules(Again::Every(100)));
    let text = |body: &str| format!("HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\n{body}").into_bytes();
    let robots = id(&site, "/robots.txt");
    let app = told(move |_, _| text("User-agent: *"));
    assert!(matches!(make(&kept, &app, &robots, T), End::Private(_)));
    assert!(kept.refused(&robots, T + 1).is_some(), "the next visitor goes straight to the app");
    // The same address was a feed before, and there is a copy of it.
    let feed = id(&site, "/feed");
    let app = told(move |_, count| text(&if count == 1 { "<rss><item>1</item></rss>".to_string() } else { format!("{count} lines") }));
    assert!(matches!(make(&kept, &app, &feed, T), End::Kept(_)));
    for step in 1..4 {
        assert!(matches!(make(&kept, &app, &feed, T + 100 * step), End::Failed { .. }));
        assert!(body(&kept, &feed).is_some());
    }
    assert!(matches!(make(&kept, &app, &feed, T + 400), End::Private(_)));
    assert_eq!(body(&kept, &feed), None);
    // Cut for the first phone that comes: the page of the others stays, and nobody is sent past it.
    let app = told(move |request, _| {
        let phone = request.header("User-Agent").is_some_and(|agent| agent.contains("Mobi"));
        format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nVary: User-Agent\r\nConnection: close\r\n\r\n{}", if phone { "<html><p>x" } else { "<html>all</html>" }).into_bytes()
    });
    let page_of_all = id(&site, "/both");
    assert!(matches!(make(&kept, &app, &page_of_all, T), End::Kept(_)));
    let phone = Class { phone: true, ..Class::default() };
    assert!(matches!(page(&kept, &app, &page_of_all, phone, Haste::Nobody, at(T + 1)).end, End::Failed { .. }));
    assert_eq!((body(&kept, &page_of_all).as_deref(), kept.refused(&page_of_all, T + 2)), (Some("<html>all</html>"), None));
}

#[test]
fn an_app_that_has_no_such_page_any_more_takes_it_away() {
    let dir = dir();
    let site = app_version(&dir, 1);
    for answer in ["404 Not Found", "301 Moved Permanently\r\nLocation: /b", "410 Gone"] {
        let kept = kept(&site, rules(Again::Every(100)));
        let app = told(move |_, count| if count == 1 { html("good") } else { format!("HTTP/1.1 {answer}\r\n\r\nno").into_bytes() });
        let a = id(&site, "/a");
        make(&kept, &app, &a, T);
        assert_eq!(kept.size().0, 1);
        assert!(matches!(make(&kept, &app, &a, T + 100), End::Public(_)), "{answer}");
        assert_eq!((body(&kept, &a), kept.size()), (None, (0, 0)));
        assert_eq!(kept.refused(&a, T + 100), None, "the page may come back at any time");
    }
}

#[test]
fn a_page_that_begins_to_set_a_cookie_is_everybodys_no_more() {
    let dir = dir();
    let site = app_version(&dir, 1);
    let kept = kept(&site, rules(Again::Every(100)));
    let app = told(|_, count| if count == 1 { html("good") } else { b"HTTP/1.1 200 OK\r\nSet-Cookie: s=1\r\n\r\nyours".to_vec() });
    let a = id(&site, "/a");
    make(&kept, &app, &a, T);
    assert!(matches!(make(&kept, &app, &a, T + 100), End::Private(_)));
    assert_eq!(body(&kept, &a), None);
    assert_eq!(kept.refused(&id(&site, "/a?p=2"), T + 101), Some(Why::sets_cookie("s=1")), "the path goes to the app, whatever its query");
    assert_eq!(kept.refused(&a, T + 100 + REFUSED_SECONDS), None, "and is tried again after a while");
}

/// A WordPress with plain addresses: a visitor who asks for a post that is gone gets an answer for him alone, at the path of the front page.
#[test]
fn a_post_that_is_gone_leaves_the_front_page_and_the_other_posts_in_memory() {
    let dir = dir();
    let site = app_version(&dir, 1);
    let kept = kept(&site, rules(Again::Every(100)));
    kept.learn_links(&site.root, &[(pick::By::Link, "/?p=1".to_string())]);
    let (front, post, gone) = (id(&site, "/"), id(&site, "/?p=1"), id(&site, "/?p=999"));
    make(&kept, &told(|_, _| html("the page")), &front, T);
    make(&kept, &told(|_, _| html("the post")), &post, T);
    let app = told(|_, _| b"HTTP/1.1 404 Not Found\r\nCache-Control: no-store, private\r\nSet-Cookie: s=1\r\n\r\ngone".to_vec());
    assert!(matches!(make(&kept, &app, &gone, T + 1), End::Private(_)));
    assert!(kept.refused(&gone, T + 2).is_some());
    assert_eq!((kept.refused(&front, T + 2), kept.refused(&post, T + 2)), (None, None));
    assert!(body(&kept, &front).is_some() && body(&kept, &post).is_some());
}

#[test]
fn a_page_that_was_the_way_to_the_installation_is_kept_soon_after_it() {
    let dir = dir();
    let site = app_version(&dir, 1);
    let front = id(&site, "/");
    // Without the statements of the app any write counts, with them each that is no housekeeping.
    for told_of in [None, Some("INSERT INTO wp_posts (post_title) VALUES ('Hello')")] {
        let kept = kept(&site, rules(Again::Every(100)));
        let app = told(|_, count| if count == 1 { b"HTTP/1.1 302 Found\r\nLocation: /wp-admin/install.php\r\nCache-Control: no-cache, no-store\r\n\r\n".to_vec() } else { html("the first post") });
        assert!(matches!(make(&kept, &app, &front, T), End::Private(_)));
        assert!(kept.refused(&front, T + REFUSED_SECONDS - 1).is_some(), "nothing was written: it stays so");
        match told_of {
            None => kept.changed(),
            Some(sql) => {
                kept.ran("SELECT option_value FROM wp_options", T * 1000);
                assert!(kept.refused(&front, T + REFUSED_SECONDS_CHANGED).is_some(), "a statement that reads changes nothing");
                kept.ran(sql, T * 1000);
            }
        }
        assert!(kept.refused(&front, T + REFUSED_SECONDS_CHANGED - 1).is_some(), "not at each write at once: a personal page would be made again and again");
        assert_eq!(kept.refused(&front, T + REFUSED_SECONDS_CHANGED), None);
        make(&kept, &app, &front, T + REFUSED_SECONDS_CHANGED);
        assert_eq!(body(&kept, &front).as_deref(), Some("the first post"));
    }
}

#[test]
fn a_write_after_a_quiet_time_is_seen_at_once_and_a_site_that_is_written_to_all_the_time_waits_longer() {
    let dir = dir();
    let site = app_version(&dir, 1);
    let kept = Arc::new(kept(&site, rules(Again::Every(3600))));
    let app = {
        let kept = Arc::clone(&kept);
        // What the relay sees while the app makes the page.
        told(move |request, count| {
            kept.ran(if request.target == "/about" { "SELECT * FROM wp_options" } else { "SELECT * FROM wp_posts" }, 1);
            html(&format!("page {count}"))
        })
    };
    let pages = ["/post", "/about", "/calm"].map(|page| id(&site, page));
    pages.iter().for_each(|page| {
        make(&kept, &app, page, T);
        kept.before(page, Class::default()).unwrap().touch(T + 1);
    });
    assert!(due(&kept, T + 40).is_empty());
    // The page was made five seconds ago, and a post comes: it is made again now, not in half a minute.
    kept.ran("INSERT INTO wp_posts (a) VALUES (1)", (T + 5) * 1000);
    assert_eq!(due(&kept, T + 5), ["/post"], "not the page of another table, and not the one whose rule says no");
    // Somebody writes each second from here on: the renders are 2, 4, 8, 16 and then 30 seconds apart.
    let mut made = Vec::new();
    for second in 5..200 {
        kept.ran("UPDATE wp_posts SET a = 2", (T + second) * 1000 - 1);
        kept.before(&pages[0], Class::default()).unwrap().touch(T + second);
        if !due(&kept, T + second).is_empty() {
            make(&kept, &app, &pages[0], T + second);
            made.push(second);
        }
    }
    let apart: Vec<u64> = made.windows(2).map(|two| two[1] - two[0]).collect();
    assert_eq!(apart, [2, 4, 8, 16, 30, 30, 30, 30, 30], "{made:?}");
    // The page of the last write is made, then it is quiet for a minute, and the next post is seen at once again.
    make(&kept, &app, &pages[0], T + 230);
    make(&kept, &app, &pages[0], T + 300);
    kept.ran("INSERT INTO wp_posts (a) VALUES (3)", (T + 301) * 1000);
    kept.before(&pages[0], Class::default()).unwrap().touch(T + 301);
    assert_eq!(due(&kept, T + 301), ["/post"]);
}

#[test]
fn a_write_during_a_render_makes_the_page_old_at_once() {
    let dir = dir();
    let site = app_version(&dir, 1);
    let kept = Arc::new(kept(&site, rules(Again::Every(3600))));
    let app = {
        let kept = Arc::clone(&kept);
        told(move |_, _| {
            kept.ran("SELECT a FROM t", 1);
            // Another visitor's request writes after the page has read the row and before its answer is whole.
            kept.ran("UPDATE t SET a = 2", T * 1000);
            html("old")
        })
    };
    let a = id(&site, "/a");
    make(&kept, &app, &a, T);
    kept.before(&a, Class::default()).unwrap().touch(T + 1);
    assert_eq!(due(&kept, T + 30), ["/a"]);
}

#[test]
fn a_change_marks_every_page_of_a_site_whose_statements_nobody_sees() {
    let dir = dir();
    let site = app_version(&dir, 1);
    let kept = kept(&site, rules(Again::Every(3600)));
    let app = told(|_, _| html("x"));
    for page in ["/a", "/b", "/calm"] {
        make(&kept, &app, &id(&site, page), T);
        kept.before(&id(&site, page), Class::default()).unwrap().touch(T + 1);
    }
    kept.changed();
    let mut found = due(&kept, T + 30);
    found.sort();
    assert_eq!(found, ["/a", "/b"]);
    assert_eq!(kept.size().0, 3, "nothing is thrown away");
    // Once the relay tells the statements, a POST that wrote nothing changes nothing.
    ["/a", "/b"].iter().for_each(|page| {
        make(&kept, &app, &id(&site, page), T + 30);
    });
    kept.ran("SELECT 1", 1);
    kept.changed();
    assert!(due(&kept, T + 90).is_empty());
}

#[test]
fn pages_that_nobody_asks_for_are_made_one_after_the_other_and_leave_time_to_the_visitors() {
    let dir = dir();
    let site = app_version(&dir, 1);
    let kept = kept(&site, rules(Again::Every(100)));
    let app = told(|_, _| html("x"));
    for page in ["/a", "/b", "/c", "/d"] {
        make(&kept, &app, &id(&site, page), T);
    }
    kept.add_listed(&site.root, &Arc::from("/c"));
    make(&kept, &app, &id(&site, "/c"), T);
    kept.before(&id(&site, "/d"), Class::default()).unwrap().touch(T + 50);
    assert_eq!(due(&kept, T + 100), ["/d", "/c idle"], "first what a visitor asked for, then one that somebody named");
    assert_eq!(due(&kept, T + 101), ["/d"], "the idle one is on");
    make(&kept, &app, &id(&site, "/c"), T + 101);
    make(&kept, &app, &id(&site, "/d"), T + 101);
    kept.rested(2_000, (T + 103) * 1000);
    assert!(due(&kept, T + 108).is_empty(), "three times as long as it took");
    assert_eq!(due(&kept, T + 109).len(), 1);
}

#[test]
fn a_page_that_nobody_wants_for_a_day_goes() {
    let dir = dir();
    let site = app_version(&dir, 1);
    let kept = kept(&site, rules(Again::Every(100)));
    make(&kept, &told(|_, _| html("x")), &id(&site, "/a"), T);
    let _ = due(&kept, T + 86_000);
    assert_eq!(kept.size().0, 1);
    let _ = due(&kept, T + 86_600);
    assert_eq!(kept.size(), (0, 0));
}

#[test]
fn the_pages_asked_for_least_recently_go_first_and_the_named_ones_last() {
    let dir = dir();
    let site = app_version(&dir, 1);
    let mut small = rules(Again::Every(100));
    small.most_bytes = 40_000;
    let kept = kept(&site, small);
    // Bytes that nothing packs, about 5,000 for each page.
    let app = told(|request, _| [&b"HTTP/1.1 200 OK\r\nContent-Type: image/x\r\n\r\n"[..], format!("{}{}", request.target, "z".repeat(5_000)).as_bytes()].concat());
    kept.add_listed(&site.root, &Arc::from("/0"));
    for n in 0..6 {
        make(&kept, &app, &id(&site, &format!("/{n}")), T + n);
    }
    assert_eq!(kept.size().0, 6);
    kept.before(&id(&site, "/1"), Class::default()).unwrap().touch(T + 100);
    for n in 6..9 {
        make(&kept, &app, &id(&site, &format!("/{n}")), T + 10 + n);
    }
    let there = |n: u32| kept.before(&id(&site, &format!("/{n}")), Class::default()).is_some();
    assert!(there(0) && there(1) && there(8), "the named one, the one that was asked for, the new one");
    assert!(!there(2) && !there(3));
    assert!(kept.size().1 <= 40_000);
    let (count, freed) = kept.evict_bytes(1);
    assert_eq!(count, 1);
    assert!(freed > 5_000 && !there(4) && there(0));
}

#[test]
fn one_path_has_so_many_pages_with_other_queries_and_a_page_is_no_larger_than_allowed() {
    let dir = dir();
    let site = app_version(&dir, 1);
    let mut few = rules(Again::Every(100));
    (few.most_variants, few.most_entry) = (3, 2_000);
    let kept = kept(&site, few);
    kept.learn_links(&site.root, &[(pick::By::Link, "/a?v=1".to_string())]);
    let app = told(|request, _| html(if request.target == "/large" { "0123456789".repeat(300) } else { String::from("x") }.as_str()));
    for n in 0..5 {
        make(&kept, &app, &id(&site, &format!("/a?v={n}")), T + n);
    }
    make(&kept, &app, &id(&site, "/a"), T);
    assert_eq!(kept.size().0, 4, "three with a query and the page itself");
    assert!(kept.before(&id(&site, "/a?v=0"), Class::default()).is_none());
    assert!(matches!(make(&kept, &app, &id(&site, "/large"), T), End::Private(_)));
    assert!(kept.refused(&id(&site, "/large"), T + 1).is_some());
}

#[test]
fn the_memory_of_the_proxy_is_asked_for_each_page_and_gets_everything_back() {
    struct Room(Mutex<(u64, u64)>);
    impl Budget for Room {
        fn free(&self, _host: &str) -> u64 {
            let room = self.0.lock().unwrap();
            room.1 - room.0
        }

        fn reserve(&self, _host: &str, bytes: u64) -> bool {
            let mut room = self.0.lock().unwrap();
            let fits = room.0 + bytes <= room.1;
            if fits {
                room.0 += bytes;
            }
            fits
        }

        fn release(&self, _host: &str, bytes: u64) {
            let mut room = self.0.lock().unwrap();
            assert!(room.0 >= bytes, "more comes back than was taken");
            room.0 -= bytes;
        }
    }
    let dir = dir();
    let site = app_version(&dir, 1);
    let kept = kept(&site, rules(Again::Every(100)));
    let room = Arc::new(Room(Mutex::new((0, 2_500 + 3 * std::mem::size_of::<Crowd>() as u64))));
    kept.set_budget(room.clone());
    let app = told(|_, count| html(&"x".repeat(count)));
    let taken = || room.0.lock().unwrap().0;
    make(&kept, &app, &id(&site, "/a"), T);
    let one = taken();
    assert_eq!(one, kept.size().1 as u64);
    make(&kept, &app, &id(&site, "/a"), T + 1);
    assert_eq!(taken(), kept.size().1 as u64, "the page before gave its bytes back");
    (0..5).for_each(|n| {
        make(&kept, &app, &id(&site, &format!("/{n}")), T);
    });
    assert_eq!(taken(), kept.size().1 as u64);
    assert!(kept.size().0 < 6 && kept.before(&id(&site, "/a"), Class::default()).is_some(), "no room is no reason to lose what is there");
    assert_eq!(kept.purge(), 3);
    assert_eq!((taken(), kept.size()), (0, (0, 0)));
    make(&kept, &app, &id(&site, "/a"), T);
    kept.go_live(Some(&app_version(&dir, 2)), &[]);
    assert_eq!((taken(), kept.size()), (0, (0, 0)), "the pages of the version before go with it");
}

#[test]
fn a_page_that_differs_for_phones_is_kept_for_both() {
    let dir = dir();
    let site = app_version(&dir, 1);
    let kept = kept(&site, rules(Again::Every(100)));
    let app = told(|request, _| {
        let agent = request.header("User-Agent").unwrap();
        format!("HTTP/1.1 200 OK\r\nVary: User-Agent, Accept-Language\r\n\r\n{} {}", if agent.contains("Mobi") { "small" } else { "wide" }, request.header("Accept-Language").unwrap_or("-")).into_bytes()
    });
    let a = id(&site, "/a");
    let phone = Class { phone: true, language: ask::languages_of("de-AT"), ..Class::default() };
    let rendered = page(&kept, &app, &a, phone, Haste::Visitor, at(T));
    let End::Kept(copy) = rendered.end else { panic!("{rendered:?}") };
    assert_eq!((&*copy.parts.plain, app.count()), (&b"small de-at"[..], 2), "asked as nobody first, and again when the page said that it differs");
    let get = |ask: &Ask<'_>| kept.copy_of(&a, ask).map(|copy| String::from_utf8(copy.parts.plain.to_vec()).unwrap());
    assert_eq!(get(&ask("/a")).as_deref(), Some("wide -"));
    assert_eq!(get(&Ask { user_agent: "x Mobile y", accept_language: "de-AT", ..ask("/a") }).as_deref(), Some("small de-at"));
    assert_eq!(get(&Ask { user_agent: "x Mobile y", accept_language: "fr", ..ask("/a") }), None, "a language that nobody asked for yet");
    // Somebody who makes up languages gets no memory of his own for each.
    for n in 0..60u8 {
        page(&kept, &app, &a, Class { language: ask::languages_of(&format!("x{n}")), ..Class::default() }, Haste::Visitor, at(T));
    }
    assert_eq!(kept.size().0, MOST_CLASSES);
    page(&kept, &app, &a, phone, Haste::Visitor, at(T));
    page(&kept, &app, &a, Class::default(), Haste::Visitor, at(T));
    // Both are made again, each as what it is.
    kept.before(&a, phone).unwrap().touch(T + 1);
    let classes: Vec<Class> = kept.due(T + 100, (T + 100) * 1000, 9).into_iter().map(|due| due.class).collect();
    assert!(classes.len() == 2 && classes[0] == phone, "{classes:?}");
}

#[test]
fn a_path_behind_a_gate_is_neither_kept_nor_given() {
    let dir = dir();
    let site = app_version(&dir, 1);
    let kept = kept(&site, rules(Again::Every(100)));
    let app = told(|_, _| html("x"));
    make(&kept, &app, &id(&site, "/members/a"), T);
    make(&kept, &app, &id(&site, "/a"), T);
    kept.set_gate(Some(Arc::new(|path| !path.starts_with("/members/"))));
    let _ = due(&kept, T + 1);
    assert_eq!(kept.size().0, 1, "the owner closed the folder a moment ago");
    assert!(kept.keeps(&site.root, "/members/a", "").is_err());
    assert!(matches!(make(&kept, &app, &id(&site, "/members/a"), T), End::Private(_)));
    assert_eq!(app.count(), 2, "the app is not even asked");
}

#[test]
fn a_page_marked_by_another_server_is_made_again() {
    let dir = dir();
    let site = app_version(&dir, 1);
    let kept = kept(&site, rules(Again::Every(3600)));
    let app = told(|_, _| html("x"));
    for page in ["/a", "/b"] {
        make(&kept, &app, &id(&site, page), T);
        kept.before(&id(&site, page), Class::default()).unwrap().touch(T + 1);
    }
    kept.heard(&word::What::Paths(vec!["/b".to_string(), "/nobody".to_string()]), 1);
    assert_eq!(due(&kept, T + 2), ["/b"]);
    kept.heard(&word::What::Tables(vec!["t".to_string()]), 1);
    assert_eq!(due(&kept, T + 31).len(), 2, "this server does not see the statements of its app: any table may be of any page");
}

#[test]
fn a_name_that_a_page_links_to_makes_pages_of_that_path() {
    let dir = dir();
    let site = app_version(&dir, 1);
    let kept = kept(&site, rules(Again::Every(100)));
    let app = told(|_, _| html("<a href='/product.php?id=5&amp;s=x'>5</a><link rel=stylesheet href='/static/a.css?v=1'>"));
    assert!(kept.keeps(&site.root, "/product.php", "id=7").is_err());
    make(&kept, &app, &id(&site, "/"), T);
    assert!(kept.keeps(&site.root, "/product.php", "id=7").is_ok());
    assert!(kept.keeps(&site.root, "/product.php", "s=7").is_err() && kept.keeps(&site.root, "/other.php", "id=7").is_err());
    assert_eq!(kept.new_loads(&site.root, false).unwrap().into_iter().collect::<Vec<_>>(), ["/static/a.css"]);
    assert_eq!(kept.new_loads(&site.root, false), None, "nothing new");
}

/// `/like/17` counts and the key in the link of a mail works once: the request that asks for a page for everybody comes without the visitor's cookies and has
/// that effect before his own.
#[test]
fn an_address_that_does_something_is_asked_by_its_visitor_alone() {
    let dir = dir();
    let site = app_version(&dir, 1);
    let kept = kept(&site, rules(Again::Every(100)));
    let app = told(|request, _| if request.target == "/" { html("<a href='/item/7f3a9b1c2d4e5f60718293a4b5c6d7e8'>chair</a><a href='/like/18'>like</a>") } else { html("done") });
    let one_time = ["/like/17", "/item/5/Delete", "/item/5/%64elete", "/newsletter/confirm/abc", "/n/Xk29dQ7vLp3TzR8w", "/for/anna@example.org", "/chair/7f3a9b1c2d4e5f60718293a4b5c6d7e8"];
    for page in one_time {
        assert!(matches!(make(&kept, &app, &id(&site, page), T), End::Private(Why::NoLook)), "{page}");
    }
    assert_eq!(app.count(), 0, "nobody but the visitor asks for them");
    for page in ["/", "/join", "/2026/12/hello-world/", "/phone-15-pro-max", "/chunks/4f9a21c07be35d18.js", "/item/7f3a9b1c2d4e5f60718293a4b5c6d7e8"] {
        assert!(matches!(make(&kept, &app, &id(&site, page), T), End::Kept(_)), "{page}");
    }
    assert!(kept.keeps(&site.root, "/like/18", "").is_err(), "the button of a deed is a link too");
    kept.learn_links(&site.root, &[(pick::By::Sitemap, "/docs/list/add".to_string())]);
    assert!(kept.keeps(&site.root, "/docs/list/add", "").is_ok() && kept.keeps(&site.root, "/docs/list/remove", "").is_err(), "a list of pages says it");
}

#[test]
fn while_a_share_is_on_the_pages_of_both_versions_are_made_again() {
    let dir = dir();
    let (one, two) = (app_version(&dir, 1), app_version(&dir, 2));
    let kept = kept(&one, rules(Again::Every(100)));
    kept.open(&two);
    kept.set_rules(&two.root, rules(Again::Every(100)));
    kept.go_live(Some(&one), &[two.root, one.root]);
    let app = told(|_, _| html("x"));
    for site in [&one, &two] {
        make(&kept, &app, &id(site, "/a"), T);
        kept.before(&id(site, "/a"), Class::default()).unwrap().touch(T + 1);
    }
    let roots: HashSet<[u8; 32]> = kept.due(T + 100, (T + 100) * 1000, 9).into_iter().map(|due| due.id.root).collect();
    assert_eq!(roots, HashSet::from([one.root, two.root]));
}

#[test]
fn pages_that_a_visitor_makes_up_leave_nothing_behind() {
    let dir = dir();
    let site = app_version(&dir, 1);
    let mut few = rules(Again::Every(100));
    few.most_variants = 8;
    let kept = kept(&site, few);
    // The site links to `p` as to a page, and to `x` for people only.
    let app = told(|_, _| html("<a href='/?p=1'>one</a> <a rel='nofollow' href='/?x=1'>onto the list</a>"));
    make(&kept, &app, &id(&site, "/"), T);
    let asked = app.count();
    for n in 0..200 {
        make(&kept, &app, &id(&site, &format!("/?x={n}")), T);
    }
    assert_eq!(app.count(), asked, "the app is not asked for everybody what the site does not call a page");
    for n in 0..200 {
        make(&kept, &app, &id(&site, &format!("/?p={n}")), T);
    }
    let inner = kept.lock();
    assert!(inner.sets[0].states.len() <= 9, "{} states of 9 pages", inner.sets[0].states.len());
}

#[test]
fn a_site_that_leaves_the_relay_goes_back_to_marking_all_pages() {
    let dir = dir();
    let site = app_version(&dir, 1);
    let kept = kept(&site, rules(Again::Every(3600)));
    kept.ran("SELECT 1", 1);
    kept.untold();
    make(&kept, &told(|_, _| html("x")), &id(&site, "/a"), T);
    kept.before(&id(&site, "/a"), Class::default()).unwrap().touch(T + 1);
    kept.changed();
    assert_eq!(due(&kept, T + 30), ["/a"]);
}
