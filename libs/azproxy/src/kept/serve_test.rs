use std::{sync::Barrier, thread};

use azul_storage::testing::TempDir;

use super::{
    super::{
        ask::Door,
        bed::{app_version, ask, html, id, kept, rules, told},
        render::{Answer, By},
        rules::Again,
    },
    *,
};
use crate::fixtures::HOST;

const T: u64 = 1_800_000_000;
const WAIT: Duration = Duration::from_secs(10);

fn times() -> Times {
    Times { now: T, now_ms: 1 }
}

/// A proxy with one site whose pages are kept, and its memory.
fn proxy(dir: &TempDir) -> (Sites, Arc<Shared>, Arc<Site>) {
    let site = app_version(dir, 1);
    let shared = Arc::new(Shared::new(None));
    shared.set_arc(Arc::clone(&site));
    let sites = Sites::new();
    sites.add(HOST, Arc::clone(&shared));
    shared.kept.set_rules(&site.root, rules(Again::Every(100)));
    (sites, shared, site)
}

fn head(target: &str, more: &str) -> Vec<u8> {
    format!("GET {target} HTTP/1.1\r\nHost: {HOST}{more}").into_bytes()
}

fn give(seat: &mut Seat, sites: &Sites, head: &[u8], name: Option<&str>, now: u64) -> Option<(String, bool)> {
    let mut out = Vec::new();
    let given = seat.give(sites, head, None, name, name.is_some(), true, now, true, &mut out)?;
    let (keep, body) = (given.keep, given.body.map(|body| body.to_vec()).unwrap_or_default());
    out.extend_from_slice(&body);
    Some((String::from_utf8_lossy(&out).into_owned(), keep))
}

#[test]
fn a_page_in_memory_answers_whoever_brings_nothing_of_his_own() {
    let dir = TempDir::new("kept");
    let (sites, shared, site) = proxy(&dir);
    let app = told(|_, _| html("hello"));
    let mut seat = Seat::default();
    assert!(give(&mut seat, &sites, &head("/a", ""), None, T).is_none());
    assert!(matches!(first(&shared.kept, &app, &id(&site, "/a"), &ask("/a"), None, WAIT, times()), Found::Copy { made: true, .. }));
    assert!(matches!(first(&shared.kept, &app, &id(&site, "/a"), &ask("/a"), None, WAIT, times()), Found::Copy { made: false, .. }));
    let (text, keep) = give(&mut seat, &sites, &head("/a", ""), None, T + 5).expect("the seat sees the new page");
    assert!(text.starts_with("HTTP/1.1 200 OK") && text.ends_with("hello") && text.contains("Age: 5\r\n") && keep, "{text}");
    assert!(give(&mut seat, &sites, &head("/a?utm_source=x", "\r\nCookie: _ga=1"), None, T).is_some(), "advertising and its cookies");
    assert!(!give(&mut seat, &sites, &head("/a", "\r\nConnection: close"), None, T).unwrap().1);
    for (target, more) in [("/a?x=1", ""), ("/b", ""), ("/a", "\r\nCookie: wordpress_logged_in_x=me"), ("/a", "\r\nCookie: azp-fresh=1"), ("/a", "\r\nAuthorization: x"), ("/%61", ""), ("/a/", "")] {
        assert!(give(&mut seat, &sites, &head(target, more), None, T).is_none(), "{target}{more}");
    }
    let other = format!("GET /a HTTP/1.1\r\nHost: other.example").into_bytes();
    assert!(give(&mut seat, &sites, &other, None, T).is_none());
    // Over HTTPS the page is another one: its links begin with https.
    assert!(give(&mut seat, &sites, &head("/a", ""), Some(HOST), T).is_none());
    assert_eq!(app.count(), 1);
}

#[test]
fn over_tls_the_name_of_the_handshake_has_to_be_the_host() {
    let dir = TempDir::new("kept");
    let (sites, shared, site) = proxy(&dir);
    let app = told(|_, _| html("hello"));
    let page = Id { door: Door { secure: true, port: 0 }, ..id(&site, "/a") };
    assert!(matches!(first(&shared.kept, &app, &page, &ask("/a"), None, WAIT, times()), Found::Copy { .. }));
    let mut seat = Seat::default();
    assert!(give(&mut seat, &sites, &head("/a", ""), Some(HOST), T).unwrap().0.contains("Strict-Transport-Security"));
    assert!(give(&mut seat, &sites, &head("/a", ""), Some("other.example"), T).is_none());
    let mut out = Vec::new();
    assert!(seat.give(&sites, &head("/a", ""), None, None, true, true, T, true, &mut out).is_none() && out.is_empty());
}

#[test]
fn a_seat_sees_at_once_what_changed() {
    let dir = TempDir::new("kept");
    let (sites, shared, site) = proxy(&dir);
    let app = told(|_, _| html("hello"));
    let mut seat = Seat::default();
    let there = |seat: &mut Seat| give(seat, &sites, &head("/a", ""), None, T).is_some();
    let _ = first(&shared.kept, &app, &id(&site, "/a"), &ask("/a"), None, WAIT, times());
    assert!(there(&mut seat));
    shared.kept.set_open(false);
    assert!(!there(&mut seat), "a preview is on: each request is looked at by itself");
    shared.kept.set_open(true);
    assert!(there(&mut seat));
    shared.kept.purge();
    assert!(!there(&mut seat));
    let _ = first(&shared.kept, &app, &id(&site, "/a"), &ask("/a"), None, WAIT, times());
    assert!(there(&mut seat));
    shared.set_arc(app_version(&dir, 2));
    assert!(!there(&mut seat), "another version has other pages");
    sites.remove(HOST);
    assert!(give(&mut seat, &sites, &head("/static/a.css", ""), None, T).is_none(), "the site is gone");
}

#[test]
fn many_who_ask_for_a_page_that_is_not_there_wait_for_one_render() {
    let dir = TempDir::new("kept");
    let site = app_version(&dir, 1);
    let kept = kept(&site, rules(Again::Every(100)));
    let app = told(|_, _| {
        thread::sleep(Duration::from_millis(200));
        html("hello")
    });
    let barrier = Barrier::new(20);
    thread::scope(|scope| {
        for _ in 0..20 {
            scope.spawn(|| {
                barrier.wait();
                let Found::Copy { copy, .. } = first(&kept, &app, &id(&site, "/a"), &ask("/a"), None, WAIT, times()) else { panic!("no page") };
                assert_eq!(&*copy.parts.plain, b"hello");
            });
        }
    });
    assert_eq!(app.count(), 1);
}

/// An app that has each request until its time is over.
struct Hangs(std::sync::atomic::AtomicUsize);

impl App for Hangs {
    fn is_page(&self, _site: &Arc<Site>, _text: &str) -> bool {
        true
    }

    fn ask(&self, _site: &Arc<Site>, _request: &azrun::http::Request, _secure: bool, _most: usize) -> Answer {
        self.0.fetch_add(1, Ordering::SeqCst);
        thread::sleep(Duration::from_millis(200));
        Answer { by: By::OverTime, ..Answer::default() }
    }
}

#[test]
fn who_waits_for_a_page_that_runs_over_its_time_is_told_so_and_does_not_ask_the_app_himself() {
    let dir = TempDir::new("kept");
    let site = app_version(&dir, 1);
    let kept = kept(&site, rules(Again::Every(100)));
    let app = Hangs(Default::default());
    let barrier = Barrier::new(10);
    thread::scope(|scope| {
        for _ in 0..10 {
            scope.spawn(|| {
                barrier.wait();
                assert!(matches!(first(&kept, &app, &id(&site, "/a"), &ask("/a"), None, WAIT, times()), Found::OverTime));
            });
        }
    });
    assert_eq!(app.0.load(Ordering::SeqCst), 1);
}

#[test]
fn an_answer_for_everybody_that_is_no_page_is_shared_once_and_a_private_one_never() {
    let dir = TempDir::new("kept");
    let site = app_version(&dir, 1);
    let kept = kept(&site, rules(Again::Every(100)));
    let app = told(|request, _| match request.target.as_str() {
        "/gone" => b"HTTP/1.1 404 Not Found\r\n\r\nno".to_vec(),
        "/broken" => b"HTTP/1.1 502 Bad Gateway\r\n\r\ndown".to_vec(),
        "/busy" => b"HTTP/1.1 503 Service Unavailable\r\nSet-Cookie: session=1\r\n\r\nlater".to_vec(),
        "/home" => b"HTTP/1.1 302 Found\r\nLocation: /en/\r\nVary: Accept-Language\r\n\r\n".to_vec(),
        _ => b"HTTP/1.1 200 OK\r\nSet-Cookie: session=1\r\n\r\nyours".to_vec(),
    });
    let way = |page: &'static str| first(&kept, &app, &id(&site, page), &ask(page), None, WAIT, times());
    assert!(matches!(way("/gone"), Found::Bytes(answer) if answer.ends_with(b"no")));
    assert!(matches!(way("/broken"), Found::Bytes(answer) if answer.ends_with(b"down")));
    assert!(matches!(way("/mine"), Found::Ask), "a session that one visitor got is never handed to another");
    assert!(matches!(way("/busy"), Found::Ask), "nor with an answer that says that it failed");
    assert!(matches!(way("/home"), Found::Ask), "a redirect by the language of the visitor");
    assert!(page_of(&kept, &site, &ask("/home"), false, T).is_none());
    assert!(page_of(&kept, &site, &ask("/mine"), false, T).is_none(), "and the path is not tried again for a while");
    assert!(page_of(&kept, &site, &ask("/gone"), false, T).is_some());
    assert_eq!(kept.size().0, 0);
}

#[test]
fn a_request_for_a_page_is_told_from_one_for_the_app() {
    let dir = TempDir::new("kept");
    let site = app_version(&dir, 1);
    let kept = kept(&site, rules(Again::Every(100)));
    let page = |ask: &Ask<'_>| page_of(&kept, &site, ask, false, T).map(|id| id.text.to_string());
    assert_eq!(page(&ask("/a?utm_source=x")).as_deref(), Some("/a"));
    assert_eq!(page(&Ask { port: 80, ..ask("/a") }).as_deref(), Some("/a"));
    assert_eq!(page(&Ask { port: 8080, ..ask("/a") }), None, "nobody listens there: a visitor made it up");
    kept.ports().set(false, 8080);
    assert_eq!(page_of(&kept, &site, &Ask { port: 8080, ..ask("/a") }, false, T).unwrap().door, Door { secure: false, port: 8080 });
    assert!(page_of(&kept, &site, &Ask { port: 8080, ..ask("/a") }, true, T).is_none());
    assert_eq!(page(&ask("/a?x=1")), None);
    assert_eq!(page(&ask("/never/a")), None);
    assert_eq!(page(&Ask { cookie: "login=1", ..ask("/a") }), None);
    assert_eq!(page(&Ask { host: "127.0.0.1", ..ask("/a") }), None, "a page made for another name has other links");
}

/// A site of files whose next version lacks one, denies one, redirects one and has one that is too large to be held as it is. What the
/// memory gives is what the live version says, and only a file whose name says its content comes from the version before.
#[test]
fn a_file_of_the_version_before_is_given_only_when_its_name_says_what_is_in_it() {
    use super::super::{bed::{text, version}, fixed};
    let dir = TempDir::new("kept");
    let hashed = "app.01ab456789abcdef.js";
    let grown = "<p>grown</p>".repeat(2_000);
    let one = version(&dir, 1, &text("static", ""), &[("index.html", b"one"), ("404.html", b"none"), ("secret.pdf", b"secret"), ("moved.html", b"moved"), (hashed, b"old script")]);
    let rules = "[[redirect]]\nfrom = \"/moved.html\"\nto = \"/\"\nstatus = 301\n";
    let two = version(&dir, 2, &text("static", rules), &[("index.html", grown.as_bytes()), ("404.html", b"none"), ("variants/br/index.html", b"packed")]);
    let shared = Arc::new(Shared::new(None));
    let sites = Sites::new();
    sites.add(HOST, Arc::clone(&shared));
    let mut seat = Seat::default();
    let mut get = |target: &str, more: &str| give(&mut seat, &sites, &head(target, more), None, T).map(|(text, _)| text);
    for site in [&one, &two] {
        shared.set_arc(Arc::clone(site));
        shared.kept.set_files(&site.root, fixed::files_of(site, &std::collections::BTreeSet::new(), sites.pins()));
        if site.version == 1 {
            assert!(["/secret.pdf", "/moved.html", "/"].iter().all(|path| get(path, "").is_some()));
        }
    }
    for path in ["/secret.pdf", "/moved.html"] {
        assert_eq!(get(path, ""), None, "{path} is what the live version says of it");
    }
    assert!(get(&format!("/{hashed}"), "").unwrap().ends_with("old script"), "a page that is open still loads it");
    assert!(get("/", "\r\nAccept-Encoding: br").unwrap().contains("Content-Encoding: br"));
    assert_eq!(get("/", ""), None, "the plain form is too large to be held: the disk has it");
    // The memory is wanted elsewhere: what is left is still nothing of the version before.
    shared.kept.set_files(&two.root, super::super::table::Files::new());
    assert_eq!(get("/", "\r\nAccept-Encoding: br"), None);
    shared.kept.drop_older();
    assert_eq!(get(&format!("/{hashed}"), ""), None);
}

#[test]
fn a_gate_holds_for_files_and_pages_from_the_moment_it_is_there() {
    use super::super::fixed;
    let dir = TempDir::new("kept");
    let (sites, shared, site) = proxy(&dir);
    let app = told(|_, _| html("hello"));
    let _ = first(&shared.kept, &app, &id(&site, "/members"), &ask("/members"), None, WAIT, times());
    let loads = ["/static/a.css".to_string()].into();
    shared.kept.set_files(&site.root, fixed::files_of(&site, &loads, sites.pins()));
    let mut seat = Seat::default();
    let mut there = |path: &str| give(&mut seat, &sites, &head(path, ""), None, T).is_some();
    assert!(there("/members") && there("/static/a.css"));
    shared.kept.set_gate(Some(Arc::new(|path| path == "/open")));
    assert!(!there("/members") && !there("/static/a.css"));
    shared.kept.set_gate(None);
    assert!(there("/static/a.css"));
}

#[test]
fn what_the_memory_answers_is_in_the_numbers_of_the_site() {
    use azlin_metrics::tally::{cell::Span, count, ServerId};
    let dir = TempDir::new("kept");
    let (sites, shared, site) = proxy(&dir);
    let app = told(|_, _| html("hello"));
    let _made = first(&shared.kept, &app, &id(&site, "/a"), &ask("/a"), None, WAIT, times());
    shared.numbers.fold(T, 0, None);
    let mut seat = Seat::default();
    let browser = "\r\nUser-Agent: Mozilla/5.0 (X11; Linux x86_64) Firefox/146.0\r\nReferer: https://news.example/x";
    for (more, status, sent) in [(browser, 200, 5), ("\r\nUser-Agent: curl/8", 200, 5)] {
        let (head, mut out) = (head("/a", more), Vec::new());
        let given = seat.give(&sites, &head, None, None, false, true, T, true, &mut out).unwrap();
        assert_eq!((given.status, given.body.map(|body| body.len()), given.ask.referrer.is_empty()), (status, Some(sent), more != browser));
        crate::numbers::of_memory(0, &given, None, Duration::from_micros(30));
    }
    let tag = {
        let (head, mut out) = (head("/a", ""), Vec::new());
        seat.give(&sites, &head, None, None, false, true, T, true, &mut out).unwrap();
        String::from_utf8(out).unwrap().lines().find_map(|line| line.strip_prefix("ETag: ").map(str::to_string)).unwrap()
    };
    let (again, mut out) = (head("/a", &format!("{browser}\r\nIf-None-Match: {tag}")), Vec::new());
    let given = seat.give(&sites, &again, None, None, false, true, T, true, &mut out).unwrap();
    assert_eq!(given.status, 304);
    crate::numbers::of_memory(0, &given, None, Duration::from_micros(30));
    shared.numbers.fold(T + 1, 1, None);
    let book = shared.numbers.book(ServerId([1; 8]));
    let hour = &book.cells.iter().find(|(key, _)| key.span == Span::Hour).unwrap().1.cell;
    assert_eq!([count::REQUESTS, count::FROM_MEMORY, count::ANSWERED, count::REDIRECTED, count::PAGES, count::ROBOT_REQUESTS, count::BYTES].map(|id| hour.get(id)), [3, 3, 2, 1, 2, 1, 0]);
}
